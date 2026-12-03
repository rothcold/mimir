use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use lettre::transport::smtp::client::Certificate;
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use std::collections::BTreeMap;
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};
use tokio_rustls::TlsAcceptor;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

mod joined;

fn tls_fixture() -> TestResult<(CertificateDer<'static>, TlsAcceptor)> {
    let mut root = CertificateParams::default();
    root.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let root = CertifiedIssuer::self_signed(root, KeyPair::generate()?)?;
    let key = KeyPair::generate()?;
    let leaf = CertificateParams::new(vec!["localhost".into()])?.signed_by(&key, &root)?;
    let config = rustls::ServerConfig::builder_with_provider(
        rustls::crypto::ring::default_provider().into(),
    )
    .with_safe_default_protocol_versions()?
    .with_no_client_auth()
    .with_single_cert(
        vec![leaf.der().clone()],
        PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
    )?;
    Ok((
        root.der().clone(),
        TlsAcceptor::from(std::sync::Arc::new(config)),
    ))
}

async fn line(read: &mut (impl AsyncBufRead + Unpin)) -> TestResult<String> {
    let mut line = String::new();
    assert!(read.read_line(&mut line).await? > 0);
    assert!(line.len() < 4096);
    Ok(line)
}

#[test]
fn onboarding_provider_settings_require_tls_auth_and_exact_first_party_callback() -> TestResult {
    let mut values = BTreeMap::from([
        (SMTP_HOST, "mail.example.test"),
        (SMTP_PORT, "587"),
        (SMTP_TLS, "starttls"),
        (SMTP_USERNAME, "fixture-mail-user"),
        (SMTP_PASSWORD, "synthetic mail password"),
        (SMTP_FROM, "sender@example.test"),
        (GITHUB_CLIENT_ID, "fixture-oauth-app"),
        (GITHUB_CLIENT_SECRET, "fixture-not-a-secret"),
        (GITHUB_CALLBACK, "https://host.example.test/auth/callback"),
    ]);
    let parse = |values: &BTreeMap<&str, &str>| {
        Providers::from_settings("https://host.example.test", true, |name| {
            values.get(name).map(|value| (*value).to_owned())
        })
    };
    let providers = parse(&values)?;
    let github = providers.github.ok_or("full mode must configure GitHub")?;
    assert_eq!(github.user_url.as_str(), GITHUB_USER);
    assert_eq!(github.token_url.as_str(), GITHUB_TOKEN);
    let url = Url::parse(&github.authorize_url("fixture-state", "fixture-s256"))?;
    assert_eq!(url.origin().ascii_serialization(), "https://github.com");
    assert_eq!(url.path(), "/login/oauth/authorize");
    let query: BTreeMap<_, _> = url.query_pairs().collect();
    assert_eq!(
        query.get("redirect_uri").ok_or("fixture callback query")?,
        "https://host.example.test/auth/callback"
    );
    assert_eq!(query.get("scope").ok_or("fixture scope query")?, "");
    assert_eq!(
        query
            .get("code_challenge_method")
            .ok_or("fixture PKCE query")?,
        "S256"
    );
    assert_eq!(
        query.get("state").ok_or("fixture state query")?,
        "fixture-state"
    );
    assert!(!query.contains_key("client_secret"));

    let ip_origin = "https://192.168.31.183:8765";
    let email_only = Providers::from_settings(ip_origin, false, |name| {
        assert!(!name.starts_with("ROTHCOLD_HOST_GITHUB_"));
        values.get(name).map(|value| (*value).to_owned())
    })?;
    assert!(email_only.github.is_none());
    let without_password = Providers::from_settings(ip_origin, false, |name| {
        (name != SMTP_PASSWORD)
            .then(|| values.get(name).map(|value| (*value).to_owned()))
            .flatten()
    });
    assert!(without_password.is_err_and(|error| error.to_string().ends_with(SMTP_PASSWORD)));

    let original = values.clone();
    values.insert(GITHUB_CALLBACK, "https://host.example.test/");
    let legacy = parse(&values)?
        .github
        .ok_or("legacy mode must configure GitHub")?;
    assert_eq!(
        legacy.callback_uri(legacy.callback_path),
        "https://host.example.test/"
    );
    values = original.clone();
    for origin in [
        "https://127.0.0.1",
        "https://[::1]",
        "http://host.example.test",
    ] {
        assert!(callback_path(origin, &format!("{origin}/auth/callback")).is_none());
    }
    for (name, value) in [
        (SMTP_TLS, "opportunistic"),
        (SMTP_HOST, "mail.example.test/tmp"),
        (SMTP_PORT, "0"),
        (SMTP_PASSWORD, "username\0password"),
        (SMTP_FROM, "Display name <sender@example.test>"),
        (GITHUB_CALLBACK, "http://host.example.test/"),
        (GITHUB_CALLBACK, "https://host.example.test/?other=1"),
        (GITHUB_CALLBACK, "https://host.example.test/callback"),
        (GITHUB_CALLBACK, "https://host.example.test/auth/callback/"),
        (GITHUB_CALLBACK, "https://host.example.test/auth%2Fcallback"),
        (GITHUB_CALLBACK, "https://host.example.test/auth/%63allback"),
        (
            GITHUB_CALLBACK,
            "https://host.example.test/auth/x/../callback",
        ),
        (GITHUB_CALLBACK, "https://host.example.test/auth/callback?"),
        (
            GITHUB_CALLBACK,
            "https://host.example.test/auth/callback#fragment",
        ),
        (
            GITHUB_CALLBACK,
            "https://user@host.example.test/auth/callback",
        ),
        (
            GITHUB_CALLBACK,
            "https://host.example.test@untrusted.example.test/auth/callback",
        ),
        (
            GITHUB_CALLBACK,
            "https://untrusted.example.test/auth/callback",
        ),
        (GITHUB_CLIENT_SECRET, ""),
    ] {
        values.insert(name, value);
        assert!(parse(&values).is_err_and(|error| error.to_string().ends_with(name)));
        values = original.clone();
    }
    Ok(())
}

async fn http_request(
    stream: &mut BufReader<tokio_rustls::server::TlsStream<tokio::net::TcpStream>>,
) -> TestResult<(String, BTreeMap<String, String>, Vec<u8>)> {
    let request = line(stream).await?;
    let mut headers = BTreeMap::new();
    loop {
        let header = line(stream).await?;
        if header == "\r\n" {
            break;
        }
        let (name, value) = header.split_once(':').ok_or("malformed HTTP header")?;
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let mut body = vec![
        0;
        headers
            .get("content-length")
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    ];
    stream.read_exact(&mut body).await?;
    Ok((request, headers, body))
}

fn fixture_github(root: CertificateDer<'static>, listener: &TcpListener) -> TestResult<Github> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(root)?;
    let port = listener.local_addr()?.port();
    Ok(Github {
        http: github_client(roots.roots).map_err(|_| "fixture GitHub TLS client")?,
        client_id: "fixture-client".into(),
        client_secret: Zeroizing::new("fixture-only-secret".into()),
        browser_origin: "https://host.example.test".into(),
        callback_path: GithubCallbackPath::AuthCallback,
        token_url: Url::parse(&format!("https://localhost:{port}/token"))?,
        user_url: Url::parse(&format!("https://localhost:{port}/user"))?,
    })
}

#[tokio::test]
async fn github_uses_claimed_legacy_redirect_pkce_and_bearer_only_to_fetch_numeric_identity()
-> TestResult {
    let (root, tls) = tls_fixture()?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let github = fixture_github(root, &listener)?;
    let server = tokio::spawn(async move {
        for path in ["token", "user"] {
            let stream = listener.accept().await?.0;
            let mut stream = BufReader::new(tls.accept(stream).await?);
            let (request, headers, body) = http_request(&mut stream).await?;
            let json: &str = if path == "token" {
                assert_eq!(request, "POST /token HTTP/1.1\r\n");
                assert_eq!(
                    headers.get("accept").ok_or("missing accept header")?,
                    "application/json"
                );
                assert_eq!(
                    headers.get("content-type").ok_or("missing content type")?,
                    "application/x-www-form-urlencoded"
                );
                assert!(!headers.contains_key("authorization"));
                let form: BTreeMap<_, _> = Url::parse(&format!(
                    "https://fixture.test/?{}",
                    std::str::from_utf8(&body)?
                ))?
                .query_pairs()
                .into_owned()
                .collect();
                assert!(form.get("client_id").is_some_and(|v| v == "fixture-client"));
                assert!(
                    form.get("client_secret")
                        .is_some_and(|v| v == "fixture-only-secret")
                );
                assert!(form.get("code").is_some_and(|v| v == "sample-code"));
                assert!(
                    form.get("code_verifier")
                        .is_some_and(|v| v == "sample-verifier")
                );
                assert!(
                    form.get("redirect_uri")
                        .is_some_and(|v| v == "https://host.example.test/")
                );
                r#"{"access_token":"local-example-token","token_type":"bearer","scope":""}"#
            } else {
                assert_eq!(request, "GET /user HTTP/1.1\r\n");
                assert!(body.is_empty());
                assert!(
                    headers
                        .get("authorization")
                        .is_some_and(|v| v == "Bearer local-example-token")
                );
                assert_eq!(
                    headers.get("accept").ok_or("missing accept header")?,
                    "application/vnd.github+json"
                );
                assert_eq!(
                    headers
                        .get("x-github-api-version")
                        .ok_or("missing GitHub API version")?,
                    "2022-11-28"
                );
                r#"{"id":987654321,"login":"not-a-site-username"}"#
            };
            stream.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}", json.len()).as_bytes()).await?;
            stream.get_mut().shutdown().await?;
        }
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    });
    assert_eq!(
        github
            .identify(
                "sample-code",
                "sample-verifier",
                GithubCallbackPath::LegacyRoot
            )
            .await
            .map_err(|_| "fixture GitHub identity exchange")?,
        987654321
    );
    server.await??;
    Ok(())
}

#[tokio::test]
async fn github_rejects_redirects_excess_scope_and_oversized_provider_responses() -> TestResult {
    let (root, tls) = tls_fixture()?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let github = fixture_github(root, &listener)?;
    let target = github.user_url.to_string();
    let server = tokio::spawn(async move {
        let scoped =
            r#"{"access_token":"local-example-token","token_type":"bearer","scope":"repo"}"#;
        let responses = [
            format!(
                "HTTP/1.1 307 Temporary Redirect\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{scoped}",
                scoped.len()
            ),
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                MAX_RESPONSE + 1
            ),
        ];
        for response in responses {
            let mut stream = BufReader::new(tls.accept(listener.accept().await?.0).await?);
            assert_eq!(
                http_request(&mut stream).await?.0,
                "POST /token HTTP/1.1\r\n"
            );
            stream.get_mut().write_all(response.as_bytes()).await?;
            stream.get_mut().shutdown().await?;
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(100), listener.accept())
                .await
                .is_err()
        );
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    });
    for _ in 0..3 {
        assert!(
            github
                .identify(
                    "sample-code",
                    "sample-verifier",
                    GithubCallbackPath::AuthCallback
                )
                .await
                .is_err()
        );
    }
    server.await??;
    Ok(())
}

async fn smtp_exchange(
    mut stream: BufReader<tokio_rustls::server::TlsStream<tokio::net::TcpStream>>,
) -> TestResult<Option<(String, String)>> {
    assert!(line(&mut stream).await?.starts_with("EHLO "));
    stream
        .get_mut()
        .write_all(b"250-fixture.local\r\n250 AUTH PLAIN\r\n")
        .await?;
    let auth = line(&mut stream).await?;
    let payload = auth
        .trim_end()
        .strip_prefix("AUTH PLAIN ")
        .and_then(|encoded| STANDARD.decode(encoded).ok())
        .ok_or("missing SMTP AUTH PLAIN payload")?;
    assert!(payload == b"\0fixture-auth-user\0fixture-auth-pass");
    stream.get_mut().write_all(b"235 authenticated\r\n").await?;
    assert!(
        line(&mut stream)
            .await?
            .starts_with("MAIL FROM:<sender@example.test>")
    );
    stream.get_mut().write_all(b"250 ok\r\n").await?;
    let recipient = line(&mut stream).await?;
    let recipient = recipient
        .trim_end()
        .strip_prefix("RCPT TO:<")
        .and_then(|address| address.strip_suffix('>'))
        .ok_or("missing fixture SMTP recipient")?;
    if recipient == "bounce@example.test" {
        stream.get_mut().write_all(b"550 rejected\r\n").await?;
        return Ok(None);
    }
    stream.get_mut().write_all(b"250 ok\r\n").await?;
    assert_eq!(line(&mut stream).await?, "DATA\r\n");
    stream.get_mut().write_all(b"354 send\r\n").await?;
    let mut code = None;
    loop {
        let part = line(&mut stream).await?;
        if part == ".\r\n" {
            break;
        }
        if let Some(value) = part
            .trim_end()
            .strip_prefix("Your Rothcold Host verification code is: ")
        {
            code = Some(value.to_owned());
        }
    }
    let code = code
        .filter(|value| value.len() == 8 && value.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or("SMTP verification text is missing")?;
    stream.get_mut().write_all(b"250 accepted\r\n").await?;
    assert_eq!(line(&mut stream).await?, "QUIT\r\n");
    stream.get_mut().write_all(b"221 done\r\n").await?;
    Ok(Some((recipient.to_owned(), code)))
}

#[tokio::test]
async fn smtp_requires_verified_tls_before_auth_and_sends_real_message() -> TestResult {
    let (root, tls) = tls_fixture()?;
    for starttls in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let params = TlsParameters::builder("localhost".to_owned())
            .add_root_certificate(Certificate::from_der(root.to_vec())?)
            .build_rustls()?;
        let mode = if starttls {
            Tls::Required(params)
        } else {
            Tls::Wrapper(params)
        };
        let smtp = Smtp::new(
            "127.0.0.1".into(),
            listener.local_addr()?.port(),
            mode,
            "fixture-auth-user".into(),
            "fixture-auth-pass".into(),
            mail_address("sender@example.test").ok_or("fixture sender mailbox")?,
        );
        let tls = tls.clone();
        let server = tokio::spawn(async move {
            let mut stream = listener.accept().await?.0;
            if starttls {
                stream.write_all(b"220 fixture.local ready\r\n").await?;
                let mut stream = BufReader::new(&mut stream);
                assert!(line(&mut stream).await?.starts_with("EHLO "));
                stream
                    .get_mut()
                    .write_all(b"250-fixture.local\r\n250-STARTTLS\r\n250 AUTH PLAIN\r\n")
                    .await?;
                assert_eq!(line(&mut stream).await?, "STARTTLS\r\n");
                stream.get_mut().write_all(b"220 start TLS\r\n").await?;
            }
            let mut stream = BufReader::new(tls.accept(stream).await?);
            if !starttls {
                stream
                    .get_mut()
                    .write_all(b"220 fixture.local ready\r\n")
                    .await?;
            }
            let received = smtp_exchange(stream).await?;
            assert!(received.is_some_and(
                |(recipient, code)| recipient == "owner@example.test" && code == "01234567"
            ));
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
        });
        assert!(smtp.send("owner@example.test", "01234567").await.is_ok());
        server.await??;
    }
    Ok(())
}

#[tokio::test]
async fn smtp_never_authenticates_when_starttls_is_missing_or_identity_is_wrong() -> TestResult {
    let (root, tls) = tls_fixture()?;
    for missing_starttls in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let params = TlsParameters::builder("wrong-name.test".to_owned())
            .add_root_certificate(Certificate::from_der(root.to_vec())?)
            .build_rustls()?;
        let mode = if missing_starttls {
            Tls::Required(params)
        } else {
            Tls::Wrapper(params)
        };
        let smtp = Smtp::new(
            "127.0.0.1".into(),
            listener.local_addr()?.port(),
            mode,
            "fixture-auth-user".into(),
            "fixture-auth-pass".into(),
            mail_address("sender@example.test").ok_or("fixture sender mailbox")?,
        );
        let tls = tls.clone();
        let server = tokio::spawn(async move {
            let stream = listener.accept().await?.0;
            if missing_starttls {
                let mut stream = BufReader::new(stream);
                stream
                    .get_mut()
                    .write_all(b"220 fixture.local ready\r\n")
                    .await?;
                assert!(line(&mut stream).await?.starts_with("EHLO "));
                stream
                    .get_mut()
                    .write_all(b"250-fixture.local\r\n250 AUTH PLAIN\r\n")
                    .await?;
                let mut data = [0_u8];
                assert_eq!(stream.read(&mut data).await?, 0);
            } else {
                assert!(tls.accept(stream).await.is_err());
            }
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
        });
        assert!(smtp.send("owner@example.test", "01234567").await.is_err());
        server.await??;
    }
    Ok(())
}
