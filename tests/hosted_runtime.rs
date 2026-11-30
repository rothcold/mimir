//! Black-box verification of the hosted executable, not a store-only test.
use super::{BINARY, Client, Server, parse_pin};
use rothcold_noise_protocol::{
    Key,
    v1::{self, Capability, ErrorCode, Outcome, Record, Reply, Request},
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

const USERNAME: &str = "fixture-owner";
const PASSWORD: &str = "a synthetic fixture password (before reset)";
const REPLACEMENT: &str = "a synthetic fixture password (after reset)";
const INTEGRATION_HOST: &str = "hermes.fixture.example:8443";

struct Workspace {
    dir: PathBuf,
    dsn: String,
}

impl Workspace {
    fn command(&self) -> Command {
        let mut cmd = Command::new(BINARY);
        cmd.env_clear()
            .env("ROTHCOLD_AGENT_MODE", "hosted")
            .env("ROTHCOLD_HOST_DATA_DIR", &self.dir)
            .env("ROTHCOLD_HOST_DATABASE_URL", &self.dsn)
            .env("ROTHCOLD_NOISE_NATIVE_BIND", "127.0.0.1:0")
            .env("ROTHCOLD_HOST_INTEGRATION_BIND", "127.0.0.1:0")
            .env("ROTHCOLD_HOST_INTEGRATION_HOST", INTEGRATION_HOST);
        cmd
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
    fn serve(&self) -> io::Result<(Server, SocketAddr, SocketAddr)> {
        let mut child = Server(self.command().stdout(Stdio::piped()).spawn()?);
        let mut stdout = BufReader::new(child.0.stdout.take().expect("piped stdout"));
        let mut native = String::new();
        let mut integration = String::new();
        stdout.read_line(&mut native)?;
        stdout.read_line(&mut integration)?;
        let integration = integration
            .trim_end()
            .strip_prefix("Rothcold Agent hosted integration listening on ")
            .expect("hosted integration ready")
            .parse::<SocketAddr>()
            .map_err(io::Error::other)?;
        assert!(integration.ip().is_loopback());
        let addr = native
            .trim_end()
            .strip_prefix("Rothcold Agent hosted native Noise listening on ")
            .expect("normal hosted runtime ready")
            .parse()
            .map_err(io::Error::other)?;
        Ok((child, addr, integration))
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
    } = request(
        client,
        Request::StartThread {
            channel: "general".into(),
            message: start,
        },
    )?
    else {
        panic!("expected transactional thread receipt")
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
    assert_eq!(page.items[0].turn.attachments[0].id, attachment);
    assert!(!page.items[0].has_updates);
    assert!(matches!(page.items[0].turn.state, v1::TurnState::Queued));
    let since = page.since;
    for index in 1..128 {
        let message = message(format!("synthetic turn {index}"), vec![]);
        let expected_id = message.id.clone();
        let Outcome::TurnSent { id, fresh: true } = request(
            client,
            Request::SendTurn {
                chat: chat.clone(),
                message,
            },
        )?
        else {
            panic!("enqueue receipt")
        };
        assert_eq!(id, expected_id);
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
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let body = body.to_string();
    write!(
        stream,
        "POST /integration/v1/{path} HTTP/1.1\r\nHost: {INTEGRATION_HOST}\r\nAuthorization: Bearer {token}\r\n"
    )?;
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
    assert_eq!(call("update", json!({"chat":chat,"turn":turn,"id":update,"kind":"commentary","text":"synthetic update"}))?.0, 200);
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
    let Outcome::TurnUpdates { page } = request(
        client,
        Request::TurnUpdates {
            chat: chat.into(),
            turn: turn.into(),
            after: None,
        },
    )?
    else {
        panic!("lazy update history")
    };
    assert_eq!(page.items[0].id, update);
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

#[test]
#[ignore = "requires script/test-host-runtime disposable PG 17 and network namespace"]
fn normal_binary_scopes_hosted_devices_and_persists_pg_workspace() -> io::Result<()> {
    let outer = env::var("ROTHCOLD_HOST_RUNTIME_TEST_NETNS").map_err(io::Error::other)?;
    let namespace = fs::read_link("/proc/self/ns/net")?;
    assert_ne!(
        namespace.to_str(),
        Some(outer.as_str()),
        "hosted smoke requires a new network namespace"
    );
    let socket = env::var("ROTHCOLD_HOST_RUNTIME_TEST_PG_SOCKET").map_err(io::Error::other)?;
    assert!(socket.starts_with("/tmp/rothcold-runtime.") && socket.ends_with("/socket"));
    let temp = tempfile::tempdir()?;
    let workspace = Workspace {
        dir: temp.path().join("workspace"),
        dsn: format!("host={socket} user=postgres dbname=postgres sslmode=disable"),
    };
    let pin = workspace.pin()?;
    workspace.administer(&["create-account", USERNAME], PASSWORD)?;
    // Reserving the legacy port proves the hosted process never needs it. This is inside the
    // namespace, never the host adapter's port.
    let _unavailable_adapter = TcpListener::bind("127.0.0.1:8766")?;
    let (server, addr, ingress) = workspace.serve()?;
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
    let (mut second, second_credential, second_id) = login(addr, pin, PASSWORD)?;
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

    workspace.administer(&["reset-password"], REPLACEMENT)?;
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

    // Same PostgreSQL workspace with deliberately separate pins verifies responder scoping.
    let separate = Workspace {
        dir: temp.path().join("separate"),
        dsn: workspace.dsn.clone(),
    };
    let separate_pin = separate.pin()?;
    assert_ne!(pin, separate_pin);
    let (separate_server, separate_addr, _) = separate.serve()?;
    denied(
        &mut Client::connect(separate_addr, separate_pin)?,
        Request::ResumeNative {
            pin: separate_pin,
            credential: replacement_credential,
        },
        ErrorCode::Unauthorized,
    )?;
    drop(separate_server);
    let (_restarted, restarted_addr, _) = workspace.serve()?;
    let mut resumed = Client::connect(restarted_addr, pin)?;
    assert!(matches!(
        request(
            &mut resumed,
            Request::ResumeNative {
                pin,
                credential: replacement_credential
            }
        )?,
        Outcome::Device { .. }
    ));
    assert!(
        matches!(request(&mut resumed, Request::LatestHistory { chat, older: None })?, Outcome::LatestHistory { page } if page.items.len() == 20)
    );
    assert_eq!(super::download(&mut resumed, attachment.id), content);
    Ok(())
}
