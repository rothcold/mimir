//! Black-box verification of the hosted executable, not a store-only test.
use super::{
    BINARY, BrowserSocket, Client, HOST, ORIGIN, Server, parse_pin, web, web_request, web_verify,
};
use ring::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair},
};
use rothcold_noise_protocol::{
    Key,
    v1::{self, Capability, ErrorCode, Outcome, PasswordChangeSecret, Record, Reply, Request},
};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use uuid::Uuid;

#[path = "host_runtime_knowledge.rs"]
mod knowledge;
#[path = "host_runtime_release.rs"]
mod release;

fn check_diagnostics(data: &[u8], markers: &[&str]) {
    for marker in [PASSWORD, "PRIVATE KEY-----", "openssh-key-v1"]
        .iter()
        .chain(markers)
    {
        assert!(
            !data
                .windows(marker.len())
                .any(|part| part == marker.as_bytes()),
            "sensitive marker in Hosted fixture diagnostics"
        );
    }
}

fn check_host_log(mut file: fs::File, markers: &[&str]) -> io::Result<()> {
    use std::io::Seek;
    file.rewind()?;
    let mut data = Vec::new();
    file.read_to_end(&mut data)?;
    check_diagnostics(&data, markers);
    Ok(())
}

const USERNAME: &str = "fixture-owner";
const PASSWORD: &str = "a synthetic fixture password (before reset)";
const REPLACEMENT: &str = "a synthetic fixture password (after reset)";
const CHANGED: &str = "a synthetic fixture password (after self-service)";
const INTEGRATION_HOST: &str = "hermes.fixture.example:8443";

struct Workspace {
    dir: PathBuf,
    dsn: String,
    binary: PathBuf,
}

impl Workspace {
    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.binary);
        cmd.env_clear()
            .env("ROTHCOLD_AGENT_MODE", "hosted")
            .env("ROTHCOLD_HOST_DATA_DIR", &self.dir)
            .env("ROTHCOLD_HOST_DATABASE_URL", &self.dsn)
            .env("ROTHCOLD_NOISE_NATIVE_BIND", "127.0.0.1:0")
            .env("ROTHCOLD_NOISE_WS_BIND", "127.0.0.1:0")
            .env("ROTHCOLD_NOISE_WS_HOST", HOST)
            .env("ROTHCOLD_NOISE_WS_ORIGIN", ORIGIN)
            .env("ROTHCOLD_HOST_INTEGRATION_BIND", "127.0.0.1:0")
            .env("ROTHCOLD_HOST_INTEGRATION_HOST", INTEGRATION_HOST);
        cmd
    }
    fn attachments(&self) -> io::Result<PathBuf> {
        let mut namespaces = fs::read_dir(self.dir.join("workspaces"))?;
        let account = namespaces
            .next()
            .ok_or_else(|| io::Error::other("no fixture workspace"))??;
        assert!(namespaces.next().is_none(), "one fixture workspace");
        Ok(account.path().join("attachments"))
    }
    fn pin(&self) -> io::Result<Key> {
        let output = self.command().arg("noise-pin").output()?;
        assert!(output.status.success(), "hosted noise-pin failed");
        parse_pin(std::str::from_utf8(&output.stdout).map_err(io::Error::other)?)
    }
    fn administer(&self, args: &[&str], password: &str) -> io::Result<()> {
        let mut child = Server(self.command().args(args).stdin(Stdio::piped()).spawn()?);
        let mut stdin = child.0.stdin.take().expect("piped stdin");
        writeln!(stdin, "{password}")?;
        drop(stdin);
        assert!(
            child.0.wait()?.success(),
            "hosted account administration failed"
        );
        Ok(())
    }
    fn serve(&self) -> io::Result<(Server, SocketAddr, SocketAddr, SocketAddr)> {
        self.serve_with(self.command())
    }
    fn serve_with(
        &self,
        mut command: Command,
    ) -> io::Result<(Server, SocketAddr, SocketAddr, SocketAddr)> {
        let mut child = Server(command.stdout(Stdio::piped()).spawn()?);
        let mut stdout = BufReader::new(child.0.stdout.take().expect("piped stdout"));
        // The v6 fixture binary predates the Mimir name.
        let name = if self.binary == Path::new(BINARY) {
            "Mimir"
        } else {
            "Rothcold Agent"
        };
        let mut native = String::new();
        let mut integration = String::new();
        stdout.read_line(&mut native)?;
        stdout.read_line(&mut integration)?;
        let integration = integration
            .trim_end()
            .strip_prefix(format!("{name} hosted integration listening on ").as_str())
            .expect("hosted integration ready")
            .parse::<SocketAddr>()
            .map_err(io::Error::other)?;
        assert!(integration.ip().is_loopback());
        let addr = native
            .trim_end()
            .strip_prefix(format!("{name} hosted native Noise listening on ").as_str())
            .expect("normal hosted runtime ready")
            .parse()
            .map_err(io::Error::other)?;
        let mut browser = String::new();
        stdout.read_line(&mut browser)?;
        let browser = browser
            .trim_end()
            .strip_prefix(format!("{name} hosted browser Noise listening on ").as_str())
            .expect("hosted browser ready")
            .parse::<SocketAddr>()
            .map_err(io::Error::other)?;
        assert!(browser.ip().is_loopback());
        // The knowledge listener announces readiness last. Closing the pipe after the
        // browser line can otherwise terminate the Host with a broken pipe.
        if command.get_envs().any(|(name, value)| {
            name == "ROTHCOLD_HOST_KNOWLEDGE" && value.is_some_and(|v| v == "1")
        }) {
            let mut git = String::new();
            stdout.read_line(&mut git)?;
            assert!(git.starts_with("Mimir hosted Git entry listening on "));
        }
        Ok((child, addr, integration, browser))
    }
}

fn request(client: &mut Client, request: Request) -> io::Result<Outcome> {
    client.exchange(&request)?.map_err(|reply| match reply {
        Reply::Error { code, message } => {
            io::Error::other(format!("unexpected Noise error {code:?}: {message}"))
        }
        _ => io::Error::other("unexpected Noise record"),
    })
}

fn denied(client: &mut Client, req: Request, code: ErrorCode) -> io::Result<()> {
    assert!(
        matches!(client.exchange(&req)?, Err(Reply::Error { code: received, .. }) if received == code),
        "expected {code:?}"
    );
    Ok(())
}

fn change_password(current: &str, next: &str) -> Request {
    Request::ChangePassword {
        current_password: PasswordChangeSecret::new(current.into()),
        new_password: PasswordChangeSecret::new(next.into()),
    }
}

#[test]
fn change_password_wire_has_no_target_or_mixed_credential_scope() -> io::Result<()> {
    let mut wire = serde_json::to_value(change_password(PASSWORD, CHANGED))?;
    assert_eq!(
        wire.get("type").and_then(Value::as_str),
        Some("change_password")
    );
    assert!(matches!(
        serde_json::from_value::<Request>(wire.clone())?,
        Request::ChangePassword { .. }
    ));
    for key in [
        "owner_token",
        "token",
        "credential",
        "username",
        "pin",
        "id",
        "confirm_password",
    ] {
        wire[key] = json!("synthetic extra credential field");
        assert!(
            serde_json::from_value::<Request>(wire.clone()).is_err(),
            "unexpected accepted field: {key}"
        );
        wire.as_object_mut()
            .ok_or_else(|| io::Error::other("expected request object"))?
            .remove(key);
    }
    let receipt = serde_json::to_value(Outcome::PasswordChanged)?;
    assert_eq!(receipt, json!({"type": "password_changed"}));
    Ok(())
}

fn password_login(pin: Key, password: &str) -> Request {
    Request::LoginNativePassword {
        pin,
        username: USERNAME.into(),
        password: password.into(),
        name: "Fixture Native".into(),
    }
}

fn login(addr: SocketAddr, pin: Key, password: &str) -> io::Result<(Client, Key, String)> {
    let mut client = Client::connect(addr, pin)?;
    let Outcome::NativeLogin {
        pin: received,
        credential,
        device,
    } = request(&mut client, password_login(pin, password))?
    else {
        panic!("expected native login result")
    };
    assert_eq!(pin, received);
    Ok((client, credential, device.id))
}

struct Browser {
    id: String,
    key: EcdsaKeyPair,
    ws: BrowserSocket,
    channel: v1::VerifiedClient,
}

fn sign(key: &EcdsaKeyPair, channel: &v1::VerifiedClient, registering: bool, id: &str) -> Vec<u8> {
    key.sign(
        &SystemRandom::new(),
        &channel.browser_proof(registering, id, key.public_key().as_ref()),
    )
    .expect("sign verified browser proof")
    .as_ref()
    .to_vec()
}

async fn browser_login(addr: SocketAddr, pin: Key, native: Key) -> Browser {
    assert!(
        matches!(web(addr, Some("https://not-the-workspace.invalid"), HOST).await, Err(tokio_tungstenite::tungstenite::Error::Http(response)) if response.status() == 403)
    );
    let mut ws = web(addr, Some(ORIGIN), HOST)
        .await
        .expect("exact origin and host");
    let mut channel = web_verify(&mut ws, pin).await;
    assert!(matches!(
        web_request(
            &mut ws,
            &mut channel,
            &Request::ResumeNative {
                pin,
                credential: native
            }
        )
        .await,
        Err(ErrorCode::Unauthorized)
    ));
    assert!(matches!(
        web_request(&mut ws, &mut channel, &password_login(pin, PASSWORD)).await,
        Err(ErrorCode::Unauthorized)
    ));
    let rand = SystemRandom::new();
    let pkcs8 =
        EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rand).expect("fixture key");
    let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rand)
        .expect("fixture key pair");
    let register = Request::RegisterBrowserPassword {
        pin,
        username: USERNAME.into(),
        password: PASSWORD.into(),
        name: "Fixture Browser".into(),
        public_key: key.public_key().as_ref().to_vec(),
        signature: sign(&key, &channel, true, ""),
    };
    let Outcome::Device { device } = web_request(&mut ws, &mut channel, &register)
        .await
        .expect("browser password + proof")
    else {
        panic!("browser enrollment must not return a native credential")
    };
    let stale = sign(&key, &channel, false, &device.id);
    drop(ws);
    let mut ws = web(addr, Some(ORIGIN), HOST)
        .await
        .expect("browser reconnect");
    let mut channel = web_verify(&mut ws, pin).await;
    let resume = |signature| Request::ResumeBrowser {
        pin,
        id: device.id.clone(),
        public_key: key.public_key().as_ref().to_vec(),
        signature,
    };
    assert!(matches!(
        web_request(&mut ws, &mut channel, &resume(stale)).await,
        Err(ErrorCode::Unauthorized)
    ));
    let fresh = sign(&key, &channel, false, &device.id);
    assert!(matches!(
        web_request(&mut ws, &mut channel, &resume(fresh)).await,
        Ok(Outcome::Device { .. })
    ));
    Browser {
        id: device.id,
        key,
        ws,
        channel,
    }
}

async fn browser_reset(mut browser: Browser, addr: SocketAddr, pin: Key) {
    assert!(matches!(
        web_request(&mut browser.ws, &mut browser.channel, &Request::Me).await,
        Err(ErrorCode::Unauthorized)
    ));
    let mut ws = web(addr, Some(ORIGIN), HOST)
        .await
        .expect("browser reconnect after reset");
    let mut channel = web_verify(&mut ws, pin).await;
    let resume = Request::ResumeBrowser {
        pin,
        id: browser.id.clone(),
        public_key: browser.key.public_key().as_ref().to_vec(),
        signature: sign(&browser.key, &channel, false, &browser.id),
    };
    assert!(matches!(
        web_request(&mut ws, &mut channel, &resume).await,
        Err(ErrorCode::Unauthorized)
    ));
}

fn message(text: String, attachments: Vec<String>) -> v1::Message {
    v1::Message {
        id: Uuid::new_v4().to_string(),
        text,
        attachments,
    }
}

fn persistent_history(client: &mut Client, attachment: &str) -> io::Result<(String, String)> {
    let start = message("opening with private file".into(), vec![attachment.into()]);
    let opening_id = start.id.clone();
    let Outcome::ThreadStarted {
        id: chat,
        title,
        channel,
        fresh: true,
        sent_at: Some(opening_sent_at),
    } = request(
        client,
        Request::StartThread {
            channel: "general".into(),
            message: start,
        },
    )?
    else {
        return Err(io::Error::other("expected timestamped thread receipt"));
    };
    assert!(!title.is_empty());
    assert_eq!(channel, "general");
    let latest = |chat: &str| Request::LatestHistory {
        chat: chat.into(),
        older: None,
    };
    let Outcome::LatestHistory { page } = request(client, latest(&chat))? else {
        panic!("opening page")
    };
    assert_eq!(page.items.len(), 1);
    assert!(page.older.is_none());
    assert_eq!(page.items[0].turn.id, opening_id);
    assert_eq!(page.items[0].turn.sent_at, Some(opening_sent_at));
    assert_eq!(page.items[0].turn.answered_at, None);
    let Outcome::History { page: full } = request(
        client,
        Request::History {
            chat: chat.clone(),
            after: None,
        },
    )?
    else {
        return Err(io::Error::other("expected full history"));
    };
    assert_eq!(full.items[0].sent_at, Some(opening_sent_at));
    assert_eq!(full.items[0].answered_at, None);
    assert_eq!(page.items[0].turn.attachments[0].id, attachment);
    assert!(!page.items[0].has_updates);
    assert!(matches!(page.items[0].turn.state, v1::TurnState::Queued));
    let since = page.since;
    for index in 1..128 {
        let message = message(format!("synthetic turn {index}"), vec![]);
        let expected_id = message.id.clone();
        let Outcome::TurnSent {
            id,
            fresh: true,
            sent_at: Some(sent_at),
        } = request(
            client,
            Request::SendTurn {
                chat: chat.clone(),
                message,
            },
        )?
        else {
            return Err(io::Error::other("expected timestamped enqueue receipt"));
        };
        assert_eq!(id, expected_id);
        assert!(sent_at >= opening_sent_at);
        if index == 47 || index == 127 {
            let Outcome::LatestHistory { page } = request(client, latest(&chat))? else {
                panic!("latest page")
            };
            assert_eq!(page.items.len(), 20);
            assert!(page.older.is_some());
            assert_eq!(
                page.items.last().expect("nonempty page").turn.text,
                format!("synthetic turn {index}")
            );
        }
    }
    let Outcome::HistoryChanges {
        items, more: true, ..
    } = request(
        client,
        Request::HistoryChanges {
            chat: chat.clone(),
            since,
        },
    )?
    else {
        panic!("bounded history delta")
    };
    assert_eq!(items.len(), 20);
    assert_eq!(items[0].turn.text, "synthetic turn 1");
    assert!(
        items
            .iter()
            .all(|item| item.turn.sent_at.is_some() && item.turn.answered_at.is_none())
    );
    let Outcome::HistoryReset = request(
        client,
        Request::HistoryChanges {
            chat: chat.clone(),
            since: "untrusted-watermark".to_owned().into(),
        },
    )?
    else {
        panic!("invalid continuation must reset")
    };
    let mut older = None;
    let mut seen = 128;
    loop {
        let Outcome::LatestHistory { page } = request(
            client,
            Request::LatestHistory {
                chat: chat.clone(),
                older,
            },
        )?
        else {
            panic!("older history page")
        };
        for turn in page.items.into_iter().rev() {
            seen -= 1;
            assert!(!turn.has_updates);
            if seen == 0 {
                assert_eq!(turn.turn.id, opening_id);
            } else {
                assert_eq!(turn.turn.text, format!("synthetic turn {seen}"));
            }
        }
        if page.older.is_none() {
            break;
        }
        older = page.older;
    }
    assert_eq!(seen, 0);
    Ok((chat, opening_id))
}

fn integration(
    addr: SocketAddr,
    path: &str,
    token: &str,
    connection: Option<&str>,
    body: Value,
) -> io::Result<(u16, Value)> {
    connector(
        addr,
        &format!("/integration/v1/{path}"),
        Some(token),
        connection,
        body,
    )
}

fn connector(
    addr: SocketAddr,
    path: &str,
    token: Option<&str>,
    connection: Option<&str>,
    body: Value,
) -> io::Result<(u16, Value)> {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let body = body.to_string();
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: {INTEGRATION_HOST}\r\n"
    )?;
    if let Some(token) = token {
        write!(stream, "Authorization: Bearer {token}\r\n")?;
    }
    if let Some(connection) = connection {
        write!(stream, "X-Rothcold-Connection: {connection}\r\n")?;
    }
    write!(
        stream,
        "Connection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    let (head, body) = response
        .split_once("\r\n\r\n")
        .expect("HTTP integration response");
    let code = head
        .split_whitespace()
        .nth(1)
        .expect("HTTP status")
        .parse()
        .map_err(io::Error::other)?;
    Ok((code, serde_json::from_str(body).unwrap_or(Value::Null)))
}

fn delivered_final(
    client: &mut Client,
    ingress: SocketAddr,
    token: &str,
    chat: &str,
    turn: &str,
) -> io::Result<String> {
    let Outcome::LatestHistory { page } = request(
        client,
        Request::LatestHistory {
            chat: chat.into(),
            older: None,
        },
    )?
    else {
        panic!("initial high watermark")
    };
    let (code, reply) = integration(ingress, "connect", token, None, json!({}))?;
    assert_eq!(code, 200);
    let connection = reply["connection"]
        .as_str()
        .expect("integration connection");
    let call = |path, body| integration(ingress, path, token, Some(connection), body);
    let (code, claim) = call("claim", json!({"backend":"hermes"}))?;
    assert_eq!(code, 200);
    assert_eq!(claim["id"], turn);
    assert_eq!(claim["chat"], chat);
    assert_eq!(claim["attachments"][0]["kind"], "file");
    assert_eq!(
        call("admission", json!({"id":turn,"accepted":true}))?.0,
        200
    );
    let update = Uuid::new_v4().to_string();
    assert_eq!(call("update", json!({"chat":chat,"turn":turn,"id":update,"kind":"progress","text":"synthetic approval"}))?.0, 200);
    let poll = json!({"backend":"hermes","approvals":[{"id":update,"chat":chat,"choices":["once","deny"]}]});
    assert_eq!(call("claim", poll.clone())?, (200, Value::Null));
    let updates = || Request::TurnUpdates {
        chat: chat.into(),
        turn: turn.into(),
        after: None,
    };
    let Outcome::TurnUpdates { page: open } = request(client, updates())? else {
        panic!("approval on the current update")
    };
    assert_eq!(open.items[0].id, update);
    let recorded_at = open.items[0]
        .recorded_at
        .ok_or_else(|| io::Error::other("missing persisted activity time"))?;
    assert_eq!(
        serde_json::to_value(&open.items[0].choices)?,
        json!(["once", "deny"])
    );
    let decide = |choice| Request::DecideApproval {
        chat: chat.into(),
        id: update.clone(),
        choice,
    };
    denied(
        client,
        decide(v1::ApprovalChoice::Session),
        ErrorCode::Conflict,
    )?;
    assert!(matches!(
        request(client, decide(v1::ApprovalChoice::Once))?,
        Outcome::Ok
    ));
    assert_eq!(
        call("claim", poll.clone())?,
        (200, json!({"approval":update,"choice":"once","chat":chat}))
    );
    assert_eq!(
        call("claim", poll)?,
        (200, Value::Null),
        "approval must not be replayed"
    );
    assert_eq!(
        call(
            "final",
            json!({"chat":chat,"id":turn,"text":"synthetic final"})
        )?
        .0,
        200
    );
    let Outcome::HistoryChanges {
        items, more: false, ..
    } = request(
        client,
        Request::HistoryChanges {
            chat: chat.into(),
            since: page.since,
        },
    )?
    else {
        panic!("final for an old turn must arrive via delta")
    };
    assert_eq!(items.len(), 1);
    assert!(items[0].has_updates);
    assert_eq!(items[0].turn.id, turn);
    assert!(matches!(items[0].turn.state, v1::TurnState::Answered));
    assert_eq!(items[0].turn.answer.as_deref(), Some("synthetic final"));
    assert!(
        items[0]
            .turn
            .sent_at
            .is_some_and(|sent_at| sent_at <= recorded_at)
    );
    assert!(
        items[0]
            .turn
            .answered_at
            .is_some_and(|answered_at| recorded_at <= answered_at)
    );
    let Outcome::TurnUpdates { page } = request(client, updates())? else {
        panic!("lazy update history")
    };
    assert_eq!(page.items[0].id, update);
    assert_eq!(page.items[0].recorded_at, Some(recorded_at));
    assert!(page.items[0].choices.is_empty());
    denied(
        client,
        decide(v1::ApprovalChoice::Once),
        ErrorCode::Conflict,
    )?;
    let Outcome::Inbox { page } = request(client, Request::Inbox { after: None })? else {
        panic!("final inbox entry")
    };
    assert_eq!(page.items.len(), 1);
    assert!(page.items[0].unread);
    assert_eq!(page.items[0].request, turn);
    assert!(matches!(
        request(
            client,
            Request::ReadReply {
                chat: chat.into(),
                id: turn.into()
            }
        )?,
        Outcome::Ok
    ));
    Ok(connection.into())
}

fn assert_private_tree(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        assert_eq!(meta.permissions().mode() & 0o077, 0);
        assert!(!entry.file_name().to_string_lossy().contains("sqlite"));
        if meta.is_dir() {
            assert_private_tree(&entry.path())?;
        }
    }
    Ok(())
}

fn disposable_pg_socket() -> io::Result<String> {
    let outer = env::var("ROTHCOLD_HOST_RUNTIME_TEST_NETNS").map_err(io::Error::other)?;
    let namespace = fs::read_link("/proc/self/ns/net")?;
    assert_ne!(
        namespace.to_str(),
        Some(outer.as_str()),
        "hosted smoke requires a new network namespace"
    );
    let socket = env::var("ROTHCOLD_HOST_RUNTIME_TEST_PG_SOCKET").map_err(io::Error::other)?;
    assert!(socket.starts_with("/tmp/rothcold-runtime.") && socket.ends_with("/socket"));
    Ok(socket)
}

fn legacy_snapshot(db: &mut rothcold_host_store::postgres::Client) -> io::Result<String> {
    let row = db
        .query_one(
            "SELECT jsonb_build_object(
            'versions', (SELECT jsonb_agg(version ORDER BY version) FROM public.host_schema),
            'account', (SELECT to_jsonb(a) FROM public.host_account a),
            'thread', (SELECT to_jsonb(t) FROM public.host_threads t),
            'turn', (SELECT to_jsonb(t) FROM public.host_turns t),
            'integration', (SELECT to_jsonb(i) FROM public.host_integration i),
            'push', (SELECT to_jsonb(p) FROM public.host_push_handles p)
         )::text",
            &[],
        )
        .map_err(io::Error::other)?;
    row.try_get(0).map_err(io::Error::other)
}

#[test]
#[ignore = "requires script/test-host-runtime disposable PG 17, network namespace and v6 binary"]
fn invalid_onboarding_config_leaves_v6_usable() -> io::Result<()> {
    use rothcold_host_store::postgres::{Client as PgClient, NoTls};
    let socket = disposable_pg_socket()?;
    let database = format!("preflight_{}", Uuid::new_v4().simple());
    PgClient::connect(
        &format!("host={socket} user=postgres dbname=postgres sslmode=disable"),
        NoTls,
    )
    .and_then(|mut admin| admin.batch_execute(&format!("CREATE DATABASE {database}")))
    .map_err(io::Error::other)?;
    let old_binary = env::var_os("ROTHCOLD_HOST_RUNTIME_TEST_M2_BINARY")
        .ok_or_else(|| io::Error::other("missing v6 fixture executable"))?;
    let temp = tempfile::tempdir()?;
    let mut workspace = Workspace {
        binary: old_binary.into(),
        dir: temp.path().join("workspace"),
        dsn: format!("host={socket} user=postgres dbname={database} sslmode=disable"),
    };
    let pin = workspace.pin()?;
    workspace.administer(&["create-account", USERNAME], PASSWORD)?;
    let mut db = PgClient::connect(&workspace.dsn, NoTls).map_err(io::Error::other)?;
    db.batch_execute(
        "INSERT INTO host_threads(id,channel,original_channel,title)
            VALUES ('00000000-0000-4000-8000-000000000001','general','general','fixture thread');
         UPDATE host_integration SET generation=5,epoch=7,connection=decode(repeat('11',32),'hex');
         INSERT INTO host_turns(id,chat,text,state,origin,claim_id,claim_generation,claim_epoch,claim_handle)
            VALUES ('00000000-0000-4000-8000-000000000002','00000000-0000-4000-8000-000000000001',
                'fixture opening','accepted','start','00000000-0000-4000-8000-000000000003',5,7,decode(repeat('11',32),'hex'));
         INSERT INTO host_push_handles(verifier,expires_at) VALUES (decode(repeat('22',32),'hex'), 4102444800)",
    ).map_err(io::Error::other)?;
    let before = legacy_snapshot(&mut db)?;
    assert_eq!(
        serde_json::from_str::<Value>(&before)?["versions"],
        json!([1, 2, 3, 4, 5, 6])
    );
    let workspace_entries = || -> io::Result<Vec<_>> {
        let mut entries: Vec<_> = fs::read_dir(&workspace.dir)?
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<io::Result<_>>()?;
        entries.sort();
        Ok(entries)
    };
    let entries_before = workspace_entries()?;
    let old_binary = std::mem::replace(&mut workspace.binary, BINARY.into());
    let mut invites_only = workspace.command();
    invites_only.env("ROTHCOLD_HOST_INVITES", "1");
    let output = invites_only.output()?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("ROTHCOLD_HOST_INVITES=1 requires"));
    let mut command = workspace.command();
    command
        .env("ROTHCOLD_HOST_REGISTRATION", "1")
        .env(
            "ROTHCOLD_HOST_ONBOARDING_KEY",
            base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, [41; 32]),
        )
        .envs([
            ("ROTHCOLD_HOST_SMTP_HOST", "mail.fixture.invalid"),
            ("ROTHCOLD_HOST_SMTP_PORT", "465"),
            ("ROTHCOLD_HOST_SMTP_TLS", "implicit"),
            ("ROTHCOLD_HOST_SMTP_USERNAME", "fixture-user"),
            ("ROTHCOLD_HOST_SMTP_PASSWORD", "fixture-password"),
            ("ROTHCOLD_HOST_SMTP_FROM", "signup@example.test"),
        ]);
    let reject = |output: std::process::Output, setting: &str| {
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains(setting));
    };
    reject(command.output()?, "ROTHCOLD_HOST_GITHUB_CLIENT_ID");
    command.envs([
        ("ROTHCOLD_HOST_GITHUB_CLIENT_ID", "fixture-client"),
        ("ROTHCOLD_HOST_GITHUB_CLIENT_SECRET", "fixture-secret"),
        (
            "ROTHCOLD_HOST_GITHUB_CALLBACK",
            "https://unmatched.fixture.invalid/",
        ),
    ]);
    reject(command.output()?, "ROTHCOLD_HOST_GITHUB_CALLBACK");
    let row = db.query_one("SELECT to_regnamespace('rothcold_host') IS NULL AND to_regnamespace('rothcold_onboarding') IS NULL", &[]).map_err(io::Error::other)?;
    assert!(
        row.get::<_, bool>(0),
        "invalid settings must not install the isolated or onboarding schema"
    );
    assert!(
        legacy_snapshot(&mut db)? == before,
        "invalid settings must not change v6 records, version or in-flight claim"
    );
    assert_eq!(workspace_entries()?, entries_before);

    workspace.binary = old_binary;
    let (_old, addr, _, _) = workspace.serve()?;
    let (mut owner, _, _) = login(addr, pin, PASSWORD)?;
    assert!(matches!(request(&mut owner, Request::LatestHistory {
        chat: "00000000-0000-4000-8000-000000000001".into(), older: None,
    })?, Outcome::LatestHistory { page } if page.items.len() == 1 && matches!(page.items[0].turn.state, v1::TurnState::Unknown)));
    Ok(())
}

#[test]
#[ignore = "requires script/test-host-runtime disposable PG 17 and network namespace"]
fn private_probes_separate_liveness_from_database_readiness() -> io::Result<()> {
    use rothcold_host_store::postgres::{Client as PgClient, NoTls};
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    let socket = disposable_pg_socket()?;
    let database = format!("probe_{}", Uuid::new_v4().simple());
    PgClient::connect(
        &format!("host={socket} user=postgres dbname=postgres sslmode=disable"),
        NoTls,
    )
    .and_then(|mut client| client.batch_execute(&format!("CREATE DATABASE {database}")))
    .map_err(io::Error::other)?;
    let temp = tempfile::tempdir()?;
    let workspace = Workspace {
        binary: BINARY.into(),
        dir: temp.path().join("ws"),
        dsn: format!("host={socket} user=postgres dbname={database} sslmode=disable"),
    };
    let probe = |kind| {
        Command::new(BINARY)
            .env_clear()
            .env("ROTHCOLD_AGENT_MODE", "hosted")
            .env("ROTHCOLD_HOST_DATA_DIR", &workspace.dir)
            .args(["health", kind])
            .output()
    };
    let start = || {
        let mut command = workspace.command();
        command.env("ROTHCOLD_HOST_HEALTH", "1");
        workspace.serve_with(command)
    };
    assert!(!probe("live")?.status.success());
    assert!(
        !workspace.dir.exists(),
        "a probe must not initialize a workspace"
    );
    workspace.pin()?;
    let (disabled, _, _, _) = workspace.serve()?;
    let path = workspace.dir.join(".host-health.sock");
    assert!(!path.exists());
    assert!(!probe("ready")?.status.success());
    drop(disabled);
    let (service, _, _, _) = start()?;
    let metadata = fs::symlink_metadata(&path)?;
    assert!(metadata.file_type().is_socket());
    assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
    let ready = probe("ready")?;
    assert!(ready.status.success());
    assert_eq!(ready.stdout, b"ready\n");
    let mut db = PgClient::connect(&workspace.dsn, NoTls).map_err(io::Error::other)?;
    let mut tx = db.transaction().map_err(io::Error::other)?;
    tx.batch_execute("LOCK TABLE rothcold_host.schema_version IN ACCESS EXCLUSIVE MODE")
        .map_err(io::Error::other)?;
    let unavailable = probe("ready")?;
    assert!(!unavailable.status.success());
    assert!(unavailable.stdout.is_empty());
    assert_eq!(probe("live")?.stdout, b"live\n");
    tx.rollback().map_err(io::Error::other)?;
    assert!(probe("ready")?.status.success());
    drop(service);
    assert!(!probe("live")?.status.success());
    let (restarted, _, _, _) = start()?;
    assert!(probe("ready")?.status.success());
    drop(restarted);
    Ok(())
}

#[test]
#[ignore = "requires script/test-host-runtime disposable PG 17 and network namespace"]
fn normal_binary_scopes_hosted_devices_and_persists_pg_workspace() -> io::Result<()> {
    let socket = disposable_pg_socket()?;
    let temp = tempfile::tempdir()?;
    let workspace = Workspace {
        binary: BINARY.into(),
        dir: temp.path().join("workspace"),
        dsn: format!("host={socket} user=postgres dbname=postgres sslmode=disable"),
    };
    let pin = workspace.pin()?;
    workspace.administer(&["create-account", USERNAME], PASSWORD)?;
    let invalid_opt_in = workspace
        .command()
        .env("ROTHCOLD_HOST_REGISTRATION", "1")
        .output()?;
    assert!(!invalid_opt_in.status.success());
    assert!(invalid_opt_in.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&invalid_opt_in.stderr).contains("ROTHCOLD_HOST_ONBOARDING_KEY")
    );
    // Reserving the legacy port proves the hosted process never needs it. This is inside the
    // namespace, never the host adapter's port.
    let _unavailable_adapter = TcpListener::bind("127.0.0.1:8766")?;
    let (server, addr, ingress, browser_addr) = workspace.serve()?;
    let mut wrong = pin;
    wrong[0] ^= 1;
    assert!(
        Client::connect(addr, wrong).is_err(),
        "wrong pin must fail before a client can construct a request"
    );
    let mut anonymous = Client::connect(addr, pin)?;
    let Outcome::Status { capabilities, .. } = request(&mut anonymous, Request::Status)? else {
        panic!("hosted status")
    };
    assert!(capabilities.contains(&Capability::HostedAccountV1));
    assert!(capabilities.contains(&Capability::HermesIntegrationV1));
    assert!(capabilities.contains(&Capability::HistoryWindowV1));
    assert!(capabilities.contains(&Capability::ChangePasswordV1));
    assert!(capabilities.contains(&Capability::HostedAccountMetadataV1));
    assert!(!capabilities.contains(&Capability::HostedRegistrationV1));
    denied(
        &mut anonymous,
        Request::AccountEmail,
        ErrorCode::Unauthorized,
    )?;
    denied(
        &mut anonymous,
        Request::GithubBegin {
            pin,
            client_nonce: [17; 32],
        },
        ErrorCode::Unauthorized,
    )?;
    denied(
        &mut anonymous,
        change_password(PASSWORD, CHANGED),
        ErrorCode::Unauthorized,
    )?;
    denied(
        &mut anonymous,
        Request::IntegrationStatus,
        ErrorCode::Unauthorized,
    )?;
    denied(
        &mut anonymous,
        Request::LoginNative {
            owner_token: PASSWORD.into(),
            name: "wrong connector mode".into(),
        },
        ErrorCode::Unauthorized,
    )?;
    denied(
        &mut anonymous,
        password_login(pin, "wrong synthetic password"),
        ErrorCode::Unauthorized,
    )?;

    let (mut first, credential, _) = login(addr, pin, PASSWORD)?;
    assert!(matches!(
        request(&mut first, Request::AccountEmail)?,
        Outcome::AccountEmail {
            email: None,
            has_password: true
        }
    ));
    denied(
        &mut first,
        Request::EmailBindBegin {
            email: "disabled@example.test".into(),
        },
        ErrorCode::Unauthorized,
    )?;
    let (mut second, second_credential, second_id) = login(addr, pin, PASSWORD)?;
    let events = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut browser = events.block_on(browser_login(browser_addr, pin, credential));
    let native_clone = Request::ResumeBrowser {
        pin,
        id: browser.id.clone(),
        public_key: browser.key.public_key().as_ref().to_vec(),
        signature: vec![0; 64],
    };
    denied(&mut anonymous, native_clone, ErrorCode::Unauthorized)?;
    let Outcome::IntegrationIssued { token } = request(&mut first, Request::IssueIntegration)?
    else {
        panic!("device can authorize integration")
    };
    assert!(!token.is_empty());
    let Outcome::IntegrationStatus {
        bound: true,
        last_seen: None,
    } = request(&mut second, Request::IntegrationStatus)?
    else {
        panic!("integration shared across devices")
    };
    first.send(&Request::Upload {
        purpose: v1::UploadPurpose::Turn,
        filename: "cancel-me.txt".into(),
        size: 20,
        mime: None,
    })?;
    assert!(matches!(
        first.receive()?,
        Record::Control(Reply::UploadReady)
    ));
    first.send(&Request::UploadCancel)?;
    assert!(matches!(
        first.receive()?,
        Record::Control(Reply::UploadCancelled)
    ));
    assert!(fs::read_dir(workspace.attachments()?)?.next().is_none());
    let content = vec![0x7d; v1::CHUNK_BYTES + 37];
    let Reply::UploadComplete { attachment } =
        first.upload(v1::UploadPurpose::Turn, "../fixture.svg".into(), &content)?
    else {
        panic!("upload completion")
    };
    assert_eq!(attachment.filename, "fixture.svg");
    assert_eq!(attachment.kind, "file");
    assert_eq!(attachment.mime, "application/octet-stream");
    second.send(&Request::Download {
        id: attachment.id.clone(),
    })?;
    assert!(
        matches!(
            second.receive()?,
            Record::Control(Reply::Error {
                code: ErrorCode::Missing,
                ..
            })
        ),
        "another device cannot read an unlinked upload"
    );
    let (chat, opening) = persistent_history(&mut first, &attachment.id)?;
    let connection = delivered_final(&mut first, ingress, &token, &chat, &opening)?;
    assert!(
        matches!(events.block_on(web_request(&mut browser.ws, &mut browser.channel, &Request::LatestHistory { chat: chat.clone(), older: None })), Ok(Outcome::LatestHistory { page }) if page.items.len() == 20)
    );
    assert_eq!(super::download(&mut second, attachment.id.clone()), content);
    assert!(matches!(
        request(&mut second, Request::Profile)?,
        Outcome::Profile { .. }
    ));
    second.send(&Request::Download {
        id: attachment.id.clone(),
    })?;
    assert!(matches!(
        second.receive()?,
        Record::Control(Reply::DownloadStart { .. })
    ));
    assert!(matches!(
        request(&mut first, Request::RevokeDevice { id: second_id })?,
        Outcome::Revoked { current: false }
    ));
    second.send(&Request::DownloadNext)?;
    assert!(matches!(
        second.receive()?,
        Record::Control(Reply::Error {
            code: ErrorCode::Unauthorized,
            ..
        })
    ));
    denied(
        &mut Client::connect(addr, pin)?,
        Request::ResumeNative {
            pin,
            credential: second_credential,
        },
        ErrorCode::Unauthorized,
    )?;

    denied(
        &mut second,
        change_password(PASSWORD, CHANGED),
        ErrorCode::Unauthorized,
    )?;
    denied(
        &mut first,
        change_password(&token, CHANGED),
        ErrorCode::Invalid,
    )?;
    denied(
        &mut first,
        change_password(PASSWORD, "short"),
        ErrorCode::Invalid,
    )?;
    assert!(matches!(
        request(&mut first, Request::Me)?,
        Outcome::Device { .. }
    ));
    assert!(matches!(
        request(&mut first, change_password(PASSWORD, CHANGED))?,
        Outcome::PasswordChanged
    ));
    events.block_on(browser_reset(browser, browser_addr, pin));
    denied(&mut first, Request::Me, ErrorCode::Unauthorized)?;
    denied(
        &mut Client::connect(addr, pin)?,
        Request::ResumeNative { pin, credential },
        ErrorCode::Unauthorized,
    )?;
    denied(
        &mut Client::connect(addr, pin)?,
        password_login(pin, PASSWORD),
        ErrorCode::Unauthorized,
    )?;
    let (mut changed, changed_credential, _) = login(addr, pin, CHANGED)?;
    assert!(matches!(
        request(&mut changed, Request::IntegrationStatus)?,
        Outcome::IntegrationStatus {
            bound: true,
            last_seen: Some(_)
        }
    ));
    assert_eq!(
        integration(
            ingress,
            "claim",
            &token,
            Some(&connection),
            json!({"backend":"hermes"})
        )?
        .0,
        200
    );
    workspace.administer(&["reset-password"], REPLACEMENT)?;
    denied(&mut changed, Request::Me, ErrorCode::Unauthorized)?;
    denied(
        &mut Client::connect(addr, pin)?,
        Request::ResumeNative {
            pin,
            credential: changed_credential,
        },
        ErrorCode::Unauthorized,
    )?;
    let (mut replacement, replacement_credential, _) = login(addr, pin, REPLACEMENT)?;
    assert!(matches!(
        request(&mut replacement, Request::IntegrationStatus)?,
        Outcome::IntegrationStatus { bound: true, .. }
    ));
    assert_eq!(
        super::download(&mut replacement, attachment.id.clone()),
        content
    );
    assert!(matches!(
        request(&mut replacement, Request::RevokeIntegration)?,
        Outcome::Ok
    ));
    assert!(matches!(
        request(&mut replacement, Request::IntegrationStatus)?,
        Outcome::IntegrationStatus {
            bound: false,
            last_seen: None
        }
    ));
    assert_eq!(
        integration(
            ingress,
            "claim",
            &token,
            Some(&connection),
            json!({"backend":"hermes"})
        )?
        .0,
        401
    );
    assert_eq!(
        integration(ingress, "connect", &token, None, json!({}))?.0,
        401
    );
    drop(first);
    drop(second);
    drop(replacement);
    drop(anonymous);
    drop(server);
    assert_private_tree(&workspace.dir)?;
    let root = workspace.attachments()?;
    assert_eq!(
        fs::read_dir(&root)?.count(),
        1,
        "only the committed blob remains"
    );
    // Leave a synthetic, uncommitted in-flight temporary as a process crash would.
    let pending = root.join(format!(".device-upload-{}", Uuid::new_v4()));
    fs::write(&pending, b"abandoned partial bytes")?;

    // Same PostgreSQL workspace with deliberately separate pins verifies responder scoping.
    let separate = Workspace {
        binary: BINARY.into(),
        dir: temp.path().join("separate"),
        dsn: workspace.dsn.clone(),
    };
    let separate_pin = separate.pin()?;
    assert_ne!(pin, separate_pin);
    let (separate_server, separate_addr, _, _) = separate.serve()?;
    denied(
        &mut Client::connect(separate_addr, separate_pin)?,
        Request::ResumeNative {
            pin: separate_pin,
            credential: replacement_credential,
        },
        ErrorCode::Unauthorized,
    )?;
    drop(separate_server);
    let (_restarted, restarted_addr, _, restarted_browser) = workspace.serve()?;
    assert!(
        !pending.exists(),
        "startup must clean an abandoned private temporary file"
    );
    let mut resumed = Client::connect(restarted_addr, pin)?;
    let Outcome::Device { device } = request(
        &mut resumed,
        Request::ResumeNative {
            pin,
            credential: replacement_credential,
        },
    )?
    else {
        panic!("existing credential after hosted restart");
    };
    assert!(
        matches!(request(&mut resumed, Request::LatestHistory { chat: chat.clone(), older: None })?, Outcome::LatestHistory { page } if page.items.len() == 20)
    );
    assert_eq!(
        super::download(&mut resumed, attachment.id.clone()),
        content
    );

    const OTHER: &str = "fixture-m3-other-owner";
    let mut db = rothcold_host_store::postgres::Client::connect(
        &workspace.dsn,
        rothcold_host_store::postgres::NoTls,
    )
    .map_err(io::Error::other)?;
    let owner: Uuid = db
        .query_one(
            "SELECT id FROM rothcold_host.accounts WHERE username=$1",
            &[&USERNAME],
        )
        .map_err(io::Error::other)?
        .get(0);
    super::host_pg_schema::seed_password_account(&mut db, OTHER, owner)
        .map_err(io::Error::other)?;
    let mut other = Client::connect(restarted_addr, pin)?;
    let Outcome::NativeLogin { .. } = request(
        &mut other,
        Request::LoginNativePassword {
            pin,
            username: OTHER.into(),
            password: REPLACEMENT.into(),
            name: "M3 second owner Native".into(),
        },
    )?
    else {
        panic!("independent hosted account login");
    };
    assert!(matches!(
        request(&mut other, Request::IntegrationStatus)?,
        Outcome::IntegrationStatus { bound: false, .. }
    ));
    assert!(
        matches!(request(&mut other, Request::Inbox { after: None })?, Outcome::Inbox { page } if page.items.is_empty())
    );
    denied(
        &mut other,
        Request::LatestHistory { chat, older: None },
        ErrorCode::Missing,
    )?;
    denied(
        &mut other,
        Request::RevokeDevice { id: device.id },
        ErrorCode::Missing,
    )?;
    assert_eq!(
        super::download(&mut resumed, attachment.id.clone()),
        content
    );
    other.send(&Request::Download { id: attachment.id })?;
    assert!(matches!(
        other.receive()?,
        Record::Control(Reply::Error {
            code: ErrorCode::Missing,
            ..
        })
    ));

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let mut ws = web(restarted_browser, Some(ORIGIN), HOST).await.expect("fixture browser");
        let mut channel = web_verify(&mut ws, pin).await;
        let random = SystemRandom::new();
        let key_file = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &random).expect("fixture browser key");
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, key_file.as_ref(), &random).expect("fixture browser key pair");
        let register = Request::RegisterBrowserPassword {
            pin,
            username: OTHER.into(),
            password: REPLACEMENT.into(),
            name: "M3 second owner Browser".into(),
            public_key: key.public_key().as_ref().to_vec(),
            signature: sign(&key, &channel, true, ""),
        };
        assert!(matches!(web_request(&mut ws, &mut channel, &register).await, Ok(Outcome::Device { .. })));
        assert!(matches!(web_request(&mut ws, &mut channel, &Request::Inbox { after: None }).await, Ok(Outcome::Inbox { page }) if page.items.is_empty()));
    });
    Ok(())
}

#[test]
#[ignore = "requires script/test-host-runtime disposable PG 17 and network namespace"]
fn normal_binary_negotiates_pairing_and_only_reports_connected_after_claim() -> io::Result<()> {
    use rothcold_host_store::postgres::{Client as PgClient, NoTls};
    use v1::{AgentPairDecision, AgentPairPlatform, AgentPairProgress};

    let socket = disposable_pg_socket()?;
    let name = format!("runtime_pair_{}", Uuid::new_v4().simple());
    let root_dsn = format!("host={socket} user=postgres dbname=postgres sslmode=disable");
    let mut root = PgClient::connect(&root_dsn, NoTls).map_err(io::Error::other)?;
    root.batch_execute(&format!("CREATE DATABASE {name}"))
        .map_err(io::Error::other)?;
    let temp = tempfile::tempdir()?;
    let workspace = Workspace {
        binary: BINARY.into(),
        dir: temp.path().join("workspace"),
        dsn: format!("host={socket} user=postgres dbname={name} sslmode=disable"),
    };
    let mode = "ROTHCOLD_HOST_AGENT_PAIRING";
    let invalid = workspace
        .command()
        .env(mode, "1")
        .env_remove("ROTHCOLD_NOISE_WS_ORIGIN")
        .env_remove("ROTHCOLD_NOISE_WS_BIND")
        .env_remove("ROTHCOLD_NOISE_WS_HOST")
        .output()?;
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("configured HTTPS browser Origin"));
    let mut db = PgClient::connect(&workspace.dsn, NoTls).map_err(io::Error::other)?;
    let schema: bool = db
        .query_one("SELECT to_regnamespace('rothcold_host') IS NOT NULL", &[])
        .map_err(io::Error::other)?
        .get(0);
    assert!(!schema, "invalid opt-in must not migrate");
    let pin = workspace.pin()?;
    workspace.administer(&["create-account", USERNAME], PASSWORD)?;
    let (server, addr, ingress, _) = workspace.serve()?;
    let (mut owner, _, _) = login(addr, pin, PASSWORD)?;
    let Outcome::Status { capabilities, .. } = request(&mut owner, Request::Status)? else {
        panic!("expected status")
    };
    assert!(!capabilities.contains(&Capability::AgentPairingV1));
    denied(
        &mut owner,
        Request::AgentConnection {},
        ErrorCode::Unauthorized,
    )?;
    let start = || json!({"platform":"hermes","instance_name":"Runtime pairing Gateway"});
    assert_eq!(
        connector(ingress, "/pair/v1/start", None, None, start())?.0,
        404
    );
    drop(server);

    let mut command = workspace.command();
    command.env(mode, "1");
    let (_server, addr, ingress, _) = workspace.serve_with(command)?;
    let mut guest = Client::connect(addr, pin)?;
    let Outcome::Status { capabilities, .. } = request(&mut guest, Request::Status)? else {
        panic!("expected status")
    };
    assert!(capabilities.contains(&Capability::AgentPairingV1));
    denied(
        &mut guest,
        Request::AgentConnection {},
        ErrorCode::Unauthorized,
    )?;
    let (mut owner, _, _) = login(addr, pin, PASSWORD)?;
    let (code, pair) = connector(ingress, "/pair/v1/start", None, None, start())?;
    assert_eq!(code, 200);
    let user_code = pair["user_code"]
        .as_str()
        .expect("public pairing code")
        .to_string();
    let device_code = pair["device_code"]
        .as_str()
        .expect("private polling credential");
    assert_eq!(
        pair["verification_uri_complete"],
        format!("{ORIGIN}/connect#pair={user_code}")
    );
    let preview = || Request::AgentPairPreview {
        user_code: user_code.clone(),
    };
    denied(&mut guest, preview(), ErrorCode::Unauthorized)?;
    let Outcome::AgentPairPreview {
        instance_name,
        platform: AgentPairPlatform::Hermes,
        workspace,
        generation,
        replacing,
        ..
    } = request(&mut owner, preview())?
    else {
        panic!("expected pairing preview")
    };
    assert_eq!(workspace, USERNAME);
    assert_eq!(instance_name, "Runtime pairing Gateway");
    assert!(!replacing);
    assert!(matches!(
        request(
            &mut owner,
            Request::AgentPairDecide {
                user_code: user_code.clone(),
                generation,
                decision: AgentPairDecision::Allow,
                library: None,
            }
        )?,
        Outcome::Ok
    ));
    let progress = || Request::AgentPairProgress {
        user_code: user_code.clone(),
    };
    assert!(matches!(
        request(&mut owner, progress())?,
        Outcome::AgentPairProgress {
            status: AgentPairProgress::Waiting
        }
    ));
    assert!(matches!(
        request(&mut owner, Request::AgentConnection {})?,
        Outcome::AgentConnection {
            bound: false,
            presence: Some(v1::AgentPresence::Waiting),
            ..
        }
    ));
    // The isolated test advances the persisted poll deadline, not the production clock.
    db.execute("UPDATE rothcold_host.agent_pairs SET next_poll=0", &[])
        .map_err(io::Error::other)?;
    let (code, poll) = connector(ingress, "/pair/v1/poll", Some(device_code), None, json!({}))?;
    assert_eq!(code, 200);
    assert_eq!(poll["status"], "approved");
    let token = poll["integration_token"].as_str().expect("candidate grant");
    assert_eq!(
        integration(ingress, "connect", token, None, json!({"push_only":true}))?.0,
        401
    );
    assert_eq!(
        integration(ingress, "connect", token, None, json!({}))?.0,
        200
    );
    assert!(matches!(
        request(&mut owner, progress())?,
        Outcome::AgentPairProgress {
            status: AgentPairProgress::Connecting
        }
    ));
    let (code, reconnect) = integration(ingress, "connect", token, None, json!({}))?;
    assert_eq!(code, 200);
    let handle = reconnect["connection"]
        .as_str()
        .expect("connector handle after reconnect");
    let Outcome::AgentConnection {
        generation,
        bound,
        instance_name,
        last_seen,
        presence,
        ..
    } = request(&mut owner, Request::AgentConnection {})?
    else {
        panic!("expected paired grant status")
    };
    assert!(bound);
    assert!(last_seen.is_some());
    assert_eq!(instance_name.as_deref(), Some("Runtime pairing Gateway"));
    assert_eq!(presence, Some(v1::AgentPresence::Connecting));
    assert!(matches!(
        request(&mut owner, progress())?,
        Outcome::AgentPairProgress {
            status: AgentPairProgress::Connecting
        }
    ));
    assert_eq!(
        integration(
            ingress,
            "claim",
            token,
            Some(handle),
            json!({"backend":"hermes"})
        )?,
        (200, Value::Null)
    );
    assert!(matches!(
        request(&mut owner, progress())?,
        Outcome::AgentPairProgress {
            status: AgentPairProgress::Connected
        }
    ));
    assert!(matches!(
        request(&mut owner, Request::AgentDisconnect { generation })?,
        Outcome::Ok
    ));
    assert_eq!(
        integration(
            ingress,
            "claim",
            token,
            Some(handle),
            json!({"backend":"hermes"})
        )?
        .0,
        401
    );
    assert!(matches!(
        request(&mut owner, progress())?,
        Outcome::AgentPairProgress {
            status: AgentPairProgress::Superseded
        }
    ));
    Ok(())
}

#[test]
#[ignore = "requires script/test-host-runtime disposable PG 17 and network namespace"]
fn normal_binary_deletes_accounts_and_the_ledger_blocks_a_restored_backup() -> io::Result<()> {
    use rothcold_host_store::postgres::{Client as PgClient, NoTls};
    use std::os::unix::fs::DirBuilderExt;
    let socket = disposable_pg_socket()?;
    let pg =
        |database: &str| format!("host={socket} user=postgres dbname={database} sslmode=disable");
    let live = format!("deletion_{}", Uuid::new_v4().simple());
    let backup = format!("{live}_backup");
    let mut root = PgClient::connect(&pg("postgres"), NoTls).map_err(io::Error::other)?;
    root.batch_execute(&format!("CREATE DATABASE {live}"))
        .map_err(io::Error::other)?;
    let temp = tempfile::tempdir()?;
    let workspace = Workspace {
        binary: BINARY.into(),
        dir: temp.path().join("workspace"),
        dsn: pg(&live),
    };
    let pin = workspace.pin()?;
    workspace.administer(&["create-account", USERNAME], PASSWORD)?;
    let delete = |password: &str| Request::DeleteAccount {
        password: PasswordChangeSecret::new(password.into()),
    };

    // Without a ledger the Host does not offer deletion and refuses the request.
    let (server, addr, _, _) = workspace.serve()?;
    let (mut client, _, _) = login(addr, pin, PASSWORD)?;
    let Outcome::Status { capabilities, .. } = request(&mut client, Request::Status)? else {
        panic!("hosted status")
    };
    assert!(capabilities.contains(&Capability::SetPasswordV1));
    assert!(!capabilities.contains(&Capability::DeleteAccountV1));
    denied(&mut client, delete(PASSWORD), ErrorCode::Invalid)?;
    drop(server);

    let inside = workspace
        .command()
        .env(
            "ROTHCOLD_HOST_DELETION_LEDGER",
            workspace.dir.join("deleted-accounts"),
        )
        .output()?;
    assert!(!inside.status.success());
    assert!(String::from_utf8_lossy(&inside.stderr).contains("outside the Host data directory"));
    let ledger_dir = temp.path().join("ledger");
    fs::DirBuilder::new().mode(0o700).create(&ledger_dir)?;
    let ledger = ledger_dir.join("deleted-accounts");
    let with_ledger = |dsn: &str| {
        let mut command = workspace.command();
        command
            .env("ROTHCOLD_HOST_DATABASE_URL", dsn)
            .env("ROTHCOLD_HOST_DELETION_LEDGER", &ledger);
        workspace.serve_with(command)
    };

    let (server, addr, _, _) = with_ledger(&workspace.dsn)?;
    assert_eq!(fs::read(&ledger)?, b"");
    let (mut owner, _, _) = login(addr, pin, PASSWORD)?;
    let (second, _, _) = login(addr, pin, PASSWORD)?;
    let Outcome::Status { capabilities, .. } = request(&mut owner, Request::Status)? else {
        panic!("hosted status")
    };
    assert!(capabilities.contains(&Capability::DeleteAccountV1));
    owner.upload(
        v1::UploadPurpose::Turn,
        "fixture.txt".into(),
        b"deleted bytes",
    )?;
    let files = workspace.attachments()?;
    let account = files
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::other("account directory"))?
        .to_owned();
    // A backup taken before the deletion, with the account still in it.
    drop((owner, second, server));
    root.batch_execute(&format!("CREATE DATABASE {backup} TEMPLATE {live}"))
        .map_err(io::Error::other)?;

    let (server, addr, _, _) = with_ledger(&workspace.dsn)?;
    let (mut owner, _, _) = login(addr, pin, PASSWORD)?;
    let (mut second, _, _) = login(addr, pin, PASSWORD)?;
    denied(
        &mut owner,
        delete("wrong synthetic password"),
        ErrorCode::Invalid,
    )?;
    assert!(matches!(
        request(&mut owner, delete(PASSWORD))?,
        Outcome::AccountDeleted
    ));
    // The session that deleted the account is signed out; other devices lose access at once.
    denied(&mut owner, Request::Me, ErrorCode::Unauthorized)?;
    denied(&mut second, Request::Me, ErrorCode::Unauthorized)?;
    assert_eq!(fs::read_to_string(&ledger)?, format!("{account}\n"));
    assert!(!workspace.dir.join("workspaces").join(&account).exists());
    let mut retry = Client::connect(addr, pin)?;
    denied(
        &mut retry,
        password_login(pin, PASSWORD),
        ErrorCode::Unauthorized,
    )?;
    drop((owner, second, retry, server));

    // Restoring the old database does not bring the account back.
    let (server, addr, _, _) = with_ledger(&pg(&backup))?;
    let mut restored = Client::connect(addr, pin)?;
    denied(
        &mut restored,
        password_login(pin, PASSWORD),
        ErrorCode::Unauthorized,
    )?;
    drop((restored, server));
    let mut db = PgClient::connect(&pg(&backup), NoTls).map_err(io::Error::other)?;
    let accounts: i64 = db
        .query_one("SELECT count(*) FROM rothcold_host.accounts", &[])
        .map_err(io::Error::other)?
        .get(0);
    assert_eq!(accounts, 0);
    Ok(())
}
