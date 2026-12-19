//! How people sign in (AWD-336, K1.30): a list of providers, any number of
//! OpenID Connect issuers and WorkOS, beside the server's own passwords.
//!
//! The list comes from one of two places, never both:
//!
//! - `AGENT_WORKSPACE_SIGN_IN_PROVIDERS` (usually as
//!   `AGENT_WORKSPACE_SIGN_IN_PROVIDERS_FILE`, a path): a TOML or JSON
//!   document holding the whole list;
//! - or the environment alone: one OpenID Connect provider from
//!   `AGENT_WORKSPACE_OIDC_*`, and WorkOS from `AGENT_WORKSPACE_WORKOS_*`.
//!
//! Both are checked the same way when the server starts, and a mistake names
//! the provider and the setting. Secrets are only ever named by a file path.
//!
//! WorkOS's credentials always come from `AGENT_WORKSPACE_WORKOS_*`, since
//! agents registering through WorkOS use them too: people signing in through
//! WorkOS is a separate choice, so turning it off leaves agents working.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use serde::Deserialize;

use super::{ConfigError, Environment, PREFIX, SecretString, WorkOsConfig, validate_secret_file};

/// The setting holding the whole list.
pub const PROVIDERS: &str = "AGENT_WORKSPACE_SIGN_IN_PROVIDERS";

/// The issuer WorkOS identities are filed under.
pub fn workos_issuer(client_id: &str) -> String {
    format!("workos:{client_id}")
}

/// Everything about how people sign in.
#[derive(Clone, Debug)]
pub struct SignInConfig {
    /// Whether people may sign in with a username and password here.
    pub password: bool,
    /// The provider marked automatic, if one is.
    auto: Option<String>,
    /// In the order the sign-in page shows them.
    pub providers: Vec<Provider>,
}

impl Default for SignInConfig {
    fn default() -> Self {
        Self {
            password: true,
            auto: None,
            providers: Vec::new(),
        }
    }
}

impl SignInConfig {
    pub fn provider(&self, id: &str) -> Option<&Provider> {
        self.providers.iter().find(|provider| provider.id == id)
    }

    /// The provider identities from this issuer sign in through, if it is
    /// still configured.
    pub fn by_issuer(&self, issuer: &str) -> Option<&Provider> {
        self.providers
            .iter()
            .find(|provider| provider.issuer == issuer)
    }

    /// WorkOS, when people sign in through it.
    pub fn workos(&self) -> Option<&Provider> {
        self.providers
            .iter()
            .find(|provider| matches!(provider.kind, ProviderKind::WorkOs))
    }

    /// Lists WorkOS as a way people sign in, as `AGENT_WORKSPACE_WORKOS_*`
    /// would: for a server whose configuration is put together in code.
    pub fn add_workos(&mut self, workos: &WorkOsConfig, allow_signup: bool) {
        self.providers.push(Provider {
            id: "workos".into(),
            name: "Single sign-on".into(),
            label: "Continue with single sign-on".into(),
            icon: None,
            issuer: workos_issuer(&workos.client_id),
            allow_signup,
            trust_email: false,
            email_domains: Vec::new(),
            require: Vec::new(),
            claims: ClaimMap::default(),
            joins: Vec::new(),
            kind: ProviderKind::WorkOs,
        });
    }

    /// The provider `/login` goes straight to: the one marked automatic, or
    /// the only way in there is.
    pub fn automatic(&self) -> Option<&Provider> {
        match &self.auto {
            Some(id) => self.provider(id),
            None if !self.password && self.providers.len() == 1 => self.providers.first(),
            None => None,
        }
    }
}

/// One way people sign in.
#[derive(Clone, Debug)]
pub struct Provider {
    /// Short and stable, such as `home`: in addresses and settings.
    pub id: String,
    /// What people call it, such as "Home".
    pub name: String,
    /// What its button says.
    pub label: String,
    /// An image for its button: an https address, or a path on this server.
    pub icon: Option<String>,
    /// Where its identities are filed (`sign_in_identities.issuer`).
    pub issuer: String,
    /// Whether someone new with a verified email gets an account.
    pub allow_signup: bool,
    /// Whether a verified email links to the account holding the address.
    pub trust_email: bool,
    /// Only emails in these domains get in; empty, any.
    pub email_domains: Vec<String>,
    /// Claims every sign-in must carry.
    pub require: Vec<ClaimRule>,
    /// Where in the provider's claims each detail is.
    pub claims: ClaimMap,
    /// Workspaces people join when they arrive.
    pub joins: Vec<JoinRule>,
    pub kind: ProviderKind,
}

#[derive(Clone, Debug)]
pub enum ProviderKind {
    Oidc(OidcSettings),
    /// Its credentials are `AppConfig::workos`.
    WorkOs,
}

impl ProviderKind {
    pub fn key(&self) -> &'static str {
        match self {
            Self::Oidc(_) => "oidc",
            Self::WorkOs => "workos",
        }
    }
}

#[derive(Clone, Debug)]
pub struct OidcSettings {
    pub client_id: String,
    pub client_secret: SecretString,
    /// Space separated, `openid` among them.
    pub scopes: String,
    /// Whether signing out here also signs out at the issuer.
    pub logout_at_provider: bool,
}

/// A claim a sign-in must carry: the claim at `claim` (a name, or a dotted
/// path into nested claims) is `value`, or is a list holding it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaimRule {
    pub claim: String,
    pub value: String,
}

/// Where each detail is in the provider's claims.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaimMap {
    pub username: String,
    pub name: String,
    pub email: String,
    pub email_verified: String,
    pub picture: String,
    pub groups: String,
}

impl Default for ClaimMap {
    fn default() -> Self {
        Self {
            username: "preferred_username".into(),
            name: "name".into(),
            email: "email".into(),
            email_verified: "email_verified".into(),
            picture: "picture".into(),
            groups: "groups".into(),
        }
    }
}

/// People who arrive and match join a workspace (by its address) with a
/// role. With neither a group nor a domain, everyone who gets in matches.
/// Someone already in the workspace keeps the role they have.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct JoinRule {
    pub workspace: String,
    pub role: String,
    pub group: Option<String>,
    pub email_domain: Option<String>,
}

// The document, as written.

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    password: Option<bool>,
    auto: Option<String>,
    #[serde(default)]
    providers: Vec<RawProvider>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProvider {
    id: String,
    kind: String,
    name: Option<String>,
    label: Option<String>,
    icon: Option<String>,
    issuer: Option<String>,
    client_id: Option<String>,
    client_secret_path: Option<String>,
    scopes: Option<Vec<String>>,
    #[serde(default)]
    allow_signup: bool,
    #[serde(default)]
    trust_email: bool,
    #[serde(default)]
    email_domains: Vec<String>,
    #[serde(default)]
    require: Vec<RawRule>,
    #[serde(default)]
    claims: RawClaims,
    #[serde(default)]
    join: Vec<RawJoin>,
    logout: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    claim: String,
    value: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawClaims {
    username: Option<String>,
    name: Option<String>,
    email: Option<String>,
    email_verified: Option<String>,
    picture: Option<String>,
    groups: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawJoin {
    workspace: String,
    #[serde(default = "member")]
    role: String,
    group: Option<String>,
    email_domain: Option<String>,
}

fn member() -> String {
    "member".into()
}

/// Reads and checks how people sign in.
pub(super) fn sign_in_config(
    values: &BTreeMap<String, String>,
    environment: Environment,
    data_root: &Path,
    web_root: &Path,
    workos: Option<&WorkOsConfig>,
) -> Result<SignInConfig, ConfigError> {
    let setting = |suffix: &str| {
        values
            .get(&format!("{PREFIX}{suffix}"))
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
    };
    let flag = |suffix: &str| -> Result<Option<bool>, ConfigError> {
        match setting(suffix) {
            None => Ok(None),
            Some("true" | "on") => Ok(Some(true)),
            Some("false" | "off") => Ok(Some(false)),
            Some(_) => Err(invalid_env(suffix, "true or false")),
        }
    };
    let password_env = flag("PASSWORD_SIGN_IN")?;
    let auto_env = setting("SIGN_IN_AUTO").map(str::to_owned);
    let document = match values.get(PROVIDERS).map(|value| value.trim()) {
        Some(text) if !text.is_empty() => {
            // The environment's own provider settings would be a second
            // list: one place only.
            if let Some(key) = values.keys().find(|key| {
                key.starts_with(&format!("{PREFIX}OIDC_"))
                    || key.as_str() == format!("{PREFIX}WORKOS_SIGN_IN")
                    || key.as_str() == format!("{PREFIX}WORKOS_ALLOW_SIGNUP")
                    || ENV_PROVIDER_EXTRAS
                        .iter()
                        .any(|extra| key.as_str() == format!("{PREFIX}WORKOS_{extra}"))
            }) {
                return Err(ConfigError::Invalid {
                    key: key.clone(),
                    reason: format!(
                        "describe providers in {PROVIDERS} or in the environment, not both"
                    ),
                });
            }
            Some(parse_document(text)?)
        }
        _ => None,
    };
    let (password, auto, raw) = match document {
        Some(document) => {
            if document.password.is_some() && password_env.is_some() {
                return Err(invalid_env(
                    "PASSWORD_SIGN_IN",
                    &format!("{PROVIDERS} sets password already"),
                ));
            }
            if document.auto.is_some() && auto_env.is_some() {
                return Err(invalid_env(
                    "SIGN_IN_AUTO",
                    &format!("{PROVIDERS} sets auto already"),
                ));
            }
            (
                document.password.or(password_env).unwrap_or(true),
                document.auto.or(auto_env),
                document
                    .providers
                    .into_iter()
                    .map(|provider| (Origin::Document, provider))
                    .collect::<Vec<_>>(),
            )
        }
        None => {
            let mut raw = Vec::new();
            if let Some(provider) = env_oidc(values)? {
                raw.push((Origin::Env("OIDC_"), provider));
            }
            if workos.is_some() && flag("WORKOS_SIGN_IN")?.unwrap_or(true) {
                raw.push((Origin::Env("WORKOS_"), env_workos(values)?));
            }
            (password_env.unwrap_or(true), auto_env, raw)
        }
    };
    let mut providers = Vec::new();
    for (origin, provider) in raw {
        let checked = check_provider(provider, &origin, environment, data_root, web_root, workos)?;
        let clash = providers
            .iter()
            .find(|known: &&Provider| known.id == checked.id || known.issuer == checked.issuer);
        if let Some(known) = clash {
            return Err(origin.invalid(
                &checked.id,
                if known.id == checked.id {
                    "another provider has this id"
                } else {
                    "another provider names the same issuer"
                },
            ));
        }
        providers.push(checked);
    }
    if let Some(auto) = &auto
        && !providers.iter().any(|provider| &provider.id == auto)
    {
        return Err(ConfigError::Invalid {
            key: format!("{PREFIX}SIGN_IN_AUTO"),
            reason: format!("names {auto:?}, which is no configured provider"),
        });
    }
    if !password && providers.is_empty() {
        return Err(invalid_env(
            "PASSWORD_SIGN_IN",
            "with passwords off, configure at least one provider, or nobody can sign in",
        ));
    }
    Ok(SignInConfig {
        password,
        auto,
        providers,
    })
}

/// Where a provider was described, for errors that point at it.
enum Origin {
    Document,
    /// The environment, under this prefix.
    Env(&'static str),
}

impl Origin {
    fn invalid(&self, id: &str, reason: &str) -> ConfigError {
        match self {
            Self::Document => ConfigError::Invalid {
                key: PROVIDERS.into(),
                reason: format!("provider {id:?}: {reason}"),
            },
            Self::Env(prefix) => ConfigError::Invalid {
                key: format!("{PREFIX}{prefix}*"),
                reason: format!("provider {id:?}: {reason}"),
            },
        }
    }
}

fn invalid_env(suffix: &str, reason: &str) -> ConfigError {
    ConfigError::Invalid {
        key: format!("{PREFIX}{suffix}"),
        reason: reason.into(),
    }
}

/// JSON when it starts with `{`, TOML otherwise.
fn parse_document(text: &str) -> Result<Document, ConfigError> {
    let error = |reason: String| ConfigError::Invalid {
        key: PROVIDERS.into(),
        reason,
    };
    if text.starts_with('{') {
        let mut deserializer = serde_json::Deserializer::from_str(text);
        serde_path_to_error::deserialize(&mut deserializer)
            .map_err(|failure| error(format!("at {}: {}", failure.path(), failure.inner())))
    } else {
        toml::from_str(text).map_err(|failure| error(failure.to_string().trim().to_owned()))
    }
}

/// The settings every provider in the environment can have, after its
/// prefix (`OIDC_` or `WORKOS_`).
const ENV_PROVIDER_EXTRAS: &[&str] = &[
    "ID",
    "NAME",
    "LABEL",
    "ICON",
    "TRUST_EMAIL",
    "EMAIL_DOMAINS",
    "REQUIRE",
    "CLAIMS",
    "JOIN",
];

/// `AGENT_WORKSPACE_OIDC_*`: one OpenID Connect provider, or none when
/// none of its three required settings is set.
fn env_oidc(values: &BTreeMap<String, String>) -> Result<Option<RawProvider>, ConfigError> {
    let get = |suffix: &str| values.get(&format!("{PREFIX}OIDC_{suffix}")).cloned();
    let (issuer, client_id, secret) = (get("ISSUER"), get("CLIENT_ID"), get("CLIENT_SECRET_PATH"));
    if issuer.is_none() && client_id.is_none() && secret.is_none() {
        return Ok(None);
    }
    let mut provider = env_common(values, "OIDC_", "oidc")?;
    provider.kind = "oidc".into();
    provider.issuer = issuer;
    provider.client_id = client_id;
    provider.client_secret_path = secret;
    provider.allow_signup = env_flag(values, "OIDC_ALLOW_SIGNUP")?;
    provider.scopes = get("SCOPES").map(|scopes| list(&scopes, &[' ', ',']));
    provider.logout = get("LOGOUT");
    Ok(Some(provider))
}

/// WorkOS as a way people sign in, from `AGENT_WORKSPACE_WORKOS_*`.
fn env_workos(values: &BTreeMap<String, String>) -> Result<RawProvider, ConfigError> {
    let mut provider = env_common(values, "WORKOS_", "workos")?;
    provider.kind = "workos".into();
    provider.allow_signup = env_flag(values, "WORKOS_ALLOW_SIGNUP")?;
    Ok(provider)
}

fn env_flag(values: &BTreeMap<String, String>, suffix: &str) -> Result<bool, ConfigError> {
    match values
        .get(&format!("{PREFIX}{suffix}"))
        .map(|value| value.trim())
    {
        None | Some("" | "false" | "off") => Ok(false),
        Some("true" | "on") => Ok(true),
        Some(_) => Err(invalid_env(suffix, "true or false")),
    }
}

fn list(value: &str, separators: &[char]) -> Vec<String> {
    value
        .split(separators)
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The settings every provider in the environment shares.
fn env_common(
    values: &BTreeMap<String, String>,
    prefix: &'static str,
    default_id: &str,
) -> Result<RawProvider, ConfigError> {
    let get = |suffix: &str| values.get(&format!("{PREFIX}{prefix}{suffix}")).cloned();
    let pairs = |suffix: &str| -> Result<Vec<(String, String)>, ConfigError> {
        get(suffix)
            .map(|value| list(&value, &[',']))
            .unwrap_or_default()
            .into_iter()
            .map(|item| {
                item.split_once('=')
                    .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
                    .filter(|(key, value)| !key.is_empty() && !value.is_empty())
                    .ok_or_else(|| invalid_env(&format!("{prefix}{suffix}"), "a list of key=value"))
            })
            .collect()
    };
    let mut claims = RawClaims::default();
    for (key, path) in pairs("CLAIMS")? {
        let slot = match key.as_str() {
            "username" => &mut claims.username,
            "name" => &mut claims.name,
            "email" => &mut claims.email,
            "email_verified" => &mut claims.email_verified,
            "picture" => &mut claims.picture,
            "groups" => &mut claims.groups,
            _ => {
                return Err(invalid_env(
                    &format!("{prefix}CLAIMS"),
                    "keys are username, name, email, email_verified, picture and groups",
                ));
            }
        };
        *slot = Some(path);
    }
    // `example.com=acme`, `group:admins=acme:admin` or `*=acme`.
    let join = pairs("JOIN")?
        .into_iter()
        .map(|(matching, target)| {
            let (workspace, role) = target
                .split_once(':')
                .map_or((target.as_str(), "member"), |(workspace, role)| {
                    (workspace, role)
                });
            let (group, email_domain) = match matching.strip_prefix("group:") {
                Some(group) => (Some(group.to_owned()), None),
                None if matching == "*" => (None, None),
                None => (None, Some(matching.clone())),
            };
            RawJoin {
                workspace: workspace.to_owned(),
                role: role.to_owned(),
                group,
                email_domain,
            }
        })
        .collect();
    Ok(RawProvider {
        id: get("ID").unwrap_or_else(|| default_id.to_owned()),
        name: get("NAME"),
        label: get("LABEL"),
        icon: get("ICON"),
        trust_email: env_flag(values, &format!("{prefix}TRUST_EMAIL"))?,
        email_domains: get("EMAIL_DOMAINS")
            .map(|value| list(&value, &[',', ' ']))
            .unwrap_or_default(),
        require: pairs("REQUIRE")?
            .into_iter()
            .map(|(claim, value)| RawRule { claim, value })
            .collect(),
        claims,
        join,
        ..RawProvider::default()
    })
}

fn one_line(value: &str, most: usize) -> bool {
    !value.is_empty() && value.chars().count() <= most && !value.chars().any(char::is_control)
}

fn valid_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    (1..=32).contains(&bytes.len())
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

fn valid_domain(domain: &str) -> bool {
    domain.len() <= 253
        && domain.contains('.')
        && !domain.starts_with(['.', '-'])
        && domain
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-'))
}

/// A claim's name or a dotted path to it, as issuers write them (a URL
/// for a namespaced claim included).
fn valid_claim_path(path: &str) -> bool {
    (1..=200).contains(&path.len())
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | '/'))
}

fn check_provider(
    raw: RawProvider,
    origin: &Origin,
    environment: Environment,
    data_root: &Path,
    web_root: &Path,
    workos: Option<&WorkOsConfig>,
) -> Result<Provider, ConfigError> {
    let id = raw.id.trim().to_owned();
    let bad = |reason: &str| origin.invalid(&id, reason);
    if !valid_id(&id) || id == "password" {
        return Err(bad(
            "id is 1 to 32 lowercase letters, digits and dashes (and not \"password\")",
        ));
    }
    let name = raw
        .name
        .map(|name| name.trim().to_owned())
        .unwrap_or_else(|| "Single sign-on".to_owned());
    if !one_line(&name, 60) {
        return Err(bad("name is 1 to 60 characters on one line"));
    }
    let label = raw
        .label
        .map(|label| label.trim().to_owned())
        .unwrap_or_else(|| match name.as_str() {
            "Single sign-on" => "Continue with single sign-on".to_owned(),
            name => format!("Continue with {name}"),
        });
    if !one_line(&label, 80) {
        return Err(bad("label is 1 to 80 characters on one line"));
    }
    let icon = raw.icon.map(|icon| icon.trim().to_owned());
    if let Some(icon) = &icon {
        let fine = one_line(icon, 500)
            && !icon.contains(['"', '\'', '<', '>', ' ', '\\'])
            && ((icon.starts_with('/') && !icon.starts_with("//"))
                || url::Url::parse(icon).is_ok_and(|url| url.scheme() == "https"));
        if !fine {
            return Err(bad("icon is an https address or a path on this server"));
        }
    }
    let mut email_domains = Vec::new();
    for domain in raw.email_domains {
        let domain = domain.trim().trim_start_matches('@').to_ascii_lowercase();
        if !valid_domain(&domain) {
            return Err(bad(&format!("{domain:?} is not an email domain")));
        }
        email_domains.push(domain);
    }
    let mut require = Vec::new();
    for rule in raw.require {
        if !valid_claim_path(&rule.claim) || !one_line(&rule.value, 200) {
            return Err(bad(
                "each required claim is a claim name or dotted path, and a value",
            ));
        }
        require.push(ClaimRule {
            claim: rule.claim,
            value: rule.value,
        });
    }
    let claims_named = raw.claims.username.is_some()
        || raw.claims.name.is_some()
        || raw.claims.email.is_some()
        || raw.claims.email_verified.is_some()
        || raw.claims.picture.is_some()
        || raw.claims.groups.is_some();
    let defaults = ClaimMap::default();
    let claim = |given: Option<String>, default: String| -> Result<String, ConfigError> {
        match given {
            Some(path) if valid_claim_path(&path) => Ok(path),
            Some(_) => Err(bad("claims are names or dotted paths")),
            None => Ok(default),
        }
    };
    let claims = ClaimMap {
        username: claim(raw.claims.username, defaults.username)?,
        name: claim(raw.claims.name, defaults.name)?,
        email: claim(raw.claims.email, defaults.email)?,
        email_verified: claim(raw.claims.email_verified, defaults.email_verified)?,
        picture: claim(raw.claims.picture, defaults.picture)?,
        groups: claim(raw.claims.groups, defaults.groups)?,
    };
    let mut joins = Vec::new();
    for join in raw.join {
        let workspace = join.workspace.trim().to_owned();
        if !one_line(&workspace, 64) {
            return Err(bad("join names a workspace by its address"));
        }
        // People are let in as members or administrators; ownership is
        // given by a person.
        let role = match agent_workspace_kernel::roles::MembershipRole::parse(join.role.trim()) {
            Some(
                role @ (agent_workspace_kernel::roles::MembershipRole::Member
                | agent_workspace_kernel::roles::MembershipRole::Admin),
            ) => role.key().to_owned(),
            _ => return Err(bad("join roles are member or admin")),
        };
        let email_domain = join
            .email_domain
            .map(|domain| domain.trim().trim_start_matches('@').to_ascii_lowercase());
        if email_domain
            .as_deref()
            .is_some_and(|domain| !valid_domain(domain))
        {
            return Err(bad("join's email_domain is not an email domain"));
        }
        if join
            .group
            .as_deref()
            .is_some_and(|group| !one_line(group, 200))
        {
            return Err(bad("join's group is 1 to 200 characters"));
        }
        joins.push(JoinRule {
            workspace,
            role,
            group: join.group,
            email_domain,
        });
    }
    let (issuer, kind) = match raw.kind.as_str() {
        "oidc" => {
            let together =
                || bad("an OpenID Connect provider needs issuer, client_id and client_secret_path");
            let issuer = url::Url::parse(raw.issuer.as_deref().ok_or_else(together)?.trim())
                .map_err(|_| bad("issuer must be a URL"))?;
            let loopback = issuer.scheme() == "http"
                && matches!(issuer.host_str(), Some("127.0.0.1" | "localhost"))
                && environment.is_development();
            if (issuer.scheme() != "https" && !loopback)
                || issuer.host_str().is_none()
                || !issuer.username().is_empty()
                || issuer.password().is_some()
                || issuer.query().is_some()
                || issuer.fragment().is_some()
            {
                return Err(bad(
                    "issuer must be an https URL with no query (a loopback http one in development)",
                ));
            }
            let client_id = raw
                .client_id
                .map(|id| id.trim().to_owned())
                .filter(|id| {
                    !id.is_empty() && id.len() <= 255 && id.chars().all(|c| c.is_ascii_graphic())
                })
                .ok_or_else(together)?;
            let path = PathBuf::from(raw.client_secret_path.ok_or_else(together)?.trim());
            validate_secret_file("CLIENT_SECRET_PATH", &path, data_root, web_root, 4096).map_err(
                |error| match error {
                    ConfigError::Invalid { reason, .. } => {
                        bad(&format!("client_secret_path: {reason}"))
                    }
                    other => other,
                },
            )?;
            let secret = std::fs::read_to_string(&path)
                .map_err(|_| bad("client_secret_path can't be read"))?;
            let secret = secret.trim();
            if secret.is_empty() {
                return Err(bad("client_secret_path holds nothing"));
            }
            let scopes = raw
                .scopes
                .unwrap_or_else(|| ["openid", "email", "profile"].map(str::to_owned).to_vec());
            let scopes = scopes
                .iter()
                .map(|scope| scope.trim())
                .filter(|scope| !scope.is_empty())
                .collect::<BTreeSet<_>>();
            if !scopes.contains("openid")
                || scopes.len() > 20
                || scopes.iter().any(|scope| {
                    scope.len() > 64
                        || !scope.chars().all(|c| {
                            c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '.' | '/')
                        })
                })
            {
                return Err(bad("scopes are up to 20 plain words, openid among them"));
            }
            let logout_at_provider = match raw.logout.as_deref().map(str::trim) {
                None | Some("provider") => true,
                Some("local") => false,
                Some(_) => return Err(bad("logout is provider or local")),
            };
            (
                issuer.as_str().trim_end_matches('/').to_owned(),
                ProviderKind::Oidc(OidcSettings {
                    client_id,
                    client_secret: SecretString::new(secret),
                    scopes: scopes.into_iter().collect::<Vec<_>>().join(" "),
                    logout_at_provider,
                }),
            )
        }
        "workos" => {
            let Some(workos) = workos else {
                return Err(bad(
                    "WorkOS needs AGENT_WORKSPACE_WORKOS_CLIENT_ID and its API key file",
                ));
            };
            if raw.issuer.is_some()
                || raw.client_id.is_some()
                || raw.client_secret_path.is_some()
                || raw.scopes.is_some()
                || raw.logout.is_some()
            {
                return Err(bad(
                    "WorkOS's credentials come from AGENT_WORKSPACE_WORKOS_*, not this list",
                ));
            }
            // A WorkOS sign-in hands over its user alone (sub, email,
            // email_verified, name), so a rule on any other claim, or a
            // join by group, could never be met: refused here, not at
            // every sign-in (AWD-336 review).
            if claims_named
                || require.iter().any(|rule| {
                    !matches!(
                        rule.claim.as_str(),
                        "sub" | "email" | "email_verified" | "name"
                    )
                })
                || joins.iter().any(|join| join.group.is_some())
            {
                return Err(bad(
                    "WorkOS hands over sub, email, email_verified and name only: require \
                     those, join by email_domain, and leave claims unset",
                ));
            }
            (workos_issuer(&workos.client_id), ProviderKind::WorkOs)
        }
        _ => return Err(bad("kind is oidc or workos")),
    };
    Ok(Provider {
        id,
        name,
        label,
        icon,
        issuer,
        allow_signup: raw.allow_signup,
        trust_email: raw.trust_email,
        email_domains,
        require,
        claims,
        joins,
        kind,
    })
}

#[cfg(test)]
mod tests {
    use std::{fs::OpenOptions, io::Write, os::unix::fs::OpenOptionsExt};

    use super::*;

    struct Scratch {
        dir: tempfile::TempDir,
    }

    impl Scratch {
        fn new() -> Self {
            Self {
                dir: tempfile::tempdir().expect("scratch"),
            }
        }

        fn secret(&self, name: &str) -> String {
            let path = self.dir.path().join(name);
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .expect("secret");
            file.write_all(b"client-secret\n").expect("write");
            path.to_string_lossy().into_owned()
        }

        fn read(
            &self,
            pairs: &[(&str, &str)],
            workos: Option<&WorkOsConfig>,
        ) -> Result<SignInConfig, ConfigError> {
            let values = pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect();
            let data = self.dir.path().join("data");
            let web = self.dir.path().join("web");
            sign_in_config(&values, Environment::Production, &data, &web, workos)
        }
    }

    fn workos() -> WorkOsConfig {
        WorkOsConfig {
            client_id: "client_123".into(),
            api_key: SecretString::new("sk_test"),
            authkit_domain: Some("https://example.authkit.app".into()),
            google_enabled: false,
            agent_registration_enabled: true,
            api_base: super::super::WORKOS_API_BASE.into(),
        }
    }

    fn reason(error: ConfigError) -> String {
        error.to_string()
    }

    #[test]
    fn nothing_set_is_passwords_alone() {
        let scratch = Scratch::new();
        let config = scratch.read(&[], None).expect("config");
        assert!(config.password);
        assert!(config.providers.is_empty());
        assert!(config.automatic().is_none());
    }

    #[test]
    fn the_environment_describes_one_issuer_and_workos() {
        let scratch = Scratch::new();
        let secret = scratch.secret("home");
        let workos = workos();
        let config = scratch
            .read(
                &[
                    (
                        "AGENT_WORKSPACE_OIDC_ISSUER",
                        "https://id.example.com/realms/cloud/",
                    ),
                    ("AGENT_WORKSPACE_OIDC_CLIENT_ID", "workspace"),
                    ("AGENT_WORKSPACE_OIDC_CLIENT_SECRET_PATH", &secret),
                    ("AGENT_WORKSPACE_OIDC_ID", "home"),
                    ("AGENT_WORKSPACE_OIDC_NAME", "Home"),
                    ("AGENT_WORKSPACE_OIDC_TRUST_EMAIL", "true"),
                    (
                        "AGENT_WORKSPACE_OIDC_REQUIRE",
                        "resource_access.workspace.roles=user",
                    ),
                    (
                        "AGENT_WORKSPACE_OIDC_JOIN",
                        "example.com=acme,group:admins=acme:admin",
                    ),
                    ("AGENT_WORKSPACE_PASSWORD_SIGN_IN", "false"),
                    ("AGENT_WORKSPACE_SIGN_IN_AUTO", "home"),
                ],
                Some(&workos),
            )
            .expect("config");
        assert!(!config.password);
        let ids = config
            .providers
            .iter()
            .map(|provider| provider.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["home", "workos"]);
        let home = config.provider("home").expect("home");
        assert_eq!(home.issuer, "https://id.example.com/realms/cloud");
        assert_eq!(home.label, "Continue with Home");
        assert!(home.trust_email);
        assert_eq!(
            home.require,
            [ClaimRule {
                claim: "resource_access.workspace.roles".into(),
                value: "user".into()
            }]
        );
        assert_eq!(home.joins.len(), 2);
        assert_eq!(home.joins[1].group.as_deref(), Some("admins"));
        assert_eq!(home.joins[1].role, "admin");
        assert_eq!(config.automatic().map(|p| p.id.as_str()), Some("home"));
        assert_eq!(
            config.workos().map(|p| p.issuer.as_str()),
            Some("workos:client_123")
        );
    }

    #[test]
    fn workos_refuses_claim_rules_it_can_never_meet() {
        let scratch = Scratch::new();
        let workos = workos();
        let listed = |rest: &str| format!("[[providers]]\nid = \"w\"\nkind = \"workos\"\n{rest}");
        for rest in [
            "require = [{ claim = \"role\", value = \"member\" }]",
            "[providers.claims]\ngroups = \"roles\"",
            "[[providers.join]]\nworkspace = \"acme\"\nrole = \"member\"\ngroup = \"admins\"",
        ] {
            let error = scratch
                .read(&[(PROVIDERS, &listed(rest))], Some(&workos))
                .expect_err(rest);
            assert!(reason(error).contains("WorkOS hands over"), "{rest}");
        }
        // What WorkOS does hand over can still be required.
        let config = scratch
            .read(
                &[(
                    PROVIDERS,
                    &listed("require = [{ claim = \"email_verified\", value = \"true\" }]"),
                )],
                Some(&workos),
            )
            .expect("email_verified");
        assert_eq!(config.provider("w").expect("w").require.len(), 1);
    }

    #[test]
    fn workos_can_stay_for_agents_while_people_sign_in_elsewhere() {
        let scratch = Scratch::new();
        let workos = workos();
        let config = scratch
            .read(
                &[("AGENT_WORKSPACE_WORKOS_SIGN_IN", "false")],
                Some(&workos),
            )
            .expect("config");
        assert!(config.workos().is_none());
        assert!(config.password);
    }

    #[test]
    fn a_document_lists_providers_in_toml_or_json() {
        let scratch = Scratch::new();
        let home = scratch.secret("home");
        let google = scratch.secret("google");
        let toml = format!(
            r#"
password = false
auto = "home"

[[providers]]
id = "home"
kind = "oidc"
name = "Home"
issuer = "https://id.example.com/realms/cloud"
client_id = "workspace"
client_secret_path = "{home}"
trust_email = true
require = [{{ claim = "resource_access.workspace.roles", value = "user" }}]
claims = {{ groups = "resource_access.workspace.roles" }}
join = [{{ group = "admin", workspace = "home", role = "admin" }}]

[[providers]]
id = "google"
kind = "oidc"
name = "Google"
issuer = "https://accounts.google.com"
client_id = "abc.apps.googleusercontent.com"
client_secret_path = "{google}"
email_domains = ["example.com"]
logout = "local"
"#
        );
        let config = scratch.read(&[(PROVIDERS, &toml)], None).expect("toml");
        assert_eq!(config.providers.len(), 2);
        assert_eq!(config.automatic().map(|p| p.id.as_str()), Some("home"));
        let google_provider = config.provider("google").expect("google");
        assert_eq!(google_provider.email_domains, ["example.com"]);
        assert!(matches!(
            &google_provider.kind,
            ProviderKind::Oidc(settings) if !settings.logout_at_provider
        ));
        assert_eq!(
            config.provider("home").expect("home").claims.groups,
            "resource_access.workspace.roles"
        );

        let json = serde_json::json!({
            "providers": [{
                "id": "pocket", "kind": "oidc", "name": "Pocket ID",
                "issuer": "https://pocket.example.com", "client_id": "aw",
                "client_secret_path": home,
                "scopes": ["openid", "email", "profile", "groups"],
            }]
        })
        .to_string();
        let config = scratch.read(&[(PROVIDERS, &json)], None).expect("json");
        assert!(config.password);
        assert!(config.automatic().is_none());
        assert!(matches!(
            &config.providers[0].kind,
            ProviderKind::Oidc(settings) if settings.scopes == "email groups openid profile"
        ));
    }

    #[test]
    fn mistakes_name_the_provider_and_the_setting() {
        let scratch = Scratch::new();
        let secret = scratch.secret("home");
        let workos = workos();
        let cases: Vec<(String, &str)> = vec![
            (
                "[[providers]]\nid = \"Home\"\nkind = \"oidc\"".into(),
                "id is",
            ),
            (
                "[[providers]]\nid = \"a\"\nkind = \"saml\"".into(),
                "kind is oidc or workos",
            ),
            (
                "[[providers]]\nid = \"a\"\nkind = \"oidc\"".into(),
                "needs issuer",
            ),
            (
                format!(
                    "[[providers]]\nid = \"a\"\nkind = \"oidc\"\nissuer = \"http://id.example.com\"\nclient_id = \"x\"\nclient_secret_path = \"{secret}\""
                ),
                "https URL",
            ),
            (
                format!(
                    "[[providers]]\nid = \"a\"\nkind = \"oidc\"\nissuer = \"https://id.example.com\"\nclient_id = \"x\"\nclient_secret_path = \"{secret}\"\nscopes = [\"email\"]"
                ),
                "openid among them",
            ),
            (
                format!(
                    "[[providers]]\nid = \"a\"\nkind = \"oidc\"\nissuer = \"https://id.example.com\"\nclient_id = \"x\"\nclient_secret_path = \"{secret}\"\njoin = [{{ workspace = \"w\", role = \"owner\" }}]"
                ),
                "member or admin",
            ),
            (
                format!(
                    "[[providers]]\nid = \"a\"\nkind = \"oidc\"\nissuer = \"https://id.example.com\"\nclient_id = \"x\"\nclient_secret_path = \"{secret}\"\n\n[[providers]]\nid = \"b\"\nkind = \"oidc\"\nissuer = \"https://id.example.com/\"\nclient_id = \"y\"\nclient_secret_path = \"{secret}\""
                ),
                "same issuer",
            ),
            (
                "[[providers]]\nid = \"a\"\nkind = \"oidc\"\nunknown = 1".into(),
                "unknown field",
            ),
            ("auto = \"nobody\"".into(), "no configured provider"),
            ("password = false".into(), "nobody can sign in"),
            (
                "[[providers]]\nid = \"w\"\nkind = \"workos\"\nclient_id = \"client_9\"".into(),
                "not this list",
            ),
        ];
        for (document, expected) in cases {
            let error = reason(
                scratch
                    .read(&[(PROVIDERS, &document)], Some(&workos))
                    .expect_err(&document),
            );
            assert!(error.contains(expected), "{document}\n=> {error}");
            assert!(
                error.contains(PROVIDERS)
                    || error.contains("SIGN_IN_AUTO")
                    || error.contains("PASSWORD"),
                "{error}"
            );
        }
        // A world-readable secret file is refused.
        let open = scratch.dir.path().join("open");
        std::fs::write(&open, "secret").expect("open file");
        let document = format!(
            "[[providers]]\nid = \"a\"\nkind = \"oidc\"\nissuer = \"https://id.example.com\"\nclient_id = \"x\"\nclient_secret_path = \"{}\"",
            open.display()
        );
        assert!(
            reason(
                scratch
                    .read(&[(PROVIDERS, &document)], None)
                    .expect_err("open")
            )
            .contains("owner-only")
        );
        // The list in one place only.
        assert!(
            reason(
                scratch
                    .read(
                        &[
                            (PROVIDERS, "password = true"),
                            ("AGENT_WORKSPACE_OIDC_ISSUER", "https://id.example.com"),
                        ],
                        None,
                    )
                    .expect_err("both")
            )
            .contains("not both")
        );
        // WorkOS in the list needs its credentials.
        assert!(
            reason(
                scratch
                    .read(
                        &[(PROVIDERS, "[[providers]]\nid = \"w\"\nkind = \"workos\"")],
                        None
                    )
                    .expect_err("workos")
            )
            .contains("AGENT_WORKSPACE_WORKOS_CLIENT_ID")
        );
    }

    #[test]
    fn the_only_way_in_is_automatic() {
        let scratch = Scratch::new();
        let secret = scratch.secret("home");
        let only = format!(
            "password = false\n[[providers]]\nid = \"home\"\nkind = \"oidc\"\nissuer = \"https://id.example.com\"\nclient_id = \"x\"\nclient_secret_path = \"{secret}\""
        );
        let config = scratch.read(&[(PROVIDERS, &only)], None).expect("only");
        assert_eq!(config.automatic().map(|p| p.id.as_str()), Some("home"));
        let with_passwords = only.replace("password = false", "password = true");
        let config = scratch
            .read(&[(PROVIDERS, &with_passwords)], None)
            .expect("with passwords");
        assert!(config.automatic().is_none());
    }

    /// Every variable this file reads is in the configuration guide.
    #[test]
    fn every_sign_in_variable_is_documented() {
        let documented = include_str!("../../../../docs/self-host/configuration.md");
        let mut names = vec![
            "SIGN_IN_PROVIDERS".to_owned(),
            "PASSWORD_SIGN_IN".to_owned(),
            "SIGN_IN_AUTO".to_owned(),
            "WORKOS_SIGN_IN".to_owned(),
            "WORKOS_ALLOW_SIGNUP".to_owned(),
            "OIDC_ISSUER".to_owned(),
            "OIDC_CLIENT_ID".to_owned(),
            "OIDC_CLIENT_SECRET_PATH".to_owned(),
            "OIDC_ALLOW_SIGNUP".to_owned(),
            "OIDC_SCOPES".to_owned(),
            "OIDC_LOGOUT".to_owned(),
        ];
        for prefix in ["OIDC_", "WORKOS_"] {
            names.extend(
                ENV_PROVIDER_EXTRAS
                    .iter()
                    .map(|extra| format!("{prefix}{extra}")),
            );
        }
        assert_eq!(PROVIDERS, format!("{PREFIX}SIGN_IN_PROVIDERS"));
        let missing = names
            .iter()
            .filter(|name| !documented.contains(&format!("`{PREFIX}{name}`")))
            .collect::<Vec<_>>();
        assert!(
            missing.is_empty(),
            "document these in docs/self-host/configuration.md: {missing:?}"
        );
    }
}
