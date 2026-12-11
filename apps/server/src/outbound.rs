//! Every connection to an address a workspace chooses goes through here: its
//! outgoing webhooks and agent wakeups, link previews of pages its members
//! post, its model provider (`ai.base_url`) and its mail server (and later
//! host links and connected modules). A workspace's owner isn't necessarily
//! the person who runs the server, and these requests leave from inside the
//! server's network, so unless the server's operator allows private
//! addresses (`AGENT_WORKSPACE_ALLOW_PRIVATE_ADDRESSES=true`, for a local
//! model or mail relay, or `AGENT_WORKSPACE_WEBHOOK_TRUSTED_ORIGINS` for one
//! runner) they must go to public ones.
//!
//! The rules every client here keeps:
//! - the name is resolved when the request is made, and every address it
//!   resolves to is checked (a name that also resolves to a private address
//!   is refused, whichever comes first);
//! - the client connects only to the addresses checked, so a second DNS
//!   answer can't point it somewhere else;
//! - it follows no redirects and uses no proxy, so nothing else picks the
//!   destination.
//!
//! A per-workspace cap on requests in flight is H1.23's, on K5.6's permits
//! shared across processes: a map in this process would be the process-local
//! state rule 5 refuses.
//!
//! Clients for fixed addresses the operator configures (GitHub, the sign-in
//! provider, push services, a provider's own cloud) are built where they are
//! used; `tests::only_outbound_builds_clients_a_workspace_can_aim` keeps that
//! list short.

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::Duration,
};

use url::{Host, Url};

use crate::error::AppError;

const RESOLVE_TIMEOUT: Duration = Duration::from_secs(10);

/// Ports mail servers take submissions on: SMTP, SMTPS, submission, and the
/// alternative submission port some providers offer.
pub const MAIL_PORTS: [u16; 4] = [25, 465, 587, 2525];

/// Why an address was refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    /// A private, loopback, link-local or otherwise non-public address, or a
    /// name that plainly stays on this machine or its network.
    Private,
    /// The name didn't resolve in time, or to anything.
    Unresolved,
}

/// Whether `ip` is on the public internet.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_ipv4(ip),
        IpAddr::V6(ip) => public_ipv6(ip),
    }
}

/// Whether an IPv4 address is on the public internet: not this-network,
/// private, loopback, shared (carrier-grade NAT, which tailnets use),
/// link-local, documentation, benchmarking, multicast or reserved.
pub(crate) fn public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0
        || a == 10
        || a == 127
        || (a == 100 && (64..=127).contains(&b))
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 0 && c == 2)
        || (a == 192 && b == 168)
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
        || a >= 224)
}

/// Whether an IPv6 address is on the public internet, including the IPv4
/// address some IPv6 forms carry.
pub(crate) fn public_ipv6(ip: Ipv6Addr) -> bool {
    let segments = ip.segments();
    !ip.is_unspecified()
        && !ip.is_loopback()
        && (segments[0] & 0xfe00) != 0xfc00
        && (segments[0] & 0xffc0) != 0xfe80
        && (segments[0] & 0xff00) != 0xff00
        && !(segments[0] == 0x2001 && segments[1] == 0x0db8)
        && ip.to_ipv4_mapped().is_none_or(public_ipv4)
        && embedded_ipv4(ip).is_none_or(public_ipv4)
}

/// The IPv4 address inside a NAT64 (64:ff9b::/96), 6to4 (2002::/16) or
/// IPv4-compatible (::a.b.c.d) address, which can reach it on hosts that
/// translate them.
fn embedded_ipv4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = ip.segments();
    let from = |high: u16, low: u16| {
        let [a, b] = high.to_be_bytes();
        let [c, d] = low.to_be_bytes();
        Ipv4Addr::new(a, b, c, d)
    };
    if s[0] == 0x0064 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0] {
        Some(from(s[6], s[7]))
    } else if s[0] == 0x2002 {
        Some(from(s[1], s[2]))
    } else if s[..6] == [0, 0, 0, 0, 0, 0] && !ip.is_loopback() && !ip.is_unspecified() {
        Some(from(s[6], s[7]))
    } else {
        None
    }
}

/// Whether `host` is plainly not a public name or address, without asking
/// DNS: `localhost`, `.local` and `.internal` names, single-label names, and
/// non-public address literals.
pub fn plainly_private(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<IpAddr>() {
        return !is_public(ip);
    }
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    name == "localhost"
        || name.ends_with(".localhost")
        || name.ends_with(".local")
        || name.ends_with(".internal")
        || !name.contains('.')
}

/// The addresses to connect to for `host` and `port`, in the order DNS gave
/// them, never empty: try each in turn, as a connection by name would.
/// Unless `allow_private`, every address the name resolves to must be public
/// (a name that also resolves to a private address is refused, whichever
/// comes first).
pub async fn resolve(
    host: &str,
    port: u16,
    allow_private: bool,
) -> Result<Vec<SocketAddr>, Refusal> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<IpAddr>() {
        return if allow_private || is_public(ip) {
            Ok(vec![SocketAddr::new(ip, port)])
        } else {
            Err(Refusal::Private)
        };
    }
    if !allow_private && plainly_private(host) {
        return Err(Refusal::Private);
    }
    let addresses = tokio::time::timeout(RESOLVE_TIMEOUT, tokio::net::lookup_host((host, port)))
        .await
        .map_err(|_| Refusal::Unresolved)?
        .map_err(|_| Refusal::Unresolved)?
        .collect::<Vec<_>>();
    if addresses.is_empty() {
        return Err(Refusal::Unresolved);
    }
    if !allow_private && addresses.iter().any(|address| !is_public(address.ip())) {
        return Err(Refusal::Private);
    }
    Ok(addresses)
}

/// How long a pinned client waits.
#[derive(Clone, Copy, Debug)]
pub struct Timeouts {
    pub connect: Duration,
    /// The whole request, or none (a model's answer streams for minutes).
    pub total: Option<Duration>,
}

/// The one way to build a client for an address a workspace chose: it
/// connects to `url`'s host only at `addresses` (every one that was checked,
/// tried in turn), follows no redirect and uses no proxy.
pub fn pinned_client(
    url: &Url,
    addresses: &[SocketAddr],
    timeouts: Timeouts,
    user_agent: Option<&'static str>,
) -> Result<reqwest::Client, reqwest::Error> {
    let mut builder = agent_workspace_tls::http_client_builder()
        .connect_timeout(timeouts.connect)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy();
    if let Some(total) = timeouts.total {
        builder = builder.timeout(total);
    }
    if let Some(user_agent) = user_agent {
        builder = builder.user_agent(user_agent);
    }
    if let (Some(Host::Domain(name)), false) = (url.host(), addresses.is_empty()) {
        builder = builder.resolve_to_addrs(name, addresses);
    }
    builder.build()
}

/// Resolves `url`'s host, checks every address, and builds a client pinned
/// to them.
pub async fn client_for(
    url: &Url,
    allow_private: bool,
    timeouts: Timeouts,
    user_agent: Option<&'static str>,
) -> Result<reqwest::Client, Refusal> {
    let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
        return Err(Refusal::Unresolved);
    };
    let addresses = resolve(host, port, allow_private).await?;
    pinned_client(url, &addresses, timeouts, user_agent).map_err(|_| Refusal::Unresolved)
}

/// A client for an address the operator configured, never one a
/// workspace can set: the built-in host program reaching its own server to
/// enrol. Follows no redirect, so the enrolment code goes only there.
pub fn operator_client(timeouts: Timeouts) -> Result<reqwest::Client, reqwest::Error> {
    let mut builder = agent_workspace_tls::http_client_builder()
        .connect_timeout(timeouts.connect)
        .redirect(reqwest::redirect::Policy::none());
    if let Some(total) = timeouts.total {
        builder = builder.timeout(total);
    }
    builder.build()
}

// --- Webhooks and agent wakeups ---------------------------------------------

const WEBHOOK_TIMEOUT: Duration = Duration::from_secs(8);

/// Whether `url` is one the operator trusts with plain http and private
/// addresses (`AGENT_WORKSPACE_WEBHOOK_TRUSTED_ORIGINS`).
fn is_trusted_origin(url: &Url, trusted_origins: &[String]) -> bool {
    matches!(url.scheme(), "http" | "https")
        && trusted_origins.contains(&url.origin().ascii_serialization())
}

/// A webhook or wakeup address as saved: https to a public host, with no
/// credentials or fragment, unless the operator trusts its exact origin.
pub(crate) fn validate_webhook_url(
    value: &str,
    trusted_origins: &[String],
) -> Result<Url, AppError> {
    let url = Url::parse(value).map_err(|_| AppError::Validation("webhook URL"))?;
    let host = url.host().ok_or(AppError::Validation("webhook URL"))?;
    if value.len() > 500
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(AppError::Validation("webhook URL"));
    }
    if is_trusted_origin(&url, trusted_origins) {
        return Ok(url);
    }
    let loopback = match host {
        Host::Ipv4(address) => address.is_loopback(),
        Host::Ipv6(address) => address.is_loopback(),
        Host::Domain(_) => false,
    };
    if url.scheme() != "https"
        || matches!(host, Host::Domain(name) if name.eq_ignore_ascii_case("localhost") || name.ends_with(".localhost"))
        || matches!(host, Host::Ipv4(address) if !loopback && !public_ipv4(address))
        || matches!(host, Host::Ipv6(address) if !loopback && !public_ipv6(address))
        || loopback
    {
        return Err(AppError::Validation("webhook URL"));
    }
    Ok(url)
}

/// The client for one webhook delivery or wakeup to `value`, checked again
/// now (the address it names may resolve somewhere else than when it was
/// saved) and pinned to what was checked.
pub(crate) async fn webhook_client(
    value: &str,
    trusted_origins: &[String],
) -> Result<(Url, reqwest::Client), &'static str> {
    push_client(value, trusted_origins, WEBHOOK_TIMEOUT).await
}

/// How long a start call's receiver has to answer. Longer than a webhook's:
/// it answers once it has started something, and a call that times out
/// after that is a second start when it is sent again.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// A client for one start call to a connection's address: checked and
/// pinned exactly as a webhook's is, with longer to answer.
pub(crate) async fn call_client(
    value: &str,
    trusted_origins: &[String],
) -> Result<(Url, reqwest::Client), &'static str> {
    push_client(value, trusted_origins, CALL_TIMEOUT).await
}

async fn push_client(
    value: &str,
    trusted_origins: &[String],
    total: Duration,
) -> Result<(Url, reqwest::Client), &'static str> {
    let url =
        validate_webhook_url(value, trusted_origins).map_err(|_| "the webhook URL is unsafe")?;
    let trusted = is_trusted_origin(&url, trusted_origins);
    let client = client_for(
        &url,
        trusted,
        Timeouts {
            connect: WEBHOOK_TIMEOUT,
            total: Some(total),
        },
        None,
    )
    .await
    .map_err(|refusal| match refusal {
        Refusal::Private => "the webhook host resolved to an unsafe address",
        Refusal::Unresolved => "the webhook host could not be resolved",
    })?;
    Ok((url, client))
}

// --- Pages a member links to (link previews) ---------------------------------

const PAGE_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const PAGE_REQUEST_TIMEOUT: Duration = Duration::from_secs(6);
const PAGE_USER_AGENT: &str = concat!("agent-workspace-link-preview/", env!("CARGO_PKG_VERSION"));

/// What may be fetched to preview a link. Outside tests, only public
/// addresses on the standard web ports.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PagePolicy {
    allow_loopback: bool,
}

impl PagePolicy {
    pub(crate) fn public() -> Self {
        Self {
            allow_loopback: false,
        }
    }

    /// Lets a test reach a server on this machine (any port). Never used
    /// outside tests.
    #[cfg(test)]
    pub(crate) fn loopback_for_tests() -> Self {
        Self {
            allow_loopback: true,
        }
    }

    fn address_allowed(self, ip: IpAddr) -> bool {
        is_public(ip) || (self.allow_loopback && ip.is_loopback())
    }

    /// The URL's shape: http or https, no credentials, the standard port,
    /// and no host that is plainly this machine or a private address.
    pub(crate) fn check_url(self, url: &Url) -> Result<(), &'static str> {
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err("the link isn't a plain web address");
        }
        if !self.allow_loopback && !matches!(url.port_or_known_default(), Some(80 | 443)) {
            return Err("the link uses an unusual port");
        }
        match url.host() {
            Some(Host::Domain(name)) => {
                if !self.allow_loopback && plainly_private(name) {
                    return Err("the link points at a private host");
                }
                Ok(())
            }
            Some(Host::Ipv4(ip)) if self.address_allowed(IpAddr::V4(ip)) => Ok(()),
            Some(Host::Ipv6(ip)) if self.address_allowed(IpAddr::V6(ip)) => Ok(()),
            _ => Err("the link points at a private address"),
        }
    }

    /// A client for one request to `url`, pinned to every address its name
    /// resolved to, all of them checked.
    pub(crate) async fn client_for(self, url: &Url) -> Result<reqwest::Client, &'static str> {
        self.check_url(url)?;
        let host = url.host_str().ok_or("the link has no host")?;
        let port = url.port_or_known_default().ok_or("the link has no port")?;
        let addresses = tokio::time::timeout(PAGE_CONNECT_TIMEOUT, resolve(host, port, true))
            .await
            .map_err(|_| "the host took too long to resolve")?
            .map_err(|_| "the host could not be resolved")?;
        if addresses
            .iter()
            .any(|address| !self.address_allowed(address.ip()))
        {
            return Err("the host resolved to a private address");
        }
        pinned_client(
            url,
            &addresses,
            Timeouts {
                connect: PAGE_CONNECT_TIMEOUT,
                total: Some(PAGE_REQUEST_TIMEOUT),
            },
            Some(PAGE_USER_AGENT),
        )
        .map_err(|_| "the request couldn't be made")
    }
}

// --- Databases a space connects (outside data, T1.34) -----------------------

/// The longest a connection to an outside database may take to open.
const DATABASE_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// An outside database's address as a space saved it:
/// `postgresql://user:password@host:port/database`, with `sslmode` the only
/// setting it may add. Its `Debug` leaves the password out.
#[derive(Clone)]
pub struct DatabaseAddress {
    host: String,
    port: u16,
    user: String,
    password: Option<String>,
    database: String,
    ssl: sqlx::postgres::PgSslMode,
}

impl std::fmt::Debug for DatabaseAddress {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.shown())
    }
}

impl DatabaseAddress {
    /// Reads a saved address, or says what's wrong with it.
    pub fn parse(value: &str) -> Result<Self, &'static str> {
        use sqlx::postgres::PgSslMode;
        const SHAPE: &str = "Give the address as postgresql://user:password@host:port/database.";
        let url = Url::parse(value.trim()).map_err(|_| SHAPE)?;
        if !matches!(url.scheme(), "postgres" | "postgresql") {
            return Err(SHAPE);
        }
        let host = match url.host() {
            Some(Host::Domain(name)) if !name.is_empty() => name.to_owned(),
            Some(Host::Ipv4(ip)) => ip.to_string(),
            Some(Host::Ipv6(ip)) => ip.to_string(),
            _ => return Err(SHAPE),
        };
        let user = percent_decoded(url.username());
        if user.is_empty() {
            return Err(
                "The address names the user to connect as: postgresql://user:password@host/database.",
            );
        }
        let database = percent_decoded(url.path().trim_start_matches('/'));
        if database.is_empty() || database.contains('/') {
            return Err(
                "The address names one database: postgresql://user:password@host/database.",
            );
        }
        let mut ssl = PgSslMode::Prefer;
        for (key, setting) in url.query_pairs() {
            if key != "sslmode" {
                return Err("The address may only add sslmode; other settings aren't taken.");
            }
            ssl = match setting.as_ref() {
                "disable" => PgSslMode::Disable,
                "allow" => PgSslMode::Allow,
                "prefer" => PgSslMode::Prefer,
                "require" => PgSslMode::Require,
                // The connection goes to the address checked, not the name,
                // so the certificate's chain is checked and its name isn't.
                "verify-ca" | "verify-full" => PgSslMode::VerifyCa,
                _ => return Err("sslmode is one of disable, prefer, require or verify-ca."),
            };
        }
        if url.fragment().is_some() {
            return Err(SHAPE);
        }
        Ok(Self {
            host,
            port: url.port().unwrap_or(5432),
            user,
            password: url.password().map(percent_decoded),
            database,
            ssl,
        })
    }

    /// What may be shown of it: `user@host:port/database`, never the
    /// password.
    pub fn shown(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        format!("{}@{host}:{}/{}", self.user, self.port, self.database)
    }
}

fn percent_decoded(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = |at: usize| {
            bytes
                .get(at)
                .and_then(|byte| char::from(*byte).to_digit(16))
        };
        match (bytes[index], hex(index + 1), hex(index + 2)) {
            (b'%', Some(high), Some(low)) => {
                decoded.push(u8::try_from(high * 16 + low).unwrap_or(b'?'));
                index += 3;
            }
            (byte, _, _) => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Why an outside database couldn't be reached.
#[derive(Debug)]
pub enum DatabaseRefusal {
    /// Its address is private (or didn't resolve).
    Address(Refusal),
    /// This server's environment would offer its own client certificate.
    ClientCertificate,
    /// It didn't answer in time.
    Timeout,
    /// It answered with an error: its words.
    Refused(String),
}

/// Opens a connection to an outside database, at the addresses its name
/// resolves to once checked (tried in turn), with `settings` (such as
/// `default_transaction_read_only`) set for the session. Nothing from this
/// server's own environment is offered to it: no password file, no
/// password, user or client certificate from `PG*` variables.
pub async fn database_connection(
    address: &DatabaseAddress,
    allow_private: bool,
    settings: &[(&str, String)],
) -> Result<sqlx::postgres::PgConnection, DatabaseRefusal> {
    use sqlx::{ConnectOptions, postgres::PgConnectOptions};
    // sqlx reads these from the environment and can't be told to forget
    // them; a server set up that way must not reach outside databases.
    if ["PGSSLCERT", "PGSSLKEY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some())
    {
        return Err(DatabaseRefusal::ClientCertificate);
    }
    let addresses = resolve(&address.host, address.port, allow_private)
        .await
        .map_err(DatabaseRefusal::Address)?;
    let mut last = DatabaseRefusal::Address(Refusal::Unresolved);
    for socket in addresses {
        let options = PgConnectOptions::new_without_pgpass()
            .host(&socket.ip().to_string())
            .port(socket.port())
            .username(&address.user)
            .password(address.password.as_deref().unwrap_or(""))
            .database(&address.database)
            .ssl_mode(address.ssl)
            .application_name("agent-workspace")
            .statement_cache_capacity(0)
            .options(settings.iter().map(|(key, value)| (*key, value.as_str())))
            .disable_statement_logging();
        match tokio::time::timeout(DATABASE_CONNECT_TIMEOUT, options.connect()).await {
            Ok(Ok(connection)) => return Ok(connection),
            Ok(Err(error)) => last = DatabaseRefusal::Refused(error.to_string()),
            Err(_) => last = DatabaseRefusal::Timeout,
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_literals_that_stay_inside_are_plainly_private() {
        for private in [
            "localhost",
            "LOCALHOST.",
            "ollama",
            "box.local",
            "metadata.google.internal",
            "app.localhost",
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.10",
            "100.64.0.10",
            "169.254.169.254",
            "[::1]",
            "::ffff:127.0.0.1",
            "fd00::1",
        ] {
            assert!(plainly_private(private), "{private}");
        }
        for public in ["api.example.com", "smtp.example.org.", "93.184.216.34"] {
            assert!(!plainly_private(public), "{public}");
        }
    }

    #[test]
    fn ipv6_addresses_carrying_a_private_ipv4_are_not_public() {
        for private in [
            "64:ff9b::10.0.0.1",
            "2002:a00:1::",
            "::192.168.1.1",
            "::ffff:127.0.0.1",
        ] {
            let ip = private.parse::<Ipv6Addr>().expect("address");
            assert!(!public_ipv6(ip), "{private}");
        }
        for public in ["64:ff9b::8.8.8.8", "2002:808:808::", "2606:4700::1111"] {
            let ip = public.parse::<Ipv6Addr>().expect("address");
            assert!(public_ipv6(ip), "{public}");
        }
    }

    #[tokio::test]
    async fn private_addresses_need_the_operator_switch() {
        assert_eq!(
            resolve("127.0.0.1", 11434, false).await,
            Err(Refusal::Private)
        );
        assert_eq!(
            resolve("localhost", 11434, false).await,
            Err(Refusal::Private)
        );
        assert_eq!(resolve("[::1]", 25, false).await, Err(Refusal::Private));
        assert_eq!(
            resolve("127.0.0.1", 11434, true).await,
            Ok(vec!["127.0.0.1:11434".parse().expect("address")])
        );
        // Resolved, not just read: localhost is only reachable with the
        // switch, and every address it has is kept to try in turn.
        let local = resolve("localhost", 2525, true).await.expect("localhost");
        assert!(!local.is_empty());
        assert!(
            local
                .iter()
                .all(|address| address.ip().is_loopback() && address.port() == 2525)
        );
        assert_eq!(
            resolve("93.184.216.34", 443, false).await,
            Ok(vec!["93.184.216.34:443".parse().expect("address")])
        );
    }

    /// A name that resolves to one public and one private address is refused
    /// for webhooks and previews alike: every address is checked, not only
    /// the first (`localhost` resolves to loopback only, so a name with two
    /// answers is built from a literal pair here).
    #[test]
    fn one_private_answer_among_public_ones_is_refused() {
        let answers: [SocketAddr; 2] = [
            "93.184.216.34:443".parse().expect("public"),
            "10.0.0.7:443".parse().expect("private"),
        ];
        assert!(answers.iter().any(|address| !is_public(address.ip())));
        let policy = PagePolicy::public();
        assert!(
            answers
                .iter()
                .any(|address| !policy.address_allowed(address.ip()))
        );
    }

    #[tokio::test]
    async fn webhooks_and_previews_refuse_private_names_before_resolving() {
        assert_eq!(
            webhook_client("https://intranet/hook", &[]).await.err(),
            Some("the webhook host resolved to an unsafe address")
        );
        assert_eq!(
            webhook_client("https://printer.local/hook", &[])
                .await
                .err(),
            Some("the webhook host resolved to an unsafe address")
        );
        let url = Url::parse("https://box.internal/").expect("url");
        assert!(PagePolicy::public().client_for(&url).await.is_err());
        // The operator's trusted origin may be private, and is pinned too.
        let trusted = ["http://127.0.0.1:8732".to_owned()];
        assert!(
            webhook_client("http://127.0.0.1:8732/wake", &trusted)
                .await
                .is_ok()
        );
    }

    #[test]
    fn browser_webhooks_reject_ssrf_and_credential_vectors() {
        for value in [
            "http://example.com/hook",
            "https://localhost/hook",
            "https://127.0.0.1/hook",
            "https://169.254.169.254/latest/meta-data",
            "https://10.0.0.1/hook",
            "https://user:password@example.com/hook",
            "https://example.com/hook#secret",
        ] {
            assert!(
                validate_webhook_url(value, &[]).is_err(),
                "accepted {value}"
            );
        }
        assert!(validate_webhook_url("https://example.com/hook", &[]).is_ok());
    }

    #[test]
    fn only_operator_trusted_origins_may_use_http_and_tailnet_addresses() {
        let trusted = ["http://100.64.0.10:8732".to_owned()];
        assert!(validate_webhook_url("http://100.64.0.10:8732/wake", &trusted).is_ok());
        // Without the operator's say-so the same listener is refused.
        assert!(validate_webhook_url("http://100.64.0.10:8732/wake", &[]).is_err());
        for value in [
            // Another port, scheme or host on the same network is not trusted.
            "http://100.64.0.10:8733/wake",
            "https://100.64.0.10:8732/wake",
            "http://100.64.0.11:8732/wake",
            "http://169.254.169.254/latest/meta-data",
            // Credentials and fragments stay refused even for trusted origins.
            "http://user:secret@100.64.0.10:8732/wake",
            "http://100.64.0.10:8732/wake#secret",
        ] {
            assert!(
                validate_webhook_url(value, &trusted).is_err(),
                "accepted {value}"
            );
        }
    }

    #[test]
    fn private_and_odd_preview_targets_are_refused() {
        let checked =
            |url: &str| PagePolicy::public().check_url(&Url::parse(url).expect("test fixture"));
        for refused in [
            "http://127.0.0.1/",
            "http://localhost/",
            "http://app.localhost/",
            "http://10.0.0.5/",
            "http://192.168.1.1/",
            "http://172.16.0.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://100.100.100.100/",
            "http://[::1]/",
            "http://[fe80::1]/",
            "http://[fd00::1]/",
            "http://[::ffff:127.0.0.1]/",
            "http://0.0.0.0/",
            "http://example.com:8080/",
            "https://user:pass@example.com/",
            "ftp://example.com/",
            "file:///etc/passwd",
            "http://intranet/",
            "http://printer.local/",
            "http://metadata.google.internal/",
        ] {
            assert!(checked(refused).is_err(), "{refused} should be refused");
        }
        for allowed in [
            "https://example.com/page",
            "http://example.org/",
            "https://93.184.216.34/",
            "https://example.com:443/x",
        ] {
            assert!(checked(allowed).is_ok(), "{allowed} should be allowed");
        }
    }

    /// Clients for addresses a workspace can aim are built only here. A
    /// client for a fixed address the operator configures is allowed where
    /// it is used, with the reason it is safe.
    #[test]
    fn only_outbound_builds_clients_a_workspace_can_aim() {
        const FIXED_ADDRESS_CLIENTS: &[(&str, &str)] = &[
            ("ai/gateway.rs", "the built-in providers' own addresses"),
            ("auth/workos.rs", "the sign-in provider's API"),
            ("github.rs", "the configured GitHub API"),
            ("provider/claude_cloud.rs", "the provider's own cloud API"),
            (
                "push.rs",
                "known push services only (push::allowed_endpoint)",
            ),
        ];
        const BUILDERS: &[&str] = &[
            "http_client_builder(",
            "Client::builder(",
            "ClientBuilder::new(",
            "reqwest::Client::new(",
            "reqwest::Client::default(",
            "reqwest::get(",
        ];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut folders = vec![root.clone()];
        let mut offenders = Vec::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).expect("read source folder") {
                let path = entry.expect("source entry").path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                if path.extension().is_none_or(|extension| extension != "rs") {
                    continue;
                }
                let relative = path
                    .strip_prefix(&root)
                    .expect("under src")
                    .to_string_lossy()
                    .replace('\\', "/");
                if relative == "outbound.rs"
                    || FIXED_ADDRESS_CLIENTS
                        .iter()
                        .any(|(file, _)| *file == relative)
                {
                    continue;
                }
                let mut source = std::fs::read_to_string(&path).expect("read source file");
                if let Some(tests) = source.find("\n#[cfg(test)]\nmod tests") {
                    source.truncate(tests);
                }
                if BUILDERS.iter().any(|builder| source.contains(builder)) {
                    offenders.push(relative);
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "build HTTP clients for addresses a workspace chooses with outbound::client_for \
             or outbound::pinned_client, or list a fixed-address client with its reason: {offenders:?}"
        );
    }
}
