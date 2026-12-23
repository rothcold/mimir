//! The normal Hosted binary with the knowledge base off (default) and on: capability, Git
//! socket, Noise editing and a real Git working copy against one formal commit.
use super::{BINARY, PASSWORD, USERNAME, Workspace, denied, disposable_pg_socket, login, request};
use rothcold_noise_protocol::v1::{
    AgentPairDecision, KnowledgeDecision, KnowledgePairChoice, KnowledgePendingKind,
    KnowledgeRegionChoice, KnowledgeResolution,
};
use rothcold_noise_protocol::v1::{
    Capability, ErrorCode, KnowledgeCommit, KnowledgeContent, KnowledgeEdit, KnowledgeEntryKind,
    KnowledgeIdentity, KnowledgeImportAction, KnowledgeLibrary, KnowledgeLibraryKind,
    KnowledgeRule, KnowledgeUploadPurpose, Outcome, Reply, Request,
};
use serde_json::json;
use std::{
    io,
    os::unix::fs::{FileTypeExt, PermissionsExt},
    path::Path,
    process::{Command, Output},
};
use uuid::Uuid;

const KNOWLEDGE: &str = "ROTHCOLD_HOST_KNOWLEDGE";
const GIT_URL: &str = "ssh://git@knowledge.fixture.example:2222";
// Synthetic public keys only; no private key is used because the forced command stands in
// for OpenSSH after its public-key check.
const HOST_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFFfA0OACR+mi0OznVXPok57YjiINlBKfyEjvGkSP2cX host";
const USER_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFFfA0OACR+mi0OznVXPok57YjiINlBKfyEjvGkSP2cX synthetic@example";
const AGENT_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEZjjC6fYI5V1irvoywnWCBZYK37kQEuZGJMrGWjpU1j synthetic-agent";

fn saved(outcome: Outcome) -> io::Result<String> {
    match outcome {
        Outcome::KnowledgeSaved { commit, .. } => Ok(commit),
        _ => Err(io::Error::other("expected a saved commit")),
    }
}

fn save(base: Option<&str>, library: &str, text: &str) -> (String, Request) {
    let request = Uuid::new_v4().to_string();
    (
        request.clone(),
        Request::KnowledgeSave {
            request,
            library: library.into(),
            base: base.map(Into::into),
            changes: vec![KnowledgeEdit::Write {
                path: "notes/发布规范.md".into(),
                content: KnowledgeContent::Inline { text: text.into() },
            }],
        },
    )
}

struct Git<'a> {
    root: &'a Path,
    ssh: std::path::PathBuf,
}

impl Git<'_> {
    fn run(&self, cwd: &Path, args: &[&str]) -> io::Result<Output> {
        Command::new("git")
            .current_dir(cwd)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_SSH_COMMAND", &self.ssh)
            .env("GIT_SSH_VARIANT", "ssh")
            .env("GIT_AUTHOR_NAME", "Synthetic")
            .env("GIT_AUTHOR_EMAIL", "synthetic@example.invalid")
            .env("GIT_COMMITTER_NAME", "Synthetic")
            .env("GIT_COMMITTER_EMAIL", "synthetic@example.invalid")
            .args(args)
            .output()
    }
}

#[test]
#[ignore = "requires script/test-host-runtime disposable PG 17 and network namespace"]
fn normal_binary_keeps_knowledge_off_by_default_and_serves_one_formal_commit() -> io::Result<()> {
    use rothcold_host_store::postgres::{Client as PgClient, NoTls};

    let socket = disposable_pg_socket()?;
    let name = format!("runtime_knowledge_{}", Uuid::new_v4().simple());
    let mut root = PgClient::connect(
        &format!("host={socket} user=postgres dbname=postgres sslmode=disable"),
        NoTls,
    )
    .map_err(io::Error::other)?;
    root.batch_execute(&format!("CREATE DATABASE {name}"))
        .map_err(io::Error::other)?;
    let temp = tempfile::tempdir()?;
    let workspace = Workspace {
        binary: BINARY.into(),
        dir: temp.path().join("workspace"),
        dsn: format!("host={socket} user=postgres dbname={name} sslmode=disable"),
    };
    let git_socket = temp.path().join("git.sock");
    let host_keys = temp.path().join("host_keys.pub");
    std::fs::write(&host_keys, format!("{HOST_KEY}\n"))?;
    let configured = |enabled: Option<&str>| {
        let mut command = workspace.command();
        command
            .env("ROTHCOLD_HOST_AGENT_PAIRING", "1")
            .env("ROTHCOLD_HOST_GIT_SOCKET", &git_socket)
            .env("ROTHCOLD_HOST_GIT_URL", GIT_URL)
            .env("ROTHCOLD_HOST_GIT_HOST_KEYS", &host_keys);
        if let Some(enabled) = enabled {
            command.env(KNOWLEDGE, enabled);
        }
        command
    };
    let pin = workspace.pin()?;
    workspace.administer(&["create-account", USERNAME], PASSWORD)?;

    // Default and explicit "0": no capability, no Git socket, no knowledge operation.
    for enabled in [None, Some("0")] {
        let (server, addr, _, _) = workspace.serve_with(configured(enabled))?;
        let (mut owner, _, _) = login(addr, pin, PASSWORD)?;
        let Outcome::Status { capabilities, .. } = request(&mut owner, Request::Status)? else {
            return Err(io::Error::other("expected status"));
        };
        assert!(capabilities.contains(&Capability::AgentPairingV1));
        assert!(!capabilities.contains(&Capability::KnowledgeBaseV1));
        assert!(
            !git_socket.exists(),
            "the Git entry must not listen while disabled"
        );
        denied(
            &mut owner,
            Request::KnowledgeLibraries {},
            ErrorCode::Invalid,
        )?;
        denied(&mut owner, Request::KnowledgeKeys {}, ErrorCode::Invalid)?;
        drop(server);
    }
    // An incomplete opt-in refuses to start rather than running half-enabled.
    let mut incomplete = workspace.command();
    incomplete
        .env(KNOWLEDGE, "1")
        .env("ROTHCOLD_HOST_AGENT_PAIRING", "1");
    let output = incomplete.output()?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("ROTHCOLD_HOST_GIT_SOCKET"));

    let (_server, addr, ingress, _) = workspace.serve_with(configured(Some("1")))?;
    assert!(
        std::fs::symlink_metadata(&git_socket)?
            .file_type()
            .is_socket()
    );
    assert_eq!(
        std::fs::metadata(&git_socket)?.permissions().mode() & 0o777,
        0o660
    );
    let (mut owner, _, _) = login(addr, pin, PASSWORD)?;
    let Outcome::Status { capabilities, .. } = request(&mut owner, Request::Status)? else {
        return Err(io::Error::other("expected status"));
    };
    assert!(capabilities.contains(&Capability::KnowledgeBaseV1));
    // First-upgrade step 1 created exactly one empty global library.
    let Outcome::KnowledgeLibraries { libraries } =
        request(&mut owner, Request::KnowledgeLibraries {})?
    else {
        return Err(io::Error::other("expected libraries"));
    };
    assert_eq!(libraries.len(), 1);
    assert_eq!(libraries[0].kind, KnowledgeLibraryKind::Global);
    assert_eq!(libraries[0].head, None);
    let library = libraries[0].id.clone();
    assert_eq!(
        libraries[0].clone_url,
        format!("{GIT_URL}/{USERNAME}/knowledge-base.git")
    );
    let url = libraries[0].clone_url.clone();

    // One explicit save is one commit; a lost receipt retried with the same ID is the same.
    let (id, first) = save(None, &library, "版本一\n第二行\n");
    let c1 = saved(request(&mut owner, first)?)?;
    let retry = Request::KnowledgeSave {
        request: id,
        library: library.clone(),
        base: None,
        changes: vec![KnowledgeEdit::Write {
            path: "notes/发布规范.md".into(),
            content: KnowledgeContent::Inline {
                text: "版本一\n第二行\n".into(),
            },
        }],
    };
    assert_eq!(saved(request(&mut owner, retry)?)?, c1);

    // A personal key clones and pushes through git-auth and the forced command.
    let Outcome::KnowledgeKeyAdded { key } = request(
        &mut owner,
        Request::KnowledgeAddKey {
            request: Uuid::new_v4().to_string(),
            public_key: USER_KEY.into(),
        },
    )?
    else {
        return Err(io::Error::other("expected key"));
    };
    assert!(key.fingerprint.starts_with("SHA256:"));
    let ssh = temp.path().join("ssh");
    ssh_wrapper(&ssh, &git_socket, USER_KEY)?;
    let git = Git {
        root: temp.path(),
        ssh,
    };
    let out = git.run(temp.path(), &["clone", "--quiet", &url, "copy"])?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let copy = temp.path().join("copy");
    assert_eq!(
        std::fs::read_to_string(copy.join("notes/发布规范.md"))?,
        "版本一\n第二行\n"
    );
    let head = git.run(&copy, &["rev-parse", "HEAD"])?;
    assert_eq!(String::from_utf8_lossy(&head.stdout).trim(), c1);

    std::fs::write(copy.join("notes/发布规范.md"), "版本一\n本地修改\n")?;
    for args in [
        &["commit", "-qam", "local"][..],
        &["push", "--quiet", "origin", "main"],
    ] {
        let out = git.run(&copy, args)?;
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let pushed = git.run(&copy, &["rev-parse", "HEAD"])?;
    let c2 = String::from_utf8_lossy(&pushed.stdout).trim().to_owned();
    let by_id = git.run(
        &copy,
        &["ls-remote", &format!("{GIT_URL}/{library}.git"), "HEAD"],
    )?;
    assert!(by_id.status.success());
    assert!(String::from_utf8_lossy(&by_id.stdout).starts_with(&c2));
    let Outcome::KnowledgeLibraries { libraries } =
        request(&mut owner, Request::KnowledgeLibraries {})?
    else {
        return Err(io::Error::other("expected libraries"));
    };
    assert_eq!(libraries[0].head.as_deref(), Some(c2.as_str()));
    let Outcome::KnowledgeLog { page, .. } = request(
        &mut owner,
        Request::KnowledgeLog {
            library: library.clone(),
            path: None,
            after: None,
        },
    )?
    else {
        return Err(io::Error::other("expected log"));
    };
    assert_eq!(page.items[0].id, c2);
    assert!(matches!(
        page.items[0].pusher.as_ref().map(|p| p.kind),
        Some(KnowledgeIdentity::User)
    ));

    // A stale editor save on the same line cannot overwrite the newer commit. It also adds a
    // second file that does not conflict.
    let stale = Request::KnowledgeSave {
        request: Uuid::new_v4().to_string(),
        library: library.clone(),
        base: Some(c1.clone()),
        changes: vec![
            KnowledgeEdit::Write {
                path: "notes/发布规范.md".into(),
                content: KnowledgeContent::Inline {
                    text: "版本一\n编辑器修改\n".into(),
                },
            },
            KnowledgeEdit::Write {
                path: "notes/other.md".into(),
                content: KnowledgeContent::Inline {
                    text: "自动合入\n".into(),
                },
            },
        ],
    };
    let Outcome::KnowledgeNeedsResolution { pending, .. } = request(&mut owner, stale)? else {
        return Err(io::Error::other("expected a pending conflict"));
    };
    let Outcome::KnowledgeLibraries { libraries } =
        request(&mut owner, Request::KnowledgeLibraries {})?
    else {
        return Err(io::Error::other("expected libraries"));
    };
    assert_eq!(libraries[0].head.as_deref(), Some(c2.as_str()));
    let Outcome::KnowledgePending { page } = request(
        &mut owner,
        Request::KnowledgePending {
            library: None,
            after: None,
        },
    )?
    else {
        return Err(io::Error::other("expected pending"));
    };
    assert_eq!(page.items.len(), 1);
    resolve_publish_and_race(addr, pin, &mut owner, &library, &pending, &c2)?;
    let Outcome::KnowledgeLibraries { libraries } =
        request(&mut owner, Request::KnowledgeLibraries {})?
    else {
        return Err(io::Error::other("expected libraries"));
    };
    let c2 = libraries[0]
        .head
        .clone()
        .ok_or_else(|| io::Error::other("no head"))?;
    let c2 = publish_in_order(addr, pin, &mut owner, &library, &c2)?;
    let c2 = stale_preview_is_refused(&git, &copy, &mut owner, &library, &c2)?;

    // An invalid push is rejected whole and leaves the formal branch unchanged.
    std::fs::write(copy.join("image.bin"), b"GIF89a\0\x01\0")?;
    for args in [&["add", "image.bin"][..], &["commit", "-qm", "binary"]] {
        assert!(git.run(&copy, args)?.status.success());
    }
    let out = git.run(&copy, &["push", "origin", "main"])?;
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Mimir: binary content image.bin"));
    let Outcome::KnowledgeLibraries { libraries } =
        request(&mut owner, Request::KnowledgeLibraries {})?
    else {
        return Err(io::Error::other("expected libraries"));
    };
    assert_eq!(libraries[0].head.as_deref(), Some(c2.as_str()));
    agent_proposal_races(
        (addr, pin, ingress),
        &workspace.dsn,
        &mut owner,
        (&git_socket, temp.path()),
        &library,
    )
}

/// Review finding: a preview made before a Git push to main is refused with `conflict`, main
/// stays at the pushed commit, and a new preview asks for the expired region choice again.
/// Returns the new formal commit.
fn stale_preview_is_refused(
    git: &Git<'_>,
    copy: &Path,
    owner: &mut super::Client,
    library: &str,
    head: &str,
) -> io::Result<String> {
    let write = |base: &str, text: &str| Request::KnowledgeSave {
        request: Uuid::new_v4().to_string(),
        library: library.into(),
        base: Some(base.into()),
        changes: vec![KnowledgeEdit::Write {
            path: "notes/stale.md".into(),
            content: KnowledgeContent::Inline { text: text.into() },
        }],
    };
    let current = saved(request(owner, write(head, "所有者\n"))?)?;
    let Outcome::KnowledgeNeedsResolution { pending: id, .. } =
        request(owner, write(head, "编辑器\n"))?
    else {
        return Err(io::Error::other("expected a pending conflict"));
    };
    let choose = Request::KnowledgeResolveFile {
        id: id.clone(),
        path: "notes/stale.md".into(),
        current: current.clone(),
        resolution: KnowledgeResolution::Regions {
            choices: vec![KnowledgeRegionChoice::Candidate],
        },
    };
    assert!(matches!(request(owner, choose)?, Outcome::Ok));
    let old = preview(owner, &id)?;

    // The owner's own working copy pushes an unrelated file to main after the preview; the
    // conflict on notes/stale.md stays.
    let out = git.run(copy, &["pull", "--quiet", "--no-rebase", "origin", "main"])?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::fs::write(copy.join("notes/pushed.md"), "推送\n")?;
    for args in [
        &["add", "notes/pushed.md"][..],
        &["commit", "-qm", "pushed after the preview"],
        &["push", "--quiet", "origin", "main"],
    ] {
        let out = git.run(copy, args)?;
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let out = git.run(copy, &["rev-parse", "HEAD"])?;
    let pushed = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let publish = Request::KnowledgePublishResolution {
        request: Uuid::new_v4().to_string(),
        id: id.clone(),
        current: current.clone(),
        preview: old,
    };
    denied(owner, publish, ErrorCode::Conflict)?;
    let Outcome::KnowledgeLibraries { libraries } = request(owner, Request::KnowledgeLibraries {})?
    else {
        return Err(io::Error::other("expected libraries"));
    };
    assert_eq!(libraries[0].head.as_deref(), Some(pushed.as_str()));
    // The region choice was made on the older main: a new preview asks to review it again.
    denied(
        owner,
        Request::KnowledgeConflictPreview { id: id.clone() },
        ErrorCode::Conflict,
    )?;
    assert!(matches!(
        request(owner, Request::KnowledgeDismiss { id })?,
        Outcome::Ok
    ));
    Ok(pushed)
}

/// The forced-command stand-in for OpenSSH, with `key` as the authenticated public key.
fn ssh_wrapper(path: &Path, git_socket: &Path, key: &str) -> io::Result<()> {
    forced_command(path, git_socket, key, "exec $cmd")
}

/// Like `ssh_wrapper`, but the connection drops after the server's ref advertisement, as when
/// a push reaches the server and its reply is lost on the way back.
fn reply_losing_ssh_wrapper(path: &Path, git_socket: &Path, key: &str) -> io::Result<()> {
    forced_command(
        path,
        git_socket,
        key,
        "cut_reply() {\n    while len=$(dd bs=1 count=4 2>/dev/null) && [ ${#len} -eq 4 ]; do\n        printf %s \"$len\"\n        [ \"$len\" = 0000 ] && { cat >/dev/null; return 1; }\n        dd bs=1 count=$((0x$len - 4)) 2>/dev/null\n    done\n}\n$cmd | cut_reply",
    )
}

fn forced_command(path: &Path, git_socket: &Path, key: &str, run: &str) -> io::Result<()> {
    let algorithm_and_key: Vec<&str> = key.split(' ').collect();
    std::fs::write(
        path,
        format!(
            "#!/bin/sh\nfor last; do :; done\nline=$(\"{binary}\" git-auth \"{socket}\" {alg} {key})\n[ -n \"$line\" ] || {{ echo 'Permission denied (publickey).' >&2; exit 255; }}\ncmd=${{line#*command=\\\"}}\ncmd=${{cmd%%\\\"*}}\nexport SSH_ORIGINAL_COMMAND=\"$last\"\n{run}\n",
            binary = BINARY,
            socket = git_socket.display(),
            alg = algorithm_and_key[0],
            key = algorithm_and_key[1],
        ),
    )?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

/// A synthetic `ssh-ed25519` public key of 32 random bytes. No private key exists: the
/// forced-command stand-in replaces OpenSSH's signature check.
fn synthetic_key(comment: &str) -> String {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let point = [Uuid::new_v4().into_bytes(), Uuid::new_v4().into_bytes()].concat();
    let mut blob = Vec::new();
    for part in [&b"ssh-ed25519"[..], &point] {
        blob.extend_from_slice(&(part.len() as u32).to_be_bytes());
        blob.extend_from_slice(part);
    }
    format!("ssh-ed25519 {} {comment}", STANDARD.encode(blob))
}

/// The normal Hosted binary with the knowledge base and Agent pairing on, over its own
/// disposable database, with one owner account.
struct KnowledgeHost {
    temp: tempfile::TempDir,
    workspace: Workspace,
    git_socket: std::path::PathBuf,
    pin: super::Key,
}

impl KnowledgeHost {
    fn new() -> io::Result<Self> {
        use rothcold_host_store::postgres::{Client as PgClient, NoTls};

        let socket = disposable_pg_socket()?;
        let name = format!("runtime_knowledge_{}", Uuid::new_v4().simple());
        PgClient::connect(
            &format!("host={socket} user=postgres dbname=postgres sslmode=disable"),
            NoTls,
        )
        .and_then(|mut root| root.batch_execute(&format!("CREATE DATABASE {name}")))
        .map_err(io::Error::other)?;
        let temp = tempfile::tempdir()?;
        let workspace = Workspace {
            binary: BINARY.into(),
            dir: temp.path().join("workspace"),
            dsn: format!("host={socket} user=postgres dbname={name} sslmode=disable"),
        };
        std::fs::write(temp.path().join("host_keys.pub"), format!("{HOST_KEY}\n"))?;
        let pin = workspace.pin()?;
        workspace.administer(&["create-account", USERNAME], PASSWORD)?;
        Ok(Self {
            git_socket: temp.path().join("git.sock"),
            temp,
            workspace,
            pin,
        })
    }

    /// Starts the server, or starts it again over the same database and data directory.
    /// Returns the native Noise and integration addresses.
    fn serve(&self) -> io::Result<(super::Server, std::net::SocketAddr, std::net::SocketAddr)> {
        self.serve_with(|_| {})
    }

    fn serve_with(
        &self,
        configure: impl FnOnce(&mut Command),
    ) -> io::Result<(super::Server, std::net::SocketAddr, std::net::SocketAddr)> {
        let mut command = self.workspace.command();
        command
            .env(KNOWLEDGE, "1")
            .env("ROTHCOLD_HOST_AGENT_PAIRING", "1")
            .env("ROTHCOLD_HOST_GIT_SOCKET", &self.git_socket)
            .env("ROTHCOLD_HOST_GIT_URL", GIT_URL)
            .env(
                "ROTHCOLD_HOST_GIT_HOST_KEYS",
                self.temp.path().join("host_keys.pub"),
            );
        configure(&mut command);
        let (server, addr, ingress, _) = self.workspace.serve_with(command)?;
        Ok((server, addr, ingress))
    }

    /// A Git client that authenticates with `key` through `git-auth` and the forced command.
    fn git(&self, name: &str, key: &str) -> io::Result<Git<'_>> {
        let ssh = self.temp.path().join(name);
        ssh_wrapper(&ssh, &self.git_socket, key)?;
        Ok(Git {
            root: self.temp.path(),
            ssh,
        })
    }

    fn clone_url(library: &str) -> String {
        format!("{GIT_URL}/{library}.git")
    }
}

impl Git<'_> {
    /// Runs a command that must succeed and returns its trimmed standard output.
    fn ok(&self, cwd: &Path, args: &[&str]) -> io::Result<String> {
        let out = self.run(cwd, args)?;
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }
}

fn libraries(owner: &mut super::Client) -> io::Result<Vec<KnowledgeLibrary>> {
    match request(owner, Request::KnowledgeLibraries {})? {
        Outcome::KnowledgeLibraries { libraries } => Ok(libraries),
        _ => Err(io::Error::other("expected libraries")),
    }
}

fn global_library(owner: &mut super::Client) -> io::Result<String> {
    libraries(owner)?
        .into_iter()
        .find(|l| l.kind == KnowledgeLibraryKind::Global)
        .map(|l| l.id)
        .ok_or_else(|| io::Error::other("no global library"))
}

fn library_head(owner: &mut super::Client, library: &str) -> io::Result<Option<String>> {
    libraries(owner)?
        .into_iter()
        .find(|l| l.id == library)
        .map(|l| l.head)
        .ok_or_else(|| io::Error::other("no such library"))
}

fn write(path: &str, text: &str) -> KnowledgeEdit {
    KnowledgeEdit::Write {
        path: path.into(),
        content: KnowledgeContent::Inline { text: text.into() },
    }
}

fn edit(library: &str, base: Option<&str>, changes: Vec<KnowledgeEdit>) -> Request {
    Request::KnowledgeSave {
        request: Uuid::new_v4().to_string(),
        library: library.into(),
        base: base.map(Into::into),
        changes,
    }
}

fn read(library: &str, path: &str, commit: Option<&str>) -> Request {
    Request::KnowledgeRead {
        library: library.into(),
        path: path.into(),
        commit: commit.map(Into::into),
    }
}

fn log(owner: &mut super::Client, library: &str) -> io::Result<Vec<KnowledgeCommit>> {
    let query = Request::KnowledgeLog {
        library: library.into(),
        path: None,
        after: None,
    };
    match request(owner, query)? {
        Outcome::KnowledgeLog { page, .. } => Ok(page.items),
        _ => Err(io::Error::other("expected log")),
    }
}

/// Uploads `data` for `library` and returns the staged upload or attachment ID.
pub(super) fn upload(
    owner: &mut super::Client,
    library: &str,
    purpose: KnowledgeUploadPurpose,
    filename: &str,
    data: &[u8],
) -> io::Result<String> {
    let start = Request::KnowledgeUpload {
        library: library.into(),
        purpose,
        filename: filename.into(),
        size: data.len() as u64,
        mime: None,
    };
    match owner.upload_request(&start, data)? {
        Reply::UploadComplete { attachment } => Ok(attachment.id),
        _ => Err(io::Error::other("expected a completed upload")),
    }
}

fn field(value: &serde_json::Value, name: &str) -> io::Result<String> {
    value[name]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other(format!("missing {name}: {value}")))
}

/// A newly paired Agent set up as the Gateway does it: pairing with a new Agent library, hello
/// on the live connection, the key request on a poll, then registration. Returns the proposals
/// prefix, which the Agent learns from the libraries result alone, and its integration token.
fn paired_agent(
    ingress: std::net::SocketAddr,
    owner: &mut super::Client,
    dsn: &str,
) -> io::Result<(String, String)> {
    let agent = pair_agent(ingress, owner, dsn, AGENT_KEY)?;
    let libraries = json!({"op":"libraries"});
    let (_, libraries) = super::integration(ingress, "knowledge", &agent.token, None, libraries)?;
    let global = libraries["libraries"]
        .as_array()
        .and_then(|all| all.iter().find(|l| l["kind"] == "global"))
        .ok_or_else(|| io::Error::other(format!("no global library: {libraries}")))?;
    let prefix = field(global, "branch_prefix")?;
    assert!(prefix.starts_with("refs/heads/proposals/") && prefix.ends_with('/'));
    Ok((agent.token, prefix))
}

/// A paired Agent's integration token and its current consumer connection.
struct Paired {
    token: String,
    connection: String,
    key_request: String,
}

/// The next key request row on this connection's polls: `(request_id, reason)`.
fn key_request(
    ingress: std::net::SocketAddr,
    token: &str,
    connection: &str,
) -> io::Result<Option<(String, String)>> {
    // The key request arrives on a poll, possibly after a profile sync.
    for _ in 0..5 {
        let claim = json!({"backend":"hermes"});
        let (_, poll) = super::integration(ingress, "claim", token, Some(connection), claim)?;
        if poll["knowledge_key"] == json!(true) {
            return Ok(Some((field(&poll, "request_id")?, field(&poll, "reason")?)));
        }
    }
    Ok(None)
}

/// Pairs a new Agent with a new Agent library and registers `key` as its Git key.
fn pair_agent(
    ingress: std::net::SocketAddr,
    owner: &mut super::Client,
    dsn: &str,
    key: &str,
) -> io::Result<Paired> {
    use rothcold_host_store::postgres::{Client as PgClient, NoTls};

    let start = json!({"platform":"hermes","instance_name":"Knowledge Gateway"});
    let (code, pair) = super::connector(ingress, "/pair/v1/start", None, None, start)?;
    assert_eq!(code, 200);
    let user_code = field(&pair, "user_code")?;
    let Outcome::AgentPairPreview { generation, .. } = request(
        owner,
        Request::AgentPairPreview {
            user_code: user_code.clone(),
        },
    )?
    else {
        return Err(io::Error::other("expected a pairing preview"));
    };
    let decide = Request::AgentPairDecide {
        user_code,
        generation,
        decision: AgentPairDecision::Allow,
        library: Some(KnowledgePairChoice::New),
    };
    assert!(matches!(request(owner, decide)?, Outcome::Ok));
    // The isolated test advances the persisted poll deadline, not the production clock.
    PgClient::connect(dsn, NoTls)
        .and_then(|mut db| db.execute("UPDATE rothcold_host.agent_pairs SET next_poll=0", &[]))
        .map_err(io::Error::other)?;
    let device = field(&pair, "device_code")?;
    let (_, poll) = super::connector(ingress, "/pair/v1/poll", Some(&device), None, json!({}))?;
    let token = field(&poll, "integration_token")?;
    let (code, connected) = super::integration(ingress, "connect", &token, None, json!({}))?;
    assert_eq!(code, 200);
    let connection = field(&connected, "connection")?;
    let hello = json!({"op":"hello","features":["knowledge_v1"]});
    let (code, hello) = super::integration(ingress, "knowledge", &token, Some(&connection), hello)?;
    assert_eq!((code, &hello["enabled"]), (200, &json!(true)), "{hello}");
    let (key_request, _) = key_request(ingress, &token, &connection)?
        .ok_or_else(|| io::Error::other("no key request"))?;
    let register = json!({"op":"register_key","request_id":key_request,"public_key":key});
    let (_, registered) = super::integration(ingress, "knowledge", &token, None, register)?;
    assert_eq!(registered["status"], "ok", "{registered}");
    Ok(Paired {
        token,
        connection,
        key_request,
    })
}

/// Review findings: two devices deciding one proposal, and the Agent updating its proposal
/// while the owner approves it, never leave main moved for a decision that failed.
fn agent_proposal_races(
    (addr, pin, ingress): (std::net::SocketAddr, super::Key, std::net::SocketAddr),
    dsn: &str,
    owner: &mut super::Client,
    (git_socket, root): (&Path, &Path),
    library: &str,
) -> io::Result<()> {
    let (token, prefix) = paired_agent(ingress, owner, dsn)?;
    let ssh = root.join("agent-ssh");
    ssh_wrapper(&ssh, git_socket, AGENT_KEY)?;
    let agent = Git { root, ssh };
    let url = format!("{GIT_URL}/{library}.git");
    let out = agent.run(root, &["clone", "--quiet", &url, "agent-copy"])?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let copy = root.join("agent-copy");
    let commit = |name: &str| -> io::Result<String> {
        std::fs::write(copy.join(name), format!("{name}\n"))?;
        for args in [&["add", name][..], &["commit", "-qm", name]] {
            assert!(agent.run(&copy, args)?.status.success());
        }
        let out = agent.run(&copy, &["rev-parse", "HEAD"])?;
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    let push = |name: &str| {
        let refspec = format!("HEAD:{prefix}{name}");
        agent.run(&copy, &["push", "--quiet", "origin", &refspec])
    };
    let proposals = |owner: &mut super::Client| -> io::Result<Vec<String>> {
        let Outcome::KnowledgePending { page } = request(
            owner,
            Request::KnowledgePending {
                library: Some(library.into()),
                after: None,
            },
        )?
        else {
            return Err(io::Error::other("expected pending"));
        };
        Ok(page
            .items
            .into_iter()
            .filter(|i| i.kind == KnowledgePendingKind::Proposal)
            .map(|i| i.id)
            .collect())
    };
    let review = |owner: &mut super::Client, id: &str| -> io::Result<(String, String)> {
        match request(owner, Request::KnowledgeProposal { id: id.into() })? {
            Outcome::KnowledgeProposal {
                proposal, current, ..
            } => Ok((proposal, current)),
            _ => Err(io::Error::other("expected a proposal")),
        }
    };
    let head = |owner: &mut super::Client| -> io::Result<Option<String>> {
        let Outcome::KnowledgeLibraries { libraries } =
            request(owner, Request::KnowledgeLibraries {})?
        else {
            return Err(io::Error::other("expected libraries"));
        };
        Ok(libraries
            .into_iter()
            .find(|l| l.id == library)
            .and_then(|l| l.head))
    };
    let decide = |id: &str, (proposal, current): &(String, String), approve: bool| {
        Request::KnowledgeDecideProposal {
            request: Uuid::new_v4().to_string(),
            id: id.into(),
            proposal: proposal.clone(),
            current: current.clone(),
            decision: if approve {
                KnowledgeDecision::Approve
            } else {
                KnowledgeDecision::Reject
            },
        }
    };
    let saved_commit = |result: std::thread::Result<io::Result<_>>| match result {
        Ok(Ok(Ok(Outcome::KnowledgeSaved { commit, .. }))) => Some(commit),
        _ => None,
    };

    // Both devices review the same candidate and approve with different request IDs.
    let (mut other, _, _) = login(addr, pin, PASSWORD)?;
    let candidate = commit("approve-once.md")?;
    assert!(push("approve-once")?.status.success());
    let [id] = &proposals(owner)?[..] else {
        return Err(io::Error::other("expected a proposal for both devices"));
    };
    let reviewed = review(owner, id)?;
    assert_eq!(reviewed.0, candidate);
    assert_eq!(review(&mut other, id)?, reviewed);
    let start = std::sync::Barrier::new(2);
    let approve = |device: &mut super::Client| -> io::Result<Option<String>> {
        let request = decide(id, &reviewed, true);
        start.wait();
        match device.exchange(&request)? {
            Ok(Outcome::KnowledgeSaved { commit, .. }) => Ok(Some(commit)),
            Err(Reply::Error {
                code: ErrorCode::Conflict,
                ..
            }) => Ok(None),
            _ => Err(io::Error::other("unexpected concurrent approval response")),
        }
    };
    let (left, right) = std::thread::scope(|scope| {
        let first = scope.spawn(|| approve(owner));
        let second = approve(&mut other);
        (first.join(), second)
    });
    let published = match (
        left.map_err(|_| io::Error::other("approval panicked"))??,
        right?,
    ) {
        (Some(commit), None) | (None, Some(commit)) => commit,
        _ => return Err(io::Error::other("expected exactly one successful approval")),
    };
    assert_eq!(head(owner)?, Some(published.clone()));
    let history = log(&mut other, library)?;
    // The proposal descends directly from main, so approval fast-forwards once.
    assert_eq!(published, candidate);
    assert_eq!(history[0].id, published);
    assert_eq!(history[0].parents, [reviewed.1]);
    assert!(proposals(owner)?.is_empty());

    // Approve and reject at once from two devices: exactly one wins.
    let first = commit("agent-one.md")?;
    assert!(push("one")?.status.success());
    let [id] = &proposals(owner)?[..] else {
        return Err(io::Error::other("expected one proposal"));
    };
    let reviewed = review(owner, id)?;
    assert_eq!(reviewed.0, first);
    let (approved, rejected) = std::thread::scope(|scope| {
        let approving = scope.spawn(|| owner.exchange(&decide(id, &reviewed, true)));
        let rejecting = scope.spawn(|| other.exchange(&decide(id, &reviewed, false)));
        (approving.join(), rejecting.join())
    });
    let approved = saved_commit(approved);
    let rejected = matches!(rejected, Ok(Ok(Ok(Outcome::Ok))));
    assert!(approved.is_some() != rejected, "exactly one decision wins");
    let expected = approved.unwrap_or_else(|| reviewed.1.clone());
    assert_eq!(head(owner)?.as_deref(), Some(expected.as_str()));
    assert!(proposals(owner)?.is_empty());

    // The update and approval race below, one step at a time so that both orders run every
    // time. The owner approves first: main is the reviewed merge, and the Agent's later update
    // waits as one new proposal for the new commit.
    // Only the proposal references these staged bytes. The working copy and proposal must
    // not grant an attachment read before the formal tree includes the link.
    let attachment = upload(
        owner,
        library,
        KnowledgeUploadPurpose::Attachment,
        "sample.txt",
        b"314159",
    )?;
    let link = format!("mimir://attachment/{attachment}\n");
    std::fs::write(copy.join("linked.md"), &link)?;
    agent.ok(&copy, &["add", "linked.md"])?;
    let get_bytes = || {
        super::integration(
            ingress,
            "knowledge/attachment",
            &token,
            None,
            json!({"library":library,"path":"linked.md","id":attachment}),
        )
    };
    let proposed = commit("agent-ordered.md")?;
    assert!(push("ordered")?.status.success());
    let [id] = &proposals(owner)?[..] else {
        return Err(io::Error::other("expected one proposal"));
    };
    let Outcome::KnowledgeProposal {
        proposal,
        current,
        result: Some(result),
        ..
    } = request(owner, Request::KnowledgeProposal { id: id.clone() })?
    else {
        return Err(io::Error::other("expected a proposal that merges"));
    };
    assert_eq!(proposal, proposed);
    assert_eq!(get_bytes()?, (403, json!({"status":"forbidden"})));
    let approved = saved(request(owner, decide(id, &(proposal, current), true))?)?;
    assert_eq!(approved, result);
    assert_eq!(get_bytes()?, (200, json!(314159)));
    assert_eq!(super::super::download(owner, attachment.clone()), b"314159");
    let update = commit("agent-after-approval.md")?;
    assert!(push("ordered")?.status.success());
    assert_eq!(head(owner)?.as_deref(), Some(result.as_str()));
    let [id] = &proposals(owner)?[..] else {
        return Err(io::Error::other("expected the updated proposal"));
    };
    let reviewed = review(owner, id)?;
    assert_eq!(reviewed.0, update);
    // The Agent updates first, after the owner's review: approving the reviewed pair is
    // refused, main does not move, and one open proposal shows the new commit.
    let update = commit("agent-after-review.md")?;
    assert!(push("ordered")?.status.success());
    denied(owner, decide(id, &reviewed, true), ErrorCode::Conflict)?;
    assert_eq!(head(owner)?.as_deref(), Some(result.as_str()));
    let [id] = &proposals(owner)?[..] else {
        return Err(io::Error::other("expected the updated proposal"));
    };
    let reviewed = review(owner, id)?;
    assert_eq!(reviewed.0, update);
    // The race below starts with no open proposal.
    assert!(matches!(
        request(owner, decide(id, &reviewed, false))?,
        Outcome::Ok
    ));

    // The Agent updates its proposal while the owner approves the reviewed commit.
    let second = commit("agent-two.md")?;
    assert!(push("two")?.status.success());
    let [id] = &proposals(owner)?[..] else {
        return Err(io::Error::other("expected one proposal"));
    };
    let reviewed = review(owner, id)?;
    assert_eq!(reviewed.0, second);
    let third = commit("agent-three.md")?;
    let (approved, pushed) = std::thread::scope(|scope| {
        let approving = scope.spawn(|| owner.exchange(&decide(id, &reviewed, true)));
        let pushing = scope.spawn(|| push("two"));
        (approving.join(), pushing.join())
    });
    let approved = saved_commit(approved);
    // A failed approval never moved main; a successful one moved it to the reviewed merge.
    let expected = approved.unwrap_or_else(|| reviewed.1.clone());
    assert_eq!(head(owner)?.as_deref(), Some(expected.as_str()));
    // An accepted update waits as one new proposal for the new commit.
    let pushed = matches!(pushed, Ok(Ok(out)) if out.status.success());
    let open = proposals(owner)?;
    if pushed {
        let [id] = &open[..] else {
            return Err(io::Error::other("expected the updated proposal"));
        };
        assert_eq!(review(owner, id)?.0, third);
    } else {
        assert!(open.is_empty());
    }
    Ok(())
}

fn changed(
    owner: &mut super::Client,
    library: &str,
    base: &str,
    head: &str,
) -> io::Result<Vec<String>> {
    let Outcome::KnowledgeChanges { page, .. } = request(
        owner,
        Request::KnowledgeChanges {
            library: library.into(),
            base: base.into(),
            head: head.into(),
            after: None,
        },
    )?
    else {
        return Err(io::Error::other("expected changes"));
    };
    let mut paths: Vec<String> = page.items.into_iter().map(|c| c.path).collect();
    paths.sort();
    Ok(paths)
}

fn preview(owner: &mut super::Client, id: &str) -> io::Result<String> {
    match request(owner, Request::KnowledgeConflictPreview { id: id.into() })? {
        Outcome::KnowledgeConflictPreview { preview, .. } => Ok(preview),
        _ => Err(io::Error::other("expected a preview")),
    }
}

fn regions(choice: KnowledgeRegionChoice, id: &str, current: &str) -> Request {
    Request::KnowledgeResolveFile {
        id: id.into(),
        path: "notes/发布规范.md".into(),
        current: current.into(),
        resolution: KnowledgeResolution::Regions {
            choices: vec![choice],
        },
    }
}

/// Review findings: choices bind the formal commit the owner saw, the preview shows every file
/// publishing changes, publishing binds the draft the owner saw, and neither a draft save nor a
/// dismissal racing a publish from another device lets main move to an unreviewed tree.
fn resolve_publish_and_race(
    addr: std::net::SocketAddr,
    pin: super::Key,
    owner: &mut super::Client,
    library: &str,
    id: &str,
    current: &str,
) -> io::Result<()> {
    let Outcome::KnowledgeConflictFile {
        regions: found,
        current: computed,
        ..
    } = request(
        owner,
        Request::KnowledgeConflictFile {
            id: id.into(),
            path: "notes/发布规范.md".into(),
        },
    )?
    else {
        return Err(io::Error::other("expected a conflict file"));
    };
    assert_eq!(found.len(), 1);
    assert_eq!(computed, current);
    // Choices made against another formal commit would apply to other regions.
    denied(
        owner,
        regions(KnowledgeRegionChoice::Current, id, &"1".repeat(40)),
        ErrorCode::Conflict,
    )?;
    assert!(matches!(
        request(owner, regions(KnowledgeRegionChoice::Current, id, current))?,
        Outcome::Ok
    ));
    let first = preview(owner, id)?;
    assert_eq!(
        changed(owner, library, current, &first)?,
        ["notes/other.md"]
    );

    // Another device changes the draft after the owner's preview.
    let (mut other, _, _) = login(addr, pin, PASSWORD)?;
    assert!(matches!(
        request(
            &mut other,
            regions(KnowledgeRegionChoice::Candidate, id, current)
        )?,
        Outcome::Ok
    ));
    let publish = |preview: &str| Request::KnowledgePublishResolution {
        request: Uuid::new_v4().to_string(),
        id: id.into(),
        current: current.into(),
        preview: preview.into(),
    };
    denied(owner, publish(&first), ErrorCode::Conflict)?;
    let second = preview(owner, id)?;
    assert_eq!(
        changed(owner, library, current, &second)?,
        ["notes/other.md", "notes/发布规范.md"]
    );
    let head = |owner: &mut super::Client| -> io::Result<Option<String>> {
        let Outcome::KnowledgeLibraries { libraries } =
            request(owner, Request::KnowledgeLibraries {})?
        else {
            return Err(io::Error::other("expected libraries"));
        };
        Ok(libraries[0].head.clone())
    };

    // Another device saves a different draft while the owner publishes the reviewed one.
    let (published, saved) = std::thread::scope(|scope| {
        let publishing = scope.spawn(|| owner.exchange(&publish(&second)));
        let saving =
            scope.spawn(|| other.exchange(&regions(KnowledgeRegionChoice::Current, id, current)));
        (publishing.join(), saving.join())
    });
    let published = matches!(published, Ok(Ok(Ok(Outcome::KnowledgeSaved { .. }))));
    let saved = matches!(saved, Ok(Ok(Ok(Outcome::Ok))));
    assert!(published != saved, "exactly one write wins");
    if published {
        assert_eq!(head(owner)?.as_deref(), Some(second.as_str()));
        return Ok(());
    }
    assert_eq!(head(owner)?.as_deref(), Some(current));
    let third = preview(owner, id)?;
    assert_eq!(
        changed(owner, library, current, &third)?,
        ["notes/other.md"]
    );

    // Publish and dismiss at once from two devices.
    let (published, dismissed) = std::thread::scope(|scope| {
        let publishing = scope.spawn(|| owner.exchange(&publish(&third)));
        let dismissing =
            scope.spawn(|| other.exchange(&Request::KnowledgeDismiss { id: id.into() }));
        (publishing.join(), dismissing.join())
    });
    let published = matches!(published, Ok(Ok(Ok(Outcome::KnowledgeSaved { .. }))));
    let dismissed = matches!(dismissed, Ok(Ok(Ok(Outcome::Ok))));
    assert!(published != dismissed, "exactly one decision wins");
    let expected = if published { third.as_str() } else { current };
    assert_eq!(head(owner)?.as_deref(), Some(expected));
    Ok(())
}

/// The publish races of `resolve_publish_and_race`, one step at a time so that every order runs
/// every time (a draft save before the publish is checked there). A dismissal from another
/// device before the publish, and a draft save or a dismissal after it, are refused with
/// `conflict`; main moves only to the reviewed preview. Returns the new formal commit.
fn publish_in_order(
    addr: std::net::SocketAddr,
    pin: super::Key,
    owner: &mut super::Client,
    library: &str,
    base: &str,
) -> io::Result<String> {
    // The owner saves a new main; two edits made on the older main conflict with it.
    let current = saved(request(
        owner,
        save(Some(base), library, "版本一\n所有者\n").1,
    )?)?;
    let conflict = |owner: &mut super::Client, text: &str| -> io::Result<String> {
        match request(owner, save(Some(base), library, text).1)? {
            Outcome::KnowledgeNeedsResolution { pending, .. } => Ok(pending),
            _ => Err(io::Error::other("expected a pending conflict")),
        }
    };
    let dismissed = conflict(owner, "版本一\n先忽略\n")?;
    let published = conflict(owner, "版本一\n先发布\n")?;
    let publish = |id: &str, preview: &str| Request::KnowledgePublishResolution {
        request: Uuid::new_v4().to_string(),
        id: id.into(),
        current: current.clone(),
        preview: preview.into(),
    };
    let head = |owner: &mut super::Client| -> io::Result<Option<String>> {
        let Outcome::KnowledgeLibraries { libraries } =
            request(owner, Request::KnowledgeLibraries {})?
        else {
            return Err(io::Error::other("expected libraries"));
        };
        Ok(libraries[0].head.clone())
    };
    let (mut other, _, _) = login(addr, pin, PASSWORD)?;

    // Another device dismisses first: the publish is refused and main stays.
    assert!(matches!(
        request(
            owner,
            regions(KnowledgeRegionChoice::Candidate, &dismissed, &current)
        )?,
        Outcome::Ok
    ));
    let reviewed = preview(owner, &dismissed)?;
    let dismiss = |id: &str| Request::KnowledgeDismiss { id: id.into() };
    assert!(matches!(
        request(&mut other, dismiss(&dismissed))?,
        Outcome::Ok
    ));
    denied(owner, publish(&dismissed, &reviewed), ErrorCode::Conflict)?;
    assert_eq!(head(owner)?.as_deref(), Some(current.as_str()));

    // The owner publishes first: another device's draft save and dismissal are refused, and
    // main stays at the reviewed preview.
    assert!(matches!(
        request(
            owner,
            regions(KnowledgeRegionChoice::Candidate, &published, &current)
        )?,
        Outcome::Ok
    ));
    let reviewed = preview(owner, &published)?;
    assert_eq!(
        saved(request(owner, publish(&published, &reviewed))?)?,
        reviewed
    );
    denied(
        &mut other,
        regions(KnowledgeRegionChoice::Current, &published, &current),
        ErrorCode::Conflict,
    )?;
    denied(&mut other, dismiss(&published), ErrorCode::Conflict)?;
    assert_eq!(head(owner)?.as_deref(), Some(reviewed.as_str()));
    Ok(reviewed)
}

/// Browse, full-text search, open, move and delete through the normal binary. Every result
/// names its library, path and version; same-named files in two folders stay apart, and a move
/// onto an existing file is refused rather than overwriting it.
#[test]
#[ignore = "requires script/test-host-knowledge disposable PG 17 and network namespace"]
fn noise_browses_searches_opens_moves_and_deletes_by_library_path_and_version() -> io::Result<()> {
    let host = KnowledgeHost::new()?;
    let (_server, addr, _) = host.serve()?;
    let (mut owner, _, _) = login(addr, host.pin, PASSWORD)?;
    let library = global_library(&mut owner)?;
    let c1 = saved(request(
        &mut owner,
        edit(
            &library,
            None,
            vec![
                write("work/README.md", "发布规范：先跑回归测试\n"),
                write("archive/README.md", "旧的发布规范\n"),
                write("notes/a.md", "排查记录\n"),
            ],
        ),
    )?)?;
    type Listed = (Option<String>, Vec<(String, KnowledgeEntryKind)>);
    let list = |owner: &mut super::Client, path: &str| -> io::Result<Listed> {
        let query = Request::KnowledgeList {
            library: library.clone(),
            path: path.into(),
            commit: None,
            after: None,
        };
        match request(owner, query)? {
            Outcome::KnowledgeEntries {
                library: named,
                commit,
                path: listed,
                page,
            } => {
                assert_eq!((named.as_str(), listed.as_str()), (library.as_str(), path));
                let entries = page.items.into_iter().map(|e| (e.path, e.kind)).collect();
                Ok((commit, entries))
            }
            _ => Err(io::Error::other("expected entries")),
        }
    };
    type Hit = (String, String, Option<u32>, Option<String>);
    let search = |owner: &mut super::Client, query: &str| -> io::Result<Vec<Hit>> {
        let query = Request::KnowledgeSearch {
            library: None,
            query: query.into(),
            after: None,
        };
        let Outcome::KnowledgeSearch { page } = request(owner, query)? else {
            return Err(io::Error::other("expected search results"));
        };
        assert!(page.next.is_none());
        Ok(page
            .items
            .into_iter()
            .map(|h| {
                assert_eq!(h.library, library);
                (h.path, h.commit, h.line, h.snippet)
            })
            .collect())
    };
    let open = |owner: &mut super::Client, path: &str, commit: Option<&str>| match request(
        owner,
        read(&library, path, commit),
    )? {
        Outcome::KnowledgeFile {
            library: named,
            path: opened,
            commit: opened_at,
            text,
            references,
            ..
        } => {
            assert_eq!((named.as_str(), opened.as_str()), (library.as_str(), path));
            // Links are derived for the formal commit only.
            if commit.is_none() {
                assert!(references.is_some_and(|r| r.is_empty()));
            }
            Ok((opened_at, text))
        }
        _ => Err(io::Error::other("expected a file")),
    };
    let file = KnowledgeEntryKind::File;
    let directory = KnowledgeEntryKind::Directory;

    // Browse: folders first, every entry by its full path, at the named formal commit.
    let (commit, entries) = list(&mut owner, "")?;
    assert_eq!(commit.as_deref(), Some(c1.as_str()));
    let expected = [
        ("archive", directory),
        ("notes", directory),
        ("work", directory),
    ];
    assert_eq!(entries, expected.map(|(p, k)| (p.to_owned(), k)));
    let (_, entries) = list(&mut owner, "work")?;
    assert_eq!(entries, [("work/README.md".to_owned(), file)]);
    // Search: path matches first, then text matches with line and snippet, each at its commit.
    let hits = search(&mut owner, "readme")?;
    assert_eq!(
        hits,
        [
            ("archive/README.md".into(), c1.clone(), None, None),
            ("work/README.md".into(), c1.clone(), None, None),
        ]
    );
    let hits = search(&mut owner, "发布规范")?;
    assert_eq!(
        hits,
        [
            (
                "archive/README.md".into(),
                c1.clone(),
                Some(1),
                Some("旧的发布规范".into())
            ),
            (
                "work/README.md".into(),
                c1.clone(),
                Some(1),
                Some("发布规范：先跑回归测试".into())
            ),
        ]
    );
    // Open.
    let (commit, text) = open(&mut owner, "work/README.md", None)?;
    assert_eq!(commit, c1);
    assert_eq!(text.as_deref(), Some("发布规范：先跑回归测试\n"));

    // Move: one commit; the old path is gone from the new version and stays in the old one.
    let moved = KnowledgeEdit::Move {
        from: "notes/a.md".into(),
        to: "notes/b.md".into(),
    };
    let c2 = saved(request(&mut owner, edit(&library, Some(&c1), vec![moved]))?)?;
    assert_eq!(
        list(&mut owner, "notes")?,
        (Some(c2.clone()), vec![("notes/b.md".to_owned(), file)])
    );
    denied(
        &mut owner,
        read(&library, "notes/a.md", None),
        ErrorCode::Missing,
    )?;
    let old = open(&mut owner, "notes/a.md", Some(&c1))?;
    assert_eq!(old, (c1.clone(), Some("排查记录\n".to_owned())));
    let new = open(&mut owner, "notes/b.md", None)?;
    assert_eq!(new, (c2.clone(), Some("排查记录\n".to_owned())));
    // A move onto an existing file is refused and changes nothing.
    let onto = KnowledgeEdit::Move {
        from: "work/README.md".into(),
        to: "archive/README.md".into(),
    };
    denied(
        &mut owner,
        edit(&library, Some(&c2), vec![onto]),
        ErrorCode::Invalid,
    )?;
    assert_eq!(
        library_head(&mut owner, &library)?.as_deref(),
        Some(c2.as_str())
    );
    let kept = open(&mut owner, "archive/README.md", None)?;
    assert_eq!(kept, (c2.clone(), Some("旧的发布规范\n".to_owned())));

    // Delete: one commit; search and open no longer find the file in the new version.
    let deleted = KnowledgeEdit::Delete {
        path: "archive/README.md".into(),
    };
    let c3 = saved(request(
        &mut owner,
        edit(&library, Some(&c2), vec![deleted]),
    )?)?;
    let hits = search(&mut owner, "README")?;
    assert_eq!(hits, [("work/README.md".into(), c3.clone(), None, None)]);
    denied(
        &mut owner,
        read(&library, "archive/README.md", None),
        ErrorCode::Missing,
    )?;
    let history: Vec<(String, String)> = log(&mut owner, &library)?
        .into_iter()
        .map(|c| (c.id, c.message.trim().to_owned()))
        .collect();
    assert_eq!(
        history,
        [
            (c3, "Delete archive/README.md".to_owned()),
            (c2, "Move notes/a.md to notes/b.md".to_owned()),
            (c1, "Update 3 files".to_owned()),
        ]
    );
    Ok(())
}

#[test]
#[ignore = "requires script/test-host-knowledge disposable PG 17 and network namespace"]
fn proposal_capacity_is_checked_before_any_git_ref_moves() -> io::Result<()> {
    let host = KnowledgeHost::new()?;
    let (_server, addr, ingress) = host.serve()?;
    let (mut owner, _, _) = login(addr, host.pin, PASSWORD)?;
    let library = global_library(&mut owner)?;
    let base = saved(request(
        &mut owner,
        edit(&library, None, vec![write("note.md", "base\n")]),
    )?)?;
    let (_, prefix) = paired_agent(ingress, &mut owner, &host.workspace.dsn)?;
    let git = host.git("agent-ssh", AGENT_KEY)?;
    let root = host.temp.path();
    let url = KnowledgeHost::clone_url(&library);
    git.ok(root, &["clone", "--quiet", &url, "copy"])?;
    let copy = root.join("copy");
    let refs = || {
        git.ok(
            &copy,
            &["ls-remote", "--refs", "origin", &format!("{prefix}*")],
        )
    };
    let pending = |owner: &mut super::Client| -> io::Result<usize> {
        let Outcome::KnowledgePending { page } = request(
            owner,
            Request::KnowledgePending {
                library: Some(library.clone()),
                after: None,
            },
        )?
        else {
            return Err(io::Error::other("expected pending proposals"));
        };
        Ok(page.items.len())
    };
    std::fs::write(copy.join("note.md"), "first\n")?;
    git.ok(&copy, &["commit", "-qam", "first"])?;
    let batch: Vec<_> = (0..50).map(|i| format!("HEAD:{prefix}{i}")).collect();
    let mut push = vec!["push", "--quiet", "origin"];
    push.extend(batch.iter().map(String::as_str));
    git.ok(&copy, &push)?;
    let before = refs()?;
    assert_eq!(before.lines().count(), 50);
    assert_eq!(pending(&mut owner)?, 50);

    // Reject the whole batch, including the valid update of an existing proposal.
    std::fs::write(copy.join("note.md"), "second\n")?;
    git.ok(&copy, &["commit", "-qam", "second"])?;
    let extra = format!("HEAD:{prefix}extra");
    let rejected = git.run(&copy, &["push", "origin", &batch[0], &extra])?;
    assert!(
        !rejected.status.success(),
        "over-capacity proposal push succeeded"
    );
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("proposal limit"));
    assert_eq!(refs()?, before);
    assert_eq!(pending(&mut owner)?, 50);
    git.ok(&copy, &["push", "origin", &batch[0]])?;
    assert_ne!(refs()?, before);
    git.ok(&copy, &["push", "origin", &format!(":{prefix}0")])?;
    assert_eq!(pending(&mut owner)?, 49);
    git.ok(&copy, &["push", "origin", &extra])?;
    assert_eq!(pending(&mut owner)?, 50);
    assert_eq!(
        library_head(&mut owner, &library)?.as_deref(),
        Some(base.as_str())
    );
    Ok(())
}

// The service counts logical bytes, so sparse fixture files reach the real thresholds
// without writing a GiB of synthetic data. Never put them in a Git object directory.
fn disk_fixture(host: &KnowledgeHost, library: &str) -> io::Result<std::path::PathBuf> {
    let account = std::fs::read_dir(host.workspace.dir.join("workspaces"))?
        .next()
        .ok_or_else(|| io::Error::other("no workspace"))??;
    let repo = account
        .path()
        .join("knowledge")
        .join(format!("{library}.git"));
    assert!(repo.join("HEAD").is_file());
    Ok(repo)
}

#[test]
#[ignore = "requires script/test-host-knowledge disposable PG 17 and network namespace"]
fn disk_limits_apply_before_writing_and_allow_reads_and_pure_deletions() -> io::Result<()> {
    use rothcold_agent::knowledge::git::disk_usage;
    let host = KnowledgeHost::new()?;
    let (_server, addr, _) = host.serve()?;
    let (mut owner, _, _) = login(addr, host.pin, PASSWORD)?;
    let library = global_library(&mut owner)?;
    request(
        &mut owner,
        Request::KnowledgeAddKey {
            request: Uuid::new_v4().to_string(),
            public_key: USER_KEY.into(),
        },
    )?;
    let mut head = saved(request(
        &mut owner,
        edit(&library, None, vec![write("base.md", "base\n")]),
    )?)?;
    let repo = disk_fixture(&host, &library)?;
    let account = repo
        .parent()
        .ok_or_else(|| io::Error::other("no account directory"))?;
    let git = host.git("disk-ssh", USER_KEY)?;
    let root = host.temp.path();
    let url = KnowledgeHost::clone_url(&library);
    for (index, (dir, max)) in [(repo.as_path(), 256_u64 << 20), (account, 1_u64 << 30)]
        .into_iter()
        .enumerate()
    {
        let pad = dir.join("quota-fixture");
        std::fs::File::create_new(&pad)?.set_len(max - disk_usage(dir))?;
        assert_eq!(disk_usage(dir), max);
        let request_id = Uuid::new_v4().to_string();
        let crossing = || Request::KnowledgeSave {
            request: request_id.clone(),
            library: library.clone(),
            base: Some(head.clone()),
            changes: vec![write("a.md", "a\n"), write("b.md", "b\n")],
        };
        let crossed = saved(request(&mut owner, crossing())?)?;
        assert!(disk_usage(dir) > max);
        assert_eq!(saved(request(&mut owner, crossing())?)?, crossed);
        denied(
            &mut owner,
            edit(&library, Some(&crossed), vec![write("c.md", "denied\n")]),
            ErrorCode::Limit,
        )?;
        assert_eq!(
            library_head(&mut owner, &library)?.as_deref(),
            Some(crossed.as_str())
        );
        assert!(matches!(
            request(&mut owner, read(&library, "a.md", None))?,
            Outcome::KnowledgeFile { .. }
        ));
        head = saved(request(
            &mut owner,
            edit(
                &library,
                Some(&crossed),
                vec![KnowledgeEdit::Delete {
                    path: "a.md".into(),
                }],
            ),
        )?)?;
        let name = format!("disk-copy-{index}");
        git.ok(root, &["clone", "--quiet", &url, &name])?;
        let copy = root.join(name);
        assert_eq!(git.ok(&copy, &["rev-parse", "HEAD"])?, head);
        std::fs::write(copy.join("base.md"), "denied\n")?;
        git.ok(&copy, &["commit", "-qam", "over quota"])?;
        let denied_push = git.run(&copy, &["push", "origin", "main"])?;
        assert!(!denied_push.status.success());
        assert!(String::from_utf8_lossy(&denied_push.stderr).contains("storage limit"));
        assert_eq!(
            library_head(&mut owner, &library)?.as_deref(),
            Some(head.as_str())
        );
        // Hiding an edit behind a deletion-only tip is not a pure deletion.
        git.ok(&copy, &["rm", "base.md"])?;
        git.ok(&copy, &["commit", "-qm", "delete after edit"])?;
        let mixed = git.run(&copy, &["push", "origin", "main"])?;
        assert!(!mixed.status.success());
        assert!(String::from_utf8_lossy(&mixed.stderr).contains("storage limit"));
        git.ok(&copy, &["reset", "--hard", "origin/main"])?;
        git.ok(&copy, &["rm", "b.md"])?;
        git.ok(&copy, &["commit", "-qm", "delete only"])?;
        git.ok(&copy, &["push", "--quiet", "origin", "main"])?;
        head = git.ok(&copy, &["rev-parse", "HEAD"])?;
        assert_eq!(
            library_head(&mut owner, &library)?.as_deref(),
            Some(head.as_str())
        );
        // The incoming quarantine is not part of the usage at the start of a push.
        std::fs::remove_file(&pad)?;
        std::fs::File::create_new(&pad)?.set_len(max - disk_usage(dir))?;
        std::fs::write(copy.join("base.md"), format!("crossing {index}\n"))?;
        git.ok(&copy, &["commit", "-qam", "crossing"])?;
        git.ok(&copy, &["push", "--quiet", "origin", "main"])?;
        head = git.ok(&copy, &["rev-parse", "HEAD"])?;
        assert!(disk_usage(dir) > max);
        assert_eq!(
            library_head(&mut owner, &library)?.as_deref(),
            Some(head.as_str())
        );
        std::fs::remove_file(pad)?;
    }
    Ok(())
}

/// KB-01: the import preview keeps same-named files apart and skips binary content. Cancelling
/// writes nothing, a preview of an older formal commit is refused whole, and confirming makes
/// exactly one commit, also when the confirmation is retried after a lost receipt.
#[test]
#[ignore = "requires script/test-host-knowledge disposable PG 17 and network namespace"]
fn an_import_preview_writes_nothing_and_its_confirmation_is_one_commit() -> io::Result<()> {
    use std::io::Write as _;
    use zip::{CompressionMethod, write::SimpleFileOptions};

    let host = KnowledgeHost::new()?;
    let (_server, addr, _) = host.serve()?;
    let (mut owner, _, _) = login(addr, host.pin, PASSWORD)?;
    let library = global_library(&mut owner)?;
    let c1 = saved(request(
        &mut owner,
        edit(&library, None, vec![write("existing.md", "已有\n")]),
    )?)?;
    let mut archive = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut archive);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (name, bytes) in [
        (
            "work/README.md",
            "见[归档](../archive/README.md)\n".as_bytes(),
        ),
        ("archive/README.md", "旧版\n".as_bytes()),
        ("images/logo.png", b"\x89PNG\r\n\x1a\n\0\0\0".as_slice()),
    ] {
        zip.start_file(name, options).map_err(io::Error::other)?;
        zip.write_all(bytes)?;
    }
    zip.finish().map_err(io::Error::other)?;
    let staged = upload(
        &mut owner,
        &library,
        KnowledgeUploadPurpose::Import,
        "notes.zip",
        archive.get_ref(),
    )?;
    // Every preview of this archive: two texts with their folders, the binary file skipped.
    let preview = |owner: &mut super::Client| -> io::Result<(String, Option<String>)> {
        let query = Request::KnowledgeImportPreview {
            library: library.clone(),
            upload: staged.clone(),
        };
        let Outcome::KnowledgeImportPreview {
            preview,
            library: named,
            base,
            files,
            skipped,
            page,
        } = request(owner, query)?
        else {
            return Err(io::Error::other("expected an import preview"));
        };
        assert_eq!((named.as_str(), files, skipped), (library.as_str(), 2, 1));
        let entries: Vec<_> = page
            .items
            .into_iter()
            .map(|e| (e.path, e.action, e.rule))
            .collect();
        assert_eq!(
            entries,
            [
                ("archive/README.md".into(), KnowledgeImportAction::Add, None),
                (
                    "images/logo.png".into(),
                    KnowledgeImportAction::Skip,
                    Some(KnowledgeRule::Encoding)
                ),
                ("work/README.md".into(), KnowledgeImportAction::Add, None),
            ]
        );
        Ok((preview, base))
    };
    let confirm = |preview: &str, id: &str| Request::KnowledgeImportConfirm {
        request: id.into(),
        preview: preview.into(),
    };

    // Cancel: nothing is written, and the cancelled preview cannot be confirmed later.
    let (cancelled, base) = preview(&mut owner)?;
    assert_eq!(base.as_deref(), Some(c1.as_str()));
    // Reusing a single staged ZIP must not bypass the account's preview budget.
    let mut retained = Vec::new();
    for _ in 1..4 {
        retained.push(preview(&mut owner)?.0);
    }
    denied(
        &mut owner,
        Request::KnowledgeImportPreview {
            library: library.clone(),
            upload: staged.clone(),
        },
        ErrorCode::Limit,
    )?;
    for id in retained {
        let cancel = Request::KnowledgeImportCancel { preview: id };
        assert!(matches!(request(&mut owner, cancel)?, Outcome::Ok));
    }
    let cancel = Request::KnowledgeImportCancel {
        preview: cancelled.clone(),
    };
    assert!(matches!(request(&mut owner, cancel)?, Outcome::Ok));
    let retry = Uuid::new_v4().to_string();
    denied(&mut owner, confirm(&cancelled, &retry), ErrorCode::Missing)?;
    assert_eq!(
        library_head(&mut owner, &library)?.as_deref(),
        Some(c1.as_str())
    );
    // A preview of an older formal commit is refused whole: no half import.
    let (older, _) = preview(&mut owner)?;
    let c2 = saved(request(
        &mut owner,
        edit(&library, Some(&c1), vec![write("other.md", "另一处修改\n")]),
    )?)?;
    let retry = Uuid::new_v4().to_string();
    denied(&mut owner, confirm(&older, &retry), ErrorCode::Conflict)?;
    assert_eq!(
        library_head(&mut owner, &library)?.as_deref(),
        Some(c2.as_str())
    );
    denied(
        &mut owner,
        read(&library, "work/README.md", None),
        ErrorCode::Missing,
    )?;

    // Confirm: exactly one commit, on top of the formal commit the preview showed.
    let (confirmed, base) = preview(&mut owner)?;
    assert_eq!(base.as_deref(), Some(c2.as_str()));
    let id = Uuid::new_v4().to_string();
    // Storage is checked at confirmation, not at preview time.
    let pad = disk_fixture(&host, &library)?.join("quota-fixture");
    std::fs::File::create_new(&pad)?.set_len(256 << 20)?;
    denied(&mut owner, confirm(&confirmed, &id), ErrorCode::Limit)?;
    assert_eq!(
        library_head(&mut owner, &library)?.as_deref(),
        Some(c2.as_str())
    );
    std::fs::remove_file(pad)?;
    let c3 = saved(request(&mut owner, confirm(&confirmed, &id))?)?;
    let history = log(&mut owner, &library)?;
    let ids: Vec<&str> = history.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, [c3.as_str(), c2.as_str(), c1.as_str()]);
    assert_eq!(history[0].parents.as_slice(), std::slice::from_ref(&c2));
    assert_eq!(
        changed(&mut owner, &library, &c2, &c3)?,
        ["archive/README.md", "work/README.md"]
    );
    let Outcome::KnowledgeFile { commit, text, .. } =
        request(&mut owner, read(&library, "work/README.md", None))?
    else {
        return Err(io::Error::other("expected a file"));
    };
    assert_eq!(commit, c3);
    assert_eq!(text.as_deref(), Some("见[归档](../archive/README.md)\n"));
    denied(
        &mut owner,
        read(&library, "images/logo.png", None),
        ErrorCode::Missing,
    )?;
    // A retry after a lost receipt returns the same commit; the used preview makes no other.
    assert_eq!(saved(request(&mut owner, confirm(&confirmed, &id))?)?, c3);
    let retry = Uuid::new_v4().to_string();
    denied(&mut owner, confirm(&confirmed, &retry), ErrorCode::Missing)?;
    assert_eq!(log(&mut owner, &library)?.len(), 3);
    assert_eq!(
        library_head(&mut owner, &library)?.as_deref(),
        Some(c3.as_str())
    );
    Ok(())
}

#[test]
#[ignore = "requires script/test-host-knowledge disposable PG 17 and network namespace"]
fn an_offline_key_change_waits_for_the_same_library_and_ignores_late_reports() -> io::Result<()> {
    use rothcold_noise_protocol::v1::KnowledgeKeyState;
    let host = KnowledgeHost::new()?;
    let (server, addr, ingress) = host.serve()?;
    let (mut owner, _, _) = login(addr, host.pin, PASSWORD)?;
    let agent = pair_agent(ingress, &mut owner, &host.workspace.dsn, AGENT_KEY)?;
    let Outcome::KnowledgeAgent {
        library: Some(library),
        ..
    } = request(&mut owner, Request::KnowledgeAgent {})?
    else {
        return Err(io::Error::other("expected a bound library"));
    };
    drop((owner, server));
    let (_server, addr, ingress) = host.serve()?;
    let (mut owner, _, _) = login(addr, host.pin, PASSWORD)?;
    let poll = |connection: &str| {
        super::integration(
            ingress,
            "claim",
            &agent.token,
            Some(connection),
            json!({"backend":"hermes"}),
        )
    };
    assert_ne!(poll(&agent.connection)?.0, 200);
    let status = |owner: &mut super::Client| -> io::Result<_> {
        let Outcome::KnowledgeAgent {
            library: bound,
            generation,
            key,
            access,
            ..
        } = request(owner, Request::KnowledgeAgent {})?
        else {
            return Err(io::Error::other("expected Agent state"));
        };
        assert!(access && bound.as_deref() == Some(library.as_str()));
        Ok((generation, key))
    };
    let (generation, initial) = status(&mut owner)?;
    assert!(matches!(initial, KnowledgeKeyState::Registered));
    request(
        &mut owner,
        Request::KnowledgeRegenerateAgentKey { generation },
    )?;
    assert!(matches!(status(&mut owner)?.1, KnowledgeKeyState::Waiting));
    let url = KnowledgeHost::clone_url(&library);
    let old = host.git("old-key", AGENT_KEY)?;
    assert!(
        !old.run(host.temp.path(), &["ls-remote", &url])?
            .status
            .success()
    );
    let (code, connected) = super::integration(ingress, "connect", &agent.token, None, json!({}))?;
    assert_eq!(code, 200);
    let connection = field(&connected, "connection")?;
    let hello = json!({"op":"hello","features":["knowledge_v1"]});
    assert_eq!(
        super::integration(ingress, "knowledge", &agent.token, Some(&connection), hello)?.1["access"],
        true
    );
    let (new, reason) = key_request(ingress, &agent.token, &connection)?
        .ok_or_else(|| io::Error::other("no pending regenerate request"))?;
    assert_eq!(reason, "regenerate");
    assert_ne!(new, agent.key_request);
    let report = |id: &str, key: &str| {
        super::integration(
            ingress,
            "knowledge",
            &agent.token,
            None,
            json!({"op":"register_key","request_id":id,"public_key":key}),
        )
    };
    let fresh = synthetic_key("regenerated");
    let first = report(&new, &fresh)?;
    assert_eq!(first.1["status"], "ok");
    assert_eq!(report(&new, &fresh)?, first);
    assert_eq!(report(&agent.key_request, AGENT_KEY)?.1["status"], "stale");
    assert!(matches!(
        status(&mut owner)?.1,
        KnowledgeKeyState::Registered
    ));
    host.git("new-key", &fresh)?
        .ok(host.temp.path(), &["ls-remote", &url])?;
    assert!(
        !old.run(host.temp.path(), &["ls-remote", &url])?
            .status
            .success()
    );
    Ok(())
}

#[test]
#[ignore = "requires script/test-host-knowledge disposable PG 17 and network namespace"]
fn git_receipt_loss_and_rotation_preserve_the_agent_commit_and_user_access() -> io::Result<()> {
    let host = KnowledgeHost::new()?;
    let (_server, addr, ingress) = host.serve()?;
    let (mut owner, _, _) = login(addr, host.pin, PASSWORD)?;
    let agent = pair_agent(ingress, &mut owner, &host.workspace.dsn, AGENT_KEY)?;
    let Outcome::KnowledgeAgent {
        library: Some(library),
        ..
    } = request(&mut owner, Request::KnowledgeAgent {})?
    else {
        return Err(io::Error::other("expected a bound library"));
    };
    let base = saved(request(
        &mut owner,
        edit(&library, None, vec![write("notes.md", "first\n")]),
    )?)?;
    let git = host.git("agent-ssh", AGENT_KEY)?;
    let root = host.temp.path();
    let url = KnowledgeHost::clone_url(&library);
    git.ok(root, &["clone", "--quiet", &url, "copy"])?;
    let copy = root.join("copy");
    std::fs::write(copy.join("notes.md"), "second\n")?;
    git.ok(&copy, &["commit", "-qam", "Agent edit"])?;
    let candidate = git.ok(&copy, &["rev-parse", "HEAD"])?;
    let lost = Git {
        root,
        ssh: root.join("lose-reply"),
    };
    reply_losing_ssh_wrapper(&lost.ssh, &host.git_socket, AGENT_KEY)?;
    assert!(
        !lost
            .run(&copy, &["push", "origin", "HEAD:main"])?
            .status
            .success()
    );
    // Check the remote ref, not the local branch or the process exit status. No second push.
    let verified = git.ok(&copy, &["ls-remote", "origin", "refs/heads/main"])?;
    assert_eq!(verified, format!("{candidate}\trefs/heads/main"));
    let history = |owner: &mut super::Client| -> io::Result<()> {
        let commits = log(owner, &library)?;
        assert_eq!(
            commits.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            [candidate.as_str(), base.as_str()]
        );
        assert!(matches!(
            commits[0].pusher.as_ref().map(|p| p.kind),
            Some(KnowledgeIdentity::Agent)
        ));
        Ok(())
    };
    history(&mut owner)?;
    request(
        &mut owner,
        Request::KnowledgeAddKey {
            request: Uuid::new_v4().to_string(),
            public_key: USER_KEY.into(),
        },
    )?;
    let personal = host.git("owner-ssh", USER_KEY)?;
    assert_eq!(
        personal.ok(root, &["ls-remote", &url, "refs/heads/main"])?,
        verified
    );
    let (ready, started) = std::sync::mpsc::channel();
    let (resume, rotated) = std::sync::mpsc::channel();
    std::thread::scope(|scope| -> io::Result<()> {
        let token = &agent.token;
        let lib = &library;
        let worker = scope.spawn(move || -> io::Result<()> {
            let call = || {
                super::integration(
                    ingress,
                    "knowledge",
                    token,
                    None,
                    json!({"op":"read","library":lib,"path":"notes.md"}),
                )
            };
            let (code, read) = call()?;
            assert_eq!((code, &read["text"]), (200, &json!("second\n")));
            ready.send(()).map_err(io::Error::other)?;
            rotated
                .recv_timeout(std::time::Duration::from_secs(10))
                .map_err(io::Error::other)?;
            assert_eq!(call()?.0, 401);
            Ok(())
        });
        started
            .recv_timeout(std::time::Duration::from_secs(10))
            .map_err(io::Error::other)?;
        assert!(matches!(
            request(&mut owner, Request::IssueIntegration)?,
            Outcome::IntegrationIssued { .. }
        ));
        resume.send(()).map_err(io::Error::other)?;
        worker
            .join()
            .map_err(|_| io::Error::other("reader failed"))?
    })?;
    assert!(!git.run(&copy, &["fetch", "origin"])?.status.success());
    assert_eq!(
        personal.ok(root, &["ls-remote", &url, "refs/heads/main"])?,
        verified
    );
    history(&mut owner)?;
    Ok(())
}

#[test]
#[ignore = "requires script/test-host-knowledge disposable PG 17 and network namespace"]
fn agent_attachment_budget_is_per_utc_day_and_survives_rotation_and_restart() -> io::Result<()> {
    use rothcold_host_store::postgres::{Client as PgClient, NoTls};
    const MIB: usize = 1024 * 1024;
    let host = KnowledgeHost::new()?;
    let log = tempfile::tempfile()?;
    let serve = || {
        let stderr = log.try_clone()?;
        host.serve_with(|command| {
            command.stderr(stderr);
        })
    };
    let (server, addr, ingress) = serve()?;
    let (mut owner, _, _) = login(addr, host.pin, PASSWORD)?;
    let library = global_library(&mut owner)?;
    let agent = pair_agent(ingress, &mut owner, &host.workspace.dsn, AGENT_KEY)?;
    let purpose = KnowledgeUploadPurpose::Attachment;
    let oversized = Request::KnowledgeUpload {
        library: library.clone(),
        purpose,
        filename: "oversized.txt".into(),
        size: (25 * MIB + 1) as u64,
        mime: None,
    };
    denied(&mut owner, oversized, ErrorCode::Limit)?;
    // A JSON string at the end checks the full transfer and acts as a log canary.
    let marker = "synthetic-attachment-budget-content";
    let quoted = format!("\"{marker}\"");
    let mut data = vec![b' '; 25 * MIB];
    data[25 * MIB - quoted.len()..].copy_from_slice(quoted.as_bytes());
    let large = upload(&mut owner, &library, purpose, "large.txt", &data)?;
    let remainder = upload(
        &mut owner,
        &library,
        purpose,
        "remainder.txt",
        &data[2 * MIB..],
    )?;
    let byte = upload(&mut owner, &library, purpose, "byte.txt", b"7")?;
    drop(data);
    let links = format!(
        "mimir://attachment/{large}\nmimir://attachment/{remainder}\nmimir://attachment/{byte}\n"
    );
    saved(request(
        &mut owner,
        edit(&library, None, vec![write("links.md", &links)]),
    )?)?;
    let get = |addr, id: &str| {
        super::integration(
            addr,
            "knowledge/attachment",
            &agent.token,
            None,
            json!({"library":library, "path":"links.md", "id":id}),
        )
    };
    let start = std::time::Instant::now();
    for _ in 0..81 {
        assert_eq!(get(ingress, &large)?, (200, json!(marker)));
    }
    assert_eq!(get(ingress, &remainder)?, (200, json!(marker)));
    eprintln!("D12 attachment load: 2048 MiB in {:?}", start.elapsed());
    let exhausted = (429, json!({"status":"limit"}));
    assert_eq!(get(ingress, &byte)?, exhausted);
    let Outcome::KnowledgeAgent { generation, .. } =
        request(&mut owner, Request::KnowledgeAgent {})?
    else {
        return Err(io::Error::other("expected a grant"));
    };
    request(
        &mut owner,
        Request::KnowledgeRegenerateAgentKey { generation },
    )?;
    assert_eq!(get(ingress, &byte)?, exhausted);
    drop((owner, server));
    let (running, _, ingress) = serve()?;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let reply = get(ingress, &byte)?;
        if reply.1["status"] != "not_ready" {
            assert_eq!(reply, exhausted);
            break;
        }
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let mut db = PgClient::connect(&host.workspace.dsn, NoTls).map_err(io::Error::other)?;
    assert_eq!(
        db.execute(
            "UPDATE rothcold_host.knowledge_downloads SET utc_day=utc_day-1",
            &[]
        )
        .map_err(io::Error::other)?,
        1
    );
    assert_eq!(get(ingress, &byte)?, (200, json!(7)));
    let used: i64 = db
        .query_one("SELECT bytes FROM rothcold_host.knowledge_downloads", &[])
        .map_err(io::Error::other)?
        .get(0);
    assert_eq!(used, 1);
    drop(running);
    super::check_host_log(
        log,
        &[marker, &agent.token, &agent.connection, &large, &remainder],
    )
}

// The shim gates only Repo::files for the armed fixture repository. Bash's bounded read
// uses no additional child; if not killed, it resumes the real Git command after four seconds.
#[cfg(target_os = "linux")]
fn search_deadline_cancels_file_listing(agent_entry: bool) -> io::Result<()> {
    use std::{
        ffi::CString,
        fs,
        os::unix::ffi::OsStrExt,
        time::{Duration, Instant},
    };

    let host = KnowledgeHost::new()?;
    let shim = host.temp.path().join("search-git");
    fs::create_dir(&shim)?;
    let git = shim.join("git");
    fs::write(
        &git,
        r#"#!/bin/bash
set -eu
fixture=${0%/*}
if [[ $# = 6 && $1 = ls-tree && $2 = -r && $3 = -z && $4 = -l && $5 = --full-tree &&
      -f "$fixture/armed" && ${GIT_DIR:-} = "$(< "$fixture/armed")" ]]; then
    printf '%s\n' "$$" > "$fixture/pid"
    # On Linux, opening both ends in one descriptor does not block.
    IFS= read -r -t 4 _ <> "$fixture/gate" || :
    : > "$fixture/resumed"
fi
export PATH=${PATH#*:}
exec git "$@"
"#,
    )?;
    fs::set_permissions(&git, fs::Permissions::from_mode(0o700))?;
    let gate = shim.join("gate");
    let fifo = CString::new(gate.as_os_str().as_bytes())?;
    // SAFETY: fifo is a live, NUL-terminated path under the disposable fixture root.
    if unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let path = std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into());
    let path =
        std::env::join_paths(std::iter::once(shim.clone()).chain(std::env::split_paths(&path)))
            .map_err(io::Error::other)?;
    let (_server, addr, ingress) = host.serve_with(|command| {
        command.env("PATH", path);
    })?;
    let (mut owner, _, _) = login(addr, host.pin, PASSWORD)?;
    let library = global_library(&mut owner)?;
    saved(request(
        &mut owner,
        edit(&library, None, vec![write("quota.md", "needle\n")]),
    )?)?;
    let agent = if agent_entry {
        Some(pair_agent(
            ingress,
            &mut owner,
            &host.workspace.dsn,
            AGENT_KEY,
        )?)
    } else {
        None
    };
    let repo = host
        .workspace
        .attachments()?
        .with_file_name("knowledge")
        .join(format!("{library}.git"));
    assert!(repo.is_dir());
    let armed = shim.join("armed");
    let pid = shim.join("pid");
    let noise_search = || Request::KnowledgeSearch {
        library: Some(library.clone()),
        query: "needle".into(),
        after: None,
    };
    let agent_search = |agent: &Paired| {
        super::integration(
            ingress,
            "knowledge",
            &agent.token,
            None,
            json!({"op":"search", "library":library, "query":"needle"}),
        )
    };

    // Two expirations for each entry point ensure a leaked account slot blocks recovery.
    for _ in 0..2 {
        fs::write(&armed, repo.as_os_str().as_bytes())?;
        let started = Instant::now();
        if let Some(agent) = &agent {
            let (code, reply) = agent_search(agent)?;
            assert_eq!(
                (code, &reply["status"], &reply["rule"]),
                (200, &json!("limit"), &json!("search time")),
                "after {:?}: unexpected Agent search status",
                started.elapsed()
            );
        } else {
            match owner.exchange(&noise_search())? {
                Err(Reply::Error {
                    code: ErrorCode::Limit,
                    ..
                }) => (),
                Err(Reply::Error { code, .. }) => panic!("after {:?}: {code:?}", started.elapsed()),
                Ok(Outcome::KnowledgeSearch { .. }) => {
                    panic!(
                        "after {:?}: unexpectedly returned search hits",
                        started.elapsed()
                    )
                }
                _ => panic!("unexpected Noise reply"),
            }
        }
        assert!(started.elapsed() >= Duration::from_secs(3));
        let child: u32 = fs::read_to_string(&pid)?
            .trim()
            .parse()
            .map_err(io::Error::other)?;
        // Require the child to exit before its fallback can resume Git. Tokio can
        // reap a cancelled child later, so a zombie is already an exited process.
        let status = Path::new("/proc").join(child.to_string()).join("status");
        let exited = || match fs::read_to_string(&status) {
            Ok(status) => Ok(status.lines().any(|line| line.starts_with("State:\tZ"))),
            // Reaping between open and read on /proc/<pid>/status returns ESRCH.
            Err(error) if error.raw_os_error() == Some(libc::ESRCH) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
            Err(error) => Err(error),
        };
        let exit_due = Instant::now() + Duration::from_millis(750);
        while !exited()? && Instant::now() < exit_due {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(exited()?, "blocked Git child {child} did not exit");
        assert!(!shim.join("resumed").exists(), "blocked command resumed");
        fs::remove_file(&pid)?;
        fs::remove_file(&armed)?;
    }

    if let Some(agent) = &agent {
        let (code, reply) = agent_search(agent)?;
        assert_eq!((code, &reply["status"]), (200, &json!("ok")));
        assert_eq!(reply["results"].as_array().map(Vec::len), Some(1));
    } else {
        let Outcome::KnowledgeSearch { page } = request(&mut owner, noise_search())? else {
            return Err(io::Error::other("expected recovered search"));
        };
        assert_eq!(page.items.len(), 1);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires disposable PG 17 and network namespace"]
fn search_deadline_noise_cancels_file_listing_and_releases_slot() -> io::Result<()> {
    search_deadline_cancels_file_listing(false)
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires disposable PG 17 and network namespace"]
fn search_deadline_agent_cancels_file_listing_and_releases_slot() -> io::Result<()> {
    search_deadline_cancels_file_listing(true)
}

#[test]
#[ignore = "requires script/test-host-knowledge disposable PG 17 and network namespace"]
fn devices_share_one_search_budget_separate_from_the_agent() -> io::Result<()> {
    let host = KnowledgeHost::new()?;
    let (_server, addr, ingress) = host.serve()?;
    let (mut owner, _, _) = login(addr, host.pin, PASSWORD)?;
    let (mut second, _, _) = login(addr, host.pin, PASSWORD)?;
    let library = global_library(&mut owner)?;
    saved(request(
        &mut owner,
        edit(&library, None, vec![write("quota.md", "needle\n")]),
    )?)?;
    let agent = pair_agent(ingress, &mut owner, &host.workspace.dsn, AGENT_KEY)?;
    let search = || Request::KnowledgeSearch {
        library: Some(library.clone()),
        query: "needle".into(),
        after: None,
    };
    let start = std::time::Instant::now();
    for _ in 0..60 {
        assert!(matches!(
            request(&mut owner, search())?,
            Outcome::KnowledgeSearch { .. }
        ));
    }
    denied(&mut second, search(), ErrorCode::RateLimited)?;
    let agent_search = || {
        super::integration(
            ingress,
            "knowledge",
            &agent.token,
            None,
            json!({"op":"search", "library": library, "query":"needle"}),
        )
    };
    for _ in 0..60 {
        let (code, reply) = agent_search()?;
        assert_eq!((code, &reply["status"]), (200, &json!("ok")));
        assert_eq!(reply["results"].as_array().map(Vec::len), Some(1));
    }
    let (code, reply) = agent_search()?;
    assert_eq!((code, &reply["status"]), (200, &json!("limit")));
    assert!(start.elapsed() < std::time::Duration::from_secs(60));
    Ok(())
}

#[test]
#[ignore = "requires script/test-host-knowledge disposable PG 17 and network namespace"]
fn knowledge_reads_follow_the_device_or_grant_and_cursors_expire_on_revocation() -> io::Result<()> {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use rothcold_host_store::postgres::{Client as PgClient, NoTls};

    let host = KnowledgeHost::new()?;
    let (_server, addr, ingress) = host.serve()?;
    let (mut owner, _, _) = login(addr, host.pin, PASSWORD)?;
    let library = global_library(&mut owner)?;
    let changes = (0..51)
        .map(|i| write(&format!("sample-{i:02}.md"), "fixture text\n"))
        .collect();
    let commit = saved(request(&mut owner, edit(&library, None, changes))?)?;
    let agent = pair_agent(ingress, &mut owner, &host.workspace.dsn, AGENT_KEY)?;
    let search = |query: &str| json!({"op":"search", "library":library, "query":query});
    let call = |token: &str, op| super::integration(ingress, "knowledge", token, None, op);
    let (code, miss) = call(&agent.token, search("absent name"))?;
    assert_eq!(
        (code, &miss["status"], &miss["results"]),
        (200, &json!("ok"), &json!([]))
    );
    let (_, first) = call(&agent.token, search("sample"))?;
    assert_eq!(first["results"].as_array().map(Vec::len), Some(50));
    let mut next = search("sample");
    next["cursor"] = json!(field(&first, "next_cursor")?);
    let (_, second) = call(&agent.token, next.clone())?;
    assert_eq!(second["results"].as_array().map(Vec::len), Some(1));
    assert_eq!(second["results"][0]["commit"], commit);
    for enabled in [false, true] {
        let Outcome::KnowledgeAgent { generation, .. } =
            request(&mut owner, Request::KnowledgeAgent {})?
        else {
            return Err(io::Error::other("expected an Agent generation"));
        };
        request(
            &mut owner,
            Request::KnowledgeSetAgentAccess {
                generation,
                enabled,
            },
        )?;
        let (code, reply) = call(&agent.token, next.clone())?;
        assert_eq!(
            (code, &reply["status"]),
            (
                200,
                &json!(if enabled {
                    "cursor_expired"
                } else {
                    "disabled"
                })
            )
        );
        assert!(reply.get("results").is_none());
    }
    assert_eq!(call(&agent.token, search("sample"))?.1["status"], "ok");

    // An independently authenticated account has its own device and its own Agent.
    let mut db = PgClient::connect(&host.workspace.dsn, NoTls).map_err(io::Error::other)?;
    let source = db
        .query_one(
            "SELECT id FROM rothcold_host.accounts WHERE username=$1",
            &[&USERNAME],
        )
        .map_err(io::Error::other)?
        .get(0);
    const OTHER: &str = "fixture-search-other";
    super::super::host_pg_schema::seed_password_account(&mut db, OTHER, source)
        .map_err(io::Error::other)?;
    let mut other = super::Client::connect(addr, host.pin)?;
    assert!(matches!(
        request(
            &mut other,
            Request::LoginNativePassword {
                pin: host.pin,
                username: OTHER.into(),
                password: PASSWORD.into(),
                name: "second owner".into()
            }
        )?,
        Outcome::NativeLogin { .. }
    ));
    assert_ne!(global_library(&mut other)?, library);
    denied(
        &mut other,
        Request::KnowledgeSearch {
            library: Some(library.clone()),
            query: "sample".into(),
            after: None,
        },
        ErrorCode::Missing,
    )?;
    let Outcome::IntegrationIssued { token: other_token } =
        request(&mut other, Request::IssueIntegration)?
    else {
        return Err(io::Error::other("expected a separate grant"));
    };
    let (code, forbidden) = call(&other_token, search("sample"))?;
    assert_eq!((code, forbidden), (200, json!({"status":"forbidden"})));

    // A push handle alone isn't a grant or a device. A current Agent bearer needs no handle.
    let (code, issued) = super::integration(
        ingress,
        "connect",
        &agent.token,
        None,
        json!({"push_only":true}),
    )?;
    assert_eq!(code, 200);
    let handle = field(&issued, "connection")?;
    assert_eq!(
        super::connector(
            ingress,
            "/integration/v1/knowledge",
            None,
            Some(&handle),
            search("sample")
        )?
        .0,
        401
    );
    assert_eq!(call(&handle, search("sample"))?.0, 401);
    let Outcome::IntegrationIssued { token: replacement } =
        request(&mut owner, Request::IssueIntegration)?
    else {
        return Err(io::Error::other("expected a replacement grant"));
    };
    assert_eq!(call(&replacement, search("sample"))?.1["status"], "ok");
    assert_eq!(call(&agent.token, search("sample"))?.0, 401);
    for credential in [&handle, &agent.token] {
        let bytes = URL_SAFE_NO_PAD
            .decode(credential)
            .map_err(io::Error::other)?;
        let credential = bytes
            .try_into()
            .map_err(|_| io::Error::other("unexpected fixture credential size"))?;
        let mut device = super::Client::connect(addr, host.pin)?;
        denied(
            &mut device,
            Request::ResumeNative {
                pin: host.pin,
                credential,
            },
            ErrorCode::Unauthorized,
        )?;
    }
    Ok(())
}

#[test]
#[ignore = "requires script/test-host-knowledge disposable PG 17 and network namespace"]
fn rebuilding_links_preserves_the_formal_version_and_reports_not_ready() -> io::Result<()> {
    use rothcold_host_store::{
        Store,
        postgres::{Client as PgClient, NoTls},
    };
    use std::time::{Duration, Instant};

    let host = KnowledgeHost::new()?;
    let (server, addr, ingress) = host.serve()?;
    let (mut owner, _, _) = login(addr, host.pin, PASSWORD)?;
    let library = global_library(&mut owner)?;
    let agent = pair_agent(ingress, &mut owner, &host.workspace.dsn, AGENT_KEY)?;
    let id = upload(
        &mut owner,
        &library,
        KnowledgeUploadPurpose::Attachment,
        "sample.txt",
        b"314159",
    )?;
    let text = format!("[sample](mimir://attachment/{id})\n");
    let commit = saved(request(
        &mut owner,
        edit(&library, None, vec![write("link.md", &text)]),
    )?)?;
    let attachment = |addr| {
        super::integration(
            addr,
            "knowledge/attachment",
            &agent.token,
            None,
            json!({"library":library, "path":"link.md", "id":id}),
        )
    };
    let read_agent = |addr| {
        super::integration(
            addr,
            "knowledge",
            &agent.token,
            None,
            json!({"op":"read", "library":library, "path":"link.md"}),
        )
    };
    assert_eq!(attachment(ingress)?, (200, json!(314159)));
    // Enter exactly the derived state used during startup, without racing its background worker.
    let db = PgClient::connect(&host.workspace.dsn, NoTls).map_err(io::Error::other)?;
    let mut store = Store::new(db);
    store.install_knowledge_schema().map_err(io::Error::other)?;
    store
        .invalidate_knowledge_links()
        .map_err(io::Error::other)?;
    let observe = |owner: &mut super::Client| -> io::Result<_> {
        let Outcome::KnowledgeFile {
            commit: seen,
            text: body,
            references,
            ..
        } = request(owner, read(&library, "link.md", None))?
        else {
            return Err(io::Error::other("expected the formal file"));
        };
        assert_eq!(seen, commit);
        assert_eq!(body.as_deref(), Some(text.as_str()));
        Ok(references)
    };
    assert!(observe(&mut owner)?.is_none());
    let (code, body) = attachment(ingress)?;
    assert!((400..500).contains(&code));
    assert_eq!(body["status"], "not_ready");
    assert_eq!(read_agent(ingress)?.1["status"], "not_ready");
    drop((owner, server));
    // The real startup rebuilds from Git. A new read sees the same version and its valid link.
    let (_server, addr, ingress) = host.serve()?;
    let (mut owner, _, _) = login(addr, host.pin, PASSWORD)?;
    let until = Instant::now() + Duration::from_secs(5);
    let references = loop {
        if let Some(refs) = observe(&mut owner)? {
            break refs;
        }
        if Instant::now() >= until {
            return Err(io::Error::other("link rebuild timed out"));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(references.len(), 1);
    assert_eq!(
        references[0].attachment.as_ref().map(|a| a.id.as_str()),
        Some(id.as_str())
    );
    assert_eq!(attachment(ingress)?, (200, json!(314159)));
    let (code, body) = read_agent(ingress)?;
    assert_eq!(
        (
            code,
            &body["commit"],
            &body["references"][0]["attachment"]["id"]
        ),
        (200, &json!(commit), &json!(id))
    );
    Ok(())
}
