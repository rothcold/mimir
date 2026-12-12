//! Knowledge base release gate on the normal Hosted binary: account deletion with repositories,
//! Git keys and live sessions. Synthetic accounts, keys and content only.
use super::{
    BINARY, Client, PASSWORD, Server, USERNAME, Workspace, denied, disposable_pg_socket,
    integration, login, request,
};
use rothcold_host_store::postgres::{Client as PgClient, NoTls};
use rothcold_noise_protocol::v1::{
    self, ErrorCode, KnowledgeContent, KnowledgeEdit, Outcome, PasswordChangeSecret, Request,
};
use serde_json::{Value, json};
use std::{
    env, fs, io,
    net::{SocketAddr, TcpListener, TcpStream},
    os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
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
fn interrupted_global_upgrade_keeps_an_existing_repository() -> io::Result<()> {
    let fixture = Knowledge::new("upgrade_rerun")?;
    let workspace = &fixture.workspace;
    let pin = workspace.pin()?;
    workspace.administer(&["create-account", USERNAME], PASSWORD)?;
    let (server, addr, _, _) = workspace.serve_with(fixture.command())?;
    let (mut owner, _, _) = login(addr, pin, PASSWORD)?;
    let library = global_library(&mut owner)?;
    let text = "retained across interrupted upgrade\n";
    let commit = save(&mut owner, &library, "existing.md", text)?;
    drop((owner, server));

    // Interrupt the global-library insert for a workspace without an Agent.
    let mut db = fixture.db()?;
    let account: Uuid = db
        .query_one("SELECT id FROM rothcold_host.accounts", &[])
        .map_err(io::Error::other)?
        .get(0);
    let other =
        super::super::host_pg_schema::seed_password_account(&mut db, "new-workspace", account)
            .map_err(io::Error::other)?;
    let table = format!("rothcold_ws_{}.host_knowledge_libraries", other.simple());
    db.batch_execute(&format!(
        "ALTER TABLE {table} ADD CONSTRAINT stop_upgrade CHECK (kind <> 'global')"
    ))
    .map_err(io::Error::other)?;
    assert!(!fixture.command().output()?.status.success());
    db.batch_execute(&format!("ALTER TABLE {table} DROP CONSTRAINT stop_upgrade"))
        .map_err(io::Error::other)?;
    let (_running, addr, _, _) = workspace.serve_with(fixture.command())?;
    let (mut owner, _, _) = login(addr, pin, PASSWORD)?;
    assert_eq!(global_library(&mut owner)?, library);
    let Outcome::KnowledgeFile {
        commit: head,
        text: body,
        ..
    } = request(
        &mut owner,
        Request::KnowledgeRead {
            library,
            path: "existing.md".into(),
            commit: None,
        },
    )?
    else {
        return Err(io::Error::other(
            "expected existing content after the rerun",
        ));
    };
    assert_eq!(head, commit);
    assert_eq!(body.as_deref(), Some(text));
    let count: i64 = db
        .query_one(
            &format!("SELECT count(*) FROM {table} WHERE kind='global'"),
            &[],
        )
        .map_err(io::Error::other)?
        .get(0);
    assert_eq!(count, 1);
    Ok(())
}

fn audited(command: &mut Command, markers: &[&str]) -> io::Result<Output> {
    let result = command.output()?;
    super::check_diagnostics(&result.stdout, markers);
    super::check_diagnostics(&result.stderr, markers);
    Ok(result)
}

// Use the deployment exclusions and a real, disposable local restic repository.
fn backup_files(source: &Knowledge, staging: &Path, markers: &[&str]) -> io::Result<PathBuf> {
    let restored = source.root.join("restored");
    let password = source.root.join("restic-password");
    let secret = Uuid::new_v4().to_string();
    fs::write(&password, &secret)?;
    let mut markers = markers.to_vec();
    markers.push(&secret);
    let restic = || {
        let mut cmd = Command::new("restic");
        cmd.env_clear()
            .env("RESTIC_REPOSITORY", source.root.join("restic"))
            .env("RESTIC_PASSWORD_FILE", &password)
            .args(["--no-cache", "--quiet"]);
        cmd
    };
    assert!(audited(restic().arg("init"), &markers)?.status.success());
    assert!(
        audited(
            restic()
                .args(["backup", "--exclude-file"])
                .arg(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../host-podman/bin/backup-excludes")
                )
                .current_dir(&source.root)
                .arg("workspace")
                .arg(
                    staging
                        .strip_prefix(&source.root)
                        .map_err(io::Error::other)?
                ),
            &markers
        )?
        .status
        .success()
    );
    assert!(
        audited(
            restic()
                .args(["restore", "latest", "--target"])
                .arg(&restored),
            &markers
        )?
        .status
        .success()
    );
    Ok(restored)
}

#[test]
#[ignore = "requires script/test-host-knowledge disposable PG 17 and network namespace"]
fn explicit_restore_checks_the_bundle_and_ledger_before_serving() -> io::Result<()> {
    use std::time::{Duration, Instant};

    let source = Knowledge::new("snapshot_source")?;
    let pin = source.workspace.pin()?;
    source
        .workspace
        .administer(&["create-account", USERNAME], PASSWORD)?;
    const OTHER: &str = "snapshot-other";
    let mut db = source.db()?;
    let account: Uuid = db
        .query_one("SELECT id FROM rothcold_host.accounts", &[])
        .map_err(io::Error::other)?
        .get(0);
    super::super::host_pg_schema::seed_password_account(&mut db, OTHER, account)
        .map_err(io::Error::other)?;
    drop(db);
    let log = tempfile::tempfile()?;
    let serve = |fixture: &Knowledge| {
        let mut command = fixture.command();
        command.stderr(log.try_clone()?);
        fixture.workspace.serve_with(command)
    };
    let (server, addr, ingress, _) = serve(&source)?;
    let other_owner = |addr| -> io::Result<Client> {
        let mut client = Client::connect(addr, pin)?;
        assert!(matches!(
            request(
                &mut client,
                Request::LoginNativePassword {
                    pin,
                    username: OTHER.into(),
                    password: PASSWORD.into(),
                    name: "other owner".into(),
                }
            )?,
            Outcome::NativeLogin { .. }
        ));
        Ok(client)
    };
    let mut other = other_owner(addr)?;
    let other_library = global_library(&mut other)?;
    let other_commit = save(
        &mut other,
        &other_library,
        "reference.md",
        "second workspace\n",
    )?;
    drop(other);
    let (mut owner, _, _) = login(addr, pin, PASSWORD)?;
    let library = global_library(&mut owner)?;
    let token = agent_with_key(ingress, &mut owner, AGENT_KEY)?;
    let Outcome::KnowledgeKeyAdded { key } = request(
        &mut owner,
        Request::KnowledgeAddKey {
            request: Uuid::new_v4().to_string(),
            public_key: USER_KEY.into(),
        },
    )?
    else {
        return Err(io::Error::other("expected a user key"));
    };
    let attachment = super::knowledge::upload(
        &mut owner,
        &library,
        v1::KnowledgeUploadPurpose::Attachment,
        "evidence.txt",
        b"823741",
    )?;
    let base = save(&mut owner, &library, "reference.md", "first\n")?;
    let edit = |base: &str, text: &str| Request::KnowledgeSave {
        request: Uuid::new_v4().to_string(),
        library: library.clone(),
        base: Some(base.into()),
        changes: vec![KnowledgeEdit::Write {
            path: "reference.md".into(),
            content: KnowledgeContent::Inline { text: text.into() },
        }],
    };
    let Outcome::KnowledgeSaved { commit: before, .. } =
        request(&mut owner, edit(&base, "before dump\n"))?
    else {
        return Err(io::Error::other("missing pre-dump commit"));
    };
    let conflict = |owner: &mut Client, text: &str| -> io::Result<String> {
        let Outcome::KnowledgeNeedsResolution { pending, .. } = request(owner, edit(&base, text))?
        else {
            return Err(io::Error::other("expected a conflict"));
        };
        Ok(pending)
    };
    let gone = conflict(&mut owner, "dismiss after dump\n")?;
    let keep = conflict(&mut owner, "still pending\n")?;
    let staging = source.root.join("backup-staging");
    fs::DirBuilder::new().mode(0o700).create(&staging)?;
    let dump = staging.join("rothcold.pgdump");
    let stage = staging.join("knowledge");
    let markers = [
        token.as_str(),
        "823741",
        "second workspace",
        "before dump",
        "dismiss after dump",
        "still pending",
        "Synthetic reference",
        "only in bundle",
    ];
    assert!(
        audited(
            Command::new("pg_dump")
                .env_clear()
                .args(["--format=custom", "--no-owner", "--no-privileges", "--file"])
                .arg(&dump)
                .arg(&source.workspace.dsn),
            &markers
        )?
        .status
        .success()
    );
    let toc = Command::new("pg_restore")
        .env_clear()
        .arg("--list")
        .stdin(fs::File::open(&dump)?)
        .output()?;
    assert!(
        toc.status.success()
            && String::from_utf8_lossy(&toc.stdout)
                .contains(" TABLE rothcold_host knowledge_keys ")
    );
    // The dump and the per-library snapshot need not represent the same instant.
    assert!(matches!(
        request(&mut owner, Request::KnowledgeDismiss { id: gone })?,
        Outcome::Ok
    ));
    let body = format!("# Synthetic reference\n[evidence](mimir://attachment/{attachment})\n");
    let Outcome::KnowledgeSaved { commit, .. } = request(&mut owner, edit(&before, &body))? else {
        return Err(io::Error::other("missing post-dump commit"));
    };
    let orphan = conflict(&mut owner, "only in bundle\n")?;
    let snapshot = audited(
        source.command().args(["knowledge", "snapshot"]).arg(&stage),
        &markers,
    )?;
    assert!(snapshot.status.success(), "snapshot failed");
    for key in [USER_KEY, AGENT_KEY] {
        assert!(!source.git_auth(key)?.is_empty());
    }
    assert!(
        !audited(
            source.command().args(["knowledge", "restore"]).arg(&stage),
            &markers
        )?
        .status
        .success()
    );
    // A revocation after the dump must survive even though neither change is in the dump.
    request(&mut owner, Request::KnowledgeRemoveKey { id: key.id })?;
    let Outcome::KnowledgeAgent { generation, .. } =
        request(&mut owner, Request::KnowledgeAgent {})?
    else {
        return Err(io::Error::other("expected a grant"));
    };
    request(
        &mut owner,
        Request::KnowledgeRegenerateAgentKey { generation },
    )?;
    for key in [USER_KEY, AGENT_KEY] {
        assert!(source.git_auth(key)?.is_empty());
    }
    let recovered = backup_files(&source, &staging, &markers)?;
    let backup_data = recovered.join("workspace");
    let dump = recovered.join("backup-staging/rothcold.pgdump");
    let stage = recovered.join("backup-staging/knowledge");
    let relative = Path::new("workspaces").join(account.simple().to_string());
    assert!(!backup_data.join(&relative).join("knowledge").exists());
    assert!(!backup_data.join(".knowledge-snapshot.sock").exists());
    assert!(!recovered.join("ledger").exists());
    let load = || -> io::Result<Knowledge> {
        let target = Knowledge::new("snapshot_restore")?;
        assert!(
            audited(
                Command::new("pg_restore")
                    .env_clear()
                    .args([
                        "--exit-on-error",
                        "--no-owner",
                        "--no-privileges",
                        "--dbname"
                    ])
                    .arg(&target.workspace.dsn)
                    .arg(&dump),
                &markers
            )?
            .status
            .success()
        );
        assert!(
            Command::new("cp")
                .arg("-a")
                .arg(&backup_data)
                .arg(&target.workspace.dir)
                .status()?
                .success()
        );
        fs::copy(&source.ledger, &target.ledger)?;
        Ok(target)
    };
    let target = load()?;
    let restore = || {
        audited(
            target.command().args(["knowledge", "restore"]).arg(&stage),
            &markers,
        )
    };
    let bundle = stage.join(format!("{account}-{library}.bundle"));
    let bytes = fs::read(&bundle)?;
    fs::remove_file(&target.ledger)?;
    assert!(!restore()?.status.success());
    assert!(!target.ledger.exists());
    fs::copy(&source.ledger, &target.ledger)?;
    let manifest = stage.join("manifest.json");
    let original = fs::read(&manifest)?;
    let mut description: Value = serde_json::from_slice(&original)?;
    assert!(
        description["libraries"]
            .as_object()
            .is_some_and(|m| m.len() == 3 && m.values().any(|v| v["kind"] == "empty"))
    );
    fs::remove_file(&manifest)?;
    assert!(!restore()?.status.success());
    fs::write(&manifest, &original)?;
    fs::remove_file(&bundle)?;
    assert!(!restore()?.status.success());
    description["libraries"][format!("{account}-{library}")] = json!({"kind":"empty"});
    fs::write(&manifest, serde_json::to_vec(&description)?)?;
    assert!(
        !restore()?.status.success(),
        "a library with recorded history cannot be empty"
    );
    fs::write(&manifest, original)?;
    fs::write(&bundle, b"incomplete")?;
    assert!(!restore()?.status.success());
    let blocked = audited(&mut target.command(), &markers)?;
    assert!(
        !blocked.status.success()
            && String::from_utf8_lossy(&blocked.stderr).contains("Complete the knowledge restore")
    );
    fs::write(&bundle, bytes)?;
    // Fail after key invalidation, during derived-link reconciliation. No listener or
    // repository can be published; a retry starts again from the same bundles.
    let mut db = target.db()?;
    let links = format!("rothcold_ws_{}.host_knowledge_link_state", account.simple());
    db.batch_execute(&format!(
        "ALTER TABLE {links} ADD CONSTRAINT stop_restore CHECK (NOT ready) NOT VALID"
    ))
    .map_err(io::Error::other)?;
    assert!(!restore()?.status.success());
    assert!(
        target
            .workspace
            .dir
            .join(".knowledge-restore-required")
            .exists()
    );
    assert!(
        !target
            .workspace
            .dir
            .join(&relative)
            .join("knowledge")
            .join(format!("{library}.git"))
            .exists()
    );
    db.batch_execute(&format!("ALTER TABLE {links} DROP CONSTRAINT stop_restore"))
        .map_err(io::Error::other)?;
    let restored = restore()?;
    assert!(restored.status.success(), "restore failed");
    let indexed: String = db
        .query_one(
            &format!("SELECT commit_id FROM {links} WHERE ready AND library=$1"),
            &[&Uuid::parse_str(&library).map_err(io::Error::other)?],
        )
        .map_err(io::Error::other)?
        .get(0);
    assert_eq!(indexed, commit);
    drop(db);
    let repo = target
        .workspace
        .dir
        .join(&relative)
        .join("knowledge")
        .join(format!("{library}.git"));
    let refs = Command::new("git")
        .env_clear()
        .env("GIT_DIR", repo)
        .args(["for-each-ref", "--format=%(refname)"])
        .output()?;
    assert!(refs.status.success());
    let refs = String::from_utf8_lossy(&refs.stdout);
    assert!(refs.contains(&format!("refs/mimir/pending/{keep}")));
    assert!(!refs.contains(&orphan));
    let (running, addr, ingress, _) = serve(&target)?;
    for key in [USER_KEY, AGENT_KEY] {
        assert!(target.git_auth(key)?.is_empty());
    }
    let mut other = other_owner(addr)?;
    denied(
        &mut other,
        Request::KnowledgeRead {
            library: library.clone(),
            path: "reference.md".into(),
            commit: None,
        },
        ErrorCode::Missing,
    )?;
    drop(other);
    let (mut reader, _, _) = login(addr, pin, PASSWORD)?;
    let Outcome::KnowledgePending { page } = request(
        &mut reader,
        Request::KnowledgePending {
            library: None,
            after: None,
        },
    )?
    else {
        return Err(io::Error::other("expected restored pending items"));
    };
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, keep);
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let Outcome::KnowledgeFile {
            commit: seen,
            text,
            references,
            ..
        } = request(
            &mut reader,
            Request::KnowledgeRead {
                library: library.clone(),
                path: "reference.md".into(),
                commit: None,
            },
        )?
        else {
            return Err(io::Error::other("missing restored file"));
        };
        assert_eq!(seen, commit);
        assert_eq!(text.as_deref(), Some(body.as_str()));
        if let Some(references) = references {
            assert_eq!(references.len(), 1);
            assert_eq!(
                references[0].attachment.as_ref().map(|a| a.id.as_str()),
                Some(attachment.as_str())
            );
            break;
        }
        assert!(Instant::now() < until, "attachment link was not rebuilt");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        integration(
            ingress,
            "knowledge/attachment",
            &token,
            None,
            json!({"library":library,"path":"reference.md","id":attachment})
        )?,
        (200, json!(823741))
    );
    drop((reader, running));

    // Replay the same old dump and files, but the independent ledger now contains the deletion.
    assert!(matches!(
        request(
            &mut owner,
            Request::DeleteAccount {
                password: PasswordChangeSecret::new(PASSWORD.into())
            }
        )?,
        Outcome::AccountDeleted
    ));
    drop((owner, server));
    let deleted = load()?;
    assert!(
        audited(
            deleted.command().args(["knowledge", "restore"]).arg(&stage),
            &markers
        )?
        .status
        .success()
    );
    let (running, addr, ingress, _) = serve(&deleted)?;
    let mut other = other_owner(addr)?;
    assert!(
        matches!(request(&mut other, Request::KnowledgeRead { library: other_library, path: "reference.md".into(), commit: None })?, Outcome::KnowledgeFile {commit, ..} if commit==other_commit)
    );
    assert!(!deleted.workspace.dir.join(relative).exists());
    assert!(
        deleted
            .db()?
            .query(
                "SELECT id FROM rothcold_host.accounts WHERE id=$1",
                &[&account]
            )
            .map_err(io::Error::other)?
            .is_empty()
    );
    for key in [USER_KEY, AGENT_KEY] {
        assert!(deleted.git_auth(key)?.is_empty());
    }
    assert_eq!(
        integration(
            ingress,
            "knowledge",
            &token,
            None,
            json!({"op":"libraries"})
        )?
        .0,
        401
    );
    drop((other, running));
    super::check_host_log(log, &markers)
}

struct LiveGitConnection {
    master: Server,
    _sshd: Server,
    home: PathBuf,
    port: String,
}

impl LiveGitConnection {
    fn tool(home: &Path, name: &str) -> Command {
        let mut command = Command::new(name);
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", home)
            .stdin(Stdio::null());
        command
    }

    fn generate_key(home: &Path, name: &str) -> io::Result<String> {
        assert!(
            Self::tool(home, "ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-C", "synthetic", "-f"])
                .arg(home.join(name))
                .stdout(Stdio::null())
                .status()?
                .success(),
            "fixture ssh-keygen failed"
        );
        fs::read_to_string(home.join(format!("{name}.pub")))
    }

    fn wait_for(child: &mut Server, name: &str, ready: impl Fn() -> bool) -> io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            if let Some(status) = child.0.try_wait()? {
                return Err(io::Error::other(format!("{name} exited: {status}")));
            }
            if ready() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(io::Error::other(format!("{name} was not ready")));
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn start(
        fixture: &Knowledge,
        home: PathBuf,
        host_public: &str,
        user_public: &str,
    ) -> io::Result<Self> {
        disposable_pg_socket()?;
        let sshd = env::var_os("MIMIR_TEST_SSHD")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| io::Error::other("set MIMIR_TEST_SSHD to an absolute sshd path"))?;
        let owner_home = env::var_os("HOME").ok_or_else(|| io::Error::other("HOME is unset"))?;
        // git-auth returns a shell forced command. Only use fixture paths safe in that command.
        assert!(
            [Path::new(BINARY), &fixture.git_socket].iter().all(|path| {
                path.to_str().is_some_and(|path| {
                    path.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
                })
            }),
            "unsafe path for the fixture forced command"
        );
        let entry = fixture.git_auth(user_public.trim())?;
        assert!(entry.starts_with("restrict,command="));
        let keys = home.join("authorized_keys");
        fs::write(&keys, format!("{entry}\n"))?;
        let addr = TcpListener::bind("127.0.0.1:0")?.local_addr()?;
        let port = addr.port().to_string();
        let config = include_str!("../../host-podman/git/sshd_config")
            .replace(
                "Port 2222",
                &format!("Port {port}\nListenAddress 127.0.0.1"),
            )
            .replace(
                "/etc/mimir-git/ssh_host_ed25519_key",
                &home.join("host_key").display().to_string(),
            )
            .replace(
                "AuthorizedKeysFile none",
                &format!("AuthorizedKeysFile {}", keys.display()),
            );
        let config_path = home.join("sshd_config");
        fs::write(
            &config_path,
            config
                .lines()
                .filter(|line| !line.starts_with("AuthorizedKeysCommand"))
                .collect::<Vec<_>>()
                .join("\n"),
        )?;
        let passwd = home.join("passwd");
        fs::write(
            &passwd,
            format!("git:x:1000:1000:Git:{}:/bin/sh\n", home.display()),
        )?;
        let known = home.join("known_hosts");
        fs::write(
            &known,
            format!("[{ip}]:{port} {host_public}", ip = addr.ip()),
        )?;

        // As in the Hosted Knowledge Gateway fixture, give sshd a synthetic, non-root login
        // inside bwrap, without unsharing the runner's already isolated loopback network.
        let mut daemon = Server(
            Self::tool(&home, "bwrap")
                .args([
                    "--unshare-user",
                    "--uid",
                    "1000",
                    "--gid",
                    "1000",
                    "--unshare-pid",
                    "--die-with-parent",
                ])
                .args(["--ro-bind", "/", "/", "--tmpfs"])
                .arg(owner_home)
                .args([
                    "--tmpfs", "/tmp", "--tmpfs", "/run", "--tmpfs", "/etc/ssh", "--dev", "/dev",
                    "--proc", "/proc",
                ])
                .arg("--ro-bind")
                .arg(&passwd)
                .arg("/etc/passwd")
                .arg("--ro-bind")
                .args([&fixture.root, &fixture.root])
                .args(["--ro-bind", BINARY, BINARY, "--"])
                .arg(sshd)
                .args(["-D", "-e", "-o", "LogLevel=ERROR", "-f"])
                .arg(config_path)
                .spawn()?,
        );
        Self::wait_for(&mut daemon, "fixture sshd", || {
            TcpStream::connect(addr).is_ok()
        })?;

        let control = home.join("control");
        let mut master = Server(
            Self::tool(&home, "ssh")
                .args(["-F", "/dev/null", "-MN", "-S"])
                .arg(&control)
                .arg("-i")
                .arg(home.join("user_key"))
                .args([
                    "-o",
                    "IdentityAgent=none",
                    "-o",
                    "IdentitiesOnly=yes",
                    "-o",
                    "BatchMode=yes",
                    "-o",
                    "ConnectTimeout=5",
                    "-o",
                    "StrictHostKeyChecking=yes",
                    "-o",
                    "GlobalKnownHostsFile=/dev/null",
                ])
                .arg("-o")
                .arg(format!("UserKnownHostsFile={}", known.display()))
                .args(["-p", &port, "git@127.0.0.1"])
                .stderr(Stdio::null())
                .spawn()?,
        );
        Self::wait_for(&mut master, "fixture SSH master", || {
            fs::metadata(&control).is_ok_and(|meta| meta.file_type().is_socket())
        })?;
        let connection = Self {
            master,
            _sshd: daemon,
            home,
            port,
        };
        connection.check_master()?;
        Ok(connection)
    }

    fn check_master(&self) -> io::Result<()> {
        let output = Self::tool(&self.home, "ssh")
            .args(["-F", "/dev/null", "-S"])
            .arg(self.home.join("control"))
            .args(["-O", "check", "-p", &self.port, "git@127.0.0.1"])
            .output()?;
        let expected = format!("Master running (pid={})", self.master.0.id());
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stderr).contains(&expected),
            "the original SSH master must still be running"
        );
        Ok(())
    }

    fn read_main(&self, library: &str) -> io::Result<Output> {
        let url = format!("ssh://git@127.0.0.1:{}/{library}.git", self.port);
        // A missing master must not fall back to a new TCP connection.
        Self::tool(&self.home, "git")
            .current_dir(&self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_SSH_VARIANT", "ssh")
            .env("MIMIR_TEST_SSH_CONTROL", self.home.join("control"))
            .env(
                "GIT_SSH_COMMAND",
                "ssh -F /dev/null -S \"$MIMIR_TEST_SSH_CONTROL\" -o ControlMaster=no -o ProxyCommand=false",
            )
            .args(["ls-remote", "--exit-code", &url, "refs/heads/main"])
            .output()
    }
}

#[test]
#[ignore = "requires script/test-host-knowledge disposable PG 17 and network namespace"]
fn deletion_removes_repositories_keys_and_live_git_sessions_of_a_migrated_owner() -> io::Result<()>
{
    let fixture = Knowledge::new("release_deletion")?;
    let ssh_home = fixture.root.join("ssh");
    fs::create_dir(&ssh_home)?;
    let host_public = LiveGitConnection::generate_key(&ssh_home, "host_key")?;
    let user_public = LiveGitConnection::generate_key(&ssh_home, "user_key")?;
    let user_public = user_public.trim();
    fs::write(&fixture.host_keys, &host_public)?;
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
            public_key: user_public.into(),
        },
    )?
    else {
        return Err(io::Error::other("expected a key"));
    };
    let token = agent_with_key(ingress, &mut owner, AGENT_KEY)?;

    let live = LiveGitConnection::start(&fixture, ssh_home, &host_public, user_public)?;
    let out = live.read_main(&library)?;
    assert!(out.status.success(), "Git read on the SSH master failed");
    assert!(String::from_utf8_lossy(&out.stdout).contains("\trefs/heads/main"));

    // Retain the working-copy and both forced-command identity checks.
    let ssh = fixture.ssh_wrapper("user-ssh", user_public)?;
    let url = format!("{GIT_URL}/{library}.git");
    let out = fixture.git(&ssh, &fixture.root, &["clone", "--quiet", &url, "copy"])?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut sessions = Vec::new();
    for key in [user_public, AGENT_KEY] {
        let line = fixture.git_auth(key)?;
        let id = line
            .split_once(" git-serve ")
            .and_then(|(_, rest)| rest.split_once('"'))
            .and_then(|(args, _)| args.rsplit(' ').next())
            .ok_or_else(|| io::Error::other("no fixture forced command"))?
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
    // The next channel on the same authenticated transport reaches Mimir and is denied.
    live.check_master()?;
    let out = live.read_main(&library)?;
    assert!(
        !out.status.success(),
        "deleted account read Git over the original SSH master"
    );
    assert!(out.stdout.is_empty(), "deleted account received Git refs");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Mimir: repository not found"),
        "Mimir must deny the Git command, not the SSH transport"
    );
    live.check_master()?;
    drop(live);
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
    for key in [user_public, AGENT_KEY] {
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
