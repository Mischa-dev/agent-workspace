# Sign-in

People sign in with a password, with one or more sign-in providers, or
both. A provider is any OpenID Connect issuer (Keycloak, Pocket ID,
Authentik, Google, …) or WorkOS. This page is how to set them up, how a
sign-in finds its account, and how to move people from one provider to
another without locking anyone out.

Agents and connected apps never sign in through any of this. Their
tokens (connection secrets, API tokens, the OAuth tokens apps get from
this server, WorkOS agent tokens) keep working whatever people's
providers are, including with WorkOS turned off for people.

## Accounts and identities

An account is a person here: their username, workspaces, messages. An
identity is what a provider says about someone: its issuer and the
subject it gives them. An account can have one identity from each issuer
and any number of issuers, so the same person can sign in with Home today
and Google tomorrow and land in the same account.

A sign-in through a provider ends in one of these:

1. **The provider's rules refuse it.** Its required claims don't hold, or
   its email domains don't include a verified email the provider sent.
   Nobody gets in, linked or not. The sign-in page says "isn't allowed".
2. **The identity is linked.** It signs in to that account.
3. **Someone signed in is linking it** from Account › Profile › Sign-in.
   It links to their account, unless it is already another account's.
4. **The provider is trusted with email** (`trust_email`), or an operator
   offered this account the link, and the provider says the email is
   verified, and one account here has that verified email. It links to
   that account.
5. **Sign-up is allowed** (`allow_signup`), and no account here has that
   email. A new account is made, named from the claims, and it joins the
   workspaces the provider's `join` rules name.
6. Otherwise nothing happens. The sign-in page says there's no account
   for that sign-in yet.

An email the provider doesn't say it verified never links an account and
never makes one. The rules live in `crates/kernel/src/sign_in.rs`, with a
property test that every sign-in reaches only the account they allow.

A session remembers the provider it began with. When that provider is
taken out of the configuration, its sessions stop working at once (and
work again if it comes back). Turning passwords off does the same for
password sessions. Unlinking an identity ends the sessions it started.

## The provider list

Put the providers in `AGENT_WORKSPACE_SIGN_IN_PROVIDERS` as TOML (or JSON
starting with `{`), or keep the document in a file and name it with
`AGENT_WORKSPACE_SIGN_IN_PROVIDERS_FILE`. The server checks it at start
and refuses to start with a clear message naming the provider and the
field that is wrong.

```toml
# Whether passwords work at all (default true).
password = false
# The provider the sign-in page goes straight to.
auto = "home"

[[providers]]
id = "home"                      # lowercase letters, digits, dashes
kind = "oidc"                    # or "workos"
name = "Home"                    # shown on the sign-in page and in settings
label = "Continue with Home"     # default: "Continue with <name>"
icon = "https://id.example.com/favicon.svg"  # https, or a path on this server
issuer = "https://id.example.com/realms/cloud"
client_id = "workspace"
client_secret_path = "/etc/agent-workspace/home-client-secret"  # owner-only
scopes = ["openid", "email", "profile"]   # the default
allow_signup = false             # default false
trust_email = true               # default false
email_domains = ["example.com"]  # optional
require = [{ claim = "resource_access.workspace.roles", value = "user" }]
logout = "provider"              # or "local"

# Where the claims are, when not the usual names.
[providers.claims]
username = "preferred_username"
name = "name"
email = "email"
email_verified = "email_verified"
picture = "picture"
groups = "groups"

# Workspaces people join on their first sign-in (by workspace address).
[[providers.join]]
workspace = "acme"
group = "engineering"            # or email_domain = "example.com", or neither
role = "member"                  # or "admin"
```

| Field | Meaning |
| --- | --- |
| `id` | The provider's id in addresses and settings. Identities are kept by issuer, so renaming it loses nothing. |
| `kind` | `oidc` or `workos`. WorkOS takes its credentials from `AGENT_WORKSPACE_WORKOS_*`, never from the list. |
| `issuer`, `client_id`, `client_secret_path` | For `oidc`: the issuer (`https`, its discovery document at `<issuer>/.well-known/openid-configuration`), this server's client id there, and an owner-only file with the client secret. Secrets are only ever read from a file. |
| `allow_signup` | Whether someone new gets an account through it. |
| `trust_email` | Whether a verified email it sends links to the account with that verified email here. Turn it on only for a provider whose users can't set an email they don't own. |
| `email_domains` | Only people with a verified email in one of these domains get in. |
| `require` | Claims that must all hold. A dotted claim reads inside objects (`resource_access.workspace.roles`); a list claim holds when the value is in it. Claims in a signed access token count too, which is where Keycloak puts client roles. |
| `claims` | Where to read each claim, when the provider uses other names. |
| `join` | Workspaces new accounts join, by a group (from the `groups` claim, a leading `/` ignored), a verified email domain, or everyone. Only the first sign-in that links the identity joins; later ones don't add memberships back. |
| `logout` | `provider` (the default): signing out here also signs out at the provider. `local`: only here. |

The same settings for one OpenID Connect provider and WorkOS can come
from the environment instead (`AGENT_WORKSPACE_OIDC_*`,
`AGENT_WORKSPACE_WORKOS_*`, listed in
[Configuration](configuration.md#sign-in)). Use one place or the other:
setting both is refused.

### Which provider starts by itself

With `auto` (or `AGENT_WORKSPACE_SIGN_IN_AUTO`) set, or with passwords off
and exactly one provider, `/sign-in` and `/login` go straight to that
provider. The page waits for a click instead after a failed sign-in,
after signing out (`/sign-in?signedOut=1`), and at `/sign-in?choose=1`,
where the "Sign in another way" link on the redirecting page goes.

### Signing out

Signing out ends the session here. For an OpenID Connect provider with
`logout = "provider"` whose discovery document has an
`end_session_endpoint`, the browser then goes there with this server's
`client_id` and `post_logout_redirect_uri=<public origin>/sign-in?signedOut=1`,
which must be allowed at the provider.

A provider can also tell this server that someone signed out there
([back-channel logout](https://openid.net/specs/openid-connect-backchannel-1_0.html)):
set its back-channel logout address to
`<public origin>/auth/oidc/backchannel-logout`. A logout token ends the
session it names (`sid`), or every session that identity started here
(`sub`). Tokens are checked against the provider's keys, audience and
issuer, and must be no more than five minutes old.

## Linking and unlinking

People link a provider in **Account › Profile › Sign-in**: it sends them
to the provider and links what comes back to the signed-in account. They
can unlink one there too, except their last way in.

Operators (the server's operators, from an owner's workspace) see every
person's identities in **Settings › Workspace › Sign-in**, with a filter
for people who haven't linked a given provider. There they can:

- **Offer a link.** For seven days, that account links the provider by
  its verified email on its next sign-in, as if the provider were
  trusted with email, for that account only.
- **Unlink** an identity, even someone's last way in. Its sessions end.

## Examples

### Keycloak

Make a client: OpenID Connect, client authentication on, standard flow
on, valid redirect URI `<public origin>/auth/oidc/callback`, valid post
logout redirect URI `<public origin>/sign-in?signedOut=1`, backchannel
logout URL `<public origin>/auth/oidc/backchannel-logout` with "session
required" on. To let in only some of the realm, add a client role (say
`user`) and give it to them.

```toml
auto = "home"

[[providers]]
id = "home"
kind = "oidc"
name = "Home"
issuer = "https://id.example.com/realms/cloud"
client_id = "workspace"
client_secret_path = "/etc/agent-workspace/home-client-secret"
trust_email = true
require = [{ claim = "resource_access.workspace.roles", value = "user" }]
```

Keycloak marks an email verified only when someone verified it, or an
administrator did. `trust_email` is safe when people can't change their
own address in the realm, or must verify a changed one.

### Pocket ID

```toml
[[providers]]
id = "pocket"
kind = "oidc"
name = "Pocket ID"
issuer = "https://pocket.example.com"
client_id = "4f3c..."
client_secret_path = "/etc/agent-workspace/pocket-client-secret"
allow_signup = true
join = [{ workspace = "family", group = "family" }]
```

Pocket ID sends its user groups in `groups`. Add the callback as an
allowed redirect address for the client, and the sign-in page's address
as its logout callback.

### Google

```toml
[[providers]]
id = "google"
kind = "oidc"
name = "Google"
issuer = "https://accounts.google.com"
client_id = "1234.apps.googleusercontent.com"
client_secret_path = "/etc/agent-workspace/google-client-secret"
email_domains = ["example.com"]
trust_email = true
logout = "local"
```

Make an OAuth web client in Google Cloud with the callback as an
authorized redirect URI. Google has no sign-out address for other sites,
so keep `logout = "local"`. `email_domains` keeps the server to your own
Google Workspace domain; without it anyone with a Google account who can
reach the server and has an account here could link.

### WorkOS

```sh
AGENT_WORKSPACE_WORKOS_CLIENT_ID=client_...
AGENT_WORKSPACE_WORKOS_API_KEY_PATH=/etc/agent-workspace/workos-api-key
AGENT_WORKSPACE_WORKOS_ALLOW_SIGNUP=false
```

In a provider list, add `[[providers]]` with `id = "workos"` and
`kind = "workos"` to keep people signing in with it. Agent registration
and agent tokens through WorkOS ([WorkOS agent auth](../workos-agent-auth.md))
need only the credentials: `AGENT_WORKSPACE_WORKOS_SIGN_IN=false` (or a
list without it) turns people's WorkOS sign-in off and leaves agents
alone.

### Passwords only

Set nothing. People sign in with a username and password, and two-factor
codes if they turned them on.

## Moving people to another provider

To move everyone from provider A to provider B without locking anyone
out:

1. Add B beside A, with `trust_email` on if B's email addresses can be
   trusted, and deploy.
2. In Settings › Workspace › Sign-in, show "Not linked to B". Each person
   there either signs in with B once (a verified email that matches links
   them), links B in Account settings, or gets an offer from an operator.
3. When the list is empty (or holds only people who shouldn't keep
   access), take A out, make B automatic, and turn passwords off if B is
   the only way in.
4. Keep A's settings at hand: putting them back is the rollback, and the
   sessions and identities A had work again.

## Upgrading from a single OpenID Connect issuer

- Identities moved to one table, `sign_in_identities`, keyed by issuer
  and subject. WorkOS identities are there with the issuer
  `workos:<client id>`. Nothing needs doing.
- **A verified email no longer links by itself.** Before, any verified
  email from the issuer linked to the account with that email. Now the
  provider must be trusted with email (`AGENT_WORKSPACE_OIDC_TRUST_EMAIL=true`),
  or the person links it in Account settings, or an operator offers the
  link. Set it if you relied on the old behaviour.
- `AGENT_WORKSPACE_OIDC_JOIN` also takes groups and roles now; the old
  `domain=workspace` form still works.
- Signing out now answers `200` with `{"redirect": …}` (the provider's
  sign-out address, or `null`) instead of `204`.
- With `logout` left at `provider`, add the post-logout redirect address
  at the issuer, or set `AGENT_WORKSPACE_OIDC_LOGOUT=local`.
