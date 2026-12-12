# Cryptography and post-quantum readiness

This page lists every place the app uses cryptography. For each one it says
what a large quantum computer would mean for it, and what protects it now.
A guard test (`public_key_crypto_is_in_the_inventory` in
`apps/server/src/structure_guards.rs`) fails when a source file starts
using public-key cryptography without being listed here. So when you add
one, add its row.

## The two threats

- **Recorded now, read later.** Someone stores encrypted traffic or files
  today. Once a quantum computer can break the key exchange (X25519, P-256
  ECDH, RSA), they open the recording. This matters now for anything that
  stays sensitive for years: conversations, prompts sent to model
  providers, credentials and backups. The fix is a post-quantum key
  exchange, and here that is always a hybrid with X25519, so it is never
  weaker than today's.
- **Forgery.** A quantum computer derives a signing key from its public
  key, then signs what it likes. This only matters once such a machine
  exists. But a public key that lives for years (a published one, or one
  derived from a long-lived master key) is exposed the whole time, and
  rotating every verifier takes time. The fix is a post-quantum signature
  next to the classical one.

Symmetric cryptography (AES-256, HMAC-SHA256, SHA-256, Argon2id) is not
broken by a quantum computer. Grover's search at most halves the effective
key length, and 256-bit keys leave 128 bits. Nothing symmetric here needs
replacing.

## Inventory

| Boundary | Algorithm | Where | Quantum exposure | State |
| --- | --- | --- | --- | --- |
| Outbound HTTPS: model providers, GitHub, push services, webhooks, wake-ups, sign-in providers, link previews, object storage, hosts reaching the server, test tools | TLS 1.3 key exchange **X25519MLKEM768** (ML-KEM-768 + X25519) offered first; X25519 fallback | `crates/tls/src/lib.rs`, used by every `reqwest` client (`apps/server/src/outbound.rs`, `apps/server/src/ai/gateway.rs`, `apps/server/src/auth/workos.rs`, `apps/server/src/github.rs`, `apps/server/src/push.rs`, `crates/host-protocol/src/client.rs`, `crates/builtin-host/src/harness/claude_cloud.rs`, `crates/host-conformance/src/server.rs`, `crates/delivery-contract/src/main.rs`, `crates/delivery-contract/src/server.rs`) | Recorded-now traffic is safe when the far end speaks the hybrid | **Done.** `AGENT_WORKSPACE_TLS_POST_QUANTUM=require` refuses servers that don't |
| Email (SMTP STARTTLS and implicit TLS) | Same TLS | `apps/server/src/mail/smtp.rs` | Same | **Done** |
| PostgreSQL over TLS | sqlx on rustls with aws-lc-rs, which offers X25519MLKEM768 first. sqlx builds its own TLS and can't take ours, so `require` is checked once at start | `apps/server/Cargo.toml` (`tls-rustls-aws-lc-rs`), `apps/server/src/db.rs` | Same | **Done**, when the database speaks TLS 1.3. Under `require` the server won't start against a database across the network unless its URL insists on TLS (`sslmode=require`, `verify-ca` or `verify-full`) and the database agrees on the hybrid (a Unix socket or loopback address never leaves the machine). A separate `AGENT_WORKSPACE_DATABASE_LISTEN_URL`, and the URL a backup, restore or drill connects with, pass the same check |
| Certificates the server checks | The web's roots (webpki-roots), classical signatures | `crates/tls/src/lib.rs` | A forged certificate only matters at the moment of connecting. Public CAs don't issue post-quantum certificates yet | Upstream: follow rustls and the CAs |
| Browser to the public address | Cloudflare's edge TLS | Cloudflare | Modern browsers (Chrome, Edge, Firefox, Safari 26) already negotiate X25519MLKEM768 with Cloudflare | Nothing to do in the app |
| Edge to origin (Cloudflare tunnel) | cloudflared's tunnel | The host | Post-quantum on the QUIC transport. The HTTP/2 transport isn't | Operator: keep cloudflared current and on QUIC (checklist below) |
| The app's own listener | Plain HTTP on 127.0.0.1 behind the tunnel | `apps/server/src/main.rs` | Never leaves the machine | Nothing to do |
| Live tickets and publishes to a live service | **Ed25519 + ML-DSA-87** (FIPS 204). Both must verify, each in its own domain | `apps/server/src/signing.rs`, `apps/server/src/realtime/contract/ticket.rs`, `apps/server/src/realtime/contract/http.rs` | Keys are derived from the long-lived keyring master key, and the public key is published. Hybrid signing holds while either algorithm does | **Done** (contract `v: 2`; version 1 is refused) |
| Web Push message encryption and VAPID | RFC 8291 (ECDH P-256, AES-128-GCM) and ES256 | `apps/server/src/push/web_push.rs` | The web standard allows nothing else, and push services hold the ciphertext | **Mitigated.** Pushes carry ids, links and buttons only. The phone fetches the words over the app's own TLS with the push's receipt (`apps/server/src/push/receipts.rs`, `apps/web/public/sw.js`) |
| GitHub App authentication | RS256 JWT, RSA private key | `apps/server/src/github.rs` | GitHub requires RS256. The JWT travels only inside post-quantum TLS, and the private key is a sealed secret | Upstream: GitHub |
| Sign-in with OIDC and WorkOS | RS256/384/512 and ES256/384 ID tokens, checked against the provider's keys | `apps/server/src/auth/oidc.rs`, `apps/server/src/auth/workos/agents.rs` | A forged ID token would need the provider's key broken. The keys are fetched over post-quantum TLS | Upstream: providers (ML-DSA for JOSE is still an IETF draft) |
| Test fixtures | P-256 and RSA keys made in tests | `apps/server/tests/integration/oidc_sign_in.rs` and other tests | None | Not shipped |
| Secrets at rest | AES-256-GCM envelope encryption, 256-bit master keys | `apps/server/src/secrets.rs` | None | Keep |
| Keys derived for one purpose (file links, live keys) | HMAC-SHA256 over the master key | `apps/server/src/secrets.rs` | None | Keep |
| Passwords | Argon2id | `apps/server/src/auth/password.rs` | None | Keep |
| Sessions, API tokens, push receipts, action tokens, invitations | 256-bit random values, stored as SHA-256 hashes | `apps/server/src/auth/mod.rs` and their owners | None | Keep |
| Webhook and host-protocol signatures, presigned object links, cursors | HMAC-SHA256 | `apps/server/src/delivery/sign.rs`, `crates/host-protocol/src/lib.rs`, `apps/server/src/files/object.rs`, `apps/server/src/delivery/cursor.rs` | None | Keep |
| Two-factor codes | TOTP (HMAC-SHA1, RFC 6238), seeds sealed with the secrets | `apps/server/src/account_security.rs` | None. HMAC-SHA1 is still a sound MAC, and authenticator apps need it | Keep |
| Backups | age, encrypted to post-quantum recipients only (`age1pq1…`, ML-KEM-768 + X25519) | `apps/server/src/backup.rs`, `deploy/redhat/agent-workspace-backup-lib.sh` | Sets are kept for years: the clearest recorded-now case | **Done** in the tools. Classical keys are refused unless `--classical-recipients allow` / `BACKUP_CLASSICAL_RECIPIENTS=allow`. Operator: new keys (checklist) |
| Copying backups and deploying over SSH | OpenSSH key exchange | The host and the Mac | OpenSSH 9.0+ uses `sntrup761x25519` by default, and 9.9+ `mlkem768x25519`. Older servers fall back to classical | Operator (checklist) |

## Rules for new code

- **Transport.** Every outbound HTTP client starts from
  `agent_workspace_tls::http_client_builder()`, and every raw TLS
  connection from `agent_workspace_tls::client_config()`. `reqwest` has no
  crypto provider of its own here, so a client built any other way panics
  in tests instead of quietly speaking classical TLS. `ring` is not in the
  dependency tree; keep it out.
- **Signatures the app makes for others to check** go through
  `apps/server/src/signing.rs` (hybrid Ed25519 + ML-DSA-87). Give each new
  use its own `Domain` and its own key purpose.
- **Don't invent cryptography.** The primitives come from aws-lc-rs (the
  AWS-LC library; its ML-KEM and ML-DSA are FIPS-validated in its FIPS
  build), through rustls and the two modules above.
- **New public-key cryptography gets a row here,** and the guard test
  checks that it does.

## Settings

| Setting | Values | Effect |
| --- | --- | --- |
| `AGENT_WORKSPACE_TLS_POST_QUANTUM` | `prefer` (default), `require` | `require` offers only X25519MLKEM768, so a server without it can't be reached. For the database, which sqlx connects to with its own TLS, the server checks at start that the URL insists on TLS (`sslmode=require` or `verify-*`) and that the database agrees on the hybrid, and won't start otherwise; the same goes for a separate `AGENT_WORKSPACE_DATABASE_LISTEN_URL` and for backups, restores and drills. sqlx still offers X25519 after the hybrid, so a database set to prefer a classical group could pick it. Anything else stops the server at start |
| `backup … --classical-recipients` | `refuse` (default), `allow` | `allow` lets the server's backup command encrypt to classical age keys |
| `BACKUP_CLASSICAL_RECIPIENTS` (backup.env) | `refuse` (default), `allow` | The same for the host's backup scripts |

`agent-workspace-server tls-check HOST[:PORT]…` connects to each address and
reports the TLS version and key exchange it settled on, without sending a
request. Use it to see which outside services already speak the hybrid.

## Operator checklist (the live host)

Each of these changes the host, so each needs the owner's OK first.

1. **Backup keys.** Install age 1.3 or later. EPEL may lag, so check
   `age --version`. Make two key pairs off the host with `age-keygen -pq`,
   then put their `age1pq1…` public keys in the recipients files
   ([backups.md](backups.md)). Keep the old classical identities until
   every set encrypted to them has aged out.
2. **Tunnel.** Check that `cloudflared --version` is current and that the
   tunnel runs on QUIC (`protocol: quic`, or `auto` with QUIC working).
   The HTTP/2 fallback isn't post-quantum.
3. **SSH.** Check `ssh -V` on the host and the Mac. Run
   `ssh -v host true 2>&1 | grep 'kex: algorithm'` and expect
   `mlkem768x25519-sha256` or `sntrup761x25519-sha512`.
4. Optionally, set `AGENT_WORKSPACE_TLS_POST_QUANTUM=require` once
   `tls-check` shows that every service the workspace uses speaks the
   hybrid.
