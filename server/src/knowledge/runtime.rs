//! Process state for the knowledge base: repository paths, per-library write locks, signed
//! cursors, short-lived staged uploads and previews, search limits and the Git authority.
use super::{
    git::{Access, Authority},
    hook::{LibraryKind as HookKind, Policy, Pusher, Update},
    import,
    repo::Repo,
};
use crate::host_state::HostedState;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{hmac, rand::SystemRandom};
use rothcold_host_store::knowledge::{
    GitAccess, GitTarget, KeyOwner, LibraryKind, RefUpdate, parse_public_key,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

const STAGE_LIFETIME: Duration = Duration::from_secs(30 * 60);
const MAX_STAGED_BYTES: usize = 256 * 1024 * 1024;
const MAX_ACCOUNT_STAGED: usize = 64 * 1024 * 1024;
// A full 64 MiB import also retains paths and entry metadata. Empty ZIPs still use a slot.
const MAX_ACCOUNT_PREVIEW_BYTES: usize = 80 * 1024 * 1024;
const MAX_PREVIEW_BYTES: usize = 256 * 1024 * 1024;
const MAX_ACCOUNT_PREVIEWS: usize = 4;
const MAX_PREVIEWS: usize = 32;
const SEARCH_WINDOW: Duration = Duration::from_secs(60);
const SEARCHES_PER_MINUTE: usize = 60;
const ACCOUNT_SEARCHES: usize = 2;
const TOTAL_SEARCHES: usize = 8;

#[derive(Clone, Debug)]
pub struct HostKey {
    pub algorithm: String,
    pub fingerprint: String,
}

/// Operator configuration; the capability is advertised only when this is present.
#[derive(Clone, Debug)]
pub struct Config {
    /// Private socket shared with the Git container.
    pub socket: PathBuf,
    /// For example `ssh://git@agent.example:2222`; never contains credentials.
    pub clone_base: String,
    pub host_keys: Vec<HostKey>,
    /// `known_hosts` lines for the clone host, handed to the Agent by `hello` (D8).
    pub known_hosts: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Text,
    Import,
    /// Bytes go to private attachment storage, never into Git (D10).
    Attachment,
}

struct Staged {
    account: Uuid,
    library: Uuid,
    purpose: Purpose,
    bytes: Arc<Vec<u8>>,
    expires: Instant,
}

pub struct Preview {
    pub account: Uuid,
    pub library: Uuid,
    pub base: Option<String>,
    pub preview: import::Preview,
    pub expires: Instant,
}

impl Preview {
    fn retained_bytes(&self) -> usize {
        let files = &self.preview.files;
        let entries = &self.preview.entries;
        size_of::<Self>()
            + self.base.as_ref().map_or(0, String::capacity)
            + files.capacity() * size_of::<(String, Vec<u8>)>()
            + entries.capacity() * size_of::<import::Entry>()
            + files
                .iter()
                .map(|(path, text)| path.capacity() + text.capacity())
                .sum::<usize>()
            + entries.iter().map(|e| e.path.capacity()).sum::<usize>()
    }
}

pub struct Download {
    pub account: Uuid,
    pub filename: String,
    pub bytes: Vec<u8>,
    expires: Instant,
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub enum SearchSource {
    Device,
    Agent,
}

#[derive(Default)]
struct Searches {
    active: HashMap<Uuid, usize>,
    total: usize,
    recent: HashMap<(Uuid, SearchSource), Vec<Instant>>,
}

pub struct SearchSlot {
    searches: Arc<Mutex<Searches>>,
    account: Uuid,
}

impl Drop for SearchSlot {
    fn drop(&mut self) {
        let mut searches = lock(&self.searches);
        searches.total -= 1;
        if let Some(count) = searches.active.get_mut(&self.account) {
            *count -= 1;
        }
    }
}

pub struct Knowledge {
    data_dir: PathBuf,
    config: Config,
    cursor_key: hmac::Key,
    locks: Mutex<HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>,
    staged: Mutex<HashMap<Uuid, Staged>>,
    previews: Mutex<HashMap<Uuid, (usize, Arc<Preview>)>>,
    downloads: Mutex<HashMap<Uuid, Arc<Download>>>,
    searches: Arc<Mutex<Searches>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Shared by the live service and the offline restore command (ADR 0003 D2).
pub(super) fn repository(data_dir: &Path, account: Uuid, library: Uuid) -> Repo {
    Repo::at(
        data_dir
            .join("workspaces")
            .join(account.simple().to_string())
            .join("knowledge")
            .join(format!("{}.git", library.hyphenated())),
    )
}

impl Knowledge {
    pub fn new(data_dir: PathBuf, config: Config) -> Result<Self, ring::error::Unspecified> {
        Ok(Self {
            data_dir,
            config,
            // Cursors are valid for one server process; a restart asks clients to reload.
            cursor_key: hmac::Key::generate(hmac::HMAC_SHA256, &SystemRandom::new())?,
            locks: Mutex::default(),
            staged: Mutex::default(),
            previews: Mutex::default(),
            downloads: Mutex::default(),
            searches: Arc::default(),
        })
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// `<data>/workspaces/<account>/knowledge/<library>.git` (ADR 0003 D2).
    pub fn repo(&self, account: Uuid, library: Uuid) -> Repo {
        repository(&self.data_dir, account, library)
    }

    pub fn clone_url(&self, target: impl Into<GitTarget>) -> String {
        let base = self.config.clone_base.trim_end_matches('/');
        match target.into() {
            GitTarget::Id(id) => format!("{base}/{id}.git"),
            GitTarget::Named { username, name } => {
                // SCP syntax cannot specify a port. Keep the URI for custom ports and IPv6.
                let remote = base.trim_start_matches("ssh://");
                let remote = remote.strip_suffix(":22").unwrap_or(remote);
                if remote.contains(':') {
                    format!("{base}/{username}/{name}.git")
                } else {
                    format!("{remote}:{username}/{name}.git")
                }
            }
        }
    }

    /// Serializes the server's own writes to one library.
    pub async fn write_lock(&self, library: Uuid) -> tokio::sync::OwnedMutexGuard<()> {
        let mutex = lock(&self.locks).entry(library).or_default().clone();
        mutex.lock_owned().await
    }

    /// A cursor binds a position to its context (account, library, commit, operation).
    pub fn cursor(&self, context: &[&[u8]], position: u64) -> String {
        let tag = self.tag(context, position);
        let mut bytes = position.to_be_bytes().to_vec();
        bytes.extend_from_slice(tag.as_ref());
        URL_SAFE_NO_PAD.encode(bytes)
    }

    /// The position of a cursor issued for this exact context, or `None`.
    pub fn position(&self, context: &[&[u8]], cursor: &str) -> Option<u64> {
        let bytes = URL_SAFE_NO_PAD.decode(cursor).ok()?;
        let (position, tag) = bytes.split_at_checked(8)?;
        let position = u64::from_be_bytes(position.try_into().ok()?);
        let mut message = Vec::new();
        for part in context {
            message.extend_from_slice(&(part.len() as u64).to_be_bytes());
            message.extend_from_slice(part);
        }
        message.extend_from_slice(&position.to_be_bytes());
        hmac::verify(&self.cursor_key, &message, tag).ok()?;
        Some(position)
    }

    fn tag(&self, context: &[&[u8]], position: u64) -> hmac::Tag {
        let mut message = Vec::new();
        for part in context {
            message.extend_from_slice(&(part.len() as u64).to_be_bytes());
            message.extend_from_slice(part);
        }
        message.extend_from_slice(&position.to_be_bytes());
        hmac::sign(&self.cursor_key, &message)
    }

    /// Keeps an upload in memory until it is used or expires.
    pub fn stage(
        &self,
        account: Uuid,
        library: Uuid,
        purpose: Purpose,
        bytes: Vec<u8>,
    ) -> Option<Uuid> {
        let mut staged = lock(&self.staged);
        let now = Instant::now();
        staged.retain(|_, s| s.expires > now);
        let total: usize = staged.values().map(|s| s.bytes.len()).sum();
        let mine: usize = staged
            .values()
            .filter(|s| s.account == account)
            .map(|s| s.bytes.len())
            .sum();
        if total + bytes.len() > MAX_STAGED_BYTES || mine + bytes.len() > MAX_ACCOUNT_STAGED {
            return None;
        }
        let id = Uuid::new_v4();
        staged.insert(
            id,
            Staged {
                account,
                library,
                purpose,
                bytes: Arc::new(bytes),
                expires: now + STAGE_LIFETIME,
            },
        );
        Some(id)
    }

    pub fn staged(
        &self,
        account: Uuid,
        library: Uuid,
        purpose: Purpose,
        id: Uuid,
    ) -> Option<Arc<Vec<u8>>> {
        let staged = lock(&self.staged);
        staged
            .get(&id)
            .filter(|s| {
                s.account == account
                    && s.library == library
                    && s.purpose == purpose
                    && s.expires > Instant::now()
            })
            .map(|s| s.bytes.clone())
    }

    pub fn keep_preview(&self, preview: Preview) -> Option<Uuid> {
        let bytes = preview.retained_bytes();
        let mut previews = lock(&self.previews);
        let now = Instant::now();
        previews.retain(|_, (_, p)| p.expires > now);
        let mut total = bytes;
        let mut mine = bytes;
        let mut count = 0;
        for (size, p) in previews.values() {
            total += size;
            if p.account == preview.account {
                mine += size;
                count += 1;
            }
        }
        if previews.len() >= MAX_PREVIEWS
            || count >= MAX_ACCOUNT_PREVIEWS
            || total > MAX_PREVIEW_BYTES
            || mine > MAX_ACCOUNT_PREVIEW_BYTES
        {
            return None;
        }
        let id = Uuid::new_v4();
        previews.insert(id, (bytes, Arc::new(preview)));
        Some(id)
    }

    pub fn preview(&self, account: Uuid, id: Uuid) -> Option<Arc<Preview>> {
        lock(&self.previews)
            .get(&id)
            .filter(|(_, p)| p.account == account && p.expires > Instant::now())
            .map(|(_, p)| p.clone())
    }

    pub fn drop_preview(&self, account: Uuid, id: Uuid) -> bool {
        let mut previews = lock(&self.previews);
        if previews.get(&id).is_some_and(|(_, p)| p.account == account) {
            previews.remove(&id);
            return true;
        }
        false
    }

    pub fn offer_download(&self, account: Uuid, filename: String, bytes: Vec<u8>) -> Uuid {
        let mut downloads = lock(&self.downloads);
        let now = Instant::now();
        downloads.retain(|_, d| d.expires > now);
        let id = Uuid::new_v4();
        downloads.insert(
            id,
            Arc::new(Download {
                account,
                filename,
                bytes,
                expires: now + STAGE_LIFETIME,
            }),
        );
        id
    }

    pub fn download(&self, account: Uuid, id: Uuid) -> Option<Arc<Download>> {
        lock(&self.downloads)
            .get(&id)
            .filter(|d| d.account == account && d.expires > Instant::now())
            .cloned()
    }

    /// D12: devices and the Agent have separate rates but share concurrency limits.
    pub fn search_slot(&self, account: Uuid, source: SearchSource) -> Option<SearchSlot> {
        let mut searches = lock(&self.searches);
        let now = Instant::now();
        let recent = searches.recent.entry((account, source)).or_default();
        recent.retain(|t| now.duration_since(*t) < SEARCH_WINDOW);
        if recent.len() >= SEARCHES_PER_MINUTE {
            return None;
        }
        recent.push(now);
        if searches.total >= TOTAL_SEARCHES
            || searches.active.get(&account).copied().unwrap_or(0) >= ACCOUNT_SEARCHES
        {
            return None;
        }
        searches.total += 1;
        *searches.active.entry(account).or_default() += 1;
        Some(SearchSlot {
            searches: self.searches.clone(),
            account,
        })
    }
}

pub fn preview_expiry() -> Instant {
    Instant::now() + STAGE_LIFETIME
}

/// Resolves Git keys and access through the Hosted store on every command and push.
pub struct HostAuthority {
    pub state: HostedState,
    pub knowledge: Arc<Knowledge>,
}

impl HostAuthority {
    async fn resolve(&self, key: &str, target: GitTarget) -> Option<(GitAccess, Repo)> {
        let key = Uuid::parse_str(key).ok()?;
        let access = self
            .state
            .run(move |host| host.store().git_access(key, target))
            .await
            .ok()??;
        let repo = self
            .knowledge
            .repo(access.account.as_uuid(), access.library);
        repo.init().await.ok()?;
        Some((access, repo))
    }
}

fn policy(access: &GitAccess) -> Policy {
    Policy {
        pusher: match access.owner {
            KeyOwner::User => Pusher::User,
            KeyOwner::Agent => Pusher::Agent,
        },
        id: access.prefix.clone(),
        library: match access.kind {
            LibraryKind::Global => HookKind::Global,
            LibraryKind::Agent => HookKind::Agent,
        },
    }
}

fn ref_updates(updates: Vec<Update>) -> Vec<RefUpdate> {
    updates
        .into_iter()
        .map(|u| RefUpdate {
            reference: u.reference,
            old: u.old,
            new: u.new,
        })
        .collect()
}

impl Authority for HostAuthority {
    async fn key(&self, algorithm: &str, key: &str) -> Option<String> {
        let parsed = parse_public_key(&format!("{algorithm} {key}"), KeyOwner::User).ok()?;
        let id = self
            .state
            .run(move |host| host.store().git_key(&parsed))
            .await
            .ok()??;
        Some(id.to_string())
    }

    async fn open(&self, key: &str, target: GitTarget, _write: bool) -> Option<Access> {
        let (access, repo) = self.resolve(key, target).await?;
        Some(Access {
            account: access.account.as_uuid(),
            library: access.library,
            repo: repo.dir().to_owned(),
            policy: policy(&access),
        })
    }

    async fn write_lock(&self, library: Uuid) -> tokio::sync::OwnedMutexGuard<()> {
        self.knowledge.write_lock(library).await
    }

    async fn recheck(
        &self,
        key: &str,
        access: &Access,
        updates: Vec<Update>,
    ) -> Result<(), &'static str> {
        let library = access.library;
        let (current, repo) = self
            .resolve(key, library.into())
            .await
            .ok_or("access revoked")?;
        if current.account.as_uuid() != access.account
            || repo.dir() != access.repo
            || policy(&current) != access.policy
        {
            return Err("access revoked");
        }
        if current.owner == KeyOwner::Agent && current.kind == LibraryKind::Global {
            let binding = Uuid::parse_str(&current.prefix).map_err(|_| "access revoked")?;
            let updates = ref_updates(updates);
            self.state
                .run(move |host| {
                    host.store().check_agent_proposal_limit(
                        current.account,
                        library,
                        binding,
                        &updates,
                    )
                })
                .await
                .map_err(|error| match error {
                    rothcold_host_store::Error::Limit => {
                        "proposal limit reached; close an existing proposal first"
                    }
                    _ => "unable to check proposals",
                })?;
        }
        Ok(())
    }

    async fn received(&self, key: &str, access: &Access, updates: Vec<Update>) {
        let Some((current, repo)) = self.resolve(key, access.library.into()).await else {
            return;
        };
        // The receive session holds the library lock from pre-receive through this callback.
        let proposals = (current.owner == KeyOwner::Agent && current.kind == LibraryKind::Global)
            .then(|| Uuid::parse_str(&current.prefix).ok())
            .flatten();
        let head = repo.head().await.ok().flatten().map(|h| h.to_string());
        let updates = ref_updates(updates);
        let _ = self
            .state
            .run({
                let current = current.clone();
                let updates = updates.clone();
                move |host| host.store().record_git_push(&current, &updates)
            })
            .await;
        // Agent pushes to its own proposals/ refs in the global library become pending items
        // for the owner to review against the formal commit at that time.
        if updates.iter().any(|u| u.reference == super::repo::MAIN) {
            refresh_links(
                &self.state,
                &self.knowledge,
                current.account,
                access.library,
            )
            .await;
            close_merged(
                &self.state,
                &self.knowledge,
                current.account,
                access.library,
            )
            .await;
        }
        if let Some(binding) = proposals {
            let account = current.account;
            let library = access.library;
            let _ = self
                .state
                .run(move |host| {
                    host.store().record_agent_proposals(
                        account,
                        library,
                        binding,
                        head.as_deref(),
                        &updates,
                    )
                })
                .await;
        }
    }
}

/// `mimir://attachment/<uuid>` references in a text, in order, without duplicates (D10).
pub fn references(text: &str) -> Vec<Uuid> {
    const PREFIX: &str = "mimir://attachment/";
    let mut seen = Vec::new();
    for (at, _) in text.match_indices(PREFIX) {
        if let Some(id) = text.get(at + PREFIX.len()..at + PREFIX.len() + 36)
            && let Ok(uuid) = Uuid::parse_str(id)
            && uuid.hyphenated().to_string() == id
            && !seen.contains(&uuid)
        {
            seen.push(uuid);
        }
    }
    seen
}

/// Rebuilds a library's attachment links from its formal commit. Call after every update of
/// the formal branch; links are derived data and Git stays the source of truth.
pub async fn refresh_links(
    state: &HostedState,
    knowledge: &Knowledge,
    account: rothcold_host_store::AccountId,
    library: Uuid,
) {
    let repo = knowledge.repo(account.as_uuid(), library);
    let _ = rebuild_links(state, &repo, account, library).await;
}

/// Restore must finish indexing before it releases the startup interlock.
pub(super) async fn rebuild_links(
    state: &HostedState,
    repo: &Repo,
    account: rothcold_host_store::AccountId,
    library: Uuid,
) -> Result<(), crate::host_state::HostedError> {
    use crate::host_state::HostedError;
    let head = repo.head().await.map_err(|_| HostedError::Storage)?;
    let mut found = Vec::new();
    if let Some(head) = &head {
        let hits = repo
            .grep(head, &["mimir://attachment/"], Duration::from_secs(30))
            .await
            .map_err(|_| HostedError::Storage)?;
        for hit in hits {
            for id in references(&hit.text) {
                found.push((hit.path.clone(), id));
            }
        }
    }
    let commit = head.map(|h| h.to_string());
    state
        .run(move |host| {
            host.store()
                .rebuild_knowledge_links(account, library, commit.as_deref(), &found)
        })
        .await
}

/// Closes conflict items whose candidate the formal branch now contains. The item ends only
/// when the server sees the merge on `main`, never because a branch was pushed elsewhere.
pub async fn close_merged(
    state: &HostedState,
    knowledge: &Knowledge,
    account: rothcold_host_store::AccountId,
    library: Uuid,
) {
    let repo = knowledge.repo(account.as_uuid(), library);
    let Ok(Some(head)) = repo.head().await else {
        return;
    };
    let Ok(open) = state
        .run(move |host| host.store().open_knowledge_conflicts(account, library))
        .await
    else {
        return;
    };
    let mut merged = Vec::new();
    for (id, candidate) in open {
        if let Some(candidate) = super::repo::Oid::parse(&candidate)
            && repo.is_ancestor(&candidate, &head).await.unwrap_or(false)
        {
            merged.push(id);
        }
    }
    if !merged.is_empty() {
        let head = head.to_string();
        let _ = state
            .run(move |host| host.store().close_merged_conflicts(account, &merged, &head))
            .await;
    }
}

/// Removes a stale socket path left by a previous process, never another kind of file.
pub fn clear_socket(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::FileTypeExt;
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => std::fs::remove_file(path),
        Ok(_) => Err(std::io::Error::other(
            "Git socket path exists and is not a socket",
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn knowledge() -> Result<Knowledge, Box<dyn std::error::Error>> {
        Ok(Knowledge::new(
            PathBuf::from("/data"),
            Config {
                socket: PathBuf::from("/run/git.sock"),
                clone_base: "ssh://git@agent.example:2222/".into(),
                host_keys: Vec::new(),
                known_hosts: Vec::new(),
            },
        )
        .map_err(|_| "no key")?)
    }

    #[test]
    fn cursors_are_bound_to_their_context() -> Result<(), Box<dyn std::error::Error>> {
        let k = knowledge()?;
        let cursor = k.cursor(&[b"account", b"library", b"list"], 40);
        assert_eq!(
            k.position(&[b"account", b"library", b"list"], &cursor),
            Some(40)
        );
        assert_eq!(k.position(&[b"account", b"other", b"list"], &cursor), None);
        assert_eq!(k.position(&[b"accountlibrary", b"list"], &cursor), None);
        assert_eq!(
            k.position(&[b"account", b"library", b"list"], "AAAAAAAAACg"),
            None
        );
        Ok(())
    }

    #[test]
    fn paths_and_clone_urls_derive_only_from_ids() -> Result<(), Box<dyn std::error::Error>> {
        let k = knowledge()?;
        let account = Uuid::from_u128(1);
        let library = Uuid::from_u128(2);
        assert_eq!(
            k.repo(account, library).dir(),
            Path::new(
                "/data/workspaces/00000000000000000000000000000001/knowledge/00000000-0000-0000-0000-000000000002.git"
            )
        );
        assert_eq!(
            k.clone_url(library),
            "ssh://git@agent.example:2222/00000000-0000-0000-0000-000000000002.git"
        );
        Ok(())
    }

    #[test]
    fn named_clone_urls_keep_nonstandard_ports() -> Result<(), Box<dyn std::error::Error>> {
        let mut k = knowledge()?;
        let target = GitTarget::parse("rothcold/hermes").ok_or("invalid target")?;
        assert_eq!(
            k.clone_url(target.clone()),
            "ssh://git@agent.example:2222/rothcold/hermes.git"
        );
        for base in [
            "ssh://git@mimir.rothcold.me",
            "ssh://git@mimir.rothcold.me:22",
        ] {
            k.config.clone_base = base.into();
            assert_eq!(
                k.clone_url(target.clone()),
                "git@mimir.rothcold.me:rothcold/hermes.git"
            );
            let global = GitTarget::parse("rothcold/knowledge-base").ok_or("invalid global")?;
            assert_eq!(
                k.clone_url(global),
                "git@mimir.rothcold.me:rothcold/knowledge-base.git"
            );
        }
        Ok(())
    }

    #[test]
    fn staged_uploads_are_scoped_to_account_library_and_purpose()
    -> Result<(), Box<dyn std::error::Error>> {
        let k = knowledge()?;
        let (a, b, lib) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let id = k
            .stage(a, lib, Purpose::Text, b"x".to_vec())
            .ok_or("not staged")?;
        assert!(k.staged(a, lib, Purpose::Text, id).is_some());
        assert!(k.staged(b, lib, Purpose::Text, id).is_none());
        assert!(k.staged(a, Uuid::from_u128(4), Purpose::Text, id).is_none());
        assert!(k.staged(a, lib, Purpose::Import, id).is_none());
        assert!(
            k.stage(a, lib, Purpose::Import, vec![0; MAX_ACCOUNT_STAGED])
                .is_none()
        );
        Ok(())
    }

    fn preview(account: Uuid, bytes: usize) -> Preview {
        Preview {
            account,
            library: Uuid::new_v4(),
            base: None,
            preview: import::Preview {
                files: vec![("note.md".into(), Vec::with_capacity(bytes))],
                entries: Vec::new(),
            },
            expires: preview_expiry(),
        }
    }

    #[test]
    fn repeated_previews_cannot_fill_the_server() -> Result<(), Box<dyn std::error::Error>> {
        let k = knowledge()?;
        let account = Uuid::new_v4();
        let first = k.keep_preview(preview(account, 0)).ok_or("first")?;
        for _ in 1..MAX_ACCOUNT_PREVIEWS {
            assert!(k.keep_preview(preview(account, 0)).is_some());
        }
        assert!(k.keep_preview(preview(account, 0)).is_none());
        assert!(!k.drop_preview(Uuid::new_v4(), first));
        assert!(k.preview(account, first).is_some());
        for _ in MAX_ACCOUNT_PREVIEWS..MAX_PREVIEWS {
            assert!(k.keep_preview(preview(Uuid::new_v4(), 0)).is_some());
        }
        assert!(k.keep_preview(preview(Uuid::new_v4(), 0)).is_none());
        assert!(k.drop_preview(account, first));
        assert!(k.keep_preview(preview(account, 0)).is_some());
        Ok(())
    }

    #[test]
    fn preview_bytes_are_bounded_across_libraries_and_accounts()
    -> Result<(), Box<dyn std::error::Error>> {
        let k = knowledge()?;
        let account = Uuid::new_v4();
        let overhead = preview(account, 0).retained_bytes();
        let sized = |owner, bytes| preview(owner, bytes - overhead);
        let full = import::MAX_EXPANDED as usize;
        let first = k.keep_preview(sized(account, full)).ok_or("first")?;
        let remaining = MAX_ACCOUNT_PREVIEW_BYTES - full;
        assert!(k.keep_preview(sized(account, remaining + 1)).is_none());
        assert!(k.keep_preview(sized(account, remaining)).is_some());
        for _ in 0..2 {
            assert!(k.keep_preview(sized(Uuid::new_v4(), full)).is_some());
        }
        let room = MAX_PREVIEW_BYTES - MAX_ACCOUNT_PREVIEW_BYTES - 2 * full;
        assert!(k.keep_preview(sized(Uuid::new_v4(), room + 1)).is_none());
        assert!(k.keep_preview(sized(Uuid::new_v4(), room)).is_some());
        assert!(k.drop_preview(account, first));
        let mut expired = sized(account, full);
        expired.expires = Instant::now();
        let id = k.keep_preview(expired).ok_or("expired fixture")?;
        assert!(k.keep_preview(sized(account, full)).is_some());
        assert!(!lock(&k.previews).contains_key(&id));
        Ok(())
    }

    #[test]
    fn search_slots_limit_concurrency_per_account() -> Result<(), Box<dyn std::error::Error>> {
        let k = knowledge()?;
        let a = Uuid::from_u128(1);
        let first = k.search_slot(a, SearchSource::Device).ok_or("first")?;
        let _second = k.search_slot(a, SearchSource::Agent).ok_or("second")?;
        assert!(k.search_slot(a, SearchSource::Device).is_none());
        assert!(k.search_slot(a, SearchSource::Agent).is_none());
        let mut slots = Vec::new();
        for account in 2..=7 {
            slots.push(
                k.search_slot(Uuid::from_u128(account), SearchSource::Device)
                    .ok_or("global slot")?,
            );
        }
        let other = Uuid::from_u128(8);
        assert!(k.search_slot(other, SearchSource::Agent).is_none());
        drop(first);
        assert!(k.search_slot(other, SearchSource::Agent).is_some());
        assert!(k.search_slot(a, SearchSource::Device).is_some());
        Ok(())
    }
}
