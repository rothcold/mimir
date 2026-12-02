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

fn tls_fixture() -> (CertificateDer<'static>, TlsAcceptor) {
    let mut root = CertificateParams::default();
    root.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let root = CertifiedIssuer::self_signed(root, KeyPair::generate().unwrap()).unwrap();
    let key = KeyPair::generate().unwrap();
    let leaf = CertificateParams::new(vec!["localhost".into()])
        .unwrap()
        .signed_by(&key, &root)
        .unwrap();
    let config = rustls::ServerConfig::builder_with_provider(
        rustls::crypto::ring::default_provider().into(),
    )
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![leaf.der().clone()],
        PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
    )
    .unwrap();
    (
        root.der().clone(),
        TlsAcceptor::from(std::sync::Arc::new(config)),
    )
}

async fn line(read: &mut (impl AsyncBufRead + Unpin)) -> String {
    let mut line = String::new();
    assert!(read.read_line(&mut line).await.unwrap() > 0);
    assert!(line.len() < 4096);
    line
}

#[test]
fn onboarding_provider_settings_require_tls_auth_and_exact_first_party_callback() {
    let mut values = BTreeMap::from([
        (SMTP_HOST, "mail.example.test"),
        (SMTP_PORT, "587"),
        (SMTP_TLS, "starttls"),
        (SMTP_USERNAME, "fixture-mail-user"),
        (SMTP_PASSWORD, "synthetic mail password"),
        (SMTP_FROM, "sender@example.test"),
        (GITHUB_CLIENT_ID, "fixture-oauth-app"),
        (GITHUB_CLIENT_SECRET, "fixture-not-a-secret"),
        (GITHUB_CALLBACK, "https://host.example.test/"),
    ]);
    let parse = |values: &BTreeMap<&str, &str>| {
        Providers::from_settings("https://host.example.test", |name| {
            values.get(name).map(|value| (*value).to_owned())
        })
    };
    let providers = parse(&values).unwrap();
    assert_eq!(providers.github.user_url.as_str(), GITHUB_USER);
    assert_eq!(providers.github.token_url.as_str(), GITHUB_TOKEN);
    let url = Url::parse(
        &providers
            .github
            .authorize_url("fixture-state", "fixture-s256"),
    )
    .unwrap();
    assert_eq!(url.origin().ascii_serialization(), "https://github.com");
    assert_eq!(url.path(), "/login/oauth/authorize");
    let query: BTreeMap<_, _> = url.query_pairs().collect();
    assert_eq!(
        query.get("redirect_uri").unwrap(),
        "https://host.example.test/"
    );
    assert_eq!(query.get("scope").unwrap(), "");
    assert_eq!(query.get("code_challenge_method").unwrap(), "S256");
    assert_eq!(query.get("state").unwrap(), "fixture-state");
    assert!(!query.contains_key("client_secret"));
    let original = values.clone();
    for (name, value) in [
        (SMTP_TLS, "opportunistic"),
        (SMTP_HOST, "mail.example.test/tmp"),
        (SMTP_PORT, "0"),
        (SMTP_PASSWORD, "username\0password"),
        (SMTP_FROM, "Display name <sender@example.test>"),
        (GITHUB_CALLBACK, "http://host.example.test/"),
        (GITHUB_CALLBACK, "https://host.example.test/?other=1"),
        (GITHUB_CALLBACK, "https://host.example.test/not-root"),
        (GITHUB_CALLBACK, "https://untrusted.example.test/"),
        (GITHUB_CLIENT_SECRET, ""),
    ] {
        values.insert(name, value);
        assert!(parse(&values).is_err_and(|error| error.to_string().ends_with(name)));
        values = original.clone();
    }
}

async fn http_request(
    stream: &mut BufReader<tokio_rustls::server::TlsStream<tokio::net::TcpStream>>,
) -> (String, BTreeMap<String, String>, Vec<u8>) {
    let request = line(stream).await;
    let mut headers = BTreeMap::new();
    loop {
        let header = line(stream).await;
        if header == "\r\n" {
            break;
        }
        let (name, value) = header.split_once(':').unwrap();
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let mut body = vec![
        0;
        headers
            .get("content-length")
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    ];
    stream.read_exact(&mut body).await.unwrap();
    (request, headers, body)
}

fn fixture_github(root: CertificateDer<'static>, listener: &TcpListener) -> Github {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(root).unwrap();
    let port = listener.local_addr().unwrap().port();
    Github {
        http: github_client(roots.roots).unwrap(),
        client_id: "fixture-client".into(),
        client_secret: Zeroizing::new("fixture-only-secret".into()),
        callback: "https://host.example.test/".into(),
        token_url: Url::parse(&format!("https://localhost:{port}/token")).unwrap(),
        user_url: Url::parse(&format!("https://localhost:{port}/user")).unwrap(),
    }
}

#[tokio::test]
async fn github_uses_tls_form_pkce_and_bearer_only_to_fetch_numeric_identity() {
    let (root, tls) = tls_fixture();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let github = fixture_github(root, &listener);
    let server = tokio::spawn(async move {
        for path in ["token", "user"] {
            let stream = listener.accept().await.unwrap().0;
            let mut stream = BufReader::new(tls.accept(stream).await.unwrap());
            let (request, headers, body) = http_request(&mut stream).await;
            let json: &str = if path == "token" {
                assert_eq!(request, "POST /token HTTP/1.1\r\n");
                assert_eq!(headers.get("accept").unwrap(), "application/json");
                assert_eq!(
                    headers.get("content-type").unwrap(),
                    "application/x-www-form-urlencoded"
                );
                assert!(!headers.contains_key("authorization"));
                let form: BTreeMap<_, _> = Url::parse(&format!(
                    "https://fixture.test/?{}",
                    std::str::from_utf8(&body).unwrap()
                ))
                .unwrap()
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
                    headers.get("accept").unwrap(),
                    "application/vnd.github+json"
                );
                assert_eq!(headers.get("x-github-api-version").unwrap(), "2022-11-28");
                r#"{"id":987654321,"login":"not-a-site-username"}"#
            };
            stream.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}", json.len()).as_bytes()).await.unwrap();
            stream.get_mut().shutdown().await.unwrap();
        }
    });
    assert_eq!(
        github
            .identify("sample-code", "sample-verifier")
            .await
            .unwrap(),
        987654321
    );
    server.await.unwrap();
}

#[tokio::test]
async fn github_rejects_redirects_excess_scope_and_oversized_provider_responses() {
    let (root, tls) = tls_fixture();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let github = fixture_github(root, &listener);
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
            let mut stream = BufReader::new(
                tls.accept(listener.accept().await.unwrap().0)
                    .await
                    .unwrap(),
            );
            assert_eq!(
                http_request(&mut stream).await.0,
                "POST /token HTTP/1.1\r\n"
            );
            stream
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
            stream.get_mut().shutdown().await.unwrap();
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(100), listener.accept())
                .await
                .is_err()
        );
    });
    for _ in 0..3 {
        assert!(
            github
                .identify("sample-code", "sample-verifier")
                .await
                .is_err()
        );
    }
    server.await.unwrap();
}

async fn smtp_exchange(
    mut stream: BufReader<tokio_rustls::server::TlsStream<tokio::net::TcpStream>>,
) {
    assert!(line(&mut stream).await.starts_with("EHLO "));
    stream
        .get_mut()
        .write_all(b"250-fixture.local\r\n250 AUTH PLAIN\r\n")
        .await
        .unwrap();
    let auth = line(&mut stream).await;
    let payload = auth
        .trim_end()
        .strip_prefix("AUTH PLAIN ")
        .and_then(|encoded| STANDARD.decode(encoded).ok())
        .unwrap();
    assert!(payload == b"\0fixture-auth-user\0fixture-auth-pass");
    stream
        .get_mut()
        .write_all(b"235 authenticated\r\n")
        .await
        .unwrap();
    assert!(
        line(&mut stream)
            .await
            .starts_with("MAIL FROM:<sender@example.test>")
    );
    stream.get_mut().write_all(b"250 ok\r\n").await.unwrap();
    assert!(
        line(&mut stream)
            .await
            .starts_with("RCPT TO:<owner@example.test>")
    );
    stream.get_mut().write_all(b"250 ok\r\n").await.unwrap();
    assert_eq!(line(&mut stream).await, "DATA\r\n");
    stream.get_mut().write_all(b"354 send\r\n").await.unwrap();
    let mut seen = false;
    loop {
        let part = line(&mut stream).await;
        if part == ".\r\n" {
            break;
        }
        seen |= part.contains("verification code is: 01234567");
    }
    assert!(seen);
    stream
        .get_mut()
        .write_all(b"250 accepted\r\n")
        .await
        .unwrap();
    assert_eq!(line(&mut stream).await, "QUIT\r\n");
    stream.get_mut().write_all(b"221 done\r\n").await.unwrap();
}

#[tokio::test]
async fn smtp_requires_verified_tls_before_auth_and_sends_real_message() {
    let (root, tls) = tls_fixture();
    for starttls in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let params = TlsParameters::builder("localhost".to_owned())
            .add_root_certificate(Certificate::from_der(root.to_vec()).unwrap())
            .build_rustls()
            .unwrap();
        let mode = if starttls {
            Tls::Required(params)
        } else {
            Tls::Wrapper(params)
        };
        let smtp = Smtp::new(
            "127.0.0.1".into(),
            listener.local_addr().unwrap().port(),
            mode,
            "fixture-auth-user".into(),
            "fixture-auth-pass".into(),
            mail_address("sender@example.test").unwrap(),
        );
        let tls = tls.clone();
        let server = tokio::spawn(async move {
            let mut stream = listener.accept().await.unwrap().0;
            if starttls {
                stream
                    .write_all(b"220 fixture.local ready\r\n")
                    .await
                    .unwrap();
                let mut stream = BufReader::new(&mut stream);
                assert!(line(&mut stream).await.starts_with("EHLO "));
                stream
                    .get_mut()
                    .write_all(b"250-fixture.local\r\n250-STARTTLS\r\n250 AUTH PLAIN\r\n")
                    .await
                    .unwrap();
                assert_eq!(line(&mut stream).await, "STARTTLS\r\n");
                stream
                    .get_mut()
                    .write_all(b"220 start TLS\r\n")
                    .await
                    .unwrap();
            }
            let mut stream = BufReader::new(tls.accept(stream).await.unwrap());
            if !starttls {
                stream
                    .get_mut()
                    .write_all(b"220 fixture.local ready\r\n")
                    .await
                    .unwrap();
            }
            smtp_exchange(stream).await;
        });
        assert!(smtp.send("owner@example.test", "01234567").await.is_ok());
        server.await.unwrap();
    }
}

#[tokio::test]
async fn smtp_never_authenticates_when_starttls_is_missing_or_identity_is_wrong() {
    let (root, tls) = tls_fixture();
    for missing_starttls in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let params = TlsParameters::builder("wrong-name.test".to_owned())
            .add_root_certificate(Certificate::from_der(root.to_vec()).unwrap())
            .build_rustls()
            .unwrap();
        let mode = if missing_starttls {
            Tls::Required(params)
        } else {
            Tls::Wrapper(params)
        };
        let smtp = Smtp::new(
            "127.0.0.1".into(),
            listener.local_addr().unwrap().port(),
            mode,
            "fixture-auth-user".into(),
            "fixture-auth-pass".into(),
            mail_address("sender@example.test").unwrap(),
        );
        let tls = tls.clone();
        let server = tokio::spawn(async move {
            let stream = listener.accept().await.unwrap().0;
            if missing_starttls {
                let mut stream = BufReader::new(stream);
                stream
                    .get_mut()
                    .write_all(b"220 fixture.local ready\r\n")
                    .await
                    .unwrap();
                assert!(line(&mut stream).await.starts_with("EHLO "));
                stream
                    .get_mut()
                    .write_all(b"250-fixture.local\r\n250 AUTH PLAIN\r\n")
                    .await
                    .unwrap();
                let mut data = [0_u8];
                assert_eq!(stream.read(&mut data).await.unwrap(), 0);
            } else {
                assert!(tls.accept(stream).await.is_err());
            }
        });
        assert!(smtp.send("owner@example.test", "01234567").await.is_err());
        server.await.unwrap();
    }
}
