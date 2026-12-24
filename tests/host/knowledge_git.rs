//! Real `git` clients against the knowledge Git entry: the forced command, stream passing over
//! the private socket, the server-owned pre-receive hook and per-identity ref visibility.
//! OpenSSH itself is replaced by a `GIT_SSH_COMMAND` script that runs the same forced command.
use rothcold_agent::knowledge::{
    git::{Access, Authority, Service},
    hook::{LibraryKind, Policy, Pusher, Update},
    repo::Repo,
};
use rothcold_host_store::knowledge::GitTarget;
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
    aliases: HashMap<(String, String), Uuid>,
    /// Real OpenSSH public keys (base64 blob) and the fixture key name they stand for.
    openssh: Mutex<HashMap<String, &'static str>>,
    revoked: AtomicBool,
    revoke_on_push: AtomicBool,
    write_lock: Arc<tokio::sync::Mutex<()>>,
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
        if let Some(name) = self.0.openssh.lock().ok()?.get(key) {
            return Some((*name).to_owned());
        }
        identity(key).map(|_| key.to_owned())
    }

    async fn open(&self, key: &str, target: GitTarget, _write: bool) -> Option<Access> {
        let (account, pusher, id) = identity(key)?;
        let library = match target {
            GitTarget::Id(id) => id,
            GitTarget::Named { username, name } => *self.0.aliases.get(&(username, name))?,
        };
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

    async fn write_lock(&self, _library: Uuid) -> tokio::sync::OwnedMutexGuard<()> {
        self.0.write_lock.clone().lock_owned().await
    }

    async fn recheck(
        &self,
        _key: &str,
        _access: &Access,
        _updates: Vec<Update>,
    ) -> Result<(), &'static str> {
        assert!(self.0.write_lock.try_lock().is_err());
        if self.0.revoked.load(Ordering::SeqCst) || self.0.revoke_on_push.load(Ordering::SeqCst) {
            return Err("access revoked");
        }
        Ok(())
    }

    async fn received(&self, key: &str, _access: &Access, updates: Vec<Update>) {
        assert!(self.0.write_lock.try_lock().is_err());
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
    socket: PathBuf,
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
        for (username, library) in [("rothcold", global), ("stranger", stranger_library)] {
            fixture
                .aliases
                .insert((username.into(), "knowledge-base".into()), library);
        }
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
            socket,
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
            .env("GIT_SSH_VARIANT", "ssh")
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

fn synthetic_text(size: usize) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    use std::io::Read as _;
    let mut random = vec![0; size];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut random)?;
    Ok(random.into_iter().map(|byte| b'!' + byte % 90).collect())
}

fn incoming_pack_size(
    h: &Harness,
    work: &Path,
    base: &str,
) -> Result<usize, Box<dyn std::error::Error>> {
    let mut command = std::process::Command::new("git");
    command
        .current_dir(work)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").ok_or("PATH is unset")?)
        .env("HOME", &h.root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(["pack-objects", "--stdout", "--revs"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    let mut child = command.spawn()?;
    use std::io::Write as _;
    child
        .stdin
        .take()
        .ok_or("no pack-objects stdin")?
        .write_all(format!("HEAD\n^{base}\n").as_bytes())?;
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err("git pack-objects failed".into());
    }
    Ok(output.stdout.len())
}

async fn create_empty_commits(h: &Harness, work: &Path, count: usize) -> Test {
    let mut stream = String::new();
    for i in 1..=count {
        stream.push_str(&format!(
            "commit refs/heads/main\nmark :{i}\nauthor Synthetic <synthetic@example.invalid> 0 +0000\ncommitter Synthetic <synthetic@example.invalid> 0 +0000\ndata 1\nx\n"
        ));
        if i == 1 {
            stream.push_str("from refs/remotes/origin/main\n");
        } else {
            stream.push_str(&format!("from :{}\n", i - 1));
        }
        stream.push('\n');
    }
    let mut command = std::process::Command::new("git");
    command
        .current_dir(work)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").ok_or("PATH is unset")?)
        .env("HOME", &h.root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(["fast-import", "--quiet"])
        .stdin(std::process::Stdio::piped());
    let mut child = command.spawn()?;
    use std::io::Write as _;
    child
        .stdin
        .take()
        .ok_or("no fast-import stdin")?
        .write_all(stream.as_bytes())?;
    let status = child.wait()?;
    if !status.success() {
        return Err("git fast-import failed".into());
    }
    Ok(())
}

#[tokio::test]
async fn scp_and_ssh_aliases_share_the_uuid_repository_and_enforce_ownership() -> Test {
    let h = Harness::start().await?;
    let scp = "git@fixture.invalid:rothcold/knowledge-base.git";
    let ssh = "ssh://git@fixture.invalid:2222/rothcold/knowledge-base.git";
    let work = h.clone("user-key", h.global, "work").await?;
    write(&work, "notes.md", b"same repository\n")?;
    commit(&h, &work, "notes").await?;
    let push = h.git(&work, "user-key", &["push", scp, "main"]).await?;
    assert!(push.status.success(), "{}", stderr(&push));

    let clone = h.git(&h.root, "user-key", &["clone", ssh, "named"]).await?;
    assert!(clone.status.success(), "{}", stderr(&clone));
    let by_id = h.clone("user-key", h.global, "by-id").await?;
    for dir in [h.root.join("named"), by_id] {
        assert_eq!(std::fs::read(dir.join("notes.md"))?, b"same repository\n");
    }
    for (key, url) in [
        ("stranger-key", scp),
        (
            "user-key",
            "git@fixture.invalid:stranger/knowledge-base.git",
        ),
        ("user-key", "git@fixture.invalid:rothcold/missing.git"),
    ] {
        let out = h.git(&h.root, key, &["ls-remote", url]).await?;
        assert!(!out.status.success(), "{url}");
        assert!(
            stderr(&out).contains("Mimir: repository not found"),
            "{}",
            stderr(&out)
        );
    }
    Ok(())
}

#[tokio::test]
async fn push_pack_size_limit_accepts_near_limit_and_rejects_over_limit() -> Test {
    let h = Harness::start().await?;
    let work = h.clone("user-key", h.global, "pack-limit").await?;
    let before = h.head(h.global);
    write(&work, "base.txt", b"base\n")?;
    commit(&h, &work, "base").await?;
    let seeded = h
        .git(&work, "user-key", &["push", "--quiet", "origin", "main"])
        .await?;
    assert!(seeded.status.success(), "{}", stderr(&seeded));
    let base = h.head(h.global).ok_or("no main after seed")?;

    // Printable, high-entropy text keeps each file below 512 KiB while producing a pack near
    // the 32 MiB receive limit. Report sizes only; generated content is never logged.
    for i in 0..74 {
        let path = format!("files/{i:03}.txt");
        write(&work, &path, &synthetic_text(512 * 1024)?)?;
    }
    commit(&h, &work, "near pack limit").await?;
    let accepted_pack_size = incoming_pack_size(&h, &work, &base)?;
    assert!(accepted_pack_size < 32 * 1024 * 1024);
    eprintln!("synthetic incoming pack below limit: {accepted_pack_size} bytes");
    let accepted = h
        .git(&work, "user-key", &["push", "--quiet", "origin", "main"])
        .await?;
    assert!(accepted.status.success(), "{}", stderr(&accepted));
    let accepted_local = h.git(&work, "user-key", &["rev-parse", "HEAD"]).await?;
    assert!(accepted_local.status.success());
    let accepted_local = String::from_utf8_lossy(&accepted_local.stdout)
        .trim()
        .to_owned();
    let accepted_remote = h.head(h.global).ok_or("no main after successful push")?;
    assert_eq!(accepted_remote, accepted_local);
    assert_ne!(accepted_remote, base);

    // Use a separate empty library so this one incoming pack exceeds 32 MiB while its
    // resulting formal tree remains below the independent 64 MiB tree limit.
    let rejected_h = Harness::start().await?;
    let rejected_work = rejected_h
        .clone("user-key", rejected_h.global, "over-pack-limit")
        .await?;
    write(&rejected_work, "base.txt", b"base\n")?;
    commit(&rejected_h, &rejected_work, "base").await?;
    let seed = rejected_h
        .git(
            &rejected_work,
            "user-key",
            &["push", "--quiet", "origin", "main"],
        )
        .await?;
    assert!(seed.status.success(), "{}", stderr(&seed));
    let rejected_base = rejected_h
        .head(rejected_h.global)
        .ok_or("no main after over-limit seed")?;
    for i in 0..82 {
        let path = format!("files/{i:03}.txt");
        write(&rejected_work, &path, &synthetic_text(512 * 1024)?)?;
    }
    commit(&rejected_h, &rejected_work, "over pack limit").await?;
    let rejected_pack_size = incoming_pack_size(&rejected_h, &rejected_work, &rejected_base)?;
    eprintln!("synthetic incoming pack above-limit candidate: {rejected_pack_size} bytes");
    assert!(rejected_pack_size > 32 * 1024 * 1024);
    let rejected = rejected_h
        .git(&rejected_work, "user-key", &["push", "origin", "main"])
        .await?;
    assert!(!rejected.status.success(), "over-limit push succeeded");
    assert!(
        stderr(&rejected).contains("pack exceeds maximum allowed size"),
        "expected pack-size rejection, got: {}",
        stderr(&rejected)
    );
    assert_eq!(
        rejected_h.head(rejected_h.global).as_deref(),
        Some(rejected_base.as_str())
    );
    assert_ne!(before, h.head(h.global));
    Ok(())
}

#[tokio::test]
async fn push_accepts_1000_new_commits_and_rejects_1001_atomically() -> Test {
    let h = Harness::start().await?;
    let work = h.clone("user-key", h.global, "commit-limit").await?;
    let initial = h.head(h.global);
    write(&work, "base.txt", b"base\n")?;
    commit(&h, &work, "base").await?;
    let base = h
        .git(&work, "user-key", &["push", "--quiet", "origin", "main"])
        .await?;
    assert!(base.status.success(), "{}", stderr(&base));

    create_empty_commits(&h, &work, 1000).await?;
    let accepted = h
        .git(&work, "user-key", &["push", "--quiet", "origin", "main"])
        .await?;
    assert!(accepted.status.success(), "{}", stderr(&accepted));
    let published = h.head(h.global).ok_or("no main after 1000 commits")?;
    assert_ne!(initial.as_deref(), Some(published.as_str()));

    create_empty_commits(&h, &work, 1001).await?;
    let rejected = h
        .git(&work, "user-key", &["push", "origin", "main"])
        .await?;
    assert!(!rejected.status.success(), "1001-commit push succeeded");
    assert!(
        stderr(&rejected).contains("more than 1000 new commits"),
        "{}",
        stderr(&rejected)
    );
    assert_eq!(h.head(h.global).as_deref(), Some(published.as_str()));
    Ok(())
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

/// Real OpenSSH: an unprivileged sshd with the shipped `host-podman/git/sshd_config`
/// (paths, port and user substituted) authenticates a real key through `git-auth` and runs
/// the forced `git-serve`. Runs when `MIMIR_TEST_SSHD` names an sshd binary.
#[tokio::test]
async fn real_openssh_runs_git_auth_and_the_forced_command() -> Test {
    let Some(sshd) = std::env::var_os("MIMIR_TEST_SSHD") else {
        eprintln!("skipped: set MIMIR_TEST_SSHD to an sshd binary");
        return Ok(());
    };
    let h = Harness::start().await?;
    let keygen = |path: &Path| -> Result<(), Box<dyn std::error::Error>> {
        let out = std::process::Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "synthetic", "-f"])
            .arg(path)
            .output()?;
        if !out.status.success() {
            return Err("ssh-keygen failed".into());
        }
        Ok(())
    };
    keygen(&h.root.join("host_key"))?;
    keygen(&h.root.join("user_key"))?;
    let public = std::fs::read_to_string(h.root.join("user_key.pub"))?;
    let blob = public.split(' ').nth(1).ok_or("no key")?.to_owned();
    h.fixture
        .openssh
        .lock()
        .map_err(|_| "poisoned")?
        .insert(blob, "user-key");
    let user = std::env::var("USER")?;
    let port = std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port();
    let shipped = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../host-podman/git/sshd_config"
    ))?;
    let config = shipped
        .replace(
            "Port 2222",
            &format!("Port {port}\nListenAddress 127.0.0.1"),
        )
        .replace(
            "/etc/mimir-git/ssh_host_ed25519_key",
            &h.root.join("host_key").display().to_string(),
        )
        .replace("AllowUsers git", &format!("AllowUsers {user}"))
        .replace(
            "AuthorizedKeysCommandUser git",
            &format!("AuthorizedKeysCommandUser {user}"),
        )
        // OpenSSH requires a root-owned AuthorizedKeysCommand; the image installs the binary as
        // root. A test build is not, so the root-owned env(1) starts it here.
        .replace(
            "AuthorizedKeysCommand /usr/local/bin/rothcold-agent",
            concat!(
                "AuthorizedKeysCommand /usr/bin/env ",
                env!("CARGO_BIN_EXE_rothcold-agent")
            ),
        )
        .replace("/run/mimir-git/git.sock", &h.socket.display().to_string());
    std::fs::write(h.root.join("sshd_config"), config)?;
    let mut server = tokio::process::Command::new(&sshd)
        .arg("-D")
        .arg("-e")
        .arg("-f")
        .arg(h.root.join("sshd_config"))
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let known = h.root.join("known_hosts");
    let host_public = std::fs::read_to_string(h.root.join("host_key.pub"))?;
    std::fs::write(&known, format!("[127.0.0.1]:{port} {host_public}"))?;
    let ssh_command = format!(
        "ssh -F /dev/null -i {} -o IdentitiesOnly=yes -o UserKnownHostsFile={} -o StrictHostKeyChecking=yes -o BatchMode=yes",
        h.root.join("user_key").display(),
        known.display()
    );
    let url = format!("ssh://{user}@127.0.0.1:{port}/rothcold/knowledge-base.git");
    let run = |args: Vec<String>, cwd: PathBuf| {
        let ssh_command = ssh_command.clone();
        let home = h.root.clone();
        tokio::task::spawn_blocking(move || {
            std::process::Command::new("git")
                .current_dir(cwd)
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .env("HOME", home)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_AUTHOR_NAME", "Synthetic")
                .env("GIT_AUTHOR_EMAIL", "synthetic@example.invalid")
                .env("GIT_COMMITTER_NAME", "Synthetic")
                .env("GIT_COMMITTER_EMAIL", "synthetic@example.invalid")
                .args([
                    "-c",
                    "init.defaultBranch=main",
                    "-c",
                    &format!("core.sshCommand={ssh_command}"),
                ])
                .args(args)
                .output()
        })
    };
    let out = run(
        vec!["clone".into(), "--quiet".into(), url.clone(), "copy".into()],
        h.root.clone(),
    )
    .await??;
    if !out.status.success() {
        let _ = server.start_kill();
        let mut log = String::new();
        if let Some(mut stderr) = server.stderr.take() {
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(1),
                tokio::io::AsyncReadExt::read_to_string(&mut stderr, &mut log),
            )
            .await;
        }
        return Err(format!(
            "clone over real ssh failed: {}\nsshd: {log}",
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    let copy = h.root.join("copy");
    write(&copy, "a.md", b"over openssh\n")?;
    for args in [
        vec!["add", "a.md"],
        vec!["commit", "-qm", "ssh"],
        vec!["push", "--quiet", "origin", "main"],
    ] {
        let out = run(args.into_iter().map(String::from).collect(), copy.clone()).await??;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let head = h.head(h.global).ok_or("missing global head")?;
    let legacy = format!("ssh://{user}@127.0.0.1:{port}/{}.git", h.global);
    let out = run(vec!["ls-remote".into(), legacy, "HEAD".into()], copy).await??;
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(String::from_utf8_lossy(&out.stdout).starts_with(&head));
    // An unregistered key is refused by OpenSSH itself.
    keygen(&h.root.join("other_key"))?;
    let refused = format!(
        "ssh -F /dev/null -i {} -o IdentitiesOnly=yes -o UserKnownHostsFile={} -o StrictHostKeyChecking=yes -o BatchMode=yes",
        h.root.join("other_key").display(),
        known.display()
    );
    let out = tokio::task::spawn_blocking({
        let url = url.clone();
        move || {
            std::process::Command::new("git")
                .args([
                    "-c",
                    &format!("core.sshCommand={refused}"),
                    "ls-remote",
                    &url,
                ])
                .output()
        }
    })
    .await??;
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Permission denied"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = server.start_kill();
    Ok(())
}
