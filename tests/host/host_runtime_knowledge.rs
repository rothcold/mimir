//! The normal Hosted binary with the knowledge base off (default) and on: capability, Git
//! socket, Noise editing and a real Git working copy against one formal commit.
use super::{BINARY, PASSWORD, USERNAME, Workspace, denied, disposable_pg_socket, login, request};
use rothcold_noise_protocol::v1::{
    AgentPairDecision, KnowledgeDecision, KnowledgePairChoice, KnowledgePendingKind,
    KnowledgeRegionChoice, KnowledgeResolution,
};
use rothcold_noise_protocol::v1::{
    Capability, ErrorCode, KnowledgeContent, KnowledgeEdit, KnowledgeIdentity,
    KnowledgeLibraryKind, Outcome, Request,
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
    ssh_wrapper(&ssh, &git_socket, USER_KEY)?;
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
    let algorithm_and_key: Vec<&str> = key.split(' ').collect();
    std::fs::write(
        path,
        format!(
            "#!/bin/sh\nfor last; do :; done\nline=$(\"{binary}\" git-auth \"{socket}\" {alg} {key})\n[ -n \"$line\" ] || {{ echo 'Permission denied (publickey).' >&2; exit 255; }}\ncmd=${{line#*command=\\\"}}\ncmd=${{cmd%%\\\"*}}\nSSH_ORIGINAL_COMMAND=\"$last\" exec $cmd\n",
            binary = BINARY,
            socket = git_socket.display(),
            alg = algorithm_and_key[0],
            key = algorithm_and_key[1],
        ),
    )?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

fn field(value: &serde_json::Value, name: &str) -> io::Result<String> {
    value[name]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other(format!("missing {name}: {value}")))
}

/// A newly paired Agent set up as the Gateway does it: pairing with a new Agent library, hello
/// on the live connection, the key request on a poll, then registration. Returns the proposals
/// prefix, which the Agent learns from the libraries result alone.
fn paired_agent(
    ingress: std::net::SocketAddr,
    owner: &mut super::Client,
    dsn: &str,
) -> io::Result<String> {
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
    // The key request arrives on a poll, possibly after a profile sync.
    let mut key_request = None;
    for _ in 0..5 {
        let claim = json!({"backend":"hermes"});
        let (_, poll) = super::integration(ingress, "claim", &token, Some(&connection), claim)?;
        if poll["knowledge_key"] == json!(true) {
            key_request = Some(field(&poll, "request_id")?);
            break;
        }
    }
    let key_request = key_request.ok_or_else(|| io::Error::other("no key request"))?;
    let register = json!({"op":"register_key","request_id":key_request,"public_key":AGENT_KEY});
    let (_, registered) = super::integration(ingress, "knowledge", &token, None, register)?;
    assert_eq!(registered["status"], "ok", "{registered}");
    let libraries = json!({"op":"libraries"});
    let (_, libraries) = super::integration(ingress, "knowledge", &token, None, libraries)?;
    let global = libraries["libraries"]
        .as_array()
        .and_then(|all| all.iter().find(|l| l["kind"] == "global"))
        .ok_or_else(|| io::Error::other(format!("no global library: {libraries}")))?;
    let prefix = field(global, "branch_prefix")?;
    assert!(prefix.starts_with("refs/heads/proposals/") && prefix.ends_with('/'));
    Ok(prefix)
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
    let prefix = paired_agent(ingress, owner, dsn)?;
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

    // Approve and reject at once from two devices: exactly one wins.
    let first = commit("agent-one.md")?;
    assert!(push("one")?.status.success());
    let [id] = &proposals(owner)?[..] else {
        return Err(io::Error::other("expected one proposal"));
    };
    let reviewed = review(owner, id)?;
    assert_eq!(reviewed.0, first);
    let (mut other, _, _) = login(addr, pin, PASSWORD)?;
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
    let approved = saved(request(owner, decide(id, &(proposal, current), true))?)?;
    assert_eq!(approved, result);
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
