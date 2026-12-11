//! Knowledge base release gate on the normal Hosted binary: account deletion with repositories,
//! Git keys and live sessions. Synthetic accounts, keys and content only.
use super::{
    BINARY, Client, PASSWORD, USERNAME, Workspace, denied, disposable_pg_socket, integration,
    login, request,
};
use rothcold_host_store::postgres::{Client as PgClient, NoTls};
use rothcold_noise_protocol::v1::{
    self, ErrorCode, KnowledgeContent, KnowledgeEdit, Outcome, PasswordChangeSecret, Request,
};
use serde_json::{Value, json};
use std::{
    fs, io,
    net::SocketAddr,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use uuid::Uuid;

const GIT_URL: &str = "ssh://git@knowledge.fixture.example:2222";
// Synthetic public keys only; their private halves were discarded. The forced command stands in
// for OpenSSH after its public-key check.
const HOST_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFFfA0OACR+mi0OznVXPok57YjiINlBKfyEjvGkSP2cX host";
const USER_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEk3xaWFVITNIXa1PVvm9Te9iEWW+zX5URrb8Rs7TXxI synthetic-a";
const AGENT_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIILodUPtMlX6anVJH+DhFOQF0phWtEzWipcHdnIareai synthetic-b";

/// A disposable database and data directory with the knowledge base and the deletion ledger on.
struct Knowledge {
    _temp: tempfile::TempDir,
    root: PathBuf,
    workspace: Workspace,
    git_socket: PathBuf,
    host_keys: PathBuf,
    ledger: PathBuf,
}

impl Knowledge {
    fn new(prefix: &str) -> io::Result<Self> {
        let socket = disposable_pg_socket()?;
        let name = format!("{prefix}_{}", Uuid::new_v4().simple());
        PgClient::connect(
            &format!("host={socket} user=postgres dbname=postgres sslmode=disable"),
            NoTls,
        )
        .and_then(|mut root| root.batch_execute(&format!("CREATE DATABASE {name}")))
        .map_err(io::Error::other)?;
        let temp = tempfile::tempdir()?;
        let root = temp.path().to_owned();
        let host_keys = root.join("host_keys.pub");
        fs::write(&host_keys, format!("{HOST_KEY}\n"))?;
        let ledger = root.join("ledger");
        fs::DirBuilder::new().mode(0o700).create(&ledger)?;
        Ok(Self {
            workspace: Workspace {
                binary: BINARY.into(),
                dir: root.join("workspace"),
                dsn: format!("host={socket} user=postgres dbname={name} sslmode=disable"),
            },
            git_socket: root.join("git.sock"),
            ledger: ledger.join("deleted-accounts"),
            host_keys,
            root,
            _temp: temp,
        })
    }

    fn command(&self) -> Command {
        let mut command = self.workspace.command();
        command
            .env("ROTHCOLD_HOST_AGENT_PAIRING", "1")
            .env("ROTHCOLD_HOST_KNOWLEDGE", "1")
            .env("ROTHCOLD_HOST_GIT_SOCKET", &self.git_socket)
            .env("ROTHCOLD_HOST_GIT_URL", GIT_URL)
            .env("ROTHCOLD_HOST_GIT_HOST_KEYS", &self.host_keys)
            .env("ROTHCOLD_HOST_DELETION_LEDGER", &self.ledger);
        command
    }

    fn db(&self) -> io::Result<PgClient> {
        PgClient::connect(&self.workspace.dsn, NoTls).map_err(io::Error::other)
    }

    /// `git-auth` as OpenSSH's AuthorizedKeysCommand runs it: the forced-command line or nothing.
    fn git_auth(&self, key: &str) -> io::Result<String> {
        let fields: Vec<&str> = key.split(' ').collect();
        let output = Command::new(BINARY)
            .env_clear()
            .arg("git-auth")
            .arg(&self.git_socket)
            .args(&fields[..2])
            .output()?;
        assert!(output.status.success());
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// The forced command for an SSH session that authenticated earlier: ControlMaster reuses
    /// it for each new Git command without asking `git-auth` again.
    fn git_serve(&self, key_id: &str, library: &str) -> io::Result<Output> {
        Command::new(BINARY)
            .env_clear()
            .env(
                "SSH_ORIGINAL_COMMAND",
                format!("git-upload-pack '/{library}.git'"),
            )
            .arg("git-serve")
            .arg(&self.git_socket)
            .arg(key_id)
            .stdin(Stdio::null())
            .output()
    }

    /// The forced-command stand-in for OpenSSH, with `key` as the authenticated public key.
    fn ssh_wrapper(&self, name: &str, key: &str) -> io::Result<PathBuf> {
        let path = self.root.join(name);
        let fields: Vec<&str> = key.split(' ').collect();
        fs::write(
            &path,
            format!(
                "#!/bin/sh\nfor last; do :; done\nline=$(\"{BINARY}\" git-auth \"{socket}\" {alg} {key})\n[ -n \"$line\" ] || {{ echo 'Permission denied (publickey).' >&2; exit 255; }}\ncmd=${{line#*command=\\\"}}\ncmd=${{cmd%%\\\"*}}\nSSH_ORIGINAL_COMMAND=\"$last\" exec $cmd\n",
                socket = self.git_socket.display(),
                alg = fields[0],
                key = fields[1],
            ),
        )?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        Ok(path)
    }

    fn git(&self, ssh: &Path, cwd: &Path, args: &[&str]) -> io::Result<Output> {
        Command::new("git")
            .current_dir(cwd)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_SSH_COMMAND", ssh)
            .env("GIT_SSH_VARIANT", "ssh")
            .args(args)
            .output()
    }
}

fn field(value: &Value, name: &str) -> io::Result<String> {
    value[name]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other(format!("missing {name}: {value}")))
}

fn global_library(owner: &mut Client) -> io::Result<String> {
    let Outcome::KnowledgeLibraries { libraries } = request(owner, Request::KnowledgeLibraries {})?
    else {
        return Err(io::Error::other("expected libraries"));
    };
    Ok(libraries[0].id.clone())
}

fn save(owner: &mut Client, library: &str, path: &str, text: &str) -> io::Result<String> {
    let Outcome::KnowledgeSaved { commit, .. } = request(
        owner,
        Request::KnowledgeSave {
            request: Uuid::new_v4().to_string(),
            library: library.into(),
            base: None,
            changes: vec![KnowledgeEdit::Write {
                path: path.into(),
                content: KnowledgeContent::Inline { text: text.into() },
            }],
        },
    )?
    else {
        return Err(io::Error::other("expected a saved commit"));
    };
    Ok(commit)
}

/// A manually issued grant whose adapter declares knowledge_v1, receives the key request and
/// registers `key`, as the Gateway does. Returns the integration token.
fn agent_with_key(ingress: SocketAddr, owner: &mut Client, key: &str) -> io::Result<String> {
    let Outcome::IntegrationIssued { token } = request(owner, Request::IssueIntegration)? else {
        return Err(io::Error::other("expected an integration token"));
    };
    let (code, connected) = integration(ingress, "connect", &token, None, json!({}))?;
    assert_eq!(code, 200, "{connected}");
    let connection = field(&connected, "connection")?;
    let hello = json!({"op":"hello","features":["knowledge_v1"]});
    let (code, hello) = integration(ingress, "knowledge", &token, Some(&connection), hello)?;
    assert_eq!((code, &hello["enabled"]), (200, &json!(true)), "{hello}");
    let mut key_request = None;
    for _ in 0..5 {
        let claim = json!({"backend":"hermes"});
        let (_, poll) = integration(ingress, "claim", &token, Some(&connection), claim)?;
        if poll["knowledge_key"] == json!(true) {
            key_request = Some(field(&poll, "request_id")?);
            break;
        }
    }
    let key_request = key_request.ok_or_else(|| io::Error::other("no key request"))?;
    let register = json!({"op":"register_key","request_id":key_request,"public_key":key});
    let (_, registered) = integration(ingress, "knowledge", &token, None, register)?;
    assert_eq!(registered["status"], "ok", "{registered}");
    Ok(token)
}

#[test]
#[ignore = "requires script/test-host-knowledge disposable PG 17 and network namespace"]
fn deletion_removes_repositories_keys_and_live_git_sessions_of_a_migrated_owner() -> io::Result<()>
{
    let fixture = Knowledge::new("release_deletion")?;
    let workspace = &fixture.workspace;
    let pin = workspace.pin()?;
    workspace.administer(&["create-account", USERNAME], PASSWORD)?;
    // The migrated owner keeps chat attachments in data/attachments; its knowledge repositories
    // are under workspaces/<account>/ like every other account's (ADR 0003 D2).
    let mut db = fixture.db()?;
    let account: Uuid = db
        .query_one(
            "UPDATE rothcold_host.accounts SET legacy_files=true RETURNING id",
            &[],
        )
        .map_err(io::Error::other)?
        .get(0);
    let account_dir = workspace
        .dir
        .join("workspaces")
        .join(account.simple().to_string());

    let (server, addr, ingress, _) = workspace.serve_with(fixture.command())?;
    let (mut owner, _, _) = login(addr, pin, PASSWORD)?;
    let library = global_library(&mut owner)?;
    save(
        &mut owner,
        &library,
        "notes/发布规范.md",
        "synthetic text\n",
    )?;
    owner.upload(
        v1::UploadPurpose::Turn,
        "fixture.txt".into(),
        b"deleted bytes",
    )?;
    assert!(
        account_dir
            .join("knowledge")
            .join(format!("{library}.git"))
            .is_dir()
    );
    assert!(
        fs::read_dir(workspace.dir.join("attachments"))?
            .next()
            .is_some()
    );
    let Outcome::KnowledgeKeyAdded { .. } = request(
        &mut owner,
        Request::KnowledgeAddKey {
            request: Uuid::new_v4().to_string(),
            public_key: USER_KEY.into(),
        },
    )?
    else {
        return Err(io::Error::other("expected a key"));
    };
    let token = agent_with_key(ingress, &mut owner, AGENT_KEY)?;

    // Git sessions are open: a working copy exists and both keys authenticate.
    let ssh = fixture.ssh_wrapper("user-ssh", USER_KEY)?;
    let url = format!("{GIT_URL}/{library}.git");
    let out = fixture.git(&ssh, &fixture.root, &["clone", "--quiet", &url, "copy"])?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut sessions = Vec::new();
    for key in [USER_KEY, AGENT_KEY] {
        let line = fixture.git_auth(key)?;
        let id = line
            .split_once(" git-serve ")
            .and_then(|(_, rest)| rest.split_once('"'))
            .and_then(|(args, _)| args.rsplit(' ').next())
            .ok_or_else(|| io::Error::other(format!("no forced command: {line}")))?
            .to_owned();
        // upload-pack advertises main, then ends at the closed input.
        let out = fixture.git_serve(&id, &library)?;
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("refs/heads/main"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        sessions.push(id);
    }
    let (code, _) = integration(
        ingress,
        "knowledge",
        &token,
        None,
        json!({"op":"libraries"}),
    )?;
    assert_eq!(code, 200);

    assert!(matches!(
        request(
            &mut owner,
            Request::DeleteAccount {
                password: PasswordChangeSecret::new(PASSWORD.into()),
            }
        )?,
        Outcome::AccountDeleted
    ));
    assert_eq!(
        fs::read_to_string(&fixture.ledger)?,
        format!("{}\n", account.simple())
    );
    // The attachments and the repository folders went with the account.
    assert!(!workspace.dir.join("attachments").exists());
    assert!(
        !account_dir.exists(),
        "knowledge repositories of the deleted account remain"
    );
    // At once: a session that authenticated before cannot run another Git command, neither key
    // authenticates again, a fetch fails, and the adapter's token is refused.
    for id in &sessions {
        let out = fixture.git_serve(id, &library)?;
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("Mimir: repository not found"));
    }
    for key in [USER_KEY, AGENT_KEY] {
        assert_eq!(fixture.git_auth(key)?, "");
    }
    let out = fixture.git(&ssh, &fixture.root.join("copy"), &["fetch", "--quiet"])?;
    assert!(!out.status.success());
    let (code, _) = integration(
        ingress,
        "knowledge",
        &token,
        None,
        json!({"op":"libraries"}),
    )?;
    assert_eq!(code, 401);
    let keys: i64 = db
        .query_one("SELECT count(*) FROM rothcold_host.knowledge_keys", &[])
        .map_err(io::Error::other)?
        .get(0);
    assert_eq!(keys, 0);
    denied(&mut owner, Request::Me, ErrorCode::Unauthorized)?;
    drop((owner, server));
    Ok(())
}
