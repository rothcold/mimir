//! The normal Hosted binary with the knowledge base off (default) and on: capability, Git
//! socket, Noise editing and a real Git working copy against one formal commit.
use super::{BINARY, PASSWORD, USERNAME, Workspace, denied, disposable_pg_socket, login, request};
use rothcold_noise_protocol::v1::{
    Capability, ErrorCode, KnowledgeContent, KnowledgeEdit, KnowledgeIdentity,
    KnowledgeLibraryKind, Outcome, Request,
};
use rothcold_noise_protocol::v1::{KnowledgeRegionChoice, KnowledgeResolution};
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
            .env("GIT_SSH_VARIANT", "simple")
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

    let (_server, addr, _, _) = workspace.serve_with(configured(Some("1")))?;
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
    assert_eq!(libraries[0].clone_url, format!("{GIT_URL}/{library}.git"));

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
    let algorithm_and_key: Vec<&str> = USER_KEY.split(' ').collect();
    std::fs::write(
        &ssh,
        format!(
            "#!/bin/sh\nfor last; do :; done\nline=$(\"{binary}\" git-auth \"{socket}\" {alg} {key})\n[ -n \"$line\" ] || {{ echo 'Permission denied (publickey).' >&2; exit 255; }}\ncmd=${{line#*command=\\\"}}\ncmd=${{cmd%%\\\"*}}\nSSH_ORIGINAL_COMMAND=\"$last\" exec $cmd\n",
            binary = BINARY,
            socket = git_socket.display(),
            alg = algorithm_and_key[0],
            key = algorithm_and_key[1],
        ),
    )?;
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755))?;
    let git = Git {
        root: temp.path(),
        ssh,
    };
    let url = format!("{GIT_URL}/{library}.git");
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
    let out = git.run(&copy, &["pull", "--quiet", "--no-rebase", "origin", "main"])?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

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

fn regions(choice: KnowledgeRegionChoice, id: &str) -> Request {
    Request::KnowledgeResolveFile {
        id: id.into(),
        path: "notes/发布规范.md".into(),
        resolution: KnowledgeResolution::Regions {
            choices: vec![choice],
        },
    }
}

/// Review findings: the preview shows every file publishing changes, publishing binds the
/// draft the owner saw, and a publish racing a dismissal from another device never moves main
/// for an item that ends dismissed.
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
    assert!(matches!(
        request(owner, regions(KnowledgeRegionChoice::Current, id))?,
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
        request(&mut other, regions(KnowledgeRegionChoice::Candidate, id))?,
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

    // Publish and dismiss at once from two devices.
    let (published, dismissed) = std::thread::scope(|scope| {
        let publishing = scope.spawn(|| owner.exchange(&publish(&second)));
        let dismissing =
            scope.spawn(|| other.exchange(&Request::KnowledgeDismiss { id: id.into() }));
        (publishing.join(), dismissing.join())
    });
    let published = matches!(published, Ok(Ok(Ok(Outcome::KnowledgeSaved { .. }))));
    let dismissed = matches!(dismissed, Ok(Ok(Ok(Outcome::Ok))));
    assert!(published != dismissed, "exactly one decision wins");
    let Outcome::KnowledgeLibraries { libraries } = request(owner, Request::KnowledgeLibraries {})?
    else {
        return Err(io::Error::other("expected libraries"));
    };
    let head = libraries[0].head.clone();
    if published {
        assert_eq!(head.as_deref(), Some(second.as_str()));
    } else {
        assert_eq!(head.as_deref(), Some(current));
    }
    Ok(())
}
