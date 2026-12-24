//! Device knowledge operations over verified Noise (official Hosted only). Every operation
//! resolves the library through the device's own account; Git work runs off the store thread.
use super::{Failure, Link, LinkResult, host::uuid};
use crate::{BAD, Error};
use ring::digest::{SHA256, digest};
use rothcold_agent::{
    host_state::{HostedError, HostedState},
    knowledge::{
        content,
        git::within_quota,
        import,
        repo::{self, Edit, Identity, Merge, Oid, Repo},
        resolve::{self, Side},
        runtime::{Knowledge, Preview, Purpose, SearchSource, preview_expiry},
    },
};
use rothcold_host_store::{
    DeviceScope,
    knowledge::{self as store, KeyOwner, LibraryKind, RefUpdate, RequestResult, parse_public_key},
};
use rothcold_noise_protocol::{
    Attachment,
    v1::{
        CHUNK_BYTES, KnowledgeChange, KnowledgeChangeKind, KnowledgeCommit, KnowledgeConflictKind,
        KnowledgeConflictPath, KnowledgeConflictRegion, KnowledgeContent, KnowledgeCursor,
        KnowledgeDecision, KnowledgeDraft, KnowledgeEdit, KnowledgeEntry, KnowledgeEntryKind,
        KnowledgeHit, KnowledgeHostKey, KnowledgeHunk, KnowledgeIdentity, KnowledgeImportEntry,
        KnowledgeKey, KnowledgeLibrary, KnowledgeLibraryKind, KnowledgeLine, KnowledgeLineKind,
        KnowledgeLines, KnowledgeOrigin, KnowledgePage, KnowledgePendingItem, KnowledgePendingKind,
        KnowledgePendingState, KnowledgeReference, KnowledgeRegionChoice, KnowledgeResolution,
        KnowledgeRule, KnowledgeUploadPurpose, MAX_RESULT, Outcome, Record, Reply, Request,
    },
};
use std::{collections::BTreeSet, sync::Arc, time::Duration};
use uuid::Uuid;

type Result<T> = std::result::Result<T, HostedError>;

const LIST_PAGE: usize = 200;
const LOG_PAGE: usize = 30;
const SEARCH_PAGE: usize = 50;
const IMPORT_PAGE: usize = 200;
const PENDING_PAGE: i64 = 50;
const MAX_EDITS: usize = 1000;
const SEARCH_TIME: Duration = Duration::from_secs(3);
const LINES_PER_FILE: usize = 3;

pub(super) fn is_request(request: &Request) -> bool {
    matches!(
        request,
        Request::KnowledgeLibraries {}
            | Request::KnowledgeList { .. }
            | Request::KnowledgeRead { .. }
            | Request::KnowledgeSearch { .. }
            | Request::KnowledgeLog { .. }
            | Request::KnowledgeChanges { .. }
            | Request::KnowledgeDiff { .. }
            | Request::KnowledgeUpload { .. }
            | Request::KnowledgeSave { .. }
            | Request::KnowledgeImportPreview { .. }
            | Request::KnowledgeImportEntries { .. }
            | Request::KnowledgeImportConfirm { .. }
            | Request::KnowledgeImportCancel { .. }
            | Request::KnowledgePending { .. }
            | Request::KnowledgeProposal { .. }
            | Request::KnowledgeDecideProposal { .. }
            | Request::KnowledgeConflict { .. }
            | Request::KnowledgeConflictFile { .. }
            | Request::KnowledgeResolveFile { .. }
            | Request::KnowledgeConflictPreview { .. }
            | Request::KnowledgePublishResolution { .. }
            | Request::KnowledgeDismiss { .. }
            | Request::KnowledgeKeys {}
            | Request::KnowledgeAddKey { .. }
            | Request::KnowledgeRemoveKey { .. }
            | Request::KnowledgePairLibraries { .. }
            | Request::KnowledgeAgent {}
            | Request::KnowledgeSetAgentAccess { .. }
            | Request::KnowledgeRegenerateAgentKey { .. }
    )
}

struct Ctx<'a> {
    host: &'a HostedState,
    knowledge: &'a Arc<Knowledge>,
    scope: Arc<DeviceScope>,
}

pub(super) async fn handle(
    host: &HostedState,
    knowledge: &Arc<Knowledge>,
    scope: Arc<DeviceScope>,
    link: &mut Link,
    request: Request,
) -> LinkResult<()> {
    let ctx = Ctx {
        host,
        knowledge,
        scope,
    };
    if let Request::KnowledgeUpload {
        library,
        purpose,
        filename,
        size,
        mime: _,
    } = request
    {
        let result = upload(&ctx, link, &library, purpose, filename, size).await;
        return link.transfer_result(result).await;
    }
    match ctx.execute(request).await {
        Ok(outcome) => link.outcome(outcome).await,
        Err(error) => link.error(error.into()).await,
    }
}

/// Serves a text file that does not fit one result through the ordinary download records.
pub(super) async fn download(
    knowledge: &Knowledge,
    scope: &DeviceScope,
    link: &mut Link,
    id: Uuid,
) -> Option<LinkResult<()>> {
    let file = knowledge.download(scope.account().as_uuid(), id)?;
    Some(
        async {
            link.reply(Reply::DownloadStart {
                attachment: Attachment {
                    id: id.to_string(),
                    filename: file.filename.clone(),
                    mime: "text/plain; charset=utf-8".into(),
                    kind: "file".into(),
                    size: file.bytes.len() as u64,
                },
            })
            .await?;
            let mut chunks = file.bytes.chunks(CHUNK_BYTES).enumerate();
            loop {
                match link.receive().await? {
                    Record::Control(Request::DownloadNext) => match chunks.next() {
                        Some((sequence, data)) => link.chunk(sequence as u32, data).await?,
                        None => return link.reply(Reply::DownloadComplete).await,
                    },
                    Record::Control(Request::DownloadCancel) => {
                        return link.reply(Reply::DownloadCancelled).await;
                    }
                    _ => return Err(Failure::Close),
                }
            }
        }
        .await,
    )
}

fn git(error: repo::Error) -> HostedError {
    match error {
        repo::Error::Rule(rule, _) => HostedError::Invalid(rule_message(rule)),
        repo::Error::Missing => HostedError::Missing,
        repo::Error::Conflict => HostedError::Conflict("The library changed; reload and try again"),
        repo::Error::Limit => HostedError::Limit,
        repo::Error::Git => HostedError::Storage,
    }
}

fn rule_message(rule: KnowledgeRule) -> &'static str {
    match rule {
        KnowledgeRule::Binary => "Only text files can be saved in a library",
        KnowledgeRule::Encoding => "Files must be UTF-8 text",
        KnowledgeRule::Path => "Use a file or folder name that works on every device",
        KnowledgeRule::Collision => "A file or folder with that name already exists",
        KnowledgeRule::CaseCollision => "Another name differs only by letter case",
        KnowledgeRule::TooLarge => "The file is too large",
        KnowledgeRule::Mode | KnowledgeRule::Symlink | KnowledgeRule::Submodule => {
            "Unsupported file type"
        }
        KnowledgeRule::EmptyDirectory | KnowledgeRule::UnresolvedLink => "Invalid import",
    }
}

fn oid(value: &str) -> Result<Oid> {
    Oid::parse(value).ok_or(HostedError::Invalid("Invalid commit"))
}

fn cursor_position(
    knowledge: &Knowledge,
    context: &[&[u8]],
    after: Option<&KnowledgeCursor>,
) -> Result<usize> {
    match after {
        None => Ok(0),
        Some(cursor) => knowledge
            .position(context, cursor.as_ref())
            .map(|p| p as usize)
            .ok_or(HostedError::Conflict("The list changed; reload it")),
    }
}

fn page<T>(
    knowledge: &Knowledge,
    context: &[&[u8]],
    start: usize,
    size: usize,
    mut items: Vec<T>,
) -> KnowledgePage<T> {
    let total = items.len();
    let end = (start + size).min(total);
    let next = (end < total).then(|| KnowledgeCursor::from(knowledge.cursor(context, end as u64)));
    let items = if start < total {
        items.drain(start..end).collect()
    } else {
        Vec::new()
    };
    KnowledgePage { items, next }
}

fn summary(edits: &[KnowledgeEdit]) -> String {
    match edits {
        [KnowledgeEdit::Write { path, .. }] => format!("Update {path}"),
        [KnowledgeEdit::Delete { path }] => format!("Delete {path}"),
        [KnowledgeEdit::Move { from, to }] => format!("Move {from} to {to}"),
        edits => format!("Update {} files", edits.len()),
    }
}

fn input_hash(parts: &impl serde::Serialize) -> Result<[u8; 32]> {
    let bytes = serde_json::to_vec(parts).map_err(|_| HostedError::Storage)?;
    digest(&SHA256, &bytes)
        .as_ref()
        .try_into()
        .map_err(|_| HostedError::Storage)
}

impl Ctx<'_> {
    fn account(&self) -> Uuid {
        self.scope.account().as_uuid()
    }

    async fn store<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut rothcold_host_store::Store, &DeviceScope) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let scope = self.scope.clone();
        self.host.run(move |host| f(host.store(), &scope)).await
    }

    async fn library(&self, id: &str) -> Result<(store::Library, Repo)> {
        let id = uuid(id)?;
        let library = self
            .store(move |s, scope| s.knowledge_library(scope, id))
            .await?;
        let repo = self.knowledge.repo(self.account(), id);
        repo.init().await.map_err(git)?;
        Ok((library, repo))
    }

    /// The formal commit, or any commit of the owner's own repository: history, proposals,
    /// conflict candidates and merge previews. Agents never use this path.
    async fn at(&self, repo: &Repo, commit: Option<&str>) -> Result<Option<Oid>> {
        let Some(commit) = commit else {
            return repo.head().await.map_err(git);
        };
        let commit = oid(commit)?;
        if repo.is_commit(&commit).await.map_err(git)? {
            Ok(Some(commit))
        } else {
            Err(HostedError::Missing)
        }
    }

    async fn execute(&self, request: Request) -> Result<Outcome> {
        let outcome = self.dispatch(request).await;
        if let Ok(Outcome::KnowledgeSaved { library, .. }) = &outcome
            && let Ok(library) = uuid(library)
        {
            rothcold_agent::knowledge::runtime::refresh_links(
                self.host,
                self.knowledge,
                self.scope.account(),
                library,
            )
            .await;
        }
        outcome
    }

    async fn dispatch(&self, request: Request) -> Result<Outcome> {
        match request {
            Request::KnowledgeLibraries {} => self.libraries().await,
            Request::KnowledgeList {
                library,
                path,
                commit,
                after,
            } => {
                self.list(&library, &path, commit.as_deref(), after.as_ref())
                    .await
            }
            Request::KnowledgeRead {
                library,
                path,
                commit,
            } => self.read(&library, &path, commit.as_deref()).await,
            Request::KnowledgeSearch {
                library,
                query,
                after,
            } => {
                self.search(library.as_deref(), &query, after.as_ref())
                    .await
            }
            Request::KnowledgeLog {
                library,
                path,
                after,
            } => self.log(&library, path.as_deref(), after.as_ref()).await,
            Request::KnowledgeChanges {
                library,
                base,
                head,
                after,
            } => self.changes(&library, &base, &head, after.as_ref()).await,
            Request::KnowledgeDiff {
                library,
                base,
                head,
                path,
            } => self.diff(&library, &base, &head, &path).await,
            Request::KnowledgeSave {
                request,
                library,
                base,
                changes,
            } => {
                self.save(&request, &library, base.as_deref(), changes)
                    .await
            }
            Request::KnowledgeImportPreview { library, upload } => {
                self.import_preview(&library, &upload).await
            }
            Request::KnowledgeImportEntries { preview, after } => {
                self.import_entries(&preview, after.as_ref())
            }
            Request::KnowledgeImportConfirm { request, preview } => {
                self.import_confirm(&request, &preview).await
            }
            Request::KnowledgeImportCancel { preview } => {
                self.store(|s, scope| s.check_device(scope).map(|_| ()))
                    .await?;
                self.knowledge.drop_preview(self.account(), uuid(&preview)?);
                Ok(Outcome::Ok)
            }
            Request::KnowledgeProposal { id } => self.proposal(&id).await,
            Request::KnowledgeDecideProposal {
                request,
                id,
                proposal,
                current,
                decision,
            } => {
                self.decide(&request, &id, &proposal, &current, decision)
                    .await
            }
            Request::KnowledgeConflict { id } => self.conflict_view(&id).await,
            Request::KnowledgeConflictFile { id, path } => self.conflict_file(&id, &path).await,
            Request::KnowledgeResolveFile {
                id,
                path,
                current,
                resolution,
            } => self.resolve_file(&id, &path, &current, resolution).await,
            Request::KnowledgeConflictPreview { id } => self.conflict_preview(&id).await,
            Request::KnowledgePublishResolution {
                request,
                id,
                current,
                preview,
            } => {
                self.publish_resolution(&request, &id, &current, &preview)
                    .await
            }
            Request::KnowledgeDismiss { id } => self.dismiss(&id).await,
            Request::KnowledgePending { library, after } => {
                self.pending(library.as_deref(), after.as_ref()).await
            }
            Request::KnowledgeKeys {} => self.keys().await,
            Request::KnowledgeAddKey {
                request,
                public_key,
            } => {
                let request = uuid(&request)?;
                let key = parse_public_key(&public_key, KeyOwner::User)?;
                let added = self
                    .store(move |s, scope| s.add_knowledge_key(scope, request, &key))
                    .await?;
                Ok(Outcome::KnowledgeKeyAdded {
                    key: wire_key(added),
                })
            }
            Request::KnowledgePairLibraries { user_code } => {
                let libraries = self
                    .store(|s, scope| s.knowledge_pair_libraries(scope))
                    .await?;
                let mut out = Vec::with_capacity(libraries.len());
                for library in libraries {
                    out.push(self.wire_library(library).await?);
                }
                Ok(Outcome::KnowledgePairLibraries {
                    user_code,
                    libraries: out,
                })
            }
            Request::KnowledgeAgent {} => {
                let agent = self.store(|s, scope| s.knowledge_agent(scope)).await?;
                Ok(Outcome::KnowledgeAgent {
                    generation: agent.generation,
                    access: agent.access,
                    library: agent.library.map(|id| id.to_string()),
                    key: agent.key,
                    updated_at: agent.updated_at,
                })
            }
            Request::KnowledgeSetAgentAccess {
                generation,
                enabled,
            } => {
                self.store(move |s, scope| s.set_knowledge_access(scope, &generation, enabled))
                    .await?;
                Ok(Outcome::Ok)
            }
            Request::KnowledgeRegenerateAgentKey { generation } => {
                self.store(move |s, scope| s.regenerate_agent_key(scope, &generation))
                    .await?;
                Ok(Outcome::Ok)
            }
            Request::KnowledgeRemoveKey { id } => {
                let id = uuid(&id)?;
                self.store(move |s, scope| s.remove_knowledge_key(scope, id))
                    .await?;
                Ok(Outcome::Ok)
            }
            _ => {
                self.store(|s, scope| s.check_device(scope).map(|_| ()))
                    .await?;
                Err(HostedError::Invalid(
                    "Request not supported by this workspace",
                ))
            }
        }
    }

    async fn libraries(&self) -> Result<Outcome> {
        let libraries = self.store(|s, scope| s.knowledge_libraries(scope)).await?;
        let mut out = Vec::with_capacity(libraries.len());
        for library in libraries {
            out.push(self.wire_library(library).await?);
        }
        Ok(Outcome::KnowledgeLibraries { libraries: out })
    }

    async fn wire_library(&self, library: store::Library) -> Result<KnowledgeLibrary> {
        let repo = self.knowledge.repo(self.account(), library.id);
        repo.init().await.map_err(git)?;
        let head = repo.head().await.map_err(git)?;
        let updated_at = match &head {
            Some(head) => repo
                .log(head, None, 0, 1)
                .await
                .map_err(git)?
                .first()
                .map(|c| c.time),
            None => None,
        };
        Ok(KnowledgeLibrary {
            id: library.id.to_string(),
            kind: match library.kind {
                LibraryKind::Global => KnowledgeLibraryKind::Global,
                LibraryKind::Agent => KnowledgeLibraryKind::Agent,
            },
            name: library.name,
            bound: library.binding.is_some(),
            head: head.map(|h| h.to_string()),
            updated_at,
            clone_url: self.knowledge.clone_url(library.git_target),
        })
    }

    async fn list(
        &self,
        id: &str,
        path: &str,
        commit: Option<&str>,
        after: Option<&KnowledgeCursor>,
    ) -> Result<Outcome> {
        let (library, repo) = self.library(id).await?;
        if !path.is_empty() {
            content::path(path).map_err(|_| HostedError::Missing)?;
        }
        let commit = self.at(&repo, commit).await?;
        let mut entries = match &commit {
            Some(commit) => repo.entries(commit, path).await.map_err(git)?,
            None if path.is_empty() => Vec::new(),
            None => return Err(HostedError::Missing),
        };
        entries.sort_by(|a, b| {
            b.directory
                .cmp(&a.directory)
                .then_with(|| a.name.cmp(&b.name))
        });
        let items: Vec<KnowledgeEntry> = entries
            .into_iter()
            .map(|e| KnowledgeEntry {
                path: if path.is_empty() {
                    e.name
                } else {
                    format!("{path}/{}", e.name)
                },
                kind: if e.directory {
                    KnowledgeEntryKind::Directory
                } else {
                    KnowledgeEntryKind::File
                },
                size: e.size,
            })
            .collect();
        let head = commit.as_ref().map_or("", Oid::as_str);
        let account = self.account();
        let context: [&[u8]; 5] = [
            account.as_bytes(),
            library.id.as_bytes(),
            head.as_bytes(),
            path.as_bytes(),
            b"list",
        ];
        let start = cursor_position(self.knowledge, &context, after)?;
        Ok(Outcome::KnowledgeEntries {
            library: library.id.to_string(),
            commit: commit.as_ref().map(ToString::to_string),
            path: path.to_owned(),
            page: page(self.knowledge, &context, start, LIST_PAGE, items),
        })
    }

    async fn read(&self, id: &str, path: &str, commit: Option<&str>) -> Result<Outcome> {
        let (library, repo) = self.library(id).await?;
        let commit = self.at(&repo, commit).await?.ok_or(HostedError::Missing)?;
        let file = repo.file(&commit, path).await.map_err(git)?;
        let bytes = repo.blob(&file.oid, content::MAX_FILE).await.map_err(git)?;
        let text = String::from_utf8(bytes).map_err(|_| HostedError::Storage)?;
        let ids = rothcold_agent::knowledge::runtime::references(&text);
        let (library_id, commit_id, file_path) = (library.id, commit.to_string(), path.to_owned());
        let linked = self
            .store(move |s, scope| {
                s.knowledge_references(scope, library_id, &commit_id, &file_path)
            })
            .await?;
        // Absent while links are rebuilt; otherwise every reference, linked or not.
        let references = linked.map(|mut linked| {
            ids.iter()
                .map(|id| KnowledgeReference {
                    id: id.to_string(),
                    attachment: linked
                        .iter()
                        .position(|a| a.id == id.to_string())
                        .map(|at| linked.swap_remove(at)),
                })
                .collect::<Vec<_>>()
        });
        let mut outcome = Outcome::KnowledgeFile {
            library: library.id.to_string(),
            path: path.to_owned(),
            commit: commit.to_string(),
            size: file.size,
            text: Some(text),
            download: None,
            references,
        };
        // JSON escaping can make a 512 KiB file larger than one result.
        if serde_json::to_vec(&outcome).map_or(true, |b| b.len() > MAX_RESULT - 1024)
            && let Outcome::KnowledgeFile { text, download, .. } = &mut outcome
            && let Some(text) = text.take()
        {
            let name = path.rsplit('/').next().unwrap_or(path).to_owned();
            *download = Some(
                self.knowledge
                    .offer_download(self.account(), name, text.into_bytes())
                    .to_string(),
            );
        }
        Ok(outcome)
    }

    async fn search(
        &self,
        only: Option<&str>,
        query: &str,
        after: Option<&KnowledgeCursor>,
    ) -> Result<Outcome> {
        let deadline = tokio::time::Instant::now() + SEARCH_TIME;
        let result =
            tokio::time::timeout_at(deadline, self.search_until(only, query, after, deadline))
                .await;
        // A final synchronous poll can finish after the timer is due.
        match result {
            Ok(result) if tokio::time::Instant::now() < deadline => result,
            _ => Err(HostedError::Limit),
        }
    }

    async fn search_until(
        &self,
        only: Option<&str>,
        query: &str,
        after: Option<&KnowledgeCursor>,
        deadline: tokio::time::Instant,
    ) -> Result<Outcome> {
        let terms: Vec<&str> = query.split_whitespace().collect();
        if terms.is_empty() || terms.len() > 8 || terms.iter().any(|t| t.chars().count() > 200) {
            return Err(HostedError::Invalid("Enter one to eight search words"));
        }
        let libraries = match only {
            Some(id) => vec![self.library(id).await?],
            None => {
                let all = self.store(|s, scope| s.knowledge_libraries(scope)).await?;
                let mut out = Vec::new();
                for library in all {
                    let repo = self.knowledge.repo(self.account(), library.id);
                    repo.init().await.map_err(git)?;
                    out.push((library, repo));
                }
                out
            }
        };
        let _slot = self
            .knowledge
            .search_slot(self.account(), SearchSource::Device)
            .ok_or(HostedError::RateLimited)?;
        let folded: Vec<String> = terms.iter().map(|t| t.to_lowercase()).collect();
        let mut context = vec![
            self.account().as_bytes().to_vec(),
            query.as_bytes().to_vec(),
            b"search".to_vec(),
        ];
        let mut by_path = Vec::new();
        let mut by_text = Vec::new();
        for (library, repo) in &libraries {
            let Some(head) = repo.head().await.map_err(git)? else {
                continue;
            };
            context.push(library.id.as_bytes().to_vec());
            context.push(head.as_str().as_bytes().to_vec());
            for file in repo.files(head.as_str()).await.map_err(git)? {
                let lower = file.path.to_lowercase();
                if folded.iter().all(|t| lower.contains(t.as_str())) {
                    by_path.push(KnowledgeHit {
                        library: library.id.to_string(),
                        path: file.path,
                        commit: head.to_string(),
                        line: None,
                        snippet: None,
                    });
                }
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(HostedError::Limit);
            }
            let hits = repo.grep(&head, &terms, remaining).await.map_err(git)?;
            let mut files: Vec<(String, Vec<repo::Hit>)> = Vec::new();
            for hit in hits {
                match files.last_mut() {
                    Some((path, lines)) if *path == hit.path => lines.push(hit),
                    _ => files.push((hit.path.clone(), vec![hit])),
                }
            }
            files.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
            for (_, lines) in files {
                for hit in lines.into_iter().take(LINES_PER_FILE) {
                    let snippet: String = hit.text.trim().chars().take(200).collect();
                    by_text.push(KnowledgeHit {
                        library: library.id.to_string(),
                        path: hit.path,
                        commit: head.to_string(),
                        line: Some(hit.line),
                        snippet: Some(snippet),
                    });
                }
            }
        }
        by_path.extend(by_text);
        let context: Vec<&[u8]> = context.iter().map(Vec::as_slice).collect();
        let start = cursor_position(self.knowledge, &context, after)?;
        Ok(Outcome::KnowledgeSearch {
            page: page(self.knowledge, &context, start, SEARCH_PAGE, by_path),
        })
    }

    async fn log(
        &self,
        id: &str,
        path: Option<&str>,
        after: Option<&KnowledgeCursor>,
    ) -> Result<Outcome> {
        let (library, repo) = self.library(id).await?;
        let Some(head) = repo.head().await.map_err(git)? else {
            return Ok(Outcome::KnowledgeLog {
                library: library.id.to_string(),
                page: KnowledgePage {
                    items: Vec::new(),
                    next: None,
                },
            });
        };
        let account = self.account();
        let context: [&[u8]; 5] = [
            account.as_bytes(),
            library.id.as_bytes(),
            head.as_str().as_bytes(),
            path.unwrap_or("").as_bytes(),
            b"log",
        ];
        let start = cursor_position(self.knowledge, &context, after)?;
        let mut commits = repo
            .log(&head, path, start, LOG_PAGE + 1)
            .await
            .map_err(git)?;
        let next = (commits.len() > LOG_PAGE).then(|| {
            KnowledgeCursor::from(self.knowledge.cursor(&context, (start + LOG_PAGE) as u64))
        });
        commits.truncate(LOG_PAGE);
        let ids: Vec<String> = commits.iter().map(|c| c.id.to_string()).collect();
        let library_id = library.id;
        let pushers = self
            .store(move |s, scope| s.knowledge_pushers(scope, library_id, &ids))
            .await?;
        let items = commits
            .into_iter()
            .map(|c| {
                let pusher =
                    pushers
                        .iter()
                        .find(|(id, _)| *id == c.id.as_str())
                        .map(|(_, owner)| KnowledgeOrigin {
                            kind: match owner {
                                KeyOwner::User => KnowledgeIdentity::User,
                                KeyOwner::Agent => KnowledgeIdentity::Agent,
                            },
                            name: None,
                        });
                KnowledgeCommit {
                    id: c.id.to_string(),
                    parents: c.parents.iter().map(ToString::to_string).collect(),
                    author: c.author,
                    pusher,
                    message: c.message.chars().take(4096).collect(),
                    committed_at: c.time,
                }
            })
            .collect();
        Ok(Outcome::KnowledgeLog {
            library: library.id.to_string(),
            page: KnowledgePage { items, next },
        })
    }

    /// An empty `base` is the empty tree, for a proposal to a library without a formal commit.
    async fn pair(&self, repo: &Repo, base: &str, head: &str) -> Result<(Oid, Oid)> {
        let base = if base.is_empty() {
            Oid::empty_tree()
        } else {
            self.at(repo, Some(base))
                .await?
                .ok_or(HostedError::Missing)?
        };
        let head = self
            .at(repo, Some(head))
            .await?
            .ok_or(HostedError::Missing)?;
        Ok((base, head))
    }

    async fn changes(
        &self,
        id: &str,
        base: &str,
        head: &str,
        after: Option<&KnowledgeCursor>,
    ) -> Result<Outcome> {
        let (library, repo) = self.library(id).await?;
        let (base, head) = self.pair(&repo, base, head).await?;
        let items: Vec<KnowledgeChange> = repo
            .changes(&base, &head)
            .await
            .map_err(git)?
            .into_iter()
            .map(|c| KnowledgeChange {
                path: c.path,
                change: match c.kind {
                    repo::ChangeKind::Added => KnowledgeChangeKind::Added,
                    repo::ChangeKind::Modified => KnowledgeChangeKind::Modified,
                    repo::ChangeKind::Deleted => KnowledgeChangeKind::Deleted,
                    repo::ChangeKind::Renamed => KnowledgeChangeKind::Renamed,
                },
                previous: c.previous,
            })
            .collect();
        let account = self.account();
        let context: [&[u8]; 5] = [
            account.as_bytes(),
            library.id.as_bytes(),
            base.as_str().as_bytes(),
            head.as_str().as_bytes(),
            b"changes",
        ];
        let start = cursor_position(self.knowledge, &context, after)?;
        Ok(Outcome::KnowledgeChanges {
            library: library.id.to_string(),
            base: base.to_string(),
            head: head.to_string(),
            page: page(self.knowledge, &context, start, LIST_PAGE, items),
        })
    }

    async fn diff(&self, id: &str, base: &str, head: &str, path: &str) -> Result<Outcome> {
        let (library, repo) = self.library(id).await?;
        let (base, head) = self.pair(&repo, base, head).await?;
        let hunks = repo.diff(&base, &head, path).await.map_err(git)?;
        let mut total = 0usize;
        let mut out = Vec::new();
        for hunk in hunks {
            total += hunk.lines.iter().map(|(_, t)| t.len() + 16).sum::<usize>();
            if total > MAX_RESULT / 2 {
                return Err(HostedError::Limit);
            }
            out.push(KnowledgeHunk {
                base: KnowledgeLines {
                    start: hunk.base.0,
                    count: hunk.base.1,
                },
                head: KnowledgeLines {
                    start: hunk.head.0,
                    count: hunk.head.1,
                },
                lines: hunk
                    .lines
                    .into_iter()
                    .map(|(kind, text)| KnowledgeLine {
                        kind: match kind {
                            repo::LineKind::Context => KnowledgeLineKind::Context,
                            repo::LineKind::Added => KnowledgeLineKind::Added,
                            repo::LineKind::Removed => KnowledgeLineKind::Removed,
                        },
                        text,
                    })
                    .collect(),
            });
        }
        Ok(Outcome::KnowledgeDiff {
            library: library.id.to_string(),
            base: base.to_string(),
            head: head.to_string(),
            path: path.to_owned(),
            hunks: out,
        })
    }

    async fn save(
        &self,
        request: &str,
        id: &str,
        base: Option<&str>,
        changes: Vec<KnowledgeEdit>,
    ) -> Result<Outcome> {
        let request = uuid(request)?;
        if changes.is_empty() || changes.len() > MAX_EDITS {
            return Err(HostedError::Invalid("Save between one and 1000 changes"));
        }
        let (library, repo) = self.library(id).await?;
        let input = input_hash(&(library.id, base, &changes))?;
        let _guard = self.knowledge.write_lock(library.id).await;
        if let Some(done) = self.recorded(request, input).await? {
            return Ok(done);
        }
        if !changes
            .iter()
            .all(|edit| matches!(edit, KnowledgeEdit::Delete { .. }))
            && !within_quota(repo.dir()).await
        {
            return Err(HostedError::Limit);
        }
        let base = base.map(oid).transpose()?;
        let mut texts = Vec::with_capacity(changes.len());
        for change in &changes {
            if let KnowledgeEdit::Write { content, .. } = change {
                texts.push(match content {
                    KnowledgeContent::Inline { text } => Arc::new(text.clone().into_bytes()),
                    KnowledgeContent::Staged { upload } => self
                        .knowledge
                        .staged(self.account(), library.id, Purpose::Text, uuid(upload)?)
                        .ok_or(HostedError::Missing)?,
                });
            }
        }
        let mut texts = texts.iter();
        let edits: Vec<Edit<'_>> = changes
            .iter()
            .map(|change| match change {
                KnowledgeEdit::Write { path, .. } => Edit::Write {
                    path,
                    text: texts.next().map_or(&[][..], |t| t.as_slice()),
                },
                KnowledgeEdit::Delete { path } => Edit::Delete { path },
                KnowledgeEdit::Move { from, to } => Edit::Move { from, to },
            })
            .collect();
        let author = self.store(|s, scope| s.knowledge_author(scope)).await?;
        let identity = Identity {
            name: &author,
            email: "",
        };
        let message = summary(&changes);
        let result = self
            .publish(&library, &repo, base, &edits, &identity, &message)
            .await?;
        self.record(request, input, result).await
    }

    async fn recorded(&self, request: Uuid, input: [u8; 32]) -> Result<Option<Outcome>> {
        let done = self
            .store(move |s, scope| s.knowledge_request(scope, request, &input))
            .await?;
        Ok(done.map(outcome))
    }

    async fn record(
        &self,
        request: Uuid,
        input: [u8; 32],
        published: Published,
    ) -> Result<Outcome> {
        let (result, update) = published;
        let recorded = self
            .store(move |s, scope| {
                s.record_knowledge_request(scope, request, &input, &result, update)
            })
            .await?;
        Ok(outcome(recorded))
    }

    /// Writes the edits against `base`, then publishes onto the current formal commit: a
    /// direct fast-forward, a clean three-way merge, or a conflict kept for resolution.
    async fn publish(
        &self,
        library: &store::Library,
        repo: &Repo,
        base: Option<Oid>,
        edits: &[Edit<'_>],
        identity: &Identity<'_>,
        message: &str,
    ) -> Result<Published> {
        let time = now();
        let result = |commit: &Oid| RequestResult {
            library: library.id,
            commit: Some(commit.to_string()),
            pending: None,
        };
        for _ in 0..3 {
            let head = repo.head().await.map_err(git)?;
            let (parent, tree) = match (&base, &head) {
                (None, None) => (None, None),
                (Some(base), Some(head)) if base == head => (Some(head.clone()), None),
                (Some(base), Some(head)) => {
                    if !repo.is_ancestor(base, head).await.map_err(git)? {
                        return Err(HostedError::Conflict(
                            "The library changed; reload and try again",
                        ));
                    }
                    let Some(candidate) = repo
                        .commit(Some(base), edits, identity, message, time)
                        .await
                        .map_err(git)?
                    else {
                        return Ok((result(head), None));
                    };
                    match repo.merge(base, head, &candidate).await.map_err(git)? {
                        Merge::Clean(tree) => (Some(head.clone()), Some(tree)),
                        Merge::Conflicted(..) => {
                            return self.conflict(library, repo, base, &candidate).await;
                        }
                    }
                }
                _ => {
                    return Err(HostedError::Conflict(
                        "The library changed; reload and try again",
                    ));
                }
            };
            let commit = match tree {
                Some(tree) => {
                    let current = repo
                        .tree_of(parent.as_ref().ok_or(HostedError::Storage)?)
                        .await
                        .map_err(git)?;
                    if tree == current {
                        return Ok((result(parent.as_ref().ok_or(HostedError::Storage)?), None));
                    }
                    repo.commit_tree(&tree, parent.iter().collect(), identity, message, time)
                        .await
                        .map_err(git)?
                }
                None => match repo
                    .commit(parent.as_ref(), edits, identity, message, time)
                    .await
                    .map_err(git)?
                {
                    Some(commit) => commit,
                    None => match &parent {
                        Some(parent) => return Ok((result(parent), None)),
                        None => return Err(HostedError::Invalid("Nothing to save")),
                    },
                },
            };
            match repo.update(repo::MAIN, &commit, parent.as_ref()).await {
                Ok(()) => {
                    let update = RefUpdate {
                        reference: repo::MAIN.into(),
                        old: parent.map(|p| p.to_string()),
                        new: Some(commit.to_string()),
                    };
                    return Ok((result(&commit), Some(update)));
                }
                // A Git push moved the branch meanwhile; merge onto the new commit.
                Err(repo::Error::Conflict) if base.is_some() => continue,
                Err(error) => return Err(git(error)),
            }
        }
        Err(HostedError::Conflict(
            "The library changed; reload and try again",
        ))
    }

    async fn conflict(
        &self,
        library: &store::Library,
        repo: &Repo,
        base: &Oid,
        candidate: &Oid,
    ) -> Result<Published> {
        let id = Uuid::new_v4();
        repo.update(&format!("refs/mimir/pending/{id}"), candidate, None)
            .await
            .map_err(git)?;
        let (library_id, base_id, candidate_id) =
            (library.id, base.to_string(), candidate.to_string());
        self.store(move |s, scope| {
            s.create_knowledge_conflict(scope, id, library_id, &base_id, &candidate_id)
        })
        .await?;
        Ok((
            RequestResult {
                library: library.id,
                commit: None,
                pending: Some(id),
            },
            None,
        ))
    }

    async fn import_preview(&self, id: &str, upload: &str) -> Result<Outcome> {
        let (library, repo) = self.library(id).await?;
        let bytes = self
            .knowledge
            .staged(self.account(), library.id, Purpose::Import, uuid(upload)?)
            .ok_or(HostedError::Missing)?;
        let base = repo.head().await.map_err(git)?;
        let existing: BTreeSet<String> = match &base {
            Some(base) => repo
                .files(base.as_str())
                .await
                .map_err(git)?
                .into_iter()
                .map(|f| f.path)
                .collect(),
            None => BTreeSet::new(),
        };
        let preview = tokio::task::spawn_blocking(move || import::preview(&bytes, &existing))
            .await
            .map_err(|_| HostedError::Storage)?
            .map_err(|error| match error {
                import::Error::Limit => HostedError::Limit,
                import::Error::Invalid => {
                    HostedError::Invalid("Choose a ZIP archive of text files")
                }
            })?;
        let (files, skipped) = (preview.added(), preview.skipped());
        let entries = wire_entries(&preview.entries);
        let id = self
            .knowledge
            .keep_preview(Preview {
                account: self.account(),
                library: library.id,
                base: base.as_ref().map(ToString::to_string),
                preview,
                expires: preview_expiry(),
            })
            .ok_or(HostedError::Limit)?;
        let account = self.account();
        let context: [&[u8]; 3] = [account.as_bytes(), id.as_bytes(), b"import"];
        Ok(Outcome::KnowledgeImportPreview {
            preview: id.to_string(),
            library: library.id.to_string(),
            base: base.map(|b| b.to_string()),
            files,
            skipped,
            page: page(self.knowledge, &context, 0, IMPORT_PAGE, entries),
        })
    }

    fn import_entries(&self, id: &str, after: Option<&KnowledgeCursor>) -> Result<Outcome> {
        let id = uuid(id)?;
        let preview = self
            .knowledge
            .preview(self.account(), id)
            .ok_or(HostedError::Missing)?;
        let account = self.account();
        let context: [&[u8]; 3] = [account.as_bytes(), id.as_bytes(), b"import"];
        let start = cursor_position(self.knowledge, &context, after)?;
        Ok(Outcome::KnowledgeImportEntries {
            preview: id.to_string(),
            page: page(
                self.knowledge,
                &context,
                start,
                IMPORT_PAGE,
                wire_entries(&preview.preview.entries),
            ),
        })
    }

    async fn import_confirm(&self, request: &str, id: &str) -> Result<Outcome> {
        let request = uuid(request)?;
        let id = uuid(id)?;
        let input = input_hash(&("import", id))?;
        if let Some(done) = self.recorded(request, input).await? {
            return Ok(done);
        }
        let preview = self
            .knowledge
            .preview(self.account(), id)
            .ok_or(HostedError::Missing)?;
        let (library, repo) = self.library(&preview.library.to_string()).await?;
        let _guard = self.knowledge.write_lock(library.id).await;
        if let Some(done) = self.recorded(request, input).await? {
            return Ok(done);
        }
        let head = repo.head().await.map_err(git)?;
        if head.as_ref().map(ToString::to_string) != preview.base {
            return Err(HostedError::Conflict(
                "The library changed; preview the import again",
            ));
        }
        if preview.preview.files.is_empty() {
            return Err(HostedError::Invalid("Nothing to import"));
        }
        if !within_quota(repo.dir()).await {
            return Err(HostedError::Limit);
        }
        let edits: Vec<Edit<'_>> = preview
            .preview
            .files
            .iter()
            .map(|(path, text)| Edit::Write { path, text })
            .collect();
        let author = self.store(|s, scope| s.knowledge_author(scope)).await?;
        let identity = Identity {
            name: &author,
            email: "",
        };
        let message = format!("Import {} files", edits.len());
        let commit = repo
            .commit(head.as_ref(), &edits, &identity, &message, now())
            .await
            .map_err(git)?
            .ok_or(HostedError::Invalid("Nothing to import"))?;
        repo.update(repo::MAIN, &commit, head.as_ref())
            .await
            .map_err(git)?;
        let update = RefUpdate {
            reference: repo::MAIN.into(),
            old: head.map(|h| h.to_string()),
            new: Some(commit.to_string()),
        };
        let outcome = self
            .record(
                request,
                input,
                (
                    RequestResult {
                        library: library.id,
                        commit: Some(commit.to_string()),
                        pending: None,
                    },
                    Some(update),
                ),
            )
            .await?;
        self.knowledge.drop_preview(self.account(), id);
        Ok(outcome)
    }

    async fn pending(
        &self,
        library: Option<&str>,
        after: Option<&KnowledgeCursor>,
    ) -> Result<Outcome> {
        let library = library.map(uuid).transpose()?;
        let account = self.account();
        let context: [&[u8]; 2] = [account.as_bytes(), b"pending"];
        let start = cursor_position(self.knowledge, &context, after)?;
        let items = self
            .store(move |s, scope| s.knowledge_pending(scope, library, None, 1000))
            .await?;
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let repo = self.knowledge.repo(account, item.library);
            let paths = match (Oid::parse(&item.base), Oid::parse(&item.candidate)) {
                (Some(base), Some(candidate)) => repo
                    .changes(&base, &candidate)
                    .await
                    .map_or(0, |c| c.len() as u32),
                _ => 0,
            };
            let head = repo.head().await.map_err(git)?;
            let state = if item.draft {
                KnowledgePendingState::Draft
            } else if item.proposal && head.as_ref().map(Oid::as_str) != Some(item.base.as_str()) {
                KnowledgePendingState::BaselineChanged
            } else {
                KnowledgePendingState::Open
            };
            out.push(KnowledgePendingItem {
                id: item.id.to_string(),
                library: item.library.to_string(),
                kind: if item.proposal {
                    KnowledgePendingKind::Proposal
                } else {
                    KnowledgePendingKind::Conflict
                },
                state,
                origin: KnowledgeOrigin {
                    kind: match item.origin {
                        KeyOwner::User => KnowledgeIdentity::User,
                        KeyOwner::Agent => KnowledgeIdentity::Agent,
                    },
                    name: None,
                },
                paths,
                created_at: item.created_at,
            });
        }
        Ok(Outcome::KnowledgePending {
            page: page(self.knowledge, &context, start, PENDING_PAGE as usize, out),
        })
    }

    async fn keys(&self) -> Result<Outcome> {
        let keys = self.store(|s, scope| s.knowledge_keys(scope)).await?;
        Ok(Outcome::KnowledgeKeys {
            keys: keys.into_iter().map(wire_key).collect(),
            host_keys: self
                .knowledge
                .config()
                .host_keys
                .iter()
                .map(|k| KnowledgeHostKey {
                    algorithm: k.algorithm.clone(),
                    fingerprint: k.fingerprint.clone(),
                })
                .collect(),
        })
    }
}

type Published = (RequestResult, Option<RefUpdate>);
type Item = (store::Pending, String, serde_json::Value, Repo);

const DECIDED: HostedError = HostedError::Conflict("This item was already decided");
const REVIEW_AGAIN: HostedError =
    HostedError::Conflict("The proposal or library changed; review the new difference");

impl Ctx<'_> {
    async fn item(&self, id: &str) -> Result<Item> {
        let id = uuid(id)?;
        let (item, state, draft) = self
            .store(move |s, scope| s.knowledge_pending_item(scope, id))
            .await?;
        let repo = self.knowledge.repo(self.account(), item.library);
        repo.init().await.map_err(git)?;
        Ok((item, state, draft, repo))
    }

    async fn identity(&self) -> Result<String> {
        self.store(|s, scope| s.knowledge_author(scope)).await
    }

    /// The commit that approving would publish: the proposal itself when it fast-forwards,
    /// otherwise a merge commit; `None` when it conflicts.
    async fn merged(
        &self,
        repo: &Repo,
        current: &Oid,
        candidate: &Oid,
        author: &str,
    ) -> Result<Option<Oid>> {
        if current == candidate || repo.is_ancestor(current, candidate).await.map_err(git)? {
            return Ok(Some(candidate.clone()));
        }
        let base = repo
            .merge_base(current, candidate)
            .await
            .map_err(git)?
            .ok_or(HostedError::Missing)?;
        match repo.merge(&base, current, candidate).await.map_err(git)? {
            Merge::Clean(tree) => {
                let identity = Identity {
                    name: author,
                    email: "",
                };
                repo.commit_tree(
                    &tree,
                    vec![current, candidate],
                    &identity,
                    "Approve proposal",
                    now(),
                )
                .await
                .map(Some)
                .map_err(git)
            }
            Merge::Conflicted(..) => Ok(None),
        }
    }

    async fn proposal(&self, id: &str) -> Result<Outcome> {
        let (item, _, _, repo) = self.item(id).await?;
        if !item.proposal {
            return Err(HostedError::Missing);
        }
        let current = repo.head().await.map_err(git)?;
        let candidate = oid(&item.candidate)?;
        let author = self.identity().await?;
        let result = match &current {
            Some(current) => self.merged(&repo, current, &candidate, &author).await?,
            None => Some(candidate.clone()),
        };
        let current = current.map(|c| c.to_string()).unwrap_or_default();
        Ok(Outcome::KnowledgeProposal {
            id: item.id.to_string(),
            library: item.library.to_string(),
            origin: origin(item.origin),
            proposal: item.candidate.clone(),
            baseline_changed: item.base != current,
            current,
            result: result.map(|r| r.to_string()),
            created_at: item.created_at,
        })
    }

    /// Approval binds the exact proposal and formal commits the owner reviewed; either change
    /// requires a fresh review. A retry of the same request returns the original result.
    async fn decide(
        &self,
        request: &str,
        id: &str,
        proposal: &str,
        current: &str,
        decision: KnowledgeDecision,
    ) -> Result<Outcome> {
        let request = uuid(request)?;
        let input = input_hash(&(
            "decide",
            id,
            proposal,
            current,
            decision == KnowledgeDecision::Approve,
        ))?;
        if let Some(done) = self.recorded(request, input).await? {
            return Ok(done);
        }
        let (item, _, _, _) = self.item(id).await?;
        if !item.proposal {
            return Err(HostedError::Missing);
        }
        let _guard = self.knowledge.write_lock(item.library).await;
        if let Some(done) = self.recorded(request, input).await? {
            return Ok(done);
        }
        // Read the state again under the lock: another device may have decided meanwhile, and a
        // rejection does not move main, so the ref update alone cannot detect it.
        let (item, state, _, repo) = self.item(id).await?;
        if state == "stale" {
            return Err(REVIEW_AGAIN);
        }
        if !matches!(state.as_str(), "open" | "draft") {
            return Err(DECIDED);
        }
        let head = repo.head().await.map_err(git)?;
        if item.candidate != proposal || head.as_ref().map_or("", Oid::as_str) != current {
            return Err(REVIEW_AGAIN);
        }
        let candidate = oid(&item.candidate)?;
        let reference = item.reference.clone();
        let item_id = item.id;
        let outcome = match decision {
            KnowledgeDecision::Reject => {
                self.store(move |s, scope| {
                    s.close_knowledge_pending(
                        scope,
                        item_id,
                        "rejected",
                        Some((request, input)),
                        None,
                    )
                })
                .await?;
                Outcome::Ok
            }
            KnowledgeDecision::Approve => {
                if !within_quota(repo.dir()).await {
                    return Err(HostedError::Limit);
                }
                let author = self.identity().await?;
                let merged = match &head {
                    Some(head) => self.merged(&repo, head, &candidate, &author).await?,
                    None => Some(candidate.clone()),
                }
                .ok_or(HostedError::Conflict(
                    "This proposal conflicts with the library; ask the Agent to update it",
                ))?;
                repo.update(repo::MAIN, &merged, head.as_ref())
                    .await
                    .map_err(|_| REVIEW_AGAIN)?;
                let update = RefUpdate {
                    reference: repo::MAIN.into(),
                    old: head.as_ref().map(Oid::to_string),
                    new: Some(merged.to_string()),
                };
                self.store(move |s, scope| {
                    s.close_knowledge_pending(
                        scope,
                        item_id,
                        "approved",
                        Some((request, input)),
                        Some(update),
                    )
                })
                .await?;
                Outcome::KnowledgeSaved {
                    library: item.library.to_string(),
                    commit: merged.to_string(),
                }
            }
        };
        if let Some(reference) = reference {
            let _ = repo.delete(&reference, &candidate).await;
        }
        Ok(outcome)
    }

    async fn conflict_paths(
        &self,
        item: &store::Pending,
        repo: &Repo,
    ) -> Result<(Oid, Oid, Oid, Oid, Vec<(String, KnowledgeConflictKind)>)> {
        let base = oid(&item.base)?;
        let candidate = oid(&item.candidate)?;
        let current = repo
            .head()
            .await
            .map_err(git)?
            .ok_or(HostedError::Missing)?;
        Ok(
            match repo.merge(&base, &current, &candidate).await.map_err(git)? {
                Merge::Clean(tree) => (base, current, candidate, tree, Vec::new()),
                Merge::Conflicted(tree, paths) => (base, current, candidate, tree, paths),
            },
        )
    }

    async fn conflict_view(&self, id: &str) -> Result<Outcome> {
        let (item, _, draft, repo) = self.item(id).await?;
        if item.proposal {
            return Err(HostedError::Missing);
        }
        let (base, current, candidate, _, paths) = self.conflict_paths(&item, &repo).await?;
        let resolved = |path: &str| draft.get(path).is_some_and(|v| fresh(v, &current));
        Ok(Outcome::KnowledgeConflict {
            id: item.id.to_string(),
            library: item.library.to_string(),
            base: base.to_string(),
            current: current.to_string(),
            candidate: candidate.to_string(),
            files: paths
                .into_iter()
                .map(|(path, kind)| KnowledgeConflictPath {
                    resolved: resolved(&path),
                    path,
                    kind,
                })
                .collect(),
        })
    }

    /// The text of `path` at `commit`, or `None` when the file is absent there.
    async fn text_at(repo: &Repo, commit: &Oid, path: &str) -> Result<Option<String>> {
        match repo.file(commit, path).await {
            Ok(file) => {
                let bytes = repo.blob(&file.oid, content::MAX_FILE).await.map_err(git)?;
                String::from_utf8(bytes)
                    .map(Some)
                    .map_err(|_| HostedError::Storage)
            }
            Err(repo::Error::Missing) => Ok(None),
            Err(error) => Err(git(error)),
        }
    }

    /// The three versions of a file to merge by regions. Only text conflicts (both sides
    /// changed or both added the file) have regions; a missing base is an empty file.
    async fn versions(
        repo: &Repo,
        kind: KnowledgeConflictKind,
        (base, current, candidate): (&Oid, &Oid, &Oid),
        path: &str,
    ) -> Result<Option<[String; 3]>> {
        if !matches!(
            kind,
            KnowledgeConflictKind::Content | KnowledgeConflictKind::AddAdd
        ) {
            return Ok(None);
        }
        let base = Self::text_at(repo, base, path).await?.unwrap_or_default();
        let (Some(current), Some(candidate)) = (
            Self::text_at(repo, current, path).await?,
            Self::text_at(repo, candidate, path).await?,
        ) else {
            return Ok(None);
        };
        Ok(Some([base, current, candidate]))
    }

    async fn conflict_file(&self, id: &str, path: &str) -> Result<Outcome> {
        let (item, _, draft, repo) = self.item(id).await?;
        let (base, current, candidate, _, paths) = self.conflict_paths(&item, &repo).await?;
        let kind = paths
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, k)| *k)
            .ok_or(HostedError::Missing)?;
        let versions = Self::versions(&repo, kind, (&base, &current, &candidate), path).await?;
        let regions = versions
            .as_ref()
            .map(|[b, o, t]| {
                let lines = |r: std::ops::Range<usize>| KnowledgeLines {
                    start: r.start as u32 + 1,
                    count: r.len() as u32,
                };
                resolve::regions(b, o, t)
                    .into_iter()
                    .map(|r| KnowledgeConflictRegion {
                        base: lines(r.base),
                        current: lines(r.current),
                        candidate: lines(r.candidate),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let draft = match draft.get(path).filter(|v| fresh(v, &current)) {
            None => None,
            Some(value) => Some(match value.get("type").and_then(|t| t.as_str()) {
                Some("current") => KnowledgeDraft::Current,
                Some("candidate") => KnowledgeDraft::Candidate,
                Some("delete") => KnowledgeDraft::Delete,
                Some("regions") => {
                    let choices = choices(value)?;
                    let text = versions
                        .as_ref()
                        .and_then(|[b, o, t]| resolve::apply(b, o, t, &sides(&choices)))
                        .ok_or(HostedError::Storage)?;
                    KnowledgeDraft::Regions {
                        choices,
                        size: text.len() as u64,
                        text: Some(text),
                        download: None,
                    }
                }
                _ => {
                    let text = value
                        .get("text")
                        .and_then(|t| t.as_str())
                        .unwrap_or_default()
                        .to_owned();
                    KnowledgeDraft::Content {
                        size: text.len() as u64,
                        text: Some(text),
                        download: None,
                    }
                }
            }),
        };
        let mut outcome = Outcome::KnowledgeConflictFile {
            id: item.id.to_string(),
            path: path.to_owned(),
            kind,
            current: current.to_string(),
            regions,
            draft,
        };
        // A draft as large as a file does not fit one result with its regions.
        if serde_json::to_vec(&outcome).map_or(true, |b| b.len() > MAX_RESULT - 1024)
            && let Outcome::KnowledgeConflictFile {
                draft:
                    Some(
                        KnowledgeDraft::Content { text, download, .. }
                        | KnowledgeDraft::Regions { text, download, .. },
                    ),
                ..
            } = &mut outcome
            && let Some(text) = text.take()
        {
            let name = path.rsplit('/').next().unwrap_or(path).to_owned();
            *download = Some(
                self.knowledge
                    .offer_download(self.account(), name, text.into_bytes())
                    .to_string(),
            );
        }
        Ok(outcome)
    }

    /// Saves one file's resolution, only against the formal commit the owner saw. Holds the
    /// library lock so that a publish never reads a draft that a save is about to change.
    async fn resolve_file(
        &self,
        id: &str,
        path: &str,
        seen: &str,
        resolution: KnowledgeResolution,
    ) -> Result<Outcome> {
        let (item, _, _, _) = self.item(id).await?;
        let _guard = self.knowledge.write_lock(item.library).await;
        let (item, _, _, repo) = self.item(id).await?;
        let (base, current, candidate, _, paths) = self.conflict_paths(&item, &repo).await?;
        if current.as_str() != seen {
            return Err(FILE_AGAIN);
        }
        let kind = paths
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, k)| *k)
            .ok_or(HostedError::Missing)?;
        let value = match resolution {
            KnowledgeResolution::Current => serde_json::json!({"type": "current"}),
            KnowledgeResolution::Candidate => serde_json::json!({"type": "candidate"}),
            KnowledgeResolution::Delete => serde_json::json!({"type": "delete"}),
            // Region choices and edited text belong to the formal commit they were made against.
            KnowledgeResolution::Regions { choices } => {
                let [b, o, t] = Self::versions(&repo, kind, (&base, &current, &candidate), path)
                    .await?
                    .ok_or(HostedError::Invalid(
                        "This file has no regions; choose a whole version",
                    ))?;
                let text = resolve::apply(&b, &o, &t, &sides(&choices)).ok_or(FILE_AGAIN)?;
                content::text(text.as_bytes())
                    .map_err(|rule| HostedError::Invalid(rule_message(rule)))?;
                serde_json::json!({"type": "regions", "choices": choices, "current": current.as_str()})
            }
            KnowledgeResolution::Content { content } => {
                let bytes = match content {
                    KnowledgeContent::Inline { text } => text.into_bytes(),
                    KnowledgeContent::Staged { upload } => self
                        .knowledge
                        .staged(self.account(), item.library, Purpose::Text, uuid(&upload)?)
                        .ok_or(HostedError::Missing)?
                        .to_vec(),
                };
                let text = content::text(&bytes)
                    .map_err(|rule| HostedError::Invalid(rule_message(rule)))?;
                serde_json::json!({"type": "content", "text": text, "current": current.as_str()})
            }
        };
        let (item_id, path) = (item.id, path.to_owned());
        self.store(move |s, scope| s.save_knowledge_draft(scope, item_id, &path, value))
            .await?;
        Ok(Outcome::Ok)
    }

    /// The tree that publishing the draft would produce: the server's merge, with every
    /// conflicting file replaced by its resolution. Returns the formal and candidate commits too.
    async fn resolution(
        &self,
        item: &store::Pending,
        draft: &serde_json::Value,
        repo: &Repo,
    ) -> Result<(Oid, Oid, Oid)> {
        let (base, head, candidate, tree, paths) = self.conflict_paths(item, repo).await?;
        let unresolved = HostedError::Invalid("Resolve every conflicting file first");
        let mut texts: Vec<(String, Option<Vec<u8>>)> = Vec::new();
        for (path, kind) in &paths {
            // A draft saved against an older main expired when main moved: review again.
            let value = match draft.get(path) {
                Some(value) if fresh(value, &head) => value,
                Some(_) => return Err(FILE_AGAIN),
                None => return Err(unresolved),
            };
            let bytes = match value.get("type").and_then(|t| t.as_str()) {
                Some("current") => Self::text_at(repo, &head, path)
                    .await?
                    .map(String::into_bytes),
                Some("candidate") => Self::text_at(repo, &candidate, path)
                    .await?
                    .map(String::into_bytes),
                Some("delete") => None,
                Some("regions") => {
                    let [b, o, t] = Self::versions(repo, *kind, (&base, &head, &candidate), path)
                        .await?
                        .ok_or(unresolved)?;
                    let text =
                        resolve::apply(&b, &o, &t, &sides(&choices(value)?)).ok_or(unresolved)?;
                    Some(text.into_bytes())
                }
                _ => Some(
                    value
                        .get("text")
                        .and_then(|t| t.as_str())
                        .unwrap_or_default()
                        .as_bytes()
                        .to_vec(),
                ),
            };
            texts.push((path.clone(), bytes));
        }
        let resolved = resolve::tree(repo, &tree, &texts).await.map_err(git)?;
        Ok((head, candidate, resolved))
    }

    /// Builds the merge commit that publishing would make, without moving main. The owner
    /// reviews it as an ordinary pair of commits; publishing accepts only this commit.
    async fn conflict_preview(&self, id: &str) -> Result<Outcome> {
        let (item, _, _, _) = self.item(id).await?;
        let _guard = self.knowledge.write_lock(item.library).await;
        let (item, _, draft, repo) = self.item(id).await?;
        if item.proposal {
            return Err(HostedError::Missing);
        }
        if !within_quota(repo.dir()).await {
            return Err(HostedError::Limit);
        }
        let (head, candidate, tree) = self.resolution(&item, &draft, &repo).await?;
        let author = self.identity().await?;
        let identity = Identity {
            name: &author,
            email: "",
        };
        let commit = repo
            .commit_tree(
                &tree,
                vec![&head, &candidate],
                &identity,
                "Resolve conflict",
                now(),
            )
            .await
            .map_err(git)?;
        // Keeps the preview reachable for reads; hidden from every Git identity.
        let reference = preview_ref(item.id);
        let old = repo.resolve(&reference).await.map_err(git)?;
        repo.update(&reference, &commit, old.as_ref())
            .await
            .map_err(git)?;
        Ok(Outcome::KnowledgeConflictPreview {
            id: item.id.to_string(),
            library: item.library.to_string(),
            current: head.to_string(),
            candidate: candidate.to_string(),
            preview: commit.to_string(),
        })
    }

    /// Publishes the previewed merge commit, only if the formal commit, the candidate and the
    /// draft still give exactly the tree the owner reviewed.
    async fn publish_resolution(
        &self,
        request: &str,
        id: &str,
        current: &str,
        preview: &str,
    ) -> Result<Outcome> {
        let request = uuid(request)?;
        let input = input_hash(&("publish", id, current, preview))?;
        if let Some(done) = self.recorded(request, input).await? {
            return Ok(done);
        }
        let preview = oid(preview)?;
        let (item, _, _, _) = self.item(id).await?;
        let _guard = self.knowledge.write_lock(item.library).await;
        if let Some(done) = self.recorded(request, input).await? {
            return Ok(done);
        }
        let (item, state, draft, repo) = self.item(id).await?;
        if item.proposal || !matches!(state.as_str(), "open" | "draft") {
            return Err(DECIDED);
        }
        if !within_quota(repo.dir()).await {
            return Err(HostedError::Limit);
        }
        // Main moved since the preview: refuse before the expired draft is read.
        let moved = repo.head().await.map_err(git)?;
        if moved.as_ref().map_or("", Oid::as_str) != current {
            return Err(PREVIEW_AGAIN);
        }
        let (head, candidate, tree) = self.resolution(&item, &draft, &repo).await?;
        if head.as_str() != current {
            return Err(PREVIEW_AGAIN);
        }
        if !resolve::reviewed(&repo, &preview, &head, &candidate, &tree)
            .await
            .map_err(git)?
        {
            return Err(PREVIEW_AGAIN);
        }
        repo.update(repo::MAIN, &preview, Some(&head))
            .await
            .map_err(|_| PREVIEW_AGAIN)?;
        let update = RefUpdate {
            reference: repo::MAIN.into(),
            old: Some(head.to_string()),
            new: Some(preview.to_string()),
        };
        let item_id = item.id;
        self.store(move |s, scope| {
            s.close_knowledge_pending(
                scope,
                item_id,
                "published",
                Some((request, input)),
                Some(update),
            )
        })
        .await?;
        let _ = repo
            .delete(&format!("refs/mimir/pending/{item_id}"), &candidate)
            .await;
        let _ = repo.delete(&preview_ref(item_id), &preview).await;
        Ok(Outcome::KnowledgeSaved {
            library: item.library.to_string(),
            commit: preview.to_string(),
        })
    }

    async fn dismiss(&self, id: &str) -> Result<Outcome> {
        let (item, _, _, _) = self.item(id).await?;
        let _guard = self.knowledge.write_lock(item.library).await;
        let (item, _, _, repo) = self.item(id).await?;
        let state = if item.proposal {
            "rejected"
        } else {
            "dismissed"
        };
        let item_id = item.id;
        self.store(move |s, scope| s.close_knowledge_pending(scope, item_id, state, None, None))
            .await?;
        if let Ok(candidate) = oid(&item.candidate) {
            let reference = item
                .reference
                .clone()
                .filter(|_| item.proposal)
                .unwrap_or_else(|| format!("refs/mimir/pending/{item_id}"));
            let _ = repo.delete(&reference, &candidate).await;
        }
        if let Ok(Some(preview)) = repo.resolve(&preview_ref(item_id)).await {
            let _ = repo.delete(&preview_ref(item_id), &preview).await;
        }
        Ok(Outcome::Ok)
    }
}

fn preview_ref(item: Uuid) -> String {
    format!("refs/mimir/preview/{item}")
}

const PREVIEW_AGAIN: HostedError =
    HostedError::Conflict("The library or draft changed; preview it again");

const FILE_AGAIN: HostedError =
    HostedError::Conflict("The library changed; review this file again");

/// Whether a saved resolution still applies. Region choices and edited text were made against
/// one formal commit and expire when main moves; whole-file choices always apply.
fn fresh(value: &serde_json::Value, current: &Oid) -> bool {
    !matches!(
        value.get("type").and_then(|t| t.as_str()),
        Some("regions" | "content")
    ) || value.get("current").and_then(|c| c.as_str()) == Some(current.as_str())
}

fn choices(value: &serde_json::Value) -> Result<Vec<KnowledgeRegionChoice>> {
    serde_json::from_value(value.get("choices").cloned().unwrap_or_default())
        .map_err(|_| HostedError::Storage)
}

fn sides(choices: &[KnowledgeRegionChoice]) -> Vec<Side> {
    choices
        .iter()
        .map(|c| match c {
            KnowledgeRegionChoice::Current => Side::Current,
            KnowledgeRegionChoice::Candidate => Side::Candidate,
        })
        .collect()
}

fn origin(owner: KeyOwner) -> KnowledgeOrigin {
    KnowledgeOrigin {
        kind: match owner {
            KeyOwner::User => KnowledgeIdentity::User,
            KeyOwner::Agent => KnowledgeIdentity::Agent,
        },
        name: None,
    }
}

fn outcome(result: RequestResult) -> Outcome {
    match (result.commit, result.pending) {
        (_, Some(pending)) => Outcome::KnowledgeNeedsResolution {
            library: result.library.to_string(),
            pending: pending.to_string(),
        },
        (Some(commit), None) => Outcome::KnowledgeSaved {
            library: result.library.to_string(),
            commit,
        },
        (None, None) => Outcome::Ok,
    }
}

fn wire_key(key: store::Key) -> KnowledgeKey {
    use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
    KnowledgeKey {
        id: key.id.to_string(),
        algorithm: key.algorithm,
        fingerprint: format!("SHA256:{}", STANDARD_NO_PAD.encode(key.fingerprint)),
        comment: key.comment,
        added_at: key.added_at,
    }
}

fn wire_entries(entries: &[import::Entry]) -> Vec<KnowledgeImportEntry> {
    entries
        .iter()
        .map(|e| KnowledgeImportEntry {
            path: e.path.clone(),
            action: e.action,
            rule: e.rule,
        })
        .collect()
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

async fn upload(
    ctx: &Ctx<'_>,
    link: &mut Link,
    library: &str,
    purpose: KnowledgeUploadPurpose,
    filename: String,
    size: u64,
) -> LinkResult<()> {
    let (purpose, max) = match purpose {
        KnowledgeUploadPurpose::Text => (Purpose::Text, content::MAX_FILE as u64),
        KnowledgeUploadPurpose::Import => (Purpose::Import, import::MAX_ARCHIVE),
        KnowledgeUploadPurpose::Attachment => {
            (Purpose::Attachment, crate::attachments::FILE_LIMIT as u64)
        }
    };
    if size == 0 || size > max {
        return Err(Error::from(HostedError::Limit).into());
    }
    if filename.is_empty() || filename.len() > 1024 || filename.chars().any(char::is_control) {
        return Err(BAD.into());
    }
    let (library, _) = ctx.library(library).await.map_err(Error::from)?;
    link.reply(Reply::UploadReady).await?;
    let mut bytes = Vec::with_capacity(size as usize);
    let mut sequence = 0;
    loop {
        match link.receive().await? {
            Record::Chunk {
                sequence: got,
                data,
            } if got == sequence
                && data.len() as u64 == (size - bytes.len() as u64).min(CHUNK_BYTES as u64)
                && (bytes.len() as u64) < size =>
            {
                bytes.extend_from_slice(&data);
                link.reply(Reply::UploadChunkAccepted { sequence }).await?;
                sequence += 1;
            }
            Record::Control(Request::UploadCancel) => {
                return link.reply(Reply::UploadCancelled).await;
            }
            Record::Control(Request::UploadFinish) if bytes.len() as u64 == size => break,
            _ => return Err(Failure::Close),
        }
    }
    if purpose == Purpose::Attachment {
        let filename = crate::attachments::sanitize_filename(&filename)?;
        let (kind, mime) = crate::attachments::classify(&bytes, "", &filename);
        let scope = ctx.scope.clone();
        let library_id = library.id;
        let attachment = ctx
            .host
            .run(move |host| {
                let (store, root) = host.device_attachment_storage(&scope)?;
                let id = Uuid::new_v4();
                store.stage_knowledge_attachment(
                    &scope,
                    library_id,
                    rothcold_host_store::Upload {
                        id,
                        filename: &filename,
                        mime,
                        kind,
                        size,
                    },
                    || {
                        use std::{io::Write, os::unix::fs::OpenOptionsExt};
                        let mut file = std::fs::OpenOptions::new()
                            .create_new(true)
                            .write(true)
                            .mode(0o600)
                            .custom_flags(libc::O_NOFOLLOW)
                            .open(root.join(id.to_string()))
                            .map_err(|_| HostedError::Storage)?;
                        file.write_all(&bytes)
                            .and_then(|()| file.sync_all())
                            .map_err(|_| HostedError::Storage)
                    },
                )
            })
            .await
            .map_err(Error::from)?;
        return link.reply(Reply::UploadComplete { attachment }).await;
    }
    ctx.store(|s, scope| s.check_device(scope).map(|_| ()))
        .await
        .map_err(Error::from)?;
    let id = ctx
        .knowledge
        .stage(ctx.account(), library.id, purpose, bytes)
        .ok_or_else(|| Failure::from(Error::from(HostedError::Limit)))?;
    let mime = match purpose {
        Purpose::Import => "application/zip",
        _ => "text/plain; charset=utf-8",
    };
    link.reply(Reply::UploadComplete {
        attachment: Attachment {
            id: id.to_string(),
            filename,
            mime: mime.into(),
            kind: "file".into(),
            size,
        },
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::{Oid, fresh};
    use serde_json::json;

    #[test]
    fn edited_text_and_region_choices_expire_when_main_moves() -> Result<(), &'static str> {
        let seen = Oid::parse(&"2".repeat(40)).ok_or("commit")?;
        let moved = Oid::parse(&"3".repeat(40)).ok_or("commit")?;
        for kind in ["regions", "content"] {
            let draft = json!({"type": kind, "current": seen.as_str()});
            assert!(fresh(&draft, &seen));
            assert!(!fresh(&draft, &moved));
            assert!(!fresh(&json!({"type": kind}), &seen));
        }
        for kind in ["current", "candidate", "delete"] {
            assert!(fresh(&json!({"type": kind}), &moved));
        }
        Ok(())
    }
}
