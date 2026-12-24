//! The Git entry (ADR 0003 D1). OpenSSH authenticates the key and runs `git-serve`, which hands
//! its standard streams to the server over a private Unix socket. The server rechecks the
//! identity, then runs `git upload-pack` or `git receive-pack` with its own hook and policy.
use super::hook::{self, Policy, Update};
use super::repo::isolated;
use rothcold_host_store::knowledge::GitTarget;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    io::{self, BufRead, BufReader, IoSlice, IoSliceMut, Read as _, Write},
    mem::MaybeUninit,
    os::{
        fd::{AsFd, OwnedFd},
        unix::{fs::PermissionsExt, net::UnixStream as StdStream},
    },
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader as AsyncBufReader, Interest},
    net::{UnixListener, UnixStream},
};
use uuid::Uuid;

const MAX_MESSAGE: usize = 64 * 1024;
pub const MAX_PACK: u64 = 32 * 1024 * 1024;
pub const MAX_LIBRARY_DISK: u64 = 256 * 1024 * 1024;
pub const MAX_ACCOUNT_DISK: u64 = 1024 * 1024 * 1024;
const ACCOUNT_SESSIONS: usize = 4;
const TOTAL_SESSIONS: usize = 32;
const HOURLY_SESSIONS: usize = 120;
const SOCKET_ENV: &str = "ROTHCOLD_KNOWLEDGE_SOCKET";
const SESSION_ENV: &str = "ROTHCOLD_KNOWLEDGE_SESSION";
const HOOK_ENV: &str = "ROTHCOLD_KNOWLEDGE_HOOK";
const DELETE_ONLY_ENV: &str = "ROTHCOLD_KNOWLEDGE_DELETE_ONLY";

/// The server's view of keys, libraries and access. Every call reflects current state.
pub trait Authority: Send + Sync + 'static {
    /// The registered key ID for an OpenSSH public key, if any.
    fn key(&self, algorithm: &str, key: &str) -> impl Future<Output = Option<String>> + Send;
    /// Opens a library for one key. A missing library and a denied one give the same error.
    fn open(
        &self,
        key: &str,
        target: GitTarget,
        write: bool,
    ) -> impl Future<Output = Option<Access>> + Send;
    /// Shared with editor writes, decisions and online snapshots.
    fn write_lock(
        &self,
        library: Uuid,
    ) -> impl Future<Output = tokio::sync::OwnedMutexGuard<()>> + Send;
    /// Recheck access and proposal capacity under the write lock before any ref moves.
    fn recheck(
        &self,
        key: &str,
        access: &Access,
        updates: Vec<Update>,
    ) -> impl Future<Output = Result<(), &'static str>> + Send;
    /// Ref updates that `receive-pack` committed, with the identity that pushed them.
    fn received(
        &self,
        key: &str,
        access: &Access,
        updates: Vec<Update>,
    ) -> impl Future<Output = ()> + Send;
}

#[derive(Clone, Debug)]
pub struct Access {
    pub account: Uuid,
    pub library: Uuid,
    pub repo: PathBuf,
    pub policy: Policy,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Message {
    Auth {
        algorithm: String,
        key: String,
    },
    Serve {
        key: String,
        command: String,
    },
    Check {
        session: String,
        updates: Vec<Update>,
    },
    Received {
        session: String,
        updates: Vec<Update>,
    },
}

#[derive(Default, Serialize, Deserialize)]
struct Reply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exit: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    policy: Option<Policy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rejection: Option<String>,
}

#[derive(Default)]
struct Limits {
    active: HashMap<Uuid, usize>,
    total: usize,
    recent: HashMap<String, VecDeque<Instant>>,
}

struct Slot {
    limits: Arc<Mutex<Limits>>,
    account: Uuid,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut limits = lock(&self.limits);
        limits.total -= 1;
        if let Some(count) = limits.active.get_mut(&self.account) {
            *count -= 1;
            if *count == 0 {
                limits.active.remove(&self.account);
            }
        }
    }
}

struct Session {
    key: String,
    access: Access,
    guard: Option<tokio::sync::OwnedMutexGuard<()>>,
}

pub struct Service<A> {
    authority: A,
    socket: PathBuf,
    hooks: PathBuf,
    binary: PathBuf,
    sessions: Mutex<HashMap<String, Session>>,
    limits: Arc<Mutex<Limits>>,
}

impl<A: Authority> Service<A> {
    /// `hooks` is a server-owned directory; `binary` is this executable, run as the hook.
    pub fn new(
        authority: A,
        socket: PathBuf,
        hooks: PathBuf,
        binary: PathBuf,
    ) -> io::Result<Arc<Self>> {
        std::fs::create_dir_all(&hooks)?;
        for phase in ["pre-receive", "post-receive"] {
            let path = hooks.join(phase);
            std::fs::write(
                &path,
                format!("#!/bin/sh\nexec \"${HOOK_ENV}\" knowledge-hook {phase}\n"),
            )?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
        }
        Ok(Arc::new(Self {
            authority,
            socket,
            hooks,
            binary,
            sessions: Mutex::new(HashMap::new()),
            limits: Arc::new(Mutex::new(Limits::default())),
        }))
    }

    pub async fn listen(self: Arc<Self>, listener: UnixListener) -> io::Result<()> {
        loop {
            let (stream, _) = listener.accept().await?;
            let service = self.clone();
            tokio::spawn(async move {
                let _ = service.connection(stream).await;
            });
        }
    }

    async fn connection(&self, stream: UnixStream) -> io::Result<()> {
        let (message, fds) = receive(&stream).await?;
        let reply = match message {
            Message::Auth { algorithm, key } => Reply {
                key: self.authority.key(&algorithm, &key).await,
                ..Reply::default()
            },
            Message::Serve { key, command } => {
                let [stdin, stdout, stderr]: [OwnedFd; 3] = fds
                    .try_into()
                    .map_err(|_| io::Error::other("expected three streams"))?;
                let exit = self.serve(&key, &command, stdin, stdout, stderr).await;
                Reply {
                    exit: Some(exit),
                    ..Reply::default()
                }
            }
            Message::Check { session, updates } => {
                // Wait only after the client has uploaded the pack. Keep the lock until Git
                // exits, including rejection paths that never run post-receive.
                let current = lock(&self.sessions)
                    .get(&session)
                    .map(|s| (s.key.clone(), s.access.clone()));
                let mut reply = Reply::default();
                if let Some((key, access)) = current {
                    let guard = self.authority.write_lock(access.library).await;
                    if let Err(reason) = self.authority.recheck(&key, &access, updates).await {
                        reply.rejection = Some(reason.into());
                    } else if let Some(active) = lock(&self.sessions).get_mut(&session) {
                        active.guard = Some(guard);
                        reply.policy = Some(access.policy);
                    }
                }
                reply
            }
            Message::Received { session, updates } => {
                let current = lock(&self.sessions)
                    .get(&session)
                    .filter(|s| s.guard.is_some())
                    .map(|s| (s.key.clone(), s.access.clone()));
                if let Some((key, access)) = current {
                    self.authority.received(&key, &access, updates).await;
                }
                Reply::default()
            }
        };
        let mut line = serde_json::to_vec(&reply).map_err(io::Error::other)?;
        line.push(b'\n');
        let mut stream = stream;
        stream.write_all(&line).await
    }

    async fn serve(
        &self,
        key: &str,
        command: &str,
        stdin: OwnedFd,
        stdout: OwnedFd,
        stderr: OwnedFd,
    ) -> i32 {
        let mut stderr = std::fs::File::from(stderr);
        let mut fail = |message: &str| {
            let _ = writeln!(stderr, "Mimir: {message}");
            128
        };
        let Some((write, target)) = parse_command(command) else {
            return fail("only git clone, fetch and push are available");
        };
        let Some(access) = self.authority.open(key, target, write).await else {
            return fail("repository not found");
        };
        let Some(_slot) = self.slot(access.account, key) else {
            return fail("too many Git sessions; try again later");
        };
        // Capture usage before receive-pack creates its quarantine. Only the hook can
        // distinguish a deletion from an ordinary push.
        let delete_only = write && !within_quota(&access.repo).await;
        let session = Uuid::new_v4().simple().to_string();
        lock(&self.sessions).insert(
            session.clone(),
            Session {
                key: key.to_owned(),
                access: access.clone(),
                guard: None,
            },
        );
        let mut child = self.git(&access, write, &session);
        if delete_only {
            child.env(DELETE_ONLY_ENV, "1");
        }
        child
            .stdin(Stdio::from(stdin))
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr))
            .kill_on_drop(true);
        let exit = match child.spawn() {
            Ok(mut child) => child
                .wait()
                .await
                .ok()
                .and_then(|s| s.code())
                .unwrap_or(128),
            Err(_) => 128,
        };
        lock(&self.sessions).remove(&session);
        exit
    }

    fn git(&self, access: &Access, write: bool, session: &str) -> tokio::process::Command {
        let mut command = isolated(None);
        command
            .env("ROTHCOLD_AGENT_MODE", "hosted")
            .env(HOOK_ENV, &self.binary)
            .env(SOCKET_ENV, &self.socket)
            .env(SESSION_ENV, session);
        let mut config = vec![
            format!("core.hooksPath={}", self.hooks.display()),
            "receive.fsckObjects=true".into(),
            "receive.denyNonFastForwards=true".into(),
            "receive.denyDeletes=false".into(),
            "receive.advertisePushOptions=false".into(),
            "receive.advertiseAtomic=true".into(),
            format!("receive.maxInputSize={MAX_PACK}"),
            "uploadpack.allowFilter=false".into(),
            "uploadpack.allowAnySHA1InWant=false".into(),
            "uploadpack.allowReachableSHA1InWant=false".into(),
            "uploadpack.allowTipSHA1InWant=false".into(),
        ];
        config.extend(
            access
                .policy
                .visible()
                .into_iter()
                .map(|r| format!("transfer.hideRefs={r}")),
        );
        for entry in config {
            command.arg("-c").arg(entry);
        }
        // No GIT_PROTOCOL: protocol v0 checks every want against the advertised refs.
        if write {
            command.arg("receive-pack");
        } else {
            command.args(["upload-pack", "--strict"]);
        }
        command.arg(&access.repo);
        command
    }

    fn slot(&self, account: Uuid, key: &str) -> Option<Slot> {
        let mut limits = lock(&self.limits);
        let now = Instant::now();
        let recent = limits.recent.entry(key.to_owned()).or_default();
        while recent
            .front()
            .is_some_and(|t| now.duration_since(*t) > Duration::from_secs(3600))
        {
            recent.pop_front();
        }
        if recent.len() >= HOURLY_SESSIONS {
            return None;
        }
        recent.push_back(now);
        if limits.total >= TOTAL_SESSIONS
            || limits.active.get(&account).copied().unwrap_or(0) >= ACCOUNT_SESSIONS
        {
            return None;
        }
        limits.total += 1;
        *limits.active.entry(account).or_default() += 1;
        Some(Slot {
            limits: self.limits.clone(),
            account,
        })
    }
}

/// D12 checks the current logical size, not an estimate for the incoming commit.
pub async fn within_quota(repo: &Path) -> bool {
    let repo = repo.to_owned();
    tokio::task::spawn_blocking(move || {
        disk_usage(&repo) <= MAX_LIBRARY_DISK
            && repo
                .parent()
                .is_some_and(|dir| disk_usage(dir) <= MAX_ACCOUNT_DISK)
    })
    .await
    .unwrap_or(false)
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn disk_usage(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(path)
        .map(|entries| entries.flatten().map(|e| disk_usage(&e.path())).sum())
        .unwrap_or(0)
}

/// `git-upload-pack '/<username>/<name>.git'` or `git-receive-pack '<uuid>'`, as sent by OpenSSH.
pub fn parse_command(command: &str) -> Option<(bool, GitTarget)> {
    let (service, argument) = command.split_once(' ')?;
    let write = match service {
        "git-upload-pack" => false,
        "git-receive-pack" => true,
        _ => return None,
    };
    let argument = argument.strip_prefix('\'')?.strip_suffix('\'')?;
    let argument = argument.strip_prefix('/').unwrap_or(argument);
    let argument = argument.strip_suffix('/').unwrap_or(argument);
    let path = argument.strip_suffix(".git").unwrap_or(argument);
    Some((write, GitTarget::parse(path)?))
}

async fn receive(stream: &UnixStream) -> io::Result<(Message, Vec<OwnedFd>)> {
    let mut data = Vec::new();
    let mut fds = Vec::new();
    while !data.contains(&b'\n') {
        if data.len() > MAX_MESSAGE {
            return Err(io::Error::other("message too large"));
        }
        let mut buffer = [0u8; 4096];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(3))];
        stream.readable().await?;
        let read = stream.try_io(Interest::READABLE, || {
            let mut control = rustix::net::RecvAncillaryBuffer::new(&mut space);
            let message = rustix::net::recvmsg(
                stream,
                &mut [IoSliceMut::new(&mut buffer)],
                &mut control,
                rustix::net::RecvFlags::empty(),
            )?;
            for item in control.drain() {
                if let rustix::net::RecvAncillaryMessage::ScmRights(received) = item {
                    fds.extend(received);
                }
            }
            Ok(message.bytes)
        });
        match read {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => data.extend_from_slice(&buffer[..n]),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => continue,
            Err(error) => return Err(error),
        }
        if fds.len() > 3 {
            return Err(io::Error::other("too many streams"));
        }
    }
    let end = data.iter().position(|b| *b == b'\n').unwrap_or(data.len());
    let message = serde_json::from_slice(&data[..end]).map_err(io::Error::other)?;
    Ok((message, fds))
}

fn request(
    socket: &Path,
    message: &Message,
    fds: &[std::os::fd::BorrowedFd<'_>],
) -> io::Result<Reply> {
    let stream = StdStream::connect(socket)?;
    let mut line = serde_json::to_vec(message).map_err(io::Error::other)?;
    line.push(b'\n');
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(3))];
    let mut control = rustix::net::SendAncillaryBuffer::new(&mut space);
    if !fds.is_empty() && !control.push(rustix::net::SendAncillaryMessage::ScmRights(fds)) {
        return Err(io::Error::other("unable to pass streams"));
    }
    let sent = rustix::net::sendmsg(
        &stream,
        &[IoSlice::new(&line)],
        &mut control,
        rustix::net::SendFlags::empty(),
    )?;
    (&stream).write_all(&line[sent..])?;
    let mut reply = String::new();
    BufReader::new(&stream)
        .take(MAX_MESSAGE as u64)
        .read_line(&mut reply)?;
    serde_json::from_str(&reply).map_err(io::Error::other)
}

/// `AuthorizedKeysCommand rothcold-agent git-auth <socket> %t %k`: prints a forced-command
/// line for a registered key, or nothing.
pub fn auth(socket: &Path, algorithm: &str, key: &str) -> io::Result<()> {
    let printable = |s: &str| {
        !s.is_empty()
            && s.len() <= 16 * 1024
            && s.bytes().all(|b| b.is_ascii_graphic() && b != b'"')
    };
    if !printable(algorithm) || !printable(key) || !socket.to_str().is_some_and(printable) {
        return Ok(());
    }
    let reply = request(
        socket,
        &Message::Auth {
            algorithm: algorithm.into(),
            key: key.into(),
        },
        &[],
    )?;
    if let Some(id) = reply.key.filter(|id| printable(id)) {
        let binary = std::env::current_exe()?;
        let binary = binary
            .to_str()
            .filter(|b| printable(b))
            .ok_or_else(|| io::Error::other("unprintable path"))?;
        println!(
            "restrict,command=\"{binary} git-serve {} {id}\" {algorithm} {key}",
            socket.display()
        );
    }
    Ok(())
}

/// The forced command: passes this session's streams to the server and returns git's status.
pub fn serve(socket: &Path, key: &str) -> io::Result<i32> {
    let command = std::env::var("SSH_ORIGINAL_COMMAND").unwrap_or_default();
    let stdin = io::stdin();
    let stdout = io::stdout();
    let stderr = io::stderr();
    let fds = [stdin.as_fd(), stdout.as_fd(), stderr.as_fd()];
    let reply = request(
        socket,
        &Message::Serve {
            key: key.into(),
            command,
        },
        &fds,
    )?;
    Ok(reply.exit.unwrap_or(128))
}

/// Runs inside `git receive-pack` as the server-owned hook.
pub async fn hook(phase: &str) -> io::Result<i32> {
    let socket =
        PathBuf::from(std::env::var_os(SOCKET_ENV).ok_or_else(|| io::Error::other("no socket"))?);
    let session = std::env::var(SESSION_ENV).map_err(|_| io::Error::other("no session"))?;
    let mut input = String::new();
    io::stdin().take(1 << 20).read_to_string(&mut input)?;
    let updates = match hook::parse_updates(&input) {
        Ok(updates) => updates,
        Err(rejection) => {
            eprintln!("Mimir: {}", rejection.0);
            return Ok(1);
        }
    };
    match phase {
        "pre-receive" => {
            let reply = ask(
                &socket,
                Message::Check {
                    session,
                    updates: updates.clone(),
                },
            )
            .await?;
            let Some(policy) = reply.policy else {
                eprintln!(
                    "Mimir: {}",
                    reply.rejection.as_deref().unwrap_or("access revoked")
                );
                return Ok(1);
            };
            let delete_only = std::env::var_os(DELETE_ONLY_ENV).is_some();
            match hook::check(&policy, &updates, delete_only).await {
                Ok(()) => Ok(0),
                Err(rejection) => {
                    eprintln!("Mimir: {}", rejection.0);
                    Ok(1)
                }
            }
        }
        "post-receive" => {
            ask(&socket, Message::Received { session, updates }).await?;
            Ok(0)
        }
        _ => Ok(1),
    }
}

async fn ask(socket: &Path, message: Message) -> io::Result<Reply> {
    let mut stream = UnixStream::connect(socket).await?;
    let mut line = serde_json::to_vec(&message).map_err(io::Error::other)?;
    line.push(b'\n');
    stream.write_all(&line).await?;
    let mut reply = String::new();
    AsyncBufReader::new(stream).read_line(&mut reply).await?;
    serde_json::from_str(&reply).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::{Access, Authority, GitTarget, Service, Update, parse_command};
    use std::{future::Future, path::PathBuf};
    use uuid::Uuid;

    struct TestAuthority(std::sync::Arc<tokio::sync::Mutex<()>>);

    impl Authority for TestAuthority {
        async fn key(&self, _algorithm: &str, _key: &str) -> Option<String> {
            None
        }

        async fn open(&self, _key: &str, _target: GitTarget, _write: bool) -> Option<Access> {
            None
        }

        fn write_lock(
            &self,
            _library: Uuid,
        ) -> impl Future<Output = tokio::sync::OwnedMutexGuard<()>> + Send {
            self.0.clone().lock_owned()
        }

        async fn recheck(
            &self,
            _key: &str,
            _access: &Access,
            _updates: Vec<Update>,
        ) -> Result<(), &'static str> {
            Err("access revoked")
        }

        async fn received(&self, _key: &str, _access: &Access, _updates: Vec<Update>) {}
    }

    fn make_service() -> (std::sync::Arc<Service<TestAuthority>>, tempfile::TempDir) {
        let root =
            tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error}"));
        let service = Service::new(
            TestAuthority(std::sync::Arc::new(tokio::sync::Mutex::new(()))),
            root.path().join("socket"),
            root.path().join("hooks"),
            PathBuf::from("git"),
        )
        .unwrap_or_else(|error| panic!("could not create test service: {error}"));
        (service, root)
    }

    #[tokio::test]
    async fn git_sessions_enforce_account_global_and_identity_hourly_limits() {
        let (service, _root) = make_service();
        let account = Uuid::from_u128(1);
        let mut account_slots = Vec::new();
        for index in 0..4 {
            account_slots.push(service.slot(account, &format!("ssh-key-account-{index}")));
        }
        assert!(account_slots.iter().all(Option::is_some));
        assert!(service.slot(account, "ssh-key-account-overflow").is_none());
        drop(account_slots);
        assert!(service.slot(account, "ssh-key-account-released").is_some());

        let mut global_slots = Vec::new();
        for index in 0..32 {
            let account = Uuid::from_u128(100 + index);
            let key_id = format!("ssh-key-global-{index}");
            let slot = service.slot(account, &key_id);
            assert!(slot.is_some());
            global_slots.push(slot);
        }
        assert!(
            service
                .slot(Uuid::from_u128(999), "ssh-key-global-overflow")
                .is_none()
        );
        drop(global_slots);

        let hourly_account = Uuid::from_u128(500);
        for _ in 0..120 {
            let slot = service.slot(hourly_account, "ssh-key-hourly");
            assert!(slot.is_some());
            drop(slot);
        }
        assert!(service.slot(hourly_account, "ssh-key-hourly").is_none());
        assert!(
            service
                .slot(hourly_account, "ssh-key-hourly-other-identity")
                .is_some()
        );
    }

    #[test]
    fn only_git_transport_commands_for_a_library_id_or_name_are_served() {
        let id = Uuid::nil();
        for (command, write) in [
            (format!("git-upload-pack '/{id}.git'"), false),
            (format!("git-receive-pack '{id}.git'"), true),
            (format!("git-upload-pack '/{id}'"), false),
        ] {
            assert_eq!(parse_command(&command), Some((write, GitTarget::Id(id))));
        }
        for (command, write) in [
            ("git-upload-pack '/rothcold/knowledge-base.git'", false),
            ("git-receive-pack 'rothcold/knowledge-base.git'", true),
            ("git-upload-pack 'rothcold/knowledge-base'", false),
            ("git-receive-pack '/rothcold/knowledge-base.git/'", true),
        ] {
            let target = GitTarget::Named {
                username: "rothcold".into(),
                name: "knowledge-base".into(),
            };
            assert_eq!(parse_command(command), Some((write, target)));
        }
        for command in [
            format!("git-upload-archive '/{id}.git'"),
            format!("git upload-pack '/{id}.git'"),
            format!("git-upload-pack /{id}.git"),
            format!("git-upload-pack '/../{id}.git'"),
            format!("git-upload-pack '/{}.git'", id.simple()),
            "git-upload-pack '//rothcold/knowledge-base.git'".to_owned(),
            "git-upload-pack 'rothcold//knowledge-base.git'".to_owned(),
            "git-upload-pack 'rothcold/knowledge-base.git//'".to_owned(),
            "git-upload-pack 'rothcold/knowledge-base/extra.git'".to_owned(),
            "git-upload-pack 'rothcold/../knowledge-base.git'".to_owned(),
            "git-upload-pack 'rothcold/..'".to_owned(),
            "git-upload-pack 'rothcold/.git'".to_owned(),
            "git-upload-pack 'rothcold/knowledge-base.git' 'extra'".to_owned(),
            "git-receive-pack 'rothcold/knowledge-base.git'; id".to_owned(),
            "sh -c id".to_owned(),
            String::new(),
        ] {
            assert_eq!(parse_command(&command), None, "{command}");
        }
    }
}
