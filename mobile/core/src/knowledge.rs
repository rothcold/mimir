//! Typed Mimir knowledge requests and outcomes for the iPhone, plus the shared client rules
//! (record fit, library groups, public key input, line diffs and conflict composition).

use crate::noise::{NativeAttachment, NoiseFailure};
use rothcold_noise_protocol::v1::{self, KnowledgeCursor, Outcome, Request};

/// AEAD tag added to each sealed record (`server/noise-protocol` keeps it private).
const TAG_BYTES: usize = 16;
/// A request is one control record: a one-byte record type and the JSON body.
const MAX_REQUEST_JSON: usize = v1::MAX_PACKET - TAG_BYTES - 1;
/// Length of a staged upload ID, used to size a request before its uploads exist.
const STAGED_ID: &str = "00000000-0000-4000-8000-000000000000";

#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum KnowledgeCall {
    Libraries,
    List {
        library: String,
        path: String,
        commit: Option<String>,
        after: Option<String>,
    },
    Read {
        library: String,
        path: String,
        commit: Option<String>,
    },
    Search {
        library: Option<String>,
        query: String,
        after: Option<String>,
    },
    Log {
        library: String,
        path: Option<String>,
        after: Option<String>,
    },
    Changes {
        library: String,
        base: String,
        head: String,
        after: Option<String>,
    },
    Diff {
        library: String,
        base: String,
        head: String,
        path: String,
    },
    Upload {
        library: String,
        purpose: KnowledgeUploadKind,
        filename: String,
        size: u64,
        mime: Option<String>,
    },
    Save {
        request: String,
        library: String,
        base: Option<String>,
        changes: Vec<KnowledgeEditInput>,
    },
    ImportPreview {
        library: String,
        upload: String,
    },
    ImportEntries {
        preview: String,
        after: Option<String>,
    },
    ImportConfirm {
        request: String,
        preview: String,
    },
    ImportCancel {
        preview: String,
    },
    Pending {
        library: Option<String>,
        after: Option<String>,
    },
    Proposal {
        id: String,
    },
    DecideProposal {
        request: String,
        id: String,
        proposal: String,
        current: String,
        approve: bool,
    },
    Conflict {
        id: String,
    },
    ConflictFile {
        id: String,
        path: String,
    },
    ResolveFile {
        id: String,
        path: String,
        resolution: KnowledgeResolutionInput,
    },
    PublishResolution {
        request: String,
        id: String,
        current: String,
    },
    Dismiss {
        id: String,
    },
    Keys,
    AddKey {
        request: String,
        public_key: String,
    },
    RemoveKey {
        id: String,
    },
    PairLibraries {
        user_code: String,
    },
    /// `agent_pair_decide`; an allowed pairing carries the library choice when knowledge is advertised.
    PairDecide {
        user_code: String,
        generation: String,
        allow: bool,
        library: Option<KnowledgePairChoiceInput>,
    },
    Agent,
    SetAgentAccess {
        generation: String,
        enabled: bool,
    },
    RegenerateAgentKey {
        generation: String,
    },
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnowledgeUploadKind {
    Text,
    Import,
    Attachment,
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum KnowledgeContentInput {
    Inline { text: String },
    Staged { upload: String },
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum KnowledgeEditInput {
    Write {
        path: String,
        content: KnowledgeContentInput,
    },
    Delete {
        path: String,
    },
    Move {
        from: String,
        to: String,
    },
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum KnowledgeResolutionInput {
    Current,
    Candidate,
    Delete,
    Content { content: KnowledgeContentInput },
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum KnowledgePairChoiceInput {
    New,
    Existing { id: String, replace: bool },
}

fn cursor(after: Option<String>) -> Option<KnowledgeCursor> {
    after.map(KnowledgeCursor::from)
}

fn content(input: KnowledgeContentInput) -> v1::KnowledgeContent {
    match input {
        KnowledgeContentInput::Inline { text } => v1::KnowledgeContent::Inline { text },
        KnowledgeContentInput::Staged { upload } => v1::KnowledgeContent::Staged { upload },
    }
}

impl From<KnowledgeCall> for Request {
    fn from(call: KnowledgeCall) -> Self {
        use KnowledgeCall as C;
        match call {
            C::Libraries => Request::KnowledgeLibraries {},
            C::List {
                library,
                path,
                commit,
                after,
            } => Request::KnowledgeList {
                library,
                path,
                commit,
                after: cursor(after),
            },
            C::Read {
                library,
                path,
                commit,
            } => Request::KnowledgeRead {
                library,
                path,
                commit,
            },
            C::Search {
                library,
                query,
                after,
            } => Request::KnowledgeSearch {
                library,
                query,
                after: cursor(after),
            },
            C::Log {
                library,
                path,
                after,
            } => Request::KnowledgeLog {
                library,
                path,
                after: cursor(after),
            },
            C::Changes {
                library,
                base,
                head,
                after,
            } => Request::KnowledgeChanges {
                library,
                base,
                head,
                after: cursor(after),
            },
            C::Diff {
                library,
                base,
                head,
                path,
            } => Request::KnowledgeDiff {
                library,
                base,
                head,
                path,
            },
            C::Upload {
                library,
                purpose,
                filename,
                size,
                mime,
            } => Request::KnowledgeUpload {
                library,
                purpose: match purpose {
                    KnowledgeUploadKind::Text => v1::KnowledgeUploadPurpose::Text,
                    KnowledgeUploadKind::Import => v1::KnowledgeUploadPurpose::Import,
                    KnowledgeUploadKind::Attachment => v1::KnowledgeUploadPurpose::Attachment,
                },
                filename,
                size,
                mime,
            },
            C::Save {
                request,
                library,
                base,
                changes,
            } => Request::KnowledgeSave {
                request,
                library,
                base,
                changes: changes
                    .into_iter()
                    .map(|edit| match edit {
                        KnowledgeEditInput::Write {
                            path,
                            content: text,
                        } => v1::KnowledgeEdit::Write {
                            path,
                            content: content(text),
                        },
                        KnowledgeEditInput::Delete { path } => v1::KnowledgeEdit::Delete { path },
                        KnowledgeEditInput::Move { from, to } => {
                            v1::KnowledgeEdit::Move { from, to }
                        }
                    })
                    .collect(),
            },
            C::ImportPreview { library, upload } => {
                Request::KnowledgeImportPreview { library, upload }
            }
            C::ImportEntries { preview, after } => Request::KnowledgeImportEntries {
                preview,
                after: cursor(after),
            },
            C::ImportConfirm { request, preview } => {
                Request::KnowledgeImportConfirm { request, preview }
            }
            C::ImportCancel { preview } => Request::KnowledgeImportCancel { preview },
            C::Pending { library, after } => Request::KnowledgePending {
                library,
                after: cursor(after),
            },
            C::Proposal { id } => Request::KnowledgeProposal { id },
            C::DecideProposal {
                request,
                id,
                proposal,
                current,
                approve,
            } => Request::KnowledgeDecideProposal {
                request,
                id,
                proposal,
                current,
                decision: if approve {
                    v1::KnowledgeDecision::Approve
                } else {
                    v1::KnowledgeDecision::Reject
                },
            },
            C::Conflict { id } => Request::KnowledgeConflict { id },
            C::ConflictFile { id, path } => Request::KnowledgeConflictFile { id, path },
            C::ResolveFile {
                id,
                path,
                resolution,
            } => Request::KnowledgeResolveFile {
                id,
                path,
                resolution: match resolution {
                    KnowledgeResolutionInput::Current => v1::KnowledgeResolution::Current,
                    KnowledgeResolutionInput::Candidate => v1::KnowledgeResolution::Candidate,
                    KnowledgeResolutionInput::Delete => v1::KnowledgeResolution::Delete,
                    KnowledgeResolutionInput::Content { content: text } => {
                        v1::KnowledgeResolution::Content {
                            content: content(text),
                        }
                    }
                },
            },
            C::PublishResolution {
                request,
                id,
                current,
            } => Request::KnowledgePublishResolution {
                request,
                id,
                current,
            },
            C::Dismiss { id } => Request::KnowledgeDismiss { id },
            C::Keys => Request::KnowledgeKeys {},
            C::AddKey {
                request,
                public_key,
            } => Request::KnowledgeAddKey {
                request,
                public_key,
            },
            C::RemoveKey { id } => Request::KnowledgeRemoveKey { id },
            C::PairLibraries { user_code } => Request::KnowledgePairLibraries { user_code },
            C::PairDecide {
                user_code,
                generation,
                allow,
                library,
            } => Request::AgentPairDecide {
                user_code,
                generation,
                decision: if allow {
                    v1::AgentPairDecision::Allow
                } else {
                    v1::AgentPairDecision::Deny
                },
                library: library.filter(|_| allow).map(|choice| match choice {
                    KnowledgePairChoiceInput::New => v1::KnowledgePairChoice::New,
                    KnowledgePairChoiceInput::Existing { id, replace } => {
                        v1::KnowledgePairChoice::Existing { id, replace }
                    }
                }),
            },
            C::Agent => Request::KnowledgeAgent {},
            C::SetAgentAccess {
                generation,
                enabled,
            } => Request::KnowledgeSetAgentAccess {
                generation,
                enabled,
            },
            C::RegenerateAgentKey { generation } => {
                Request::KnowledgeRegenerateAgentKey { generation }
            }
        }
    }
}

/// JSON for `NativeCodec::request`. Fails when the request cannot fit one Noise record.
#[uniffi::export]
pub fn knowledge_request(call: KnowledgeCall) -> Result<Vec<u8>, NoiseFailure> {
    let json = serde_json::to_vec(&Request::from(call)).map_err(|_| NoiseFailure::InvalidRecord)?;
    if json.len() > MAX_REQUEST_JSON {
        return Err(NoiseFailure::InvalidRecord);
    }
    Ok(json)
}

fn encoded_len(call: &KnowledgeCall) -> usize {
    serde_json::to_vec(&Request::from(call.clone())).map_or(usize::MAX, |json| json.len())
}

/// Indexes of inline texts to stage with a `text` upload so the request fits one record: the
/// `changes` of a `Save`, or `0` for a `ResolveFile`. Largest texts are staged first.
#[uniffi::export]
pub fn knowledge_staging(call: KnowledgeCall) -> Vec<u32> {
    let mut call = call;
    let mut staged = Vec::new();
    while encoded_len(&call) > MAX_REQUEST_JSON {
        let staged_id = || KnowledgeContentInput::Staged {
            upload: STAGED_ID.into(),
        };
        let largest = match &mut call {
            KnowledgeCall::Save { changes, .. } => changes
                .iter_mut()
                .enumerate()
                .filter_map(|(index, edit)| match edit {
                    KnowledgeEditInput::Write {
                        content: content @ KnowledgeContentInput::Inline { .. },
                        ..
                    } => Some((index, content)),
                    _ => None,
                })
                .max_by_key(|(_, content)| match content {
                    KnowledgeContentInput::Inline { text } => text.len(),
                    KnowledgeContentInput::Staged { .. } => 0,
                }),
            KnowledgeCall::ResolveFile {
                resolution:
                    KnowledgeResolutionInput::Content {
                        content: content @ KnowledgeContentInput::Inline { .. },
                    },
                ..
            } => Some((0, content)),
            _ => None,
        };
        let Some((index, content)) = largest else {
            break;
        };
        *content = staged_id();
        staged.push(index as u32);
    }
    staged.sort_unstable();
    staged
}

macro_rules! mirror {
    ($name:ident { $($variant:ident),* $(,)? }) => {
        #[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name { $($variant),* }
        impl From<v1::$name> for $name {
            fn from(value: v1::$name) -> Self {
                match value { $(v1::$name::$variant => Self::$variant),* }
            }
        }
    };
}

mirror!(KnowledgeLibraryKind { Global, Agent });
mirror!(KnowledgeEntryKind { File, Directory });
mirror!(KnowledgeIdentity { User, Agent });
mirror!(KnowledgeChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed
});
mirror!(KnowledgeLineKind {
    Context,
    Added,
    Removed
});
mirror!(KnowledgeImportAction { Add, Skip });
mirror!(KnowledgeRule {
    Binary,
    Encoding,
    Mode,
    Symlink,
    Submodule,
    Path,
    CaseCollision,
    Collision,
    TooLarge,
    EmptyDirectory,
    UnresolvedLink,
});
mirror!(KnowledgePendingKind { Proposal, Conflict });
mirror!(KnowledgePendingState {
    Open,
    Draft,
    BaselineChanged
});
mirror!(KnowledgeConflictKind {
    Content,
    DeleteModify,
    ModifyDelete,
    AddAdd
});

/// `None` in the wire format; renamed so Swift does not confuse it with `Optional.none`.
#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KnowledgeKeyState {
    NotRequested,
    Waiting,
    Registered,
    Failed,
}

impl From<v1::KnowledgeKeyState> for KnowledgeKeyState {
    fn from(value: v1::KnowledgeKeyState) -> Self {
        match value {
            v1::KnowledgeKeyState::None => Self::NotRequested,
            v1::KnowledgeKeyState::Waiting => Self::Waiting,
            v1::KnowledgeKeyState::Registered => Self::Registered,
            v1::KnowledgeKeyState::Failed => Self::Failed,
        }
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KnowledgeLibrary {
    pub id: String,
    pub kind: KnowledgeLibraryKind,
    pub name: String,
    pub bound: bool,
    pub head: Option<String>,
    pub updated_at: Option<i64>,
    pub clone_url: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KnowledgeEntry {
    pub path: String,
    pub kind: KnowledgeEntryKind,
    pub size: Option<u64>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KnowledgeReference {
    pub id: String,
    pub attachment: Option<NativeAttachment>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KnowledgeHit {
    pub library: String,
    pub path: String,
    pub commit: String,
    pub line: Option<u32>,
    pub snippet: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KnowledgeOrigin {
    pub kind: KnowledgeIdentity,
    pub name: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KnowledgeCommit {
    pub id: String,
    pub parents: Vec<String>,
    pub author: String,
    pub pusher: Option<KnowledgeOrigin>,
    pub message: String,
    pub committed_at: i64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KnowledgeChange {
    pub path: String,
    pub change: KnowledgeChangeKind,
    pub previous: Option<String>,
}

#[derive(uniffi::Record, Clone, Copy, Debug, PartialEq, Eq)]
pub struct KnowledgeLines {
    pub start: u32,
    pub count: u32,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KnowledgeLine {
    pub kind: KnowledgeLineKind,
    pub text: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KnowledgeHunk {
    pub base: KnowledgeLines,
    pub head: KnowledgeLines,
    pub lines: Vec<KnowledgeLine>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KnowledgeImportEntry {
    pub path: String,
    pub action: KnowledgeImportAction,
    pub rule: Option<KnowledgeRule>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KnowledgePendingItem {
    pub id: String,
    pub library: String,
    pub kind: KnowledgePendingKind,
    pub state: KnowledgePendingState,
    pub origin: KnowledgeOrigin,
    pub paths: u32,
    pub created_at: i64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KnowledgeConflictPath {
    pub path: String,
    pub kind: KnowledgeConflictKind,
    pub resolved: bool,
}

#[derive(uniffi::Record, Clone, Copy, Debug, PartialEq, Eq)]
pub struct KnowledgeConflictRegion {
    pub base: KnowledgeLines,
    pub current: KnowledgeLines,
    pub candidate: KnowledgeLines,
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum KnowledgeDraft {
    Current,
    Candidate,
    Delete,
    Content {
        size: u64,
        text: Option<String>,
        download: Option<String>,
    },
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KnowledgeKey {
    pub id: String,
    pub algorithm: String,
    pub fingerprint: String,
    pub comment: String,
    pub added_at: i64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KnowledgeHostKey {
    pub algorithm: String,
    pub fingerprint: String,
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum KnowledgeOutcome {
    Libraries {
        libraries: Vec<KnowledgeLibrary>,
    },
    Entries {
        library: String,
        commit: Option<String>,
        path: String,
        items: Vec<KnowledgeEntry>,
        next: Option<String>,
    },
    File {
        library: String,
        path: String,
        commit: String,
        size: u64,
        text: Option<String>,
        download: Option<String>,
        references: Option<Vec<KnowledgeReference>>,
    },
    Search {
        items: Vec<KnowledgeHit>,
        next: Option<String>,
    },
    Log {
        library: String,
        items: Vec<KnowledgeCommit>,
        next: Option<String>,
    },
    Changes {
        library: String,
        base: String,
        head: String,
        items: Vec<KnowledgeChange>,
        next: Option<String>,
    },
    Diff {
        library: String,
        base: String,
        head: String,
        path: String,
        hunks: Vec<KnowledgeHunk>,
    },
    Saved {
        library: String,
        commit: String,
    },
    NeedsResolution {
        library: String,
        pending: String,
    },
    ImportPreview {
        preview: String,
        library: String,
        base: Option<String>,
        files: u32,
        skipped: u32,
        items: Vec<KnowledgeImportEntry>,
        next: Option<String>,
    },
    ImportEntries {
        preview: String,
        items: Vec<KnowledgeImportEntry>,
        next: Option<String>,
    },
    Pending {
        items: Vec<KnowledgePendingItem>,
        next: Option<String>,
    },
    Proposal {
        id: String,
        library: String,
        origin: KnowledgeOrigin,
        proposal: String,
        current: String,
        result: Option<String>,
        baseline_changed: bool,
        created_at: i64,
    },
    Conflict {
        id: String,
        library: String,
        base: String,
        current: String,
        candidate: String,
        files: Vec<KnowledgeConflictPath>,
    },
    ConflictFile {
        id: String,
        path: String,
        kind: KnowledgeConflictKind,
        regions: Vec<KnowledgeConflictRegion>,
        draft: Option<KnowledgeDraft>,
    },
    Keys {
        keys: Vec<KnowledgeKey>,
        host_keys: Vec<KnowledgeHostKey>,
    },
    KeyAdded {
        key: KnowledgeKey,
    },
    PairLibraries {
        user_code: String,
        libraries: Vec<KnowledgeLibrary>,
    },
    Agent {
        generation: String,
        access: bool,
        library: Option<String>,
        key: KnowledgeKeyState,
        updated_at: Option<i64>,
    },
    Ok,
}

fn next(page_next: Option<KnowledgeCursor>) -> Option<String> {
    page_next.map(|cursor| cursor.as_ref().to_owned())
}

fn library(value: v1::KnowledgeLibrary) -> KnowledgeLibrary {
    KnowledgeLibrary {
        id: value.id,
        kind: value.kind.into(),
        name: value.name,
        bound: value.bound,
        head: value.head,
        updated_at: value.updated_at,
        clone_url: value.clone_url,
    }
}

fn origin(value: v1::KnowledgeOrigin) -> KnowledgeOrigin {
    KnowledgeOrigin {
        kind: value.kind.into(),
        name: value.name,
    }
}

fn lines(value: v1::KnowledgeLines) -> KnowledgeLines {
    KnowledgeLines {
        start: value.start,
        count: value.count,
    }
}

fn import_entries(items: Vec<v1::KnowledgeImportEntry>) -> Vec<KnowledgeImportEntry> {
    items
        .into_iter()
        .map(|entry| KnowledgeImportEntry {
            path: entry.path,
            action: entry.action.into(),
            rule: entry.rule.map(Into::into),
        })
        .collect()
}

fn key(value: v1::KnowledgeKey) -> KnowledgeKey {
    KnowledgeKey {
        id: value.id,
        algorithm: value.algorithm,
        fingerprint: value.fingerprint,
        comment: value.comment,
        added_at: value.added_at,
    }
}

impl TryFrom<Outcome> for KnowledgeOutcome {
    type Error = NoiseFailure;

    fn try_from(outcome: Outcome) -> Result<Self, NoiseFailure> {
        use KnowledgeOutcome as K;
        Ok(match outcome {
            Outcome::KnowledgeLibraries { libraries } => K::Libraries {
                libraries: libraries.into_iter().map(library).collect(),
            },
            Outcome::KnowledgeEntries {
                library,
                commit,
                path,
                page,
            } => K::Entries {
                library,
                commit,
                path,
                items: page
                    .items
                    .into_iter()
                    .map(|entry| KnowledgeEntry {
                        path: entry.path,
                        kind: entry.kind.into(),
                        size: entry.size,
                    })
                    .collect(),
                next: next(page.next),
            },
            Outcome::KnowledgeFile {
                library,
                path,
                commit,
                size,
                text,
                download,
                references,
            } => K::File {
                library,
                path,
                commit,
                size,
                text,
                download,
                references: references.map(|items| {
                    items
                        .into_iter()
                        .map(|item| KnowledgeReference {
                            id: item.id,
                            attachment: item.attachment.map(Into::into),
                        })
                        .collect()
                }),
            },
            Outcome::KnowledgeSearch { page } => K::Search {
                items: page
                    .items
                    .into_iter()
                    .map(|hit| KnowledgeHit {
                        library: hit.library,
                        path: hit.path,
                        commit: hit.commit,
                        line: hit.line,
                        snippet: hit.snippet,
                    })
                    .collect(),
                next: next(page.next),
            },
            Outcome::KnowledgeLog { library, page } => K::Log {
                library,
                items: page
                    .items
                    .into_iter()
                    .map(|commit| KnowledgeCommit {
                        id: commit.id,
                        parents: commit.parents,
                        author: commit.author,
                        pusher: commit.pusher.map(origin),
                        message: commit.message,
                        committed_at: commit.committed_at,
                    })
                    .collect(),
                next: next(page.next),
            },
            Outcome::KnowledgeChanges {
                library,
                base,
                head,
                page,
            } => K::Changes {
                library,
                base,
                head,
                items: page
                    .items
                    .into_iter()
                    .map(|change| KnowledgeChange {
                        path: change.path,
                        change: change.change.into(),
                        previous: change.previous,
                    })
                    .collect(),
                next: next(page.next),
            },
            Outcome::KnowledgeDiff {
                library,
                base,
                head,
                path,
                hunks,
            } => K::Diff {
                library,
                base,
                head,
                path,
                hunks: hunks
                    .into_iter()
                    .map(|hunk| KnowledgeHunk {
                        base: lines(hunk.base),
                        head: lines(hunk.head),
                        lines: hunk
                            .lines
                            .into_iter()
                            .map(|line| KnowledgeLine {
                                kind: line.kind.into(),
                                text: line.text,
                            })
                            .collect(),
                    })
                    .collect(),
            },
            Outcome::KnowledgeSaved { library, commit } => K::Saved { library, commit },
            Outcome::KnowledgeNeedsResolution { library, pending } => {
                K::NeedsResolution { library, pending }
            }
            Outcome::KnowledgeImportPreview {
                preview,
                library,
                base,
                files,
                skipped,
                page,
            } => K::ImportPreview {
                preview,
                library,
                base,
                files,
                skipped,
                items: import_entries(page.items),
                next: next(page.next),
            },
            Outcome::KnowledgeImportEntries { preview, page } => K::ImportEntries {
                preview,
                items: import_entries(page.items),
                next: next(page.next),
            },
            Outcome::KnowledgePending { page } => K::Pending {
                items: page
                    .items
                    .into_iter()
                    .map(|item| KnowledgePendingItem {
                        id: item.id,
                        library: item.library,
                        kind: item.kind.into(),
                        state: item.state.into(),
                        origin: origin(item.origin),
                        paths: item.paths,
                        created_at: item.created_at,
                    })
                    .collect(),
                next: next(page.next),
            },
            Outcome::KnowledgeProposal {
                id,
                library,
                origin: from,
                proposal,
                current,
                result,
                baseline_changed,
                created_at,
            } => K::Proposal {
                id,
                library,
                origin: origin(from),
                proposal,
                current,
                result,
                baseline_changed,
                created_at,
            },
            Outcome::KnowledgeConflict {
                id,
                library,
                base,
                current,
                candidate,
                files,
            } => K::Conflict {
                id,
                library,
                base,
                current,
                candidate,
                files: files
                    .into_iter()
                    .map(|file| KnowledgeConflictPath {
                        path: file.path,
                        kind: file.kind.into(),
                        resolved: file.resolved,
                    })
                    .collect(),
            },
            Outcome::KnowledgeConflictFile {
                id,
                path,
                kind,
                regions,
                draft,
            } => K::ConflictFile {
                id,
                path,
                kind: kind.into(),
                regions: regions
                    .into_iter()
                    .map(|region| KnowledgeConflictRegion {
                        base: lines(region.base),
                        current: lines(region.current),
                        candidate: lines(region.candidate),
                    })
                    .collect(),
                draft: draft.map(|draft| match draft {
                    v1::KnowledgeDraft::Current => KnowledgeDraft::Current,
                    v1::KnowledgeDraft::Candidate => KnowledgeDraft::Candidate,
                    v1::KnowledgeDraft::Delete => KnowledgeDraft::Delete,
                    v1::KnowledgeDraft::Content {
                        size,
                        text,
                        download,
                    } => KnowledgeDraft::Content {
                        size,
                        text,
                        download,
                    },
                }),
            },
            Outcome::KnowledgeKeys { keys, host_keys } => K::Keys {
                keys: keys.into_iter().map(key).collect(),
                host_keys: host_keys
                    .into_iter()
                    .map(|host| KnowledgeHostKey {
                        algorithm: host.algorithm,
                        fingerprint: host.fingerprint,
                    })
                    .collect(),
            },
            Outcome::KnowledgeKeyAdded { key: added } => K::KeyAdded { key: key(added) },
            Outcome::KnowledgePairLibraries {
                user_code,
                libraries,
            } => K::PairLibraries {
                user_code,
                libraries: libraries.into_iter().map(library).collect(),
            },
            Outcome::KnowledgeAgent {
                generation,
                access,
                library,
                key,
                updated_at,
            } => K::Agent {
                generation,
                access,
                library,
                key: key.into(),
                updated_at,
            },
            Outcome::Ok => K::Ok,
            _ => return Err(NoiseFailure::InvalidRecord),
        })
    }
}

/// Decodes the outcome JSON returned by `NativeCodec::response`; other outcome types are invalid here.
#[uniffi::export]
pub fn knowledge_outcome(json: Vec<u8>) -> Result<KnowledgeOutcome, NoiseFailure> {
    serde_json::from_slice::<Outcome>(&json)
        .map_err(|_| NoiseFailure::InvalidRecord)?
        .try_into()
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct KnowledgeLibraryGroups {
    pub global: Vec<KnowledgeLibrary>,
    /// Agent libraries bound to the current Agent connection.
    pub current: Vec<KnowledgeLibrary>,
    pub unbound: Vec<KnowledgeLibrary>,
}

/// Splits libraries for the entry screen, preserving server order within each group.
#[uniffi::export]
pub fn knowledge_library_groups(libraries: Vec<KnowledgeLibrary>) -> KnowledgeLibraryGroups {
    let mut groups = KnowledgeLibraryGroups {
        global: Vec::new(),
        current: Vec::new(),
        unbound: Vec::new(),
    };
    for library in libraries {
        match (library.kind, library.bound) {
            (KnowledgeLibraryKind::Global, _) => groups.global.push(library),
            (KnowledgeLibraryKind::Agent, true) => groups.current.push(library),
            (KnowledgeLibraryKind::Agent, false) => groups.unbound.push(library),
        }
    }
    groups
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnowledgeKeyProblem {
    Empty,
    PrivateKey,
}

/// Client check before `knowledge_add_key`: private key material never leaves the device.
#[uniffi::export]
pub fn knowledge_public_key_problem(input: String) -> Option<KnowledgeKeyProblem> {
    if input.contains("PRIVATE KEY") || input.contains("openssh-key-v1") {
        Some(KnowledgeKeyProblem::PrivateKey)
    } else if input.trim().is_empty() {
        Some(KnowledgeKeyProblem::Empty)
    } else {
        None
    }
}

fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    text.strip_suffix('\n')
        .unwrap_or(text)
        .split('\n')
        .collect()
}

/// Above this many line pairs the changed middle is shown as one replaced block.
const MAX_DIFF_CELLS: usize = 4_000_000;
const DIFF_CONTEXT: usize = 3;

/// Line diff for a local preview of unsaved text; display only, never a merge.
#[uniffi::export]
pub fn knowledge_line_diff(old: String, new: String) -> Vec<KnowledgeHunk> {
    let (a, b) = (split_lines(&old), split_lines(&new));
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (middle_a, middle_b) = (&a[prefix..a.len() - suffix], &b[prefix..b.len() - suffix]);
    let mut ops: Vec<(KnowledgeLineKind, usize, usize)> = (0..prefix)
        .map(|i| (KnowledgeLineKind::Context, i, i))
        .collect();
    if middle_a.len().saturating_mul(middle_b.len()) <= MAX_DIFF_CELLS {
        let (n, m) = (middle_a.len(), middle_b.len());
        let mut table = vec![0u32; (n + 1) * (m + 1)];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                table[i * (m + 1) + j] = if middle_a[i] == middle_b[j] {
                    table[(i + 1) * (m + 1) + j + 1] + 1
                } else {
                    table[(i + 1) * (m + 1) + j].max(table[i * (m + 1) + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            if i < n && j < m && middle_a[i] == middle_b[j] {
                ops.push((KnowledgeLineKind::Context, prefix + i, prefix + j));
                (i, j) = (i + 1, j + 1);
            } else if i < n
                && (j == m || table[(i + 1) * (m + 1) + j] >= table[i * (m + 1) + j + 1])
            {
                ops.push((KnowledgeLineKind::Removed, prefix + i, prefix + j));
                i += 1;
            } else {
                ops.push((KnowledgeLineKind::Added, prefix + i, prefix + j));
                j += 1;
            }
        }
    } else {
        ops.extend((0..middle_a.len()).map(|i| (KnowledgeLineKind::Removed, prefix + i, prefix)));
        ops.extend((0..middle_b.len()).map(|j| {
            (
                KnowledgeLineKind::Added,
                prefix + middle_a.len(),
                prefix + j,
            )
        }));
    }
    let (tail_a, tail_b) = (a.len() - suffix, b.len() - suffix);
    ops.extend((0..suffix).map(|k| (KnowledgeLineKind::Context, tail_a + k, tail_b + k)));

    let changed: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| op.0 != KnowledgeLineKind::Context)
        .map(|(i, _)| i)
        .collect();
    let mut hunks = Vec::new();
    let mut index = 0;
    while index < changed.len() {
        let first = changed[index];
        let mut last = first;
        while index + 1 < changed.len() && changed[index + 1] <= last + 2 * DIFF_CONTEXT + 1 {
            index += 1;
            last = changed[index];
        }
        index += 1;
        let (start, end) = (
            first.saturating_sub(DIFF_CONTEXT),
            (last + DIFF_CONTEXT + 1).min(ops.len()),
        );
        let slice = &ops[start..end];
        let count = |kind: KnowledgeLineKind| {
            slice
                .iter()
                .filter(|op| op.0 == kind || op.0 == KnowledgeLineKind::Context)
                .count() as u32
        };
        let (base_count, head_count) = (
            count(KnowledgeLineKind::Removed),
            count(KnowledgeLineKind::Added),
        );
        hunks.push(KnowledgeHunk {
            base: KnowledgeLines {
                start: if base_count == 0 {
                    slice[0].1 as u32
                } else {
                    slice[0].1 as u32 + 1
                },
                count: base_count,
            },
            head: KnowledgeLines {
                start: if head_count == 0 {
                    slice[0].2 as u32
                } else {
                    slice[0].2 as u32 + 1
                },
                count: head_count,
            },
            lines: slice
                .iter()
                .map(|&(kind, i, j)| KnowledgeLine {
                    kind,
                    text: if kind == KnowledgeLineKind::Added {
                        b[j]
                    } else {
                        a[i]
                    }
                    .to_owned(),
                })
                .collect(),
        });
    }
    hunks
}

fn range(text_lines: usize, lines: KnowledgeLines) -> Option<std::ops::Range<usize>> {
    let start = (lines.start as usize).saturating_sub(1);
    let start = if lines.count == 0 {
        lines.start as usize
    } else {
        start
    };
    let end = start.checked_add(lines.count as usize)?;
    (end <= text_lines).then_some(start..end)
}

/// The lines of `text` covered by a one-based region; an empty region is an insertion point.
#[uniffi::export]
pub fn knowledge_region_text(text: String, lines: KnowledgeLines) -> Result<String, NoiseFailure> {
    let all = split_lines(&text);
    let range = range(all.len(), lines).ok_or(NoiseFailure::InvalidRecord)?;
    Ok(all[range].join("\n"))
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum KnowledgeRegionChoice {
    Current,
    Candidate,
    Edited { text: String },
}

/// Final text of a content conflict: the current published text with each conflicting region
/// replaced by the chosen side or an edit. Regions must not overlap.
#[uniffi::export]
pub fn knowledge_compose_resolution(
    current: String,
    candidate: String,
    regions: Vec<KnowledgeConflictRegion>,
    choices: Vec<KnowledgeRegionChoice>,
) -> Result<String, NoiseFailure> {
    if regions.len() != choices.len() {
        return Err(NoiseFailure::InvalidRecord);
    }
    let (current_lines, candidate_lines) = (split_lines(&current), split_lines(&candidate));
    let mut order: Vec<usize> = (0..regions.len()).collect();
    order.sort_by_key(|&index| regions[index].current.start);
    let mut out: Vec<String> = Vec::new();
    let mut cursor = 0;
    for index in order {
        let target = range(current_lines.len(), regions[index].current)
            .ok_or(NoiseFailure::InvalidRecord)?;
        if target.start < cursor {
            return Err(NoiseFailure::InvalidRecord);
        }
        out.extend(
            current_lines[cursor..target.start]
                .iter()
                .map(|line| (*line).to_owned()),
        );
        match &choices[index] {
            KnowledgeRegionChoice::Current => out.extend(
                current_lines[target.clone()]
                    .iter()
                    .map(|line| (*line).to_owned()),
            ),
            KnowledgeRegionChoice::Candidate => {
                let source = range(candidate_lines.len(), regions[index].candidate)
                    .ok_or(NoiseFailure::InvalidRecord)?;
                out.extend(
                    candidate_lines[source]
                        .iter()
                        .map(|line| (*line).to_owned()),
                );
            }
            KnowledgeRegionChoice::Edited { text } => {
                out.extend(split_lines(text).into_iter().map(str::to_owned))
            }
        }
        cursor = target.end;
    }
    out.extend(
        current_lines[cursor..]
            .iter()
            .map(|line| (*line).to_owned()),
    );
    let mut text = out.join("\n");
    if !out.is_empty() && (current.ends_with('\n') || current.is_empty()) {
        text.push('\n');
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::error::Error;

    fn vectors() -> Result<Value, Box<dyn Error>> {
        Ok(serde_json::from_str(include_str!(
            "../../../server/noise-protocol/vectors/host-knowledge-v1.json"
        ))?)
    }

    fn s(value: &str) -> String {
        value.to_owned()
    }

    #[test]
    fn calls_encode_every_knowledge_request_vector() -> Result<(), Box<dyn Error>> {
        let (lib, other) = (
            s("00000000-0000-4000-8000-0000000000a1"),
            s("00000000-0000-4000-8000-0000000000a2"),
        );
        let (one, two, three) = ("1".repeat(40), "2".repeat(40), "3".repeat(40));
        let (cursor, preview) = (
            Some(s("synthetic-cursor")),
            s("00000000-0000-4000-8000-0000000000e1"),
        );
        let (proposal_id, conflict) = (
            s("00000000-0000-4000-8000-0000000000f1"),
            s("00000000-0000-4000-8000-0000000000f2"),
        );
        let id = |suffix: &str| format!("00000000-0000-4000-8000-0000000000{suffix}");
        let generation = s("synthetic-management-generation");
        let resolve = |path: &str, resolution| KnowledgeCall::ResolveFile {
            id: conflict.clone(),
            path: s(path),
            resolution,
        };
        let calls = vec![
            KnowledgeCall::Libraries,
            KnowledgeCall::List {
                library: lib.clone(),
                path: s(""),
                commit: None,
                after: None,
            },
            KnowledgeCall::List {
                library: lib.clone(),
                path: s("work"),
                commit: Some(one.clone()),
                after: cursor.clone(),
            },
            KnowledgeCall::Read {
                library: lib.clone(),
                path: s("work/README.md"),
                commit: None,
            },
            KnowledgeCall::Read {
                library: lib.clone(),
                path: s("archive/README.md"),
                commit: Some(one.clone()),
            },
            KnowledgeCall::Search {
                library: None,
                query: s("发布 回归测试"),
                after: None,
            },
            KnowledgeCall::Search {
                library: Some(lib.clone()),
                query: s("デプロイ"),
                after: cursor.clone(),
            },
            KnowledgeCall::Log {
                library: lib.clone(),
                path: None,
                after: None,
            },
            KnowledgeCall::Log {
                library: lib.clone(),
                path: Some(s("work/README.md")),
                after: cursor.clone(),
            },
            KnowledgeCall::Changes {
                library: lib.clone(),
                base: one.clone(),
                head: two.clone(),
                after: None,
            },
            KnowledgeCall::Diff {
                library: lib.clone(),
                base: one.clone(),
                head: two.clone(),
                path: s("work/README.md"),
            },
            KnowledgeCall::Upload {
                library: lib.clone(),
                purpose: KnowledgeUploadKind::Text,
                filename: s("README.md"),
                size: 70000,
                mime: None,
            },
            KnowledgeCall::Upload {
                library: lib.clone(),
                purpose: KnowledgeUploadKind::Import,
                filename: s("notes.zip"),
                size: 4096,
                mime: Some(s("application/zip")),
            },
            KnowledgeCall::Upload {
                library: lib.clone(),
                purpose: KnowledgeUploadKind::Attachment,
                filename: s("diagram.png"),
                size: 2048,
                mime: Some(s("image/png")),
            },
            KnowledgeCall::Save {
                request: id("c1"),
                library: lib.clone(),
                base: None,
                changes: vec![KnowledgeEditInput::Write {
                    path: s("README.md"),
                    content: KnowledgeContentInput::Inline {
                        text: s("# 发布规范\n"),
                    },
                }],
            },
            KnowledgeCall::Save {
                request: id("c2"),
                library: lib.clone(),
                base: Some(one.clone()),
                changes: vec![
                    KnowledgeEditInput::Write {
                        path: s("work/big.md"),
                        content: KnowledgeContentInput::Staged { upload: id("d1") },
                    },
                    KnowledgeEditInput::Delete { path: s("old.md") },
                    KnowledgeEditInput::Move {
                        from: s("a.md"),
                        to: s("archive/a.md"),
                    },
                ],
            },
            KnowledgeCall::ImportPreview {
                library: lib.clone(),
                upload: id("d2"),
            },
            KnowledgeCall::ImportEntries {
                preview: preview.clone(),
                after: cursor.clone(),
            },
            KnowledgeCall::ImportConfirm {
                request: id("c3"),
                preview: preview.clone(),
            },
            KnowledgeCall::ImportCancel {
                preview: preview.clone(),
            },
            KnowledgeCall::Pending {
                library: None,
                after: None,
            },
            KnowledgeCall::Pending {
                library: Some(lib.clone()),
                after: cursor.clone(),
            },
            KnowledgeCall::Proposal {
                id: proposal_id.clone(),
            },
            KnowledgeCall::DecideProposal {
                request: id("c4"),
                id: proposal_id.clone(),
                proposal: three.clone(),
                current: two.clone(),
                approve: true,
            },
            KnowledgeCall::DecideProposal {
                request: id("c5"),
                id: proposal_id.clone(),
                proposal: three.clone(),
                current: two.clone(),
                approve: false,
            },
            KnowledgeCall::Conflict {
                id: conflict.clone(),
            },
            KnowledgeCall::ConflictFile {
                id: conflict.clone(),
                path: s("work/README.md"),
            },
            resolve("work/README.md", KnowledgeResolutionInput::Current),
            resolve("a.md", KnowledgeResolutionInput::Candidate),
            resolve("b.md", KnowledgeResolutionInput::Delete),
            resolve(
                "c.md",
                KnowledgeResolutionInput::Content {
                    content: KnowledgeContentInput::Inline {
                        text: s("合并后的文本\n"),
                    },
                },
            ),
            KnowledgeCall::PublishResolution {
                request: id("c6"),
                id: conflict.clone(),
                current: two.clone(),
            },
            KnowledgeCall::Dismiss {
                id: conflict.clone(),
            },
            KnowledgeCall::Keys,
            KnowledgeCall::AddKey {
                request: id("c7"),
                public_key: s(
                    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA synthetic@example.invalid",
                ),
            },
            KnowledgeCall::RemoveKey { id: id("b1") },
            KnowledgeCall::PairLibraries {
                user_code: s("ABCD-WXYZ"),
            },
            KnowledgeCall::PairDecide {
                user_code: s("ABCD-WXYZ"),
                generation: s("00000000-0000-4000-8000-000000000001"),
                allow: true,
                library: Some(KnowledgePairChoiceInput::New),
            },
            KnowledgeCall::PairDecide {
                user_code: s("ABCD-WXYZ"),
                generation: s("00000000-0000-4000-8000-000000000001"),
                allow: true,
                library: Some(KnowledgePairChoiceInput::Existing {
                    id: other,
                    replace: true,
                }),
            },
            KnowledgeCall::Agent,
            KnowledgeCall::SetAgentAccess {
                generation: generation.clone(),
                enabled: false,
            },
            KnowledgeCall::RegenerateAgentKey { generation },
        ];
        let expected = vectors()?["requests"]
            .as_array()
            .ok_or("missing requests")?
            .clone();
        assert_eq!(calls.len(), expected.len());
        for (call, expected) in calls.into_iter().zip(expected) {
            assert_eq!(
                serde_json::from_slice::<Value>(&knowledge_request(call)?)?,
                expected
            );
        }
        // A denial never carries a library choice.
        let deny = KnowledgeCall::PairDecide {
            user_code: s("ABCD-WXYZ"),
            generation: s("g"),
            allow: false,
            library: Some(KnowledgePairChoiceInput::New),
        };
        assert_eq!(
            serde_json::from_slice::<Value>(&knowledge_request(deny)?)?,
            json!({"type":"agent_pair_decide","user_code":"ABCD-WXYZ","generation":"g","decision":"deny"})
        );
        Ok(())
    }

    #[test]
    fn outcomes_decode_every_knowledge_outcome_vector() -> Result<(), Box<dyn Error>> {
        let outcomes = vectors()?["outcomes"]
            .as_array()
            .ok_or("missing outcomes")?
            .clone();
        for outcome in &outcomes {
            let decoded = knowledge_outcome(serde_json::to_vec(outcome)?);
            assert_eq!(decoded.is_ok(), outcome["type"] != "status", "{outcome}");
        }
        let agent = outcomes
            .iter()
            .find(|o| o["key"] == "none")
            .ok_or("missing agent vector")?;
        assert!(matches!(
            knowledge_outcome(serde_json::to_vec(agent)?)?,
            KnowledgeOutcome::Agent {
                key: KnowledgeKeyState::NotRequested,
                library: None,
                access: false,
                ..
            }
        ));
        let preview = outcomes
            .iter()
            .find(|o| o["type"] == "knowledge_import_preview")
            .ok_or("missing preview")?;
        let KnowledgeOutcome::ImportPreview {
            files: 2,
            skipped: 3,
            items,
            ..
        } = knowledge_outcome(serde_json::to_vec(preview)?)?
        else {
            return Err("unexpected preview".into());
        };
        assert_eq!(items[1].rule, Some(KnowledgeRule::UnresolvedLink));
        let draft = outcomes
            .iter()
            .find(|o| o["draft"]["type"] == "content")
            .ok_or("missing draft")?;
        assert!(matches!(
            knowledge_outcome(serde_json::to_vec(draft)?)?,
            KnowledgeOutcome::ConflictFile {
                kind: KnowledgeConflictKind::AddAdd,
                draft: Some(KnowledgeDraft::Content { size: 19, .. }),
                ..
            }
        ));
        Ok(())
    }

    #[test]
    fn large_texts_are_staged_until_the_request_fits_one_record() -> Result<(), Box<dyn Error>> {
        let write = |path: &str, size: usize| KnowledgeEditInput::Write {
            path: s(path),
            content: KnowledgeContentInput::Inline {
                text: "\"".repeat(size),
            },
        };
        let save = |changes| KnowledgeCall::Save {
            request: s("r"),
            library: s("l"),
            base: None,
            changes,
        };
        assert!(
            knowledge_staging(save(vec![write("a.md", 100), write("b.md", 30_000)])).is_empty()
        );
        // JSON escaping doubles each quote, so 40,000 quotes no longer fit inline.
        let big = save(vec![
            write("a.md", 100),
            write("b.md", 40_000),
            KnowledgeEditInput::Delete { path: s("c.md") },
            write("d.md", 33_000),
        ]);
        assert!(knowledge_request(big.clone()).is_err());
        assert_eq!(knowledge_staging(big), vec![1, 3]);
        let resolve = |size| KnowledgeCall::ResolveFile {
            id: s("p"),
            path: s("a.md"),
            resolution: KnowledgeResolutionInput::Content {
                content: KnowledgeContentInput::Inline {
                    text: "x".repeat(size),
                },
            },
        };
        assert!(knowledge_staging(resolve(1_000)).is_empty());
        assert_eq!(knowledge_staging(resolve(70_000)), vec![0]);
        // The size limit is exactly one sealed record.
        let filler = |size| KnowledgeCall::Search {
            library: None,
            query: "x".repeat(size),
            after: None,
        };
        let overhead = knowledge_request(filler(0))?.len();
        assert!(knowledge_request(filler(MAX_REQUEST_JSON - overhead)).is_ok());
        assert!(knowledge_request(filler(MAX_REQUEST_JSON - overhead + 1)).is_err());
        Ok(())
    }

    #[test]
    fn libraries_group_by_kind_and_binding_in_server_order() {
        let lib = |id: &str, kind, bound| KnowledgeLibrary {
            id: s(id),
            kind,
            name: s(id),
            bound,
            head: None,
            updated_at: None,
            clone_url: String::new(),
        };
        let groups = knowledge_library_groups(vec![
            lib("old", KnowledgeLibraryKind::Agent, false),
            lib("global", KnowledgeLibraryKind::Global, false),
            lib("current", KnowledgeLibraryKind::Agent, true),
            lib("older", KnowledgeLibraryKind::Agent, false),
        ]);
        let ids =
            |items: &[KnowledgeLibrary]| items.iter().map(|l| l.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&groups.global), ["global"]);
        assert_eq!(ids(&groups.current), ["current"]);
        assert_eq!(ids(&groups.unbound), ["old", "older"]);
    }

    #[test]
    fn private_keys_and_empty_input_are_rejected_before_sending() {
        for private in [
            "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----",
            "-----BEGIN RSA PRIVATE KEY-----",
            "b3BlbnNzaC1rZXktdjEAAAAA openssh-key-v1",
        ] {
            assert_eq!(
                knowledge_public_key_problem(s(private)),
                Some(KnowledgeKeyProblem::PrivateKey)
            );
        }
        assert_eq!(
            knowledge_public_key_problem(s(" \n")),
            Some(KnowledgeKeyProblem::Empty)
        );
        assert_eq!(
            knowledge_public_key_problem(s("ssh-ed25519 AAAAC3Nza laptop")),
            None
        );
    }

    #[test]
    fn line_diff_reports_hunks_with_context() {
        let old = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n";
        let new = "a\nb\nC\nd\ne\nf\ng\nh\ni\nj\nk\n";
        let hunks = knowledge_line_diff(s(old), s(new));
        assert_eq!(hunks.len(), 2);
        let text = |hunk: &KnowledgeHunk| {
            hunk.lines
                .iter()
                .map(|line| {
                    format!(
                        "{}{}",
                        match line.kind {
                            KnowledgeLineKind::Context => ' ',
                            KnowledgeLineKind::Added => '+',
                            KnowledgeLineKind::Removed => '-',
                        },
                        line.text
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(text(&hunks[0]), [" a", " b", "-c", "+C", " d", " e", " f"]);
        assert_eq!(
            (hunks[0].base, hunks[0].head),
            (
                KnowledgeLines { start: 1, count: 6 },
                KnowledgeLines { start: 1, count: 6 }
            )
        );
        assert_eq!(text(&hunks[1]), [" h", " i", " j", "+k"]);
        assert!(knowledge_line_diff(s(old), s(old)).is_empty());
        assert_eq!(
            text(&knowledge_line_diff(String::new(), s("new\n"))[0]),
            ["+new"]
        );
    }

    #[test]
    fn resolution_replaces_only_the_conflicting_regions() -> Result<(), Box<dyn Error>> {
        let current = s("# Gate\n- Staging must pass for 24 hours.\nkeep\n- Owner: ops\n");
        let candidate = s(
            "# Gate\n- Staging must pass for 48 hours.\n- Record sign-off.\nkeep\n- Owner: dev\n",
        );
        let region = |current: (u32, u32), candidate: (u32, u32)| KnowledgeConflictRegion {
            base: KnowledgeLines {
                start: current.0,
                count: 1,
            },
            current: KnowledgeLines {
                start: current.0,
                count: current.1,
            },
            candidate: KnowledgeLines {
                start: candidate.0,
                count: candidate.1,
            },
        };
        let regions = vec![region((4, 1), (5, 1)), region((2, 1), (2, 2))];
        assert_eq!(
            knowledge_region_text(candidate.clone(), regions[1].candidate)?,
            "- Staging must pass for 48 hours.\n- Record sign-off."
        );
        let composed = knowledge_compose_resolution(
            current.clone(),
            candidate.clone(),
            regions.clone(),
            vec![
                KnowledgeRegionChoice::Edited {
                    text: s("- Owner: ops and dev"),
                },
                KnowledgeRegionChoice::Candidate,
            ],
        )?;
        assert_eq!(
            composed,
            "# Gate\n- Staging must pass for 48 hours.\n- Record sign-off.\nkeep\n- Owner: ops and dev\n"
        );
        let unchanged = knowledge_compose_resolution(
            current.clone(),
            candidate.clone(),
            regions.clone(),
            vec![
                KnowledgeRegionChoice::Current,
                KnowledgeRegionChoice::Current,
            ],
        )?;
        assert_eq!(unchanged, current);
        assert!(
            knowledge_compose_resolution(current.clone(), candidate.clone(), regions, vec![])
                .is_err()
        );
        let outside = vec![region((9, 1), (2, 1))];
        assert!(
            knowledge_compose_resolution(
                current,
                candidate,
                outside,
                vec![KnowledgeRegionChoice::Current]
            )
            .is_err()
        );
        Ok(())
    }
}
