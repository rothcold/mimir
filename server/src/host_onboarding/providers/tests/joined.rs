//! Only the Cargo test executable may point the real handlers at disposable providers.
use super::*;
use crate::{
    host_onboarding::HostedOnboarding,
    noise::{self, Service},
};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rothcold_agent::host_state::HostedState;
use rothcold_host_store::{
    onboarding::OnboardingKey,
    postgres::{Config as PgConfig, config::Host},
};
use rothcold_noise_protocol::Key;
use serde_json::json;
use std::{
    env, fs,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{
    sync::{Semaphore, mpsc},
    task::JoinSet,
};

struct ProvidersFixture {
    onboarding: HostedOnboarding,
    mail: mpsc::Receiver<(String, String)>,
    _tasks: JoinSet<TestResult>,
}

async fn providers_fixture(origin: &str) -> TestResult<ProvidersFixture> {
    let (root, tls) = tls_fixture()?;
    let smtp_listener = TcpListener::bind("127.0.0.1:0").await?;
    let github_listener = TcpListener::bind("127.0.0.1:0").await?;
    let smtp_tls = TlsParameters::builder("localhost".to_owned())
        .add_root_certificate(Certificate::from_der(root.to_vec())?)
        .build_rustls()?;
    let smtp = Smtp::new(
        "127.0.0.1".into(),
        smtp_listener.local_addr()?.port(),
        Tls::Wrapper(smtp_tls),
        "fixture-auth-user".into(),
        "fixture-auth-pass".into(),
        mail_address("sender@example.test").ok_or("invalid fixture sender")?,
    );
    let mut github = fixture_github(root, &github_listener)?;
    github.browser_origin = origin.into();
    let callback = github.callback_uri(github.callback_path);
    let key = OnboardingKey::parse(&URL_SAFE_NO_PAD.encode(ring_random()?))
        .ok_or("invalid fixture key")?;
    let (sender, mail) = mpsc::channel(8);
    let mut tasks = JoinSet::new();
    let smtp_acceptor = tls.clone();
    tasks.spawn(async move {
        loop {
            let mut stream = BufReader::new(
                smtp_acceptor
                    .accept(smtp_listener.accept().await?.0)
                    .await?,
            );
            stream
                .get_mut()
                .write_all(b"220 fixture.local ready\r\n")
                .await?;
            if let Some(message) = smtp_exchange(stream).await? {
                sender
                    .send(message)
                    .await
                    .map_err(|_| "fixture mailbox closed")?;
            }
        }
    });
    tasks.spawn(async move {
        loop {
            let mut stream = BufReader::new(tls.accept(github_listener.accept().await?.0).await?);
            let (request, headers, body) = http_request(&mut stream).await?;
            let (status, response) = if request == "POST /token HTTP/1.1\r\n" {
                let data = Url::parse(&format!("https://fixture.test/?{}", std::str::from_utf8(&body)?))?;
                let form: BTreeMap<_, _> = data.query_pairs().collect();
                let supplied_id = form.get("code").and_then(|code| code.strip_prefix("fixture-")).and_then(|code| code.split_once('-'));
                let expected_challenge = form.get("code_verifier").map(|verifier| URL_SAFE_NO_PAD.encode(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes())));
                if !form.get("client_id").is_some_and(|value| value == "fixture-client")
                    || !form.get("client_secret").is_some_and(|value| value == "fixture-only-secret")
                    || !form.get("redirect_uri").is_some_and(|value| value == callback.as_str()) {
                    return Err("invalid fixture OAuth application form".into());
                }
                match supplied_id.zip(expected_challenge.as_deref()) {
                    Some(((id, challenge), expected)) if challenge == expected && id.parse::<u32>().is_ok() =>
                        ("200 OK", json!({"access_token":format!("local-example-token-{id}"),"token_type":"bearer","scope":""})),
                    _ => ("400 Bad Request", json!({"error":"invalid_grant"})),
                }
            } else if request == "GET /user HTTP/1.1\r\n" {
                let id = headers.get("authorization").and_then(|value| value.strip_prefix("Bearer local-example-token-")).and_then(|value| value.parse::<u32>().ok()).ok_or("invalid fixture OAuth bearer")?;
                ("200 OK", json!({"id":id}))
            } else {
                return Err("unexpected fixture OAuth path".into());
            };
            let response = response.to_string();
            stream.get_mut().write_all(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).as_bytes()).await?;
            stream.get_mut().shutdown().await?;
        }
    });
    Ok(ProvidersFixture {
        onboarding: HostedOnboarding {
            key: Arc::new(key),
            providers: Providers {
                smtp,
                github: Some(github),
            },
            mail_slots: Semaphore::new(4),
            recovery_slots: Arc::new(Semaphore::new(4)),
            exchange_slots: Semaphore::new(8),
            invites: false,
        },
        mail,
        _tasks: tasks,
    })
}

fn ring_random() -> TestResult<Key> {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut key = [0; 32];
    SystemRandom::new()
        .fill(&mut key)
        .map_err(|_| "fixture RNG failed")?;
    Ok(key)
}

fn private_root(path: &Path) -> TestResult<PathBuf> {
    let path = path.canonicalize()?;
    let meta = fs::metadata(&path)?;
    if !meta.is_dir()
        || meta.mode() & 0o077 != 0
        || meta.uid() != rustix::process::geteuid().as_raw()
    {
        return Err("fixture requires private scratch".into());
    }
    Ok(path)
}

fn local_dsn(dsn: &str, socket: &Path) -> TestResult<PgConfig> {
    let cfg: PgConfig = dsn.parse()?;
    if !matches!(cfg.get_hosts(), [Host::Unix(path)] if path.canonicalize().is_ok_and(|path| path == socket))
        || !cfg.get_hostaddrs().is_empty()
    {
        return Err("fixture requires its disposable Unix socket".into());
    }
    Ok(cfg)
}

fn fixture_file(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .create_new(true)
        .mode(0o600)
        .write(true)
        .open(path)
}

/// Spawn this exact ignored test from the joined Chromium runner, never from a deployed binary.
#[tokio::test]
#[ignore = "requires disposable PostgreSQL, loopback Noise/Chromium and synthetic TLS providers"]
async fn serve_disposable_host_onboarding() -> TestResult {
    use std::io::Write;
    let root = private_root(Path::new(&env::var("ROTHCOLD_ONBOARDING_FIXTURE_DIR")?))?;
    let workspace = private_root(Path::new(&env::var("ROTHCOLD_HOST_DATA_DIR")?))?;
    if workspace.parent() != Some(root.as_path()) {
        return Err("fixture workspace must be inside its private scratch".into());
    }
    let dsn = env::var("ROTHCOLD_HOST_DATABASE_URL")?;
    local_dsn(&dsn, &root.join("socket").canonicalize()?)?;
    let config = noise::Config::load_hosted()?;
    let browser = config
        .browser
        .ok_or("fixture browser Noise not configured")?;
    if !config.native.ip().is_loopback() || !browser.addr.ip().is_loopback() {
        return Err("fixture listeners must be loopback".into());
    }
    let native = TcpListener::bind(config.native).await?;
    let ws = TcpListener::bind(browser.addr).await?;
    let identity = noise::identity::load_or_create(&workspace)?;
    let pin = identity.pin;
    let state = HostedState::open(dsn, workspace).await?;
    let ProvidersFixture {
        onboarding,
        mut mail,
        mut _tasks,
    } = providers_fixture(browser.origin()).await?;
    let service = Service::new_hosted(state, identity, Some(onboarding));
    let mut mail_file = fixture_file(&root.join("mail.jsonl"))?;
    let mut ready = fixture_file(&root.join("ready.json.tmp"))?;
    serde_json::to_writer(
        &mut ready,
        &json!({"pin":pin,"noise_browser_addr":ws.local_addr()?.to_string(),"noise_native_addr":native.local_addr()?.to_string()}),
    )?;
    ready.flush()?;
    fs::rename(root.join("ready.json.tmp"), root.join("ready.json"))?;
    let capture = async {
        while let Some((recipient, code)) = mail.recv().await {
            serde_json::to_writer(&mut mail_file, &json!({"recipient":recipient,"code":code}))?;
            mail_file.write_all(b"\n")?;
            mail_file.flush()?;
        }
        Err::<(), Box<dyn std::error::Error + Send + Sync>>("fixture mailbox stopped".into())
    };
    tokio::select! {
        result = service.clone().native(native) => result.map_err(Into::into),
        result = service.browser(ws, browser) => result.map_err(Into::into),
        result = capture => result,
        task = _tasks.join_next() => task.ok_or("fixtures are not running")??,
        _ = tokio::time::sleep(Duration::from_secs(300)) => Err("onboarding fixture deadline elapsed".into()),
    }
}

mod native;
