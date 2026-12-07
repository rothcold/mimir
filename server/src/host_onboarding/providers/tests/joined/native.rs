use super::*;
use rothcold_host_store::postgres::NoTls;
use rothcold_noise_protocol::v1::{
    Capability, ErrorCode, Initiator, OnboardingDevice, Outcome, PasswordChangeSecret, Record,
    Reply, Request, ResultReader, VerifiedClient,
};
use std::net::SocketAddr;
use tokio::net::TcpStream;

const PASSWORD: &str = "synthetic fixture password";
const NAME: &str = "onboarding-fixture";
const EMAIL: &str = "created@example.test";
const GITHUB_NAME: &str = "github-fixture";
const NONCE: Key = [42; 32];

struct Client {
    socket: TcpStream,
    verified: VerifiedClient,
}

impl Client {
    async fn connect(addr: SocketAddr, pin: Key) -> TestResult<Self> {
        let mut socket = TcpStream::connect(addr).await?;
        socket.set_nodelay(true)?;
        let (initiator, message) = Initiator::start(pin)?;
        send(&mut socket, &message).await?;
        let verified = initiator
            .verify(&receive(&mut socket).await?)
            .map_err(|_| "fixture handshake failed")?;
        Ok(Self { socket, verified })
    }

    async fn exchange(&mut self, request: Request) -> TestResult<Result<Outcome, ErrorCode>> {
        let record = self
            .verified
            .request(&request)
            .map_err(|_| "cannot seal fixture request")?;
        send(&mut self.socket, &record).await?;
        let Record::Control(reply) = self.read().await? else {
            return Err("missing fixture result start".into());
        };
        let mut result = match reply {
            Reply::Error { code, .. } => return Ok(Err(code)),
            Reply::ResultStart { size } => {
                ResultReader::new(size).map_err(|_| "fixture result size")?
            }
            _ => return Err("invalid fixture result start".into()),
        };
        loop {
            match self.read().await? {
                Record::Chunk { sequence, data } => result
                    .chunk(sequence, &data)
                    .map_err(|_| "invalid fixture result chunk")?,
                Record::Control(Reply::ResultComplete) => {
                    return Ok(Ok(result.finish().map_err(|_| "invalid fixture result")?));
                }
                _ => return Err("unexpected fixture result reply".into()),
            }
        }
    }

    async fn read(&mut self) -> TestResult<Record<Reply>> {
        self.verified
            .response(&receive(&mut self.socket).await?)
            .map_err(|_| "fixture result authentication failed".into())
    }

    async fn call(&mut self, request: Request) -> TestResult<Outcome> {
        self.exchange(request)
            .await?
            .map_err(|code| format!("unexpected Noise error code: {code:?}").into())
    }

    async fn reject(&mut self, request: Request, expected: ErrorCode) -> TestResult {
        let Err(code) = self.exchange(request).await? else {
            return Err("Noise operation should not succeed".into());
        };
        assert_eq!(code, expected);
        Ok(())
    }
}

async fn send(socket: &mut TcpStream, record: &[u8]) -> TestResult {
    socket.write_u16(u16::try_from(record.len())?).await?;
    socket.write_all(record).await?;
    Ok(())
}

async fn receive(socket: &mut TcpStream) -> TestResult<Vec<u8>> {
    let size = socket.read_u16().await?;
    let mut value = vec![0; usize::from(size)];
    socket.read_exact(&mut value).await?;
    Ok(value)
}

async fn listen(
    state: HostedState,
    identity: noise::identity::Identity,
    onboarding: Option<HostedOnboarding>,
) -> TestResult<(SocketAddr, JoinSet<io::Result<()>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let mut task = JoinSet::new();
    task.spawn(Service::new_hosted(state, identity, onboarding).native(listener));
    Ok((address, task))
}

fn signup(pin: Key, email: &str, username: &str) -> Request {
    Request::SignupBegin {
        pin,
        email: email.into(),
        username: username.into(),
        password: PasswordChangeSecret::new(PASSWORD.into()),
        invite: None,
    }
}

fn password_login(pin: Key) -> Request {
    Request::LoginNativePassword {
        pin,
        username: NAME.into(),
        password: PASSWORD.into(),
        name: "fixture native password device".into(),
    }
}

fn enroll(pin: Key, proof: &str, username: Option<&str>) -> Request {
    Request::GithubEnroll {
        pin,
        client_nonce: NONCE,
        proof: proof.into(),
        username: username.map(str::to_owned),
        invite: None,
        device: OnboardingDevice::Native {
            name: "fixture native github device".into(),
        },
    }
}

async fn receive_code(
    mail: &mut mpsc::Receiver<(String, String)>,
    expected: &str,
) -> TestResult<String> {
    let (recipient, code) = tokio::time::timeout(Duration::from_secs(2), mail.recv())
        .await?
        .ok_or("fixture mailbox closed")?;
    assert_eq!(recipient, expected);
    Ok(code)
}

async fn authorization(
    client: &mut Client,
    pin: Key,
    provider_id: u32,
) -> TestResult<(String, String)> {
    let Outcome::GithubAuthorize { url, .. } = client
        .call(Request::GithubBegin {
            pin,
            client_nonce: NONCE,
        })
        .await?
    else {
        return Err("missing GitHub authorization".into());
    };
    let url = Url::parse(&url)?;
    let parts: BTreeMap<_, _> = url.query_pairs().collect();
    let challenge = parts
        .get("code_challenge")
        .ok_or("missing S256 challenge")?;
    let state = parts
        .get("state")
        .ok_or("missing authorization state")?
        .to_string();
    Ok((state, format!("fixture-{provider_id}-{challenge}")))
}

fn exchange(pin: Key, nonce: Key, state: &str, code: &str) -> Request {
    Request::GithubExchange {
        pin,
        client_nonce: nonce,
        state: state.into(),
        code: code.into(),
    }
}

async fn sql(cfg: &PgConfig, sql: &'static str) -> TestResult {
    let cfg = cfg.clone();
    tokio::task::spawn_blocking(move || -> TestResult {
        cfg.connect(NoTls)?.batch_execute(sql)?;
        Ok(())
    })
    .await?
}

async fn disposable_database() -> TestResult<(String, PgConfig)> {
    let outer = env::var("ROTHCOLD_HOST_RUNTIME_TEST_NETNS")?;
    assert_ne!(
        fs::read_link("/proc/self/ns/net")?.to_str(),
        Some(outer.as_str())
    );
    let socket = PathBuf::from(env::var("ROTHCOLD_HOST_RUNTIME_TEST_PG_SOCKET")?).canonicalize()?;
    assert!(socket.to_str().is_some_and(
        |path| path.starts_with("/tmp/rothcold-runtime.") && path.ends_with("/socket")
    ));
    let dsn = format!(
        "host={} user=postgres dbname=postgres sslmode=disable",
        socket.display()
    );
    let mut cfg = local_dsn(&dsn, &socket)?;
    let database = format!("onboarding_{}", uuid::Uuid::new_v4().simple());
    let create = format!("CREATE DATABASE {database}");
    let admin = cfg.clone();
    tokio::task::spawn_blocking(move || -> TestResult {
        admin.connect(NoTls)?.batch_execute(&create)?;
        Ok(())
    })
    .await??;
    cfg.dbname(&database);
    Ok((
        format!(
            "host={} user=postgres dbname={database} sslmode=disable",
            socket.display()
        ),
        cfg,
    ))
}

async fn email_signup(
    client: &mut Client,
    mail: &mut mpsc::Receiver<(String, String)>,
    cfg: &PgConfig,
    pin: Key,
) -> TestResult<Key> {
    let Outcome::SignupChallenge {
        challenge,
        delivery_accepted: false,
        ..
    } = client
        .call(signup(pin, "bounce@example.test", "bounced-fixture"))
        .await?
    else {
        return Err("rejected SMTP delivery must return a truthful challenge".into());
    };
    client
        .reject(
            Request::SignupResend { pin, challenge },
            ErrorCode::RateLimited,
        )
        .await?;
    let Outcome::SignupChallenge {
        challenge,
        expires_at,
        delivery_accepted: true,
        ..
    } = client.call(signup(pin, EMAIL, NAME)).await?
    else {
        return Err("missing accepted signup delivery".into());
    };
    let original_code = receive_code(mail, EMAIL).await?;
    client
        .reject(password_login(pin), ErrorCode::Unauthorized)
        .await?;
    client
        .reject(
            Request::SignupResend {
                pin,
                challenge: challenge.clone(),
            },
            ErrorCode::RateLimited,
        )
        .await?;
    sql(cfg, "UPDATE rothcold_onboarding.email_challenges SET resend_at=0 WHERE email='created@example.test'; DELETE FROM rothcold_onboarding.rate_limits").await?;
    assert!(
        matches!(client.call(Request::SignupResend { pin, challenge: challenge.clone() }).await?, Outcome::SignupChallenge { expires_at: deadline, delivery_accepted: true, .. } if deadline == expires_at)
    );
    let code = receive_code(mail, EMAIL).await?;
    let verify = |code: &str| Request::SignupVerify {
        pin,
        challenge: challenge.clone(),
        code: code.into(),
    };
    client
        .reject(verify(&original_code), ErrorCode::Invalid)
        .await?;
    assert!(matches!(
        client.call(verify(&code)).await?,
        Outcome::SignupVerified
    ));
    client.reject(verify(&code), ErrorCode::Invalid).await?;
    let Outcome::NativeLogin { credential, .. } = client.call(password_login(pin)).await? else {
        return Err("missing device after verified signup".into());
    };
    assert!(
        matches!(client.call(Request::AccountEmail).await?, Outcome::AccountEmail { email: Some(value), has_password: true } if value == EMAIL)
    );
    Ok(credential)
}

/// Invite mode on the real handlers: an existing account invites, a new email account redeems.
async fn invites(
    state: &HostedState,
    workspace: &Path,
    cfg: &PgConfig,
    pin: Key,
    inviter: Key,
) -> TestResult {
    let ProvidersFixture {
        mut onboarding,
        mut mail,
        _tasks,
    } = providers_fixture("https://official.example.test").await?;
    onboarding.invites = true;
    let (addr, _listener) = listen(
        state.clone(),
        noise::identity::load_required(workspace)?,
        Some(onboarding),
    )
    .await?;
    sql(cfg, "DELETE FROM rothcold_onboarding.rate_limits").await?;
    let mut guest = Client::connect(addr, pin).await?;
    assert!(
        matches!(guest.call(Request::Status).await?, Outcome::Status { capabilities, .. } if capabilities.contains(&Capability::HostedInvitesV1))
    );
    guest
        .reject(Request::Invites {}, ErrorCode::Unauthorized)
        .await?;
    guest
        .reject(
            signup(pin, "invitee@example.test", "invitee-fixture"),
            ErrorCode::Invalid,
        )
        .await?;
    let mut owner = Client::connect(addr, pin).await?;
    owner
        .call(Request::ResumeNative {
            pin,
            credential: inviter,
        })
        .await?;
    let Outcome::InviteCreated { code, invite } = owner.call(Request::InviteCreate {}).await?
    else {
        return Err("missing created invite".into());
    };
    assert!(code.ends_with(&invite.hint));
    let with_invite = |code: &str| Request::SignupBegin {
        pin,
        email: "invitee@example.test".into(),
        username: "invitee-fixture".into(),
        password: PasswordChangeSecret::new(PASSWORD.into()),
        invite: Some(code.into()),
    };
    let Outcome::SignupChallenge { challenge, .. } = guest.call(with_invite(&code)).await? else {
        return Err("missing invited signup challenge".into());
    };
    let mail_code = receive_code(&mut mail, "invitee@example.test").await?;
    assert!(matches!(
        guest
            .call(Request::SignupVerify {
                pin,
                challenge,
                code: mail_code,
            })
            .await?,
        Outcome::SignupVerified
    ));
    let Outcome::Invites {
        allowance: 3,
        available: 2,
        invites,
    } = owner.call(Request::Invites {}).await?
    else {
        return Err("unexpected invite list".into());
    };
    assert!(
        matches!(invites.as_slice(), [listed] if listed.id == invite.id && listed.redeemed_at.is_some())
    );
    owner
        .reject(Request::InviteRevoke { id: invite.id }, ErrorCode::Missing)
        .await?;
    Ok(())
}

async fn github_signup(client: &mut Client, cfg: &PgConfig, pin: Key) -> TestResult<Key> {
    let (state, code) = authorization(client, pin, 9137).await?;
    sql(cfg, "UPDATE rothcold_onboarding.oauth_intents SET expires_at=0; DELETE FROM rothcold_onboarding.rate_limits").await?;
    client
        .reject(exchange(pin, NONCE, &state, &code), ErrorCode::Unauthorized)
        .await?;
    let (state, code) = authorization(client, pin, 9137).await?;
    client
        .reject(
            exchange(pin, [38; 32], &state, &code),
            ErrorCode::Unauthorized,
        )
        .await?;
    let Outcome::GithubVerified {
        proof,
        needs_username: true,
        ..
    } = client.call(exchange(pin, NONCE, &state, &code)).await?
    else {
        return Err("first GitHub login requires username".into());
    };
    client
        .reject(exchange(pin, NONCE, &state, &code), ErrorCode::Unauthorized)
        .await?;
    client
        .reject(enroll(pin, &proof, None), ErrorCode::Invalid)
        .await?;
    client
        .reject(enroll(pin, &proof, Some(NAME)), ErrorCode::Conflict)
        .await?;
    let Outcome::NativeLogin { .. } = client.call(enroll(pin, &proof, Some(GITHUB_NAME))).await?
    else {
        return Err("missing GitHub device".into());
    };
    assert!(matches!(
        client.call(Request::AccountEmail).await?,
        Outcome::AccountEmail {
            email: None,
            has_password: false
        }
    ));
    client.call(Request::Logout).await?;
    client
        .reject(enroll(pin, &proof, None), ErrorCode::Unauthorized)
        .await?;
    let (state, code) = authorization(client, pin, 9137).await?;
    let Outcome::GithubVerified {
        proof,
        needs_username: false,
        ..
    } = client.call(exchange(pin, NONCE, &state, &code)).await?
    else {
        return Err("returning GitHub login must not ask for a username".into());
    };
    sql(
        cfg,
        "UPDATE rothcold_onboarding.github_proofs SET expires_at=0",
    )
    .await?;
    client
        .reject(enroll(pin, &proof, None), ErrorCode::Unauthorized)
        .await?;
    let (state, code) = authorization(client, pin, 9137).await?;
    let Outcome::GithubVerified {
        proof,
        needs_username: false,
        ..
    } = client.call(exchange(pin, NONCE, &state, &code)).await?
    else {
        return Err("missing returning GitHub proof".into());
    };
    let Outcome::NativeLogin { credential, .. } = client.call(enroll(pin, &proof, None)).await?
    else {
        return Err("missing returning GitHub device".into());
    };
    Ok(credential)
}

async fn bind_email(
    client: &mut Client,
    mail: &mut mpsc::Receiver<(String, String)>,
    cfg: &PgConfig,
) -> TestResult {
    const REPLACEMENT: &str = "replacement@example.test";
    const LOCKED_EMAIL: &str = "otp-locked@example.test";
    let Outcome::EmailBindChallenge { challenge, .. } = client
        .call(Request::EmailBindBegin {
            email: LOCKED_EMAIL.into(),
        })
        .await?
    else {
        return Err("missing challenge to exercise guess limit".into());
    };
    let valid = receive_code(mail, LOCKED_EMAIL).await?;
    let invalid = if valid == "00000000" {
        "11111111"
    } else {
        "00000000"
    };
    for _ in 0..5 {
        client
            .reject(
                Request::EmailBindVerify {
                    challenge: challenge.clone(),
                    code: invalid.into(),
                },
                ErrorCode::Invalid,
            )
            .await?;
    }
    client
        .reject(
            Request::EmailBindVerify {
                challenge,
                code: valid,
            },
            ErrorCode::RateLimited,
        )
        .await?;
    let Outcome::EmailBindChallenge {
        challenge,
        delivery_accepted: true,
        ..
    } = client
        .call(Request::EmailBindBegin {
            email: REPLACEMENT.into(),
        })
        .await?
    else {
        return Err("missing bind challenge".into());
    };
    let code = receive_code(mail, REPLACEMENT).await?;
    let verify = || Request::EmailBindVerify {
        challenge: challenge.clone(),
        code: code.clone(),
    };
    assert!(
        matches!(client.call(verify()).await?, Outcome::AccountEmail { email: Some(email), has_password: false } if email == REPLACEMENT)
    );
    client.reject(verify(), ErrorCode::Invalid).await?;
    sql(cfg, "DELETE FROM rothcold_onboarding.rate_limits").await?;
    let Outcome::EmailBindChallenge {
        challenge,
        delivery_accepted: true,
        ..
    } = client
        .call(Request::EmailBindBegin {
            email: "CREATED@EXAMPLE.TEST".into(),
        })
        .await?
    else {
        return Err("missing second bind challenge".into());
    };
    let code = receive_code(mail, "CREATED@EXAMPLE.TEST").await?;
    client
        .reject(
            Request::EmailBindVerify { challenge, code },
            ErrorCode::Conflict,
        )
        .await?;
    assert!(
        matches!(client.call(Request::AccountEmail).await?, Outcome::AccountEmail { email: Some(email), has_password: false } if email == REPLACEMENT)
    );
    let Outcome::EmailBindChallenge { challenge, .. } = client
        .call(Request::EmailBindBegin {
            email: "expired@example.test".into(),
        })
        .await?
    else {
        return Err("missing expiring bind challenge".into());
    };
    let code = receive_code(mail, "expired@example.test").await?;
    sql(cfg, "UPDATE rothcold_onboarding.email_challenges SET expires_at=0 WHERE email='expired@example.test'").await?;
    client
        .reject(
            Request::EmailBindVerify { challenge, code },
            ErrorCode::Invalid,
        )
        .await?;
    assert!(
        matches!(client.call(Request::AccountEmail).await?, Outcome::AccountEmail { email: Some(email), has_password: false } if email == REPLACEMENT)
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires script/test-host-runtime disposable PostgreSQL and network namespace"]
async fn host_onboarding_noise_email_github_and_disabled_metadata() -> TestResult {
    tokio::time::timeout(Duration::from_secs(60), run()).await?
}

async fn run() -> TestResult {
    let (dsn, cfg) = disposable_database().await?;
    let scratch = tempfile::tempdir()?;
    let workspace = scratch.path().join("data");
    let state = HostedState::open(dsn, workspace.clone()).await?;
    let identity = noise::identity::load_or_create(&workspace)?;
    let pin = identity.pin;
    let ProvidersFixture {
        onboarding,
        mut mail,
        _tasks,
    } = providers_fixture("https://official.example.test").await?;
    let key = onboarding.key.clone();
    let (addr, _enabled) = listen(state.clone(), identity, Some(onboarding)).await?;
    let mut full = Client::connect(addr, pin).await?;
    assert!(
        matches!(full.call(Request::Status).await?, Outcome::Status { capabilities, .. } if capabilities.contains(&Capability::HostedRegistrationV1) && capabilities.contains(&Capability::PasswordRecoveryV1) && !capabilities.contains(&Capability::HostedEmailOnlyV1) && capabilities.contains(&Capability::HostedAccountMetadataV1))
    );
    let (verified_state, verified_code) = authorization(&mut full, pin, 9181).await?;
    let Outcome::GithubVerified {
        proof,
        needs_username: true,
        ..
    } = full
        .call(exchange(pin, NONCE, &verified_state, &verified_code))
        .await?
    else {
        return Err("missing live proof before switching modes".into());
    };
    let (pending_state, pending_code) = authorization(&mut full, pin, 9182).await?;

    let ProvidersFixture {
        onboarding: mut email_only,
        mail: mut email_only_mail,
        _tasks: _email_only_tasks,
    } = providers_fixture("https://official.example.test").await?;
    email_only.key = key;
    email_only.providers.github = None;
    let (email_addr, _email_only) = listen(
        state.clone(),
        noise::identity::load_required(&workspace)?,
        Some(email_only),
    )
    .await?;
    let mut email = Client::connect(email_addr, pin).await?;
    assert!(
        matches!(email.call(Request::Status).await?, Outcome::Status { capabilities, .. } if capabilities.contains(&Capability::HostedRegistrationV1) && capabilities.contains(&Capability::PasswordRecoveryV1) && capabilities.contains(&Capability::HostedEmailOnlyV1) && capabilities.contains(&Capability::HostedAccountMetadataV1))
    );
    for request in [
        Request::GithubBegin {
            pin,
            client_nonce: NONCE,
        },
        exchange(pin, NONCE, &pending_state, &pending_code),
        enroll(pin, &proof, Some("previously-verified")),
    ] {
        email.reject(request, ErrorCode::Unauthorized).await?;
    }
    sql(&cfg, "DO $$ BEGIN IF (SELECT count(*) FROM rothcold_onboarding.oauth_intents) <> 1 OR (SELECT count(*) FROM rothcold_onboarding.github_proofs) <> 1 OR EXISTS (SELECT FROM rothcold_host.accounts) THEN RAISE EXCEPTION 'email-only GitHub requests changed the database'; END IF; END $$;").await?;
    assert!(matches!(
        full.call(exchange(pin, NONCE, &pending_state, &pending_code))
            .await?,
        Outcome::GithubVerified { .. }
    ));
    assert!(matches!(
        full.call(enroll(pin, &proof, Some("previously-verified")))
            .await?,
        Outcome::NativeLogin { .. }
    ));
    let email_credential = email_signup(&mut email, &mut email_only_mail, &cfg, pin).await?;
    let recovery = || Request::RecoveryBegin {
        pin,
        email: "unknown@example.test".into(),
    };
    email.reject(recovery(), ErrorCode::Unauthorized).await?;
    drop(_email_only);
    drop(_email_only_tasks);
    let mut github = Client::connect(addr, pin).await?;
    let github_credential = github_signup(&mut github, &cfg, pin).await?;
    bind_email(&mut github, &mut mail, &cfg).await?;
    github
        .reject(Request::Invites {}, ErrorCode::Unauthorized)
        .await?;
    invites(&state, &workspace, &cfg, pin, email_credential).await?;
    drop(_enabled);
    drop(_tasks);
    let (disabled_addr, _disabled) =
        listen(state, noise::identity::load_required(&workspace)?, None).await?;
    let mut guest = Client::connect(disabled_addr, pin).await?;
    assert!(
        matches!(guest.call(Request::Status).await?, Outcome::Status { capabilities, .. } if !capabilities.contains(&Capability::HostedRegistrationV1) && !capabilities.contains(&Capability::PasswordRecoveryV1) && !capabilities.contains(&Capability::HostedEmailOnlyV1) && capabilities.contains(&Capability::HostedAccountMetadataV1))
    );
    guest
        .reject(Request::AccountEmail, ErrorCode::Unauthorized)
        .await?;
    guest.reject(recovery(), ErrorCode::Unauthorized).await?;
    guest
        .reject(
            Request::GithubBegin {
                pin,
                client_nonce: NONCE,
            },
            ErrorCode::Unauthorized,
        )
        .await?;
    guest
        .call(Request::ResumeNative {
            pin,
            credential: email_credential,
        })
        .await?;
    assert!(
        matches!(guest.call(Request::AccountEmail).await?, Outcome::AccountEmail { email: Some(value), has_password: true } if value == EMAIL)
    );
    guest.call(Request::Logout).await?;
    guest
        .reject(Request::AccountEmail, ErrorCode::Unauthorized)
        .await?;
    let mut restored = Client::connect(disabled_addr, pin).await?;
    restored
        .call(Request::ResumeNative {
            pin,
            credential: github_credential,
        })
        .await?;
    assert!(
        matches!(restored.call(Request::AccountEmail).await?, Outcome::AccountEmail { email: Some(email), has_password: false } if email == "replacement@example.test")
    );
    restored
        .reject(
            Request::EmailBindBegin {
                email: "disabled@example.test".into(),
            },
            ErrorCode::Unauthorized,
        )
        .await?;
    sql(&cfg, "DO $$ DECLARE ws uuid; BEGIN SELECT id INTO STRICT ws FROM rothcold_host.accounts WHERE username='github-fixture'; EXECUTE format('UPDATE %I.host_devices SET expires_at=2,created_at=1', 'rothcold_ws_' || replace(ws::text,'-','')); END $$;").await?;
    restored
        .reject(Request::AccountEmail, ErrorCode::Unauthorized)
        .await?;
    Ok(())
}
