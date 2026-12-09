//! Real `git` clients against the knowledge Git entry: the forced command, stream passing over
//! the private socket, the server-owned pre-receive hook and per-identity ref visibility.
//! OpenSSH itself is replaced by a `GIT_SSH_COMMAND` script that runs the same forced command.
use rothcold_agent::knowledge::{
    git::{Access, Authority, Service},
    hook::{LibraryKind, Policy, Pusher, Update},
    repo::Repo,
};
use std::{
    collections::HashMap,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Output,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use uuid::Uuid;

type Test = Result<(), Box<dyn std::error::Error>>;

struct Library {
    account: Uuid,
    repo: PathBuf,
    kind: LibraryKind,
    agent: Option<&'static str>,
}

#[derive(Default)]
struct Fixture {
    libraries: HashMap<Uuid, Library>,
    revoked: AtomicBool,
    revoke_on_push: AtomicBool,
    received: Mutex<Vec<(String, Vec<Update>)>>,
}

const ACCOUNT: Uuid = Uuid::from_u128(1);
const OTHER_ACCOUNT: Uuid = Uuid::from_u128(2);

fn identity(key: &str) -> Option<(Uuid, Pusher, &'static str)> {
    match key {
        "user-key" => Some((ACCOUNT, Pusher::User, "user")),
        "agent-key" => Some((ACCOUNT, Pusher::Agent, "a1")),
        "stranger-key" => Some((OTHER_ACCOUNT, Pusher::User, "user")),
        _ => None,
    }
}

struct Shared(Arc<Fixture>);

impl Authority for Shared {
    async fn key(&self, _algorithm: &str, key: &str) -> Option<String> {
        identity(key).map(|_| key.to_owned())
    }

    async fn open(&self, key: &str, library: Uuid, _write: bool) -> Option<Access> {
        let (account, pusher, id) = identity(key)?;
        let found = self.0.libraries.get(&library)?;
        if found.account != account || self.0.revoked.load(Ordering::SeqCst) {
            return None;
        }
        if pusher == Pusher::Agent && found.kind == LibraryKind::Agent && found.agent != Some(id) {
            return None;
        }
        Some(Access {
            account,
            library,
            repo: found.repo.clone(),
            policy: Policy {
                pusher,
                id: id.into(),
                library: found.kind,
            },
        })
    }

    async fn recheck(&self, _key: &str, _access: &Access) -> bool {
        !self.0.revoked.load(Ordering::SeqCst) && !self.0.revoke_on_push.load(Ordering::SeqCst)
    }

    async fn received(&self, key: &str, _access: &Access, updates: Vec<Update>) {
        self.0
            .received
            .lock()
            .map(|mut r| r.push((key.to_owned(), updates)))
            .ok();
    }
}

struct Harness {
    _dir: tempfile::TempDir,
    root: PathBuf,
    ssh: PathBuf,
    fixture: Arc<Fixture>,
    global: Uuid,
    agent_library: Uuid,
    other_agent_library: Uuid,
    stranger_library: Uuid,
}

impl Harness {
    async fn start() -> Result<Self, Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().to_owned();
        let mut fixture = Fixture::default();
        let mut make =
            async |account: Uuid, kind, agent| -> Result<Uuid, Box<dyn std::error::Error>> {
                let id = Uuid::new_v4();
                let repo = root.join(format!(
                    "data/workspaces/{}/knowledge/{id}.git",
                    account.simple()
                ));
                Repo::at(&repo).init().await.map_err(|e| format!("{e:?}"))?;
                fixture.libraries.insert(
                    id,
                    Library {
                        account,
                        repo,
                        kind,
                        agent,
                    },
                );
                Ok(id)
            };
        let global = make(ACCOUNT, LibraryKind::Global, None).await?;
        let agent_library = make(ACCOUNT, LibraryKind::Agent, Some("a1")).await?;
        let other_agent_library = make(ACCOUNT, LibraryKind::Agent, Some("a0")).await?;
        let stranger_library = make(OTHER_ACCOUNT, LibraryKind::Global, None).await?;
        let fixture = Arc::new(fixture);
        // Keep the socket path short for macOS sockaddr_un.
        let socket = PathBuf::from(format!("/tmp/mimir-kb-{}.sock", Uuid::new_v4().simple()));
        let binary = PathBuf::from(env!("CARGO_BIN_EXE_rothcold-agent"));
        let service = Service::new(
            Shared(fixture.clone()),
            socket.clone(),
            root.join("data/knowledge-hooks"),
            binary.clone(),
        )?;
        let listener = tokio::net::UnixListener::bind(&socket)?;
        tokio::spawn(service.listen(listener));
        let ssh = root.join("ssh");
        std::fs::write(
            &ssh,
            format!(
                "#!/bin/sh\nfor last; do :; done\nSSH_ORIGINAL_COMMAND=\"$last\" exec \"{}\" git-serve \"{}\" \"$MIMIR_TEST_KEY\"\n",
                binary.display(),
                socket.display()
            ),
        )?;
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755))?;
        Ok(Self {
            _dir: dir,
            root,
            ssh,
            fixture,
            global,
            agent_library,
            other_agent_library,
            stranger_library,
        })
    }

    fn url(library: Uuid) -> String {
        format!("ssh://git@fixture.invalid/{library}.git")
    }

    async fn git(
        &self,
        cwd: &Path,
        key: &str,
        args: &[&str],
    ) -> Result<Output, Box<dyn std::error::Error>> {
        let mut command = std::process::Command::new("git");
        command
            .current_dir(cwd)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_SSH_COMMAND", &self.ssh)
            .env("GIT_SSH_VARIANT", "simple")
            .env("MIMIR_TEST_KEY", key)
            .env("GIT_AUTHOR_NAME", "Synthetic")
            .env("GIT_AUTHOR_EMAIL", "synthetic@example.invalid")
            .env("GIT_COMMITTER_NAME", "Synthetic")
            .env("GIT_COMMITTER_EMAIL", "synthetic@example.invalid")
            .args(["-c", "init.defaultBranch=main", "-c", "protocol.version=2"])
            .args(args);
        Ok(tokio::task::spawn_blocking(move || command.output()).await??)
    }

    async fn clone(
        &self,
        key: &str,
        library: Uuid,
        name: &str,
    ) -> Result<PathBuf, Box<dyn std::error::Error>> {
        let out = self
            .git(
                &self.root,
                key,
                &["clone", "--quiet", &Self::url(library), name],
            )
            .await?;
        if !out.status.success() {
            return Err(format!("clone failed: {}", String::from_utf8_lossy(&out.stderr)).into());
        }
        Ok(self.root.join(name))
    }

    fn head(&self, library: Uuid) -> Option<String> {
        let repo = &self.fixture.libraries.get(&library)?.repo;
        let out = std::process::Command::new("git")
            .arg("--git-dir")
            .arg(repo)
            .args(["rev-parse", "--verify", "--quiet", "refs/heads/main"])
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }
}

fn write(dir: &Path, path: &str, text: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let path = dir.join(path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)?;
    Ok(())
}

async fn commit(h: &Harness, dir: &Path, message: &str) -> Test {
    for args in [vec!["add", "-A"], vec!["commit", "--quiet", "-m", message]] {
        let out = h.git(dir, "user-key", &args).await?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned().into());
        }
    }
    Ok(())
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[tokio::test]
async fn user_pushes_text_and_invalid_pushes_are_rejected_whole() -> Test {
    let h = Harness::start().await?;
    let work = h.clone("user-key", h.global, "user").await?;
    write(&work, "work/README.md", "发布规范\n".as_bytes())?;
    write(&work, "archive/README.md", b"old\n")?;
    commit(&h, &work, "Add notes").await?;
    let out = h
        .git(&work, "user-key", &["push", "--quiet", "origin", "main"])
        .await?;
    assert!(out.status.success(), "{}", stderr(&out));
    let published = h.head(h.global).ok_or("no main")?;
    let received = h.fixture.received.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].0, "user-key");
    assert_eq!(received[0].1[0].reference, "refs/heads/main");
    assert_eq!(received[0].1[0].new.as_deref(), Some(published.as_str()));

    // A binary blob anywhere in the new history rejects the whole push, even if a later
    // commit deletes it; a valid ref in the same push does not land either.
    write(&work, "image.bin", b"GIF89a\0\x01\0")?;
    commit(&h, &work, "binary").await?;
    std::fs::remove_file(work.join("image.bin"))?;
    write(&work, "ok.md", b"ok\n")?;
    commit(&h, &work, "remove binary").await?;
    let out = h
        .git(
            &work,
            "user-key",
            &[
                "push",
                "--atomic",
                "origin",
                "main",
                "main:refs/heads/work/user/side",
            ],
        )
        .await?;
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("Mimir: binary content image.bin"),
        "{}",
        stderr(&out)
    );
    assert_eq!(h.head(h.global).as_deref(), Some(published.as_str()));
    let out = h.git(&work, "user-key", &["ls-remote", "origin"]).await?;
    assert!(!String::from_utf8_lossy(&out.stdout).contains("work/user/side"));
    Ok(())
}

#[tokio::test]
async fn modes_paths_tags_other_refs_force_and_deletion_are_rejected() -> Test {
    let h = Harness::start().await?;
    let work = h.clone("user-key", h.global, "user").await?;
    write(&work, "a.md", b"a\n")?;
    commit(&h, &work, "a").await?;
    let out = h
        .git(&work, "user-key", &["push", "--quiet", "origin", "main"])
        .await?;
    assert!(out.status.success(), "{}", stderr(&out));
    let published = h.head(h.global).ok_or("no main")?;

    let attempt = async |setup: &[&[&str]], expected: &str| -> Test {
        let out = h
            .git(
                &work,
                "user-key",
                &["reset", "--quiet", "--hard", &published],
            )
            .await?;
        assert!(out.status.success());
        for args in setup {
            let out = h.git(&work, "user-key", args).await?;
            assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        }
        let out = h
            .git(
                &work,
                "user-key",
                &["push", "origin", "HEAD:refs/heads/main"],
            )
            .await?;
        assert!(!out.status.success(), "{expected}");
        assert!(
            stderr(&out).contains(expected),
            "{expected}: {}",
            stderr(&out)
        );
        assert_eq!(h.head(h.global).as_deref(), Some(published.as_str()));
        Ok(())
    };
    std::fs::write(work.join("run.sh"), b"echo\n")?;
    attempt(
        &[
            &["add", "run.sh"],
            &["update-index", "--chmod=+x", "run.sh"],
            &["commit", "-qm", "x"],
        ],
        "Mimir: file mode run.sh",
    )
    .await?;
    attempt(
        &[
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("120000,{},link", "78981922613b2afb6025042ff6bd878ac1994e85"),
            ],
            &["commit", "-qm", "l"],
        ],
        "Mimir: symbolic link link",
    )
    .await?;
    attempt(
        &[
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{published},sub"),
            ],
            &["commit", "-qm", "s"],
        ],
        "Mimir: submodule sub",
    )
    .await?;
    std::fs::write(work.join("CON.md"), b"x\n")?;
    attempt(
        &[&["add", "CON.md"], &["commit", "-qm", "p"]],
        "Mimir: path CON.md",
    )
    .await?;
    std::fs::write(work.join("A.md"), b"x\n")?;
    attempt(
        &[&["update-index", "--add", "A.md"], &["commit", "-qm", "c"]],
        "Mimir: case collision",
    )
    .await?;
    std::fs::write(work.join("big.md"), vec![b'a'; 512 * 1024 + 1])?;
    attempt(
        &[&["add", "big.md"], &["commit", "-qm", "b"]],
        "Mimir: too large big.md",
    )
    .await?;

    let out = h
        .git(
            &work,
            "user-key",
            &["reset", "--quiet", "--hard", &published],
        )
        .await?;
    assert!(out.status.success());
    for (refspec, expected) in [
        ("HEAD:refs/tags/v1", "ref not allowed refs/tags/v1"),
        ("HEAD:refs/heads/other", "ref not allowed refs/heads/other"),
        (
            "HEAD:refs/mimir/pending/x",
            "ref not allowed refs/mimir/pending/x",
        ),
        (":refs/heads/main", "cannot delete refs/heads/main"),
    ] {
        let out = h
            .git(&work, "user-key", &["push", "origin", refspec])
            .await?;
        assert!(!out.status.success(), "{refspec}");
        assert!(
            stderr(&out).contains(expected),
            "{refspec}: {}",
            stderr(&out)
        );
    }
    let out = h
        .git(&work, "user-key", &["tag", "-a", "-m", "t", "annotated"])
        .await?;
    assert!(out.status.success());
    let out = h
        .git(
            &work,
            "user-key",
            &["push", "origin", "annotated:refs/heads/work/user/t"],
        )
        .await?;
    assert!(!out.status.success());
    // Rewritten history: non-fast-forward even with --force.
    write(&work, "b.md", b"b\n")?;
    let out = h
        .git(
            &work,
            "user-key",
            &["commit", "--quiet", "--amend", "-am", "rewritten"],
        )
        .await?;
    assert!(out.status.success());
    let out = h
        .git(
            &work,
            "user-key",
            &["push", "--force", "origin", "HEAD:refs/heads/main"],
        )
        .await?;
    assert!(!out.status.success());
    assert_eq!(h.head(h.global).as_deref(), Some(published.as_str()));
    Ok(())
}

#[tokio::test]
async fn agent_can_only_propose_in_the_global_library_and_sees_only_its_refs() -> Test {
    let h = Harness::start().await?;
    let work = h.clone("user-key", h.global, "user").await?;
    write(&work, "a.md", b"a\n")?;
    commit(&h, &work, "a").await?;
    for refspec in ["main", "main:refs/heads/work/user/draft"] {
        let out = h
            .git(&work, "user-key", &["push", "--quiet", "origin", refspec])
            .await?;
        assert!(out.status.success(), "{}", stderr(&out));
    }
    let published = h.head(h.global).ok_or("no main")?;

    let agent = h.clone("agent-key", h.global, "agent").await?;
    write(&agent, "a.md", b"agent edit\n")?;
    commit(&h, &agent, "agent edit").await?;
    let out = h
        .git(&agent, "agent-key", &["push", "origin", "main"])
        .await?;
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("accepts Agent changes only as proposals"),
        "{}",
        stderr(&out)
    );
    assert_eq!(h.head(h.global).as_deref(), Some(published.as_str()));
    for refspec in [
        "main:refs/heads/proposals/a0/x",
        "main:refs/heads/work/a1/x",
        "main:refs/heads/work/user/x",
    ] {
        let out = h
            .git(&agent, "agent-key", &["push", "origin", refspec])
            .await?;
        assert!(!out.status.success(), "{refspec}");
    }
    let out = h
        .git(
            &agent,
            "agent-key",
            &[
                "push",
                "--quiet",
                "origin",
                "main:refs/heads/proposals/a1/edit",
            ],
        )
        .await?;
    assert!(out.status.success(), "{}", stderr(&out));

    let listing = h.git(&agent, "agent-key", &["ls-remote", "origin"]).await?;
    let listing = String::from_utf8_lossy(&listing.stdout).into_owned();
    assert!(listing.contains("refs/heads/main"));
    assert!(listing.contains("refs/heads/proposals/a1/edit"));
    assert!(!listing.contains("work/user/draft"), "{listing}");
    // A hidden commit cannot be fetched by its object name either.
    let draft = h.git(&work, "user-key", &["rev-parse", "HEAD"]).await?;
    let draft = String::from_utf8_lossy(&draft.stdout).trim().to_owned();
    write(&work, "secret.md", b"private draft\n")?;
    commit(&h, &work, "secret").await?;
    let out = h
        .git(
            &work,
            "user-key",
            &[
                "push",
                "--quiet",
                "origin",
                "HEAD:refs/heads/work/user/secret",
            ],
        )
        .await?;
    assert!(out.status.success(), "{}", stderr(&out));
    let secret = h.git(&work, "user-key", &["rev-parse", "HEAD"]).await?;
    let secret = String::from_utf8_lossy(&secret.stdout).trim().to_owned();
    assert_ne!(secret, draft);
    for protocol in ["protocol.version=0", "protocol.version=2"] {
        let out = h
            .git(
                &agent,
                "agent-key",
                &["-c", protocol, "fetch", "origin", &secret],
            )
            .await?;
        assert!(!out.status.success(), "{protocol}");
    }
    let user_view = h.git(&work, "user-key", &["ls-remote", "origin"]).await?;
    assert!(String::from_utf8_lossy(&user_view.stdout).contains("refs/heads/proposals/a1/edit"));
    Ok(())
}

#[tokio::test]
async fn agent_writes_its_bound_library_but_no_other_and_accounts_stay_isolated() -> Test {
    let h = Harness::start().await?;
    let agent = h.clone("agent-key", h.agent_library, "agent").await?;
    write(&agent, "notes/排查记录.md", "上次发布\n".as_bytes())?;
    commit(&h, &agent, "notes").await?;
    let out = h
        .git(
            &agent,
            "agent-key",
            &[
                "push",
                "--quiet",
                "origin",
                "main",
                "main:refs/heads/work/a1/conflict",
            ],
        )
        .await?;
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(h.head(h.agent_library).is_some());
    let received = h.fixture.received.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(received.last().map(|r| r.0.as_str()), Some("agent-key"));

    for (key, library) in [
        ("agent-key", h.other_agent_library),
        ("stranger-key", h.global),
        ("user-key", h.stranger_library),
        ("unknown", h.global),
    ] {
        let out = h
            .git(&h.root, key, &["ls-remote", &Harness::url(library)])
            .await?;
        assert!(!out.status.success(), "{key}");
        if key != "unknown" {
            assert!(
                stderr(&out).contains("Mimir: repository not found"),
                "{}",
                stderr(&out)
            );
        }
    }
    let missing = h
        .git(
            &h.root,
            "user-key",
            &["ls-remote", &Harness::url(Uuid::new_v4())],
        )
        .await?;
    assert!(stderr(&missing).contains("Mimir: repository not found"));
    Ok(())
}

#[tokio::test]
async fn revocation_rejects_the_next_push_of_an_open_session() -> Test {
    let h = Harness::start().await?;
    let work = h.clone("user-key", h.global, "user").await?;
    write(&work, "a.md", b"a\n")?;
    commit(&h, &work, "a").await?;
    h.fixture.revoked.store(true, Ordering::SeqCst);
    let out = h
        .git(&work, "user-key", &["push", "origin", "main"])
        .await?;
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("Mimir: repository not found"),
        "{}",
        stderr(&out)
    );
    assert_eq!(h.head(h.global), None);
    Ok(())
}

#[tokio::test]
async fn access_is_rechecked_before_a_push_is_accepted() -> Test {
    let h = Harness::start().await?;
    let work = h.clone("user-key", h.global, "user").await?;
    write(&work, "a.md", b"a\n")?;
    commit(&h, &work, "a").await?;
    // The session opens, then access changes before the hook runs.
    h.fixture.revoke_on_push.store(true, Ordering::SeqCst);
    let out = h
        .git(&work, "user-key", &["push", "origin", "main"])
        .await?;
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("Mimir: access revoked"),
        "{}",
        stderr(&out)
    );
    assert_eq!(h.head(h.global), None);
    Ok(())
}
