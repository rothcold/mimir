//! Hosted-only outbound providers. No browser-visible credentials or provider error bodies.

use std::{io, time::Duration};

use lettre::{
    Address, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::{Mailbox, header::ContentType},
    transport::smtp::{
        authentication::{Credentials, Mechanism},
        client::{Tls, TlsParameters},
    },
};
use reqwest::{Client, Response, Url, redirect::Policy};
use rothcold_host_store::onboarding::GithubCallbackPath;
use serde::{Deserialize, de::DeserializeOwned};
use zeroize::Zeroizing;

const SMTP_HOST: &str = "ROTHCOLD_HOST_SMTP_HOST";
const SMTP_PORT: &str = "ROTHCOLD_HOST_SMTP_PORT";
const SMTP_TLS: &str = "ROTHCOLD_HOST_SMTP_TLS";
const SMTP_USERNAME: &str = "ROTHCOLD_HOST_SMTP_USERNAME";
const SMTP_PASSWORD: &str = "ROTHCOLD_HOST_SMTP_PASSWORD";
const SMTP_FROM: &str = "ROTHCOLD_HOST_SMTP_FROM";
const GITHUB_CLIENT_ID: &str = "ROTHCOLD_HOST_GITHUB_CLIENT_ID";
const GITHUB_CLIENT_SECRET: &str = "ROTHCOLD_HOST_GITHUB_CLIENT_SECRET";
const GITHUB_CALLBACK: &str = "ROTHCOLD_HOST_GITHUB_CALLBACK";
const GITHUB_AUTHORIZE: &str = "https://github.com/login/oauth/authorize";
const GITHUB_TOKEN: &str = "https://github.com/login/oauth/access_token";
const GITHUB_USER: &str = "https://api.github.com/user";
const MAIL_TIMEOUT: Duration = Duration::from_secs(12);
const HTTP_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_RESPONSE: usize = 16 * 1024;

pub(super) struct Providers {
    pub(super) smtp: Smtp,
    pub(super) github: Option<Github>,
}

#[derive(Clone)]
pub(super) struct Smtp {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Address,
}

pub(super) struct Github {
    http: Client,
    client_id: String,
    client_secret: Zeroizing<String>,
    browser_origin: String,
    pub(super) callback_path: GithubCallbackPath,
    token_url: Url,
    user_url: Url,
}

#[derive(Debug)]
pub(super) struct ProviderError;

impl Providers {
    pub(super) fn load(browser_origin: &str, github_enabled: bool) -> io::Result<Self> {
        Self::from_settings(browser_origin, github_enabled, |name| {
            std::env::var(name).ok()
        })
    }

    fn from_settings(
        browser_origin: &str,
        github_enabled: bool,
        get: impl Fn(&str) -> Option<String>,
    ) -> io::Result<Self> {
        let get = |name| {
            get(name)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| setting(name))
        };
        let host = get(SMTP_HOST)?;
        if !dns_name(&host) {
            return Err(setting(SMTP_HOST));
        }
        let port: u16 = get(SMTP_PORT)?
            .parse()
            .ok()
            .filter(|port| *port != 0)
            .ok_or_else(|| setting(SMTP_PORT))?;
        let tls = TlsParameters::builder(host.clone())
            .build_rustls()
            .map_err(|_| setting(SMTP_HOST))?;
        let tls = match get(SMTP_TLS)?.as_str() {
            "implicit" => Tls::Wrapper(tls),
            "starttls" => Tls::Required(tls),
            _ => return Err(setting(SMTP_TLS)),
        };
        let user = get(SMTP_USERNAME)?;
        let password = get(SMTP_PASSWORD)?;
        if !smtp_auth_value(&user) {
            return Err(setting(SMTP_USERNAME));
        }
        if !smtp_auth_value(&password) {
            return Err(setting(SMTP_PASSWORD));
        }
        let from = get(SMTP_FROM)?;
        let from = mail_address(&from).ok_or_else(|| setting(SMTP_FROM))?;
        let smtp = Smtp::new(host, port, tls, user, password, from);
        if !github_enabled {
            return Ok(Self { smtp, github: None });
        }
        let client_id = get(GITHUB_CLIENT_ID)?;
        if !opaque(&client_id, 128) {
            return Err(setting(GITHUB_CLIENT_ID));
        }
        let client_secret = Zeroizing::new(get(GITHUB_CLIENT_SECRET)?);
        if !opaque(&client_secret, 256) {
            return Err(setting(GITHUB_CLIENT_SECRET));
        }
        let callback_path = callback_path(browser_origin, &get(GITHUB_CALLBACK)?)
            .ok_or_else(|| setting(GITHUB_CALLBACK))?;
        let http = github_client(webpki_roots::TLS_SERVER_ROOTS.iter().cloned())
            .map_err(|_| io::Error::other("Cannot initialize GitHub TLS client"))?;
        Ok(Self {
            smtp,
            github: Some(Github {
                http,
                client_id,
                client_secret,
                browser_origin: browser_origin.into(),
                callback_path,
                token_url: Url::parse(GITHUB_TOKEN).expect("fixed GitHub endpoint"),
                user_url: Url::parse(GITHUB_USER).expect("fixed GitHub endpoint"),
            }),
        })
    }
}

impl Smtp {
    fn new(
        host: String,
        port: u16,
        tls: Tls,
        user: String,
        password: String,
        from: Address,
    ) -> Self {
        let transport = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host)
            .port(port)
            .tls(tls)
            .credentials(Credentials::new(user, password))
            .authentication(vec![Mechanism::Plain, Mechanism::Login])
            .timeout(Some(MAIL_TIMEOUT))
            .build();
        Self { transport, from }
    }

    pub(super) async fn send(&self, to: &str, code: &str) -> Result<(), ProviderError> {
        self.send_code(to, code, "Verify your Rothcold Host email")
            .await
    }

    pub(super) async fn send_code(
        &self,
        to: &str,
        code: &str,
        subject: &'static str,
    ) -> Result<(), ProviderError> {
        let to = mail_address(to).ok_or(ProviderError)?;
        let message = Message::builder()
            .from(Mailbox::new(None, self.from.clone()))
            .to(Mailbox::new(None, to))
            .subject(subject)
            .header(ContentType::TEXT_PLAIN)
            .body(format!("Your Rothcold Host verification code is: {code}\r\n\r\nIf you did not request this code, ignore this email.\r\n"))
            .map_err(|_| ProviderError)?;
        tokio::time::timeout(MAIL_TIMEOUT, self.transport.send(message))
            .await
            .map_err(|_| ProviderError)?
            .map_err(|_| ProviderError)?;
        Ok(())
    }
}

impl Github {
    fn callback_uri(&self, path: GithubCallbackPath) -> String {
        format!("{}{}", self.browser_origin, path.as_str())
    }

    pub(super) fn authorize_url(&self, state: &str, s256_challenge: &str) -> String {
        let mut url = Url::parse(GITHUB_AUTHORIZE).expect("fixed GitHub endpoint");
        let callback = self.callback_uri(self.callback_path);
        url.query_pairs_mut().extend_pairs([
            ("client_id", self.client_id.as_str()),
            ("redirect_uri", callback.as_str()),
            ("scope", ""),
            ("state", state),
            ("code_challenge", s256_challenge),
            ("code_challenge_method", "S256"),
        ]);
        url.into()
    }

    pub(super) async fn identify(
        &self,
        code: &str,
        verifier: &str,
        callback_path: GithubCallbackPath,
    ) -> Result<i64, ProviderError> {
        if !opaque(code, 512) {
            return Err(ProviderError);
        }
        let callback = self.callback_uri(callback_path);
        let token = self
            .http
            .post(self.token_url.clone())
            .header("accept", "application/json")
            .form(&[
                ("client_id", self.client_id.as_str()),
                ("client_secret", self.client_secret.as_str()),
                ("code", code),
                ("redirect_uri", callback.as_str()),
                ("code_verifier", verifier),
            ])
            .send()
            .await
            .map_err(|_| ProviderError)?;
        let Token {
            access_token,
            token_type,
            scope,
            error,
        } = json(token).await?;
        let access_token = Zeroizing::new(access_token);
        if error.is_some()
            || !token_type.eq_ignore_ascii_case("bearer")
            || !scope.is_empty()
            || !opaque(&access_token, 1024)
        {
            return Err(ProviderError);
        }
        let user = self
            .http
            .get(self.user_url.clone())
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28")
            .bearer_auth(access_token.as_str())
            .send()
            .await
            .map_err(|_| ProviderError)?;
        let User { id } = json(user).await?;
        (id > 0).then_some(id).ok_or(ProviderError)
    }
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
    token_type: String,
    scope: String,
    error: Option<String>,
}

#[derive(Deserialize)]
struct User {
    id: i64,
}

async fn json<T: DeserializeOwned>(mut response: Response) -> Result<T, ProviderError> {
    if response.status() != reqwest::StatusCode::OK
        || response
            .content_length()
            .is_some_and(|n| n > MAX_RESPONSE as u64)
        || !response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value
                    .split(';')
                    .next()
                    .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json"))
            })
    {
        return Err(ProviderError);
    }
    let mut body = Zeroizing::new(Vec::new());
    while let Some(chunk) = response.chunk().await.map_err(|_| ProviderError)? {
        if body.len() + chunk.len() > MAX_RESPONSE {
            return Err(ProviderError);
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| ProviderError)
}

fn github_client(
    roots: impl IntoIterator<Item = rustls::pki_types::TrustAnchor<'static>>,
) -> Result<Client, ProviderError> {
    let roots: rustls::RootCertStore = roots.into_iter().collect();
    let tls = rustls::ClientConfig::builder_with_provider(
        rustls::crypto::ring::default_provider().into(),
    )
    .with_safe_default_protocol_versions()
    .map_err(|_| ProviderError)?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Client::builder()
        .tls_backend_preconfigured(tls)
        .https_only(true)
        .redirect(Policy::none())
        .no_proxy()
        .retry(reqwest::retry::never())
        .timeout(HTTP_TIMEOUT)
        .connect_timeout(Duration::from_secs(4))
        .user_agent("rothcold-agent-hosted")
        .build()
        .map_err(|_| ProviderError)
}

fn setting(name: &str) -> io::Error {
    io::Error::other(format!("Missing or invalid {name}"))
}

fn smtp_auth_value(value: &str) -> bool {
    !value.is_empty() && value.len() <= 1024 && !value.chars().any(char::is_control)
}

pub(super) fn opaque(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.~".contains(&b))
}

fn dns_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 253
        && value.parse::<std::net::IpAddr>().is_err()
        && value.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn callback_path(origin: &str, callback: &str) -> Option<GithubCallbackPath> {
    let path = [
        GithubCallbackPath::AuthCallback,
        GithubCallbackPath::LegacyRoot,
    ]
    .into_iter()
    .find(|path| callback.strip_prefix(origin) == Some(path.as_str()))?;
    let url = Url::parse(callback).ok()?;
    (url.scheme() == "https"
        && url.as_str() == callback
        && url.origin().ascii_serialization() == origin
        && url.host_str().is_some_and(dns_name)
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == path.as_str()
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(path)
}

pub(super) fn mail_address(value: &str) -> Option<Address> {
    let (local, domain) = value.split_once('@')?;
    if value.len() > 254
        || local.is_empty()
        || local.len() > 64
        || !dns_name(domain)
        || !domain.contains('.')
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
        || !local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+-/=?^_`{|}~".contains(&b))
    {
        return None;
    }
    value.parse().ok()
}

#[cfg(test)]
mod tests;
