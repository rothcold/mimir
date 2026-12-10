//! Synthetic in-memory Mimir knowledge for the hosted iPhone fixture. It answers the typed v1
//! knowledge requests with fixed content; it is not a Git server and computes no merges. The
//! conflict on `work/gate.md` has fixed sides and fixed server-built region texts.
use rothcold_noise_protocol::v1::{
    ErrorCode, KnowledgeChange, KnowledgeChangeKind, KnowledgeCommit, KnowledgeConflictKind,
    KnowledgeConflictPath, KnowledgeConflictRegion, KnowledgeContent, KnowledgeDecision,
    KnowledgeDraft, KnowledgeEdit, KnowledgeEntry, KnowledgeEntryKind, KnowledgeHit,
    KnowledgeHostKey, KnowledgeHunk, KnowledgeIdentity, KnowledgeKey, KnowledgeKeyState,
    KnowledgeLibrary, KnowledgeLibraryKind, KnowledgeLine, KnowledgeLineKind, KnowledgeLines,
    KnowledgeOrigin, KnowledgePage, KnowledgePairChoice, KnowledgePendingItem,
    KnowledgePendingKind, KnowledgePendingState, KnowledgeRegionChoice, KnowledgeResolution,
    Outcome, Request,
};
use std::collections::BTreeMap;

pub const GLOBAL: &str = "00000000-0000-4000-b000-000000000001";
pub const AGENT: &str = "00000000-0000-4000-b000-000000000002";
pub const OLD: &str = "00000000-0000-4000-b000-000000000003";
pub const PROPOSAL: &str = "00000000-0000-4000-b000-0000000000f1";
pub const CONFLICT: &str = "00000000-0000-4000-b000-0000000000f2";
/// A proposal to a global library that has no formal commit yet.
pub const PROPOSAL_EMPTY: &str = "00000000-0000-4000-b000-0000000000f3";
const TIME: i64 = 1_796_800_000;
const CONFLICT_BASE: u64 = 1;
const CANDIDATE: u64 = 0x5d71c08;
const FIRST_PROPOSAL: u64 = 0x6e1f004;
const GATE: &str = "work/gate.md";
const MAIN_5: &str = "- Step 5 on main.";
const AGENT_5: &str = "- Step 5 by the Agent.";
const AGENT_10: &str = "- Step 10 by the Agent.";
const B_AGENT: &str = "Shared note, updated by the Agent.";

pub type Answer = Result<Outcome, (ErrorCode, &'static str)>;

struct Library {
    kind: KnowledgeLibraryKind,
    name: String,
    bound: bool,
    files: BTreeMap<String, String>,
    commits: Vec<KnowledgeCommit>,
}

struct Pending {
    library: String,
    kind: KnowledgePendingKind,
    draft: BTreeMap<String, KnowledgeDraft>,
    /// Bumped by every draft change, so a preview of an older draft cannot be published.
    version: u64,
    /// The last preview: its commit, the formal commit and the draft version it was built from.
    preview: Option<(String, String, u64)>,
}

impl Pending {
    fn new(library: &str, kind: KnowledgePendingKind) -> Self {
        Self {
            library: library.into(),
            kind,
            draft: BTreeMap::new(),
            version: 0,
            preview: None,
        }
    }
}

/// The 18-line conflict file with lines 5 and 10 as given.
fn gate(line5: &str, line10: &str) -> String {
    (1..=18)
        .map(|n| match n {
            5 => format!("{line5}\n"),
            10 => format!("{line10}\n"),
            n => format!("- Step {n}.\n"),
        })
        .collect()
}

pub struct Knowledge {
    libraries: Vec<(String, Library)>,
    requests: BTreeMap<String, Outcome>,
    pending: BTreeMap<String, Pending>,
    keys: Vec<KnowledgeKey>,
    agent_access: bool,
    agent_key: KnowledgeKeyState,
    next: u64,
}

fn commit_id(n: u64) -> String {
    format!("{n:07x}{}", "0".repeat(33))
}

fn commit(n: u64, message: &str, pusher: KnowledgeIdentity, name: Option<&str>) -> KnowledgeCommit {
    KnowledgeCommit {
        id: commit_id(n),
        parents: if n > 1 {
            vec![commit_id(n - 1)]
        } else {
            Vec::new()
        },
        author: "Display only".into(),
        pusher: Some(KnowledgeOrigin {
            kind: pusher,
            name: name.map(Into::into),
        }),
        message: message.into(),
        committed_at: TIME + n as i64 * 3600,
    }
}

fn lines(start: u32, count: u32) -> KnowledgeLines {
    KnowledgeLines { start, count }
}

impl Default for Knowledge {
    fn default() -> Self {
        let global = BTreeMap::from([
            ("work/README.md".to_string(), "# Release work\n\n## Gate\n- Run the regression suite.\n- Staging must pass.\n\nSee [checklist](release-checklist.md)\n".to_string()),
            ("archive/README.md".to_string(), "# Archived release notes\n\nThe 2025 release gate.\n".to_string()),
            ("work/release-checklist.md".to_string(), "# Checklist\n\n1. Tag the release.\n2. Watch staging for 24 hours.\n".to_string()),
            ("notes/发布规范.md".to_string(), "# 发布规范\n每次发布前运行回归测试。\n".to_string()),
            (GATE.to_string(), gate(MAIN_5, "- Step 10.")),
            ("b.md".to_string(), "# B\n\nShared note.\n".to_string()),
        ]);
        let old = BTreeMap::from([(
            "notes/last-release-debug.md".to_string(),
            "# Last release\n\nstale cache key in staging.\n".to_string(),
        )]);
        Self {
            libraries: vec![
                (
                    GLOBAL.into(),
                    Library {
                        kind: KnowledgeLibraryKind::Global,
                        name: "Global".into(),
                        bound: false,
                        files: global,
                        commits: vec![
                            commit(2, "Add release gate", KnowledgeIdentity::User, None),
                            commit(1, "Add archive notes", KnowledgeIdentity::User, None),
                        ],
                    },
                ),
                (
                    AGENT.into(),
                    Library {
                        kind: KnowledgeLibraryKind::Agent,
                        name: "Hermes · atlas-test".into(),
                        bound: true,
                        files: BTreeMap::new(),
                        commits: Vec::new(),
                    },
                ),
                (
                    OLD.into(),
                    Library {
                        kind: KnowledgeLibraryKind::Agent,
                        name: "Hermes · old-laptop".into(),
                        bound: false,
                        files: old,
                        commits: vec![commit(
                            3,
                            "Record cache fix",
                            KnowledgeIdentity::Agent,
                            Some("old-laptop"),
                        )],
                    },
                ),
            ],
            requests: BTreeMap::new(),
            pending: BTreeMap::from([
                (
                    PROPOSAL.into(),
                    Pending::new(GLOBAL, KnowledgePendingKind::Proposal),
                ),
                (
                    CONFLICT.into(),
                    Pending::new(GLOBAL, KnowledgePendingKind::Conflict),
                ),
            ]),
            keys: vec![KnowledgeKey {
                id: "00000000-0000-4000-b000-0000000000b1".into(),
                algorithm: "ssh-ed25519".into(),
                fingerprint: "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s".into(),
                comment: "laptop@studio".into(),
                added_at: TIME,
            }],
            agent_access: true,
            agent_key: KnowledgeKeyState::Registered,
            next: 0x4f2a9c1,
        }
    }
}

impl Knowledge {
    fn library(&mut self, id: &str) -> Result<&mut Library, (ErrorCode, &'static str)> {
        self.libraries
            .iter_mut()
            .find(|(library, _)| library == id)
            .map(|(_, library)| library)
            .ok_or((ErrorCode::Missing, "Not found"))
    }

    fn wire(id: &str, library: &Library) -> KnowledgeLibrary {
        KnowledgeLibrary {
            id: id.into(),
            kind: library.kind,
            name: library.name.clone(),
            bound: library.bound,
            head: library.commits.first().map(|c| c.id.clone()),
            updated_at: library.commits.first().map(|c| c.committed_at),
            clone_url: format!("ssh://git@git.fixture.invalid:2222/{id}.git"),
        }
    }

    fn page<T>(items: Vec<T>) -> KnowledgePage<T> {
        KnowledgePage { items, next: None }
    }

    /// Handles a knowledge request, or returns `None` for everything else.
    pub fn handle(&mut self, request: &Request) -> Option<Answer> {
        Some(match request {
            Request::KnowledgeLibraries {} => Ok(Outcome::KnowledgeLibraries {
                libraries: self
                    .libraries
                    .iter()
                    .map(|(id, library)| Self::wire(id, library))
                    .collect(),
            }),
            Request::KnowledgeList { library, path, .. } => self.list(library, path),
            Request::KnowledgeRead {
                library,
                path,
                commit,
            } => self.library(library).and_then(|lib| {
                let mut text = lib
                    .files
                    .get(path)
                    .cloned()
                    .ok_or((ErrorCode::Missing, "Not found"))?;
                // Synthetic conflict sides: the base and the staged change differ from main.
                if path == GATE && commit.as_deref() == Some(commit_id(CANDIDATE).as_str()) {
                    text = gate(AGENT_5, AGENT_10);
                } else if path == GATE
                    && commit.as_deref() == Some(commit_id(CONFLICT_BASE).as_str())
                {
                    text = gate("- Step 5.", "- Step 10.");
                }
                Ok(Outcome::KnowledgeFile {
                    library: library.clone(),
                    path: path.clone(),
                    commit: lib
                        .commits
                        .first()
                        .map(|c| c.id.clone())
                        .unwrap_or_default(),
                    size: text.len() as u64,
                    text: Some(text),
                    download: None,
                    references: Some(Vec::new()),
                })
            }),
            Request::KnowledgeSearch { library, query, .. } => {
                Ok(self.search(library.as_deref(), query))
            }
            Request::KnowledgeLog { library, .. } => {
                self.library(library).map(|lib| Outcome::KnowledgeLog {
                    library: library.clone(),
                    page: Self::page(lib.commits.iter().map(clone_commit).collect()),
                })
            }
            Request::KnowledgeDiff {
                library,
                base,
                head,
                path,
            } => Ok(Outcome::KnowledgeDiff {
                library: library.clone(),
                base: base.clone(),
                head: head.clone(),
                path: path.clone(),
                hunks: if base.is_empty() {
                    // Against the empty tree every line is added.
                    vec![KnowledgeHunk {
                        base: lines(0, 0),
                        head: lines(1, 1),
                        lines: vec![line(KnowledgeLineKind::Added, "# First note")],
                    }]
                } else if self.is_preview(head) {
                    self.preview_diff(path)
                } else {
                    Self::proposal_diff()
                },
            }),
            Request::KnowledgeChanges {
                library,
                base,
                head,
                ..
            } => Ok(Outcome::KnowledgeChanges {
                library: library.clone(),
                base: base.clone(),
                head: head.clone(),
                page: Self::page(if base.is_empty() {
                    vec![
                        change("notes/first.md", KnowledgeChangeKind::Added),
                        change("work/plan.md", KnowledgeChangeKind::Added),
                    ]
                } else if self.is_preview(head) {
                    // The whole merge: the resolved conflict and b.md, merged without conflict.
                    vec![
                        change("b.md", KnowledgeChangeKind::Modified),
                        change(GATE, KnowledgeChangeKind::Modified),
                    ]
                } else {
                    vec![
                        change("work/release-checklist.md", KnowledgeChangeKind::Modified),
                        change("runbooks/oncall.md", KnowledgeChangeKind::Added),
                    ]
                }),
            }),
            Request::KnowledgeSave {
                request,
                library,
                base,
                changes,
            } => self.save(request, library, base.as_deref(), changes),
            Request::KnowledgePending { .. } => Ok(self.pending_page()),
            Request::KnowledgeProposal { id }
                if id == PROPOSAL_EMPTY && self.pending.contains_key(id) =>
            {
                Ok(Outcome::KnowledgeProposal {
                    id: id.clone(),
                    library: GLOBAL.into(),
                    origin: KnowledgeOrigin {
                        kind: KnowledgeIdentity::Agent,
                        name: Some("atlas-test".into()),
                    },
                    proposal: commit_id(FIRST_PROPOSAL),
                    current: self.head(GLOBAL),
                    result: Some(commit_id(FIRST_PROPOSAL)),
                    baseline_changed: false,
                    created_at: TIME + 10 * 3600,
                })
            }
            Request::KnowledgeProposal { id }
                if id == PROPOSAL && self.pending.contains_key(id) =>
            {
                Ok(Outcome::KnowledgeProposal {
                    id: id.clone(),
                    library: GLOBAL.into(),
                    origin: KnowledgeOrigin {
                        kind: KnowledgeIdentity::Agent,
                        name: Some("atlas-test".into()),
                    },
                    proposal: commit_id(0x8c4d2e1),
                    current: self.head(GLOBAL),
                    result: Some(commit_id(0x9d5e3f2)),
                    baseline_changed: false,
                    created_at: TIME + 9 * 3600,
                })
            }
            Request::KnowledgeDecideProposal {
                request,
                id,
                proposal,
                current,
                decision,
            } => {
                if let Some(done) = self.requests.get(request) {
                    return Some(Ok(clone_outcome(done)));
                }
                let expected = match id.as_str() {
                    PROPOSAL => commit_id(0x8c4d2e1),
                    PROPOSAL_EMPTY => commit_id(FIRST_PROPOSAL),
                    _ => String::new(),
                };
                if !self.pending.contains_key(id)
                    || *proposal != expected
                    || *current != self.head(GLOBAL)
                {
                    return Some(Err((
                        ErrorCode::Conflict,
                        "The proposal or library changed",
                    )));
                }
                self.pending.remove(id);
                // Approval publishes the reviewed merge; rejection changes nothing.
                let outcome = match decision {
                    KnowledgeDecision::Approve => self.publish(GLOBAL, "Merge proposal"),
                    KnowledgeDecision::Reject => Outcome::Ok,
                };
                self.requests
                    .insert(request.clone(), clone_outcome(&outcome));
                Ok(outcome)
            }
            Request::KnowledgeConflict { id }
                if self
                    .pending
                    .get(id)
                    .is_some_and(|p| p.kind == KnowledgePendingKind::Conflict) =>
            {
                Ok(self.conflict(id))
            }
            Request::KnowledgeConflictFile { id, path } if self.pending.contains_key(id) => {
                Ok(Outcome::KnowledgeConflictFile {
                    id: id.clone(),
                    path: path.clone(),
                    kind: if path == GATE {
                        KnowledgeConflictKind::Content
                    } else {
                        KnowledgeConflictKind::DeleteModify
                    },
                    current: self.head(GLOBAL),
                    // Only line 5 conflicts; the Agent's line 10 merges without conflict.
                    regions: if path == GATE {
                        vec![KnowledgeConflictRegion {
                            base: lines(5, 1),
                            current: lines(5, 1),
                            candidate: lines(5, 1),
                        }]
                    } else {
                        Vec::new()
                    },
                    draft: self
                        .pending
                        .get(id)
                        .and_then(|p| p.draft.get(path))
                        .map(clone_draft),
                })
            }
            // A choice made on another formal commit could apply to other regions.
            Request::KnowledgeResolveFile { current, .. } if *current != self.head(GLOBAL) => {
                Err((
                    ErrorCode::Conflict,
                    "The library changed; review this file again",
                ))
            }
            Request::KnowledgeResolveFile {
                id,
                path,
                resolution,
                ..
            } => match self.pending.get_mut(id) {
                Some(pending) => {
                    let draft = match resolution {
                        KnowledgeResolution::Current => KnowledgeDraft::Current,
                        KnowledgeResolution::Candidate => KnowledgeDraft::Candidate,
                        KnowledgeResolution::Delete => KnowledgeDraft::Delete,
                        KnowledgeResolution::Content {
                            content: KnowledgeContent::Inline { text },
                        } => KnowledgeDraft::Content {
                            size: text.len() as u64,
                            text: Some(text.clone()),
                            download: None,
                        },
                        KnowledgeResolution::Content { .. } => {
                            return Some(Err((ErrorCode::Invalid, "No staged fixture text")));
                        }
                        KnowledgeResolution::Regions { choices } => {
                            let [choice] = choices.as_slice() else {
                                return Some(Err((ErrorCode::Invalid, "One choice per region")));
                            };
                            if path != GATE {
                                return Some(Err((ErrorCode::Invalid, "No conflict regions")));
                            }
                            // The server keeps the Agent's line 10 whatever region 1 chooses.
                            let text = gate(
                                match choice {
                                    KnowledgeRegionChoice::Current => MAIN_5,
                                    KnowledgeRegionChoice::Candidate => AGENT_5,
                                },
                                AGENT_10,
                            );
                            KnowledgeDraft::Regions {
                                choices: vec![*choice],
                                size: text.len() as u64,
                                text: Some(text),
                                download: None,
                            }
                        }
                    };
                    pending.draft.insert(path.clone(), draft);
                    pending.version += 1;
                    Ok(Outcome::Ok)
                }
                None => Err((ErrorCode::Missing, "Not found")),
            },
            Request::KnowledgeConflictPreview { id } => {
                let head = self.head(GLOBAL);
                self.next += 1;
                let preview = commit_id(0xa000000 + self.next);
                match self.pending.get_mut(id) {
                    Some(pending) if pending.kind == KnowledgePendingKind::Conflict => {
                        if pending.draft.len() < 2 {
                            return Some(Err((ErrorCode::Invalid, "Resolve every file first")));
                        }
                        pending.preview = Some((preview.clone(), head.clone(), pending.version));
                        Ok(Outcome::KnowledgeConflictPreview {
                            id: id.clone(),
                            library: GLOBAL.into(),
                            current: head,
                            candidate: commit_id(CANDIDATE),
                            preview,
                        })
                    }
                    _ => Err((ErrorCode::Missing, "Not found")),
                }
            }
            Request::KnowledgePublishResolution {
                request,
                id,
                current,
                preview,
            } => {
                if let Some(done) = self.requests.get(request) {
                    return Some(Ok(clone_outcome(done)));
                }
                let head = self.head(GLOBAL);
                let shown = self.pending.get(id).and_then(|p| {
                    p.preview
                        .as_ref()
                        .filter(|(commit, at, version)| {
                            commit == preview && *at == head && *version == p.version
                        })
                        .map(|_| ())
                });
                if *current != head || shown.is_none() {
                    // The formal commit or the draft changed since that preview.
                    return Some(Err((
                        ErrorCode::Conflict,
                        "The library or draft changed; your draft is kept, preview it again",
                    )));
                }
                self.pending.remove(id);
                let outcome = self.publish(GLOBAL, "Resolve conflict");
                self.requests
                    .insert(request.clone(), clone_outcome(&outcome));
                Ok(outcome)
            }
            Request::KnowledgeDismiss { id } => match self.pending.remove(id) {
                Some(_) => Ok(Outcome::Ok),
                None => Err((ErrorCode::Missing, "Not found")),
            },
            Request::KnowledgeKeys {} => Ok(self.keys()),
            Request::KnowledgeAddKey {
                request,
                public_key,
            } => {
                if let Some(done) = self.requests.get(request) {
                    return Some(Ok(clone_outcome(done)));
                }
                if public_key.contains("PRIVATE KEY") || public_key.contains("openssh-key-v1") {
                    return Some(Err((ErrorCode::Invalid, "Upload only a public key")));
                }
                let mut parts = public_key.split_whitespace();
                let (Some(algorithm), Some(body)) = (parts.next(), parts.next()) else {
                    return Some(Err((ErrorCode::Invalid, "Not an OpenSSH public key")));
                };
                let fingerprint =
                    format!("SHA256:{}", body.chars().rev().take(43).collect::<String>());
                if self.keys.iter().any(|key| key.fingerprint == fingerprint) {
                    return Some(Err((ErrorCode::Conflict, "This key is already registered")));
                }
                self.next += 1;
                let key = KnowledgeKey {
                    id: format!("00000000-0000-4000-b000-{:012x}", self.next),
                    algorithm: algorithm.into(),
                    fingerprint,
                    comment: parts.collect::<Vec<_>>().join(" "),
                    added_at: TIME + 86_400,
                };
                self.keys.push(clone_key(&key));
                let outcome = Outcome::KnowledgeKeyAdded { key };
                self.requests
                    .insert(request.clone(), clone_outcome(&outcome));
                Ok(outcome)
            }
            Request::KnowledgeRemoveKey { id } => {
                let before = self.keys.len();
                self.keys.retain(|key| key.id != *id);
                if self.keys.len() == before {
                    Err((ErrorCode::Missing, "Not found"))
                } else {
                    Ok(Outcome::Ok)
                }
            }
            Request::KnowledgePairLibraries { user_code } => Ok(Outcome::KnowledgePairLibraries {
                user_code: user_code.clone(),
                libraries: self
                    .libraries
                    .iter()
                    .filter(|(_, library)| library.kind == KnowledgeLibraryKind::Agent)
                    .map(|(id, library)| Self::wire(id, library))
                    .collect(),
            }),
            Request::KnowledgeAgent {} => Ok(Outcome::KnowledgeAgent {
                generation: "knowledge-generation".into(),
                access: self.agent_access,
                library: self
                    .libraries
                    .iter()
                    .find(|(_, l)| l.bound)
                    .map(|(id, _)| id.clone()),
                key: self.agent_key,
                updated_at: Some(TIME + 7200),
            }),
            Request::KnowledgeSetAgentAccess {
                generation,
                enabled,
            } if generation == "knowledge-generation" => {
                self.agent_access = *enabled;
                Ok(Outcome::Ok)
            }
            Request::KnowledgeRegenerateAgentKey { generation }
                if generation == "knowledge-generation" =>
            {
                self.agent_key = KnowledgeKeyState::Waiting;
                Ok(Outcome::Ok)
            }
            Request::KnowledgeUpload { .. }
            | Request::KnowledgeImportPreview { .. }
            | Request::KnowledgeImportEntries { .. }
            | Request::KnowledgeImportConfirm { .. }
            | Request::KnowledgeImportCancel { .. } => {
                Err((ErrorCode::Invalid, "The fixture does not stage uploads"))
            }
            request if is_knowledge(request) => Err((ErrorCode::Conflict, "Fixture state changed")),
            _ => return None,
        })
    }

    /// Records the explicit library choice of an allowed pairing.
    pub fn pair(&mut self, choice: &KnowledgePairChoice) -> Result<(), (ErrorCode, &'static str)> {
        let target = match choice {
            KnowledgePairChoice::New => {
                self.next += 1;
                let id = format!("00000000-0000-4000-b000-{:012x}", self.next);
                self.libraries.push((
                    id.clone(),
                    Library {
                        kind: KnowledgeLibraryKind::Agent,
                        name: "Hermes · new".into(),
                        bound: false,
                        files: BTreeMap::new(),
                        commits: Vec::new(),
                    },
                ));
                id
            }
            KnowledgePairChoice::Existing { id, replace } => {
                let library = self.library(id)?;
                if library.kind != KnowledgeLibraryKind::Agent || library.bound && !replace {
                    return Err((ErrorCode::Conflict, "Confirm replacing the bound library"));
                }
                id.clone()
            }
        };
        for (id, library) in &mut self.libraries {
            library.bound = *id == target;
        }
        Ok(())
    }

    /// Fixture control `knowledge/empty-global`: the global library loses its formal history and
    /// the Agent proposes its first commit.
    pub fn empty_global(&mut self) -> Result<(), (ErrorCode, &'static str)> {
        let library = self.library(GLOBAL)?;
        library.files.clear();
        library.commits.clear();
        self.pending.clear();
        self.pending.insert(
            PROPOSAL_EMPTY.into(),
            Pending::new(GLOBAL, KnowledgePendingKind::Proposal),
        );
        Ok(())
    }

    fn is_preview(&self, head: &str) -> bool {
        self.pending.values().any(|p| {
            p.preview
                .as_ref()
                .is_some_and(|(commit, ..)| commit == head)
        })
    }

    fn preview_diff(&self, path: &str) -> Vec<KnowledgeHunk> {
        let changed = if path == "b.md" {
            vec![
                line(KnowledgeLineKind::Context, ""),
                line(KnowledgeLineKind::Removed, "Shared note."),
                line(KnowledgeLineKind::Added, B_AGENT),
            ]
        } else {
            vec![
                line(KnowledgeLineKind::Context, "- Step 9."),
                line(KnowledgeLineKind::Removed, "- Step 10."),
                line(KnowledgeLineKind::Added, AGENT_10),
                line(KnowledgeLineKind::Context, "- Step 11."),
            ]
        };
        let (start, count) = if path == "b.md" { (2, 2) } else { (9, 3) };
        vec![KnowledgeHunk {
            base: lines(start, count),
            head: lines(start, count),
            lines: changed,
        }]
    }

    fn proposal_diff() -> Vec<KnowledgeHunk> {
        vec![KnowledgeHunk {
            base: lines(3, 2),
            head: lines(3, 3),
            lines: vec![
                line(KnowledgeLineKind::Context, "## Gate"),
                line(KnowledgeLineKind::Removed, "- Staging must pass."),
                line(
                    KnowledgeLineKind::Added,
                    "- Staging must pass for 48 hours.",
                ),
                line(
                    KnowledgeLineKind::Added,
                    "- Record the sign-off in the thread.",
                ),
            ],
        }]
    }

    fn head(&self, id: &str) -> String {
        self.libraries
            .iter()
            .find(|(library, _)| library == id)
            .and_then(|(_, library)| library.commits.first())
            .map(|c| c.id.clone())
            .unwrap_or_default()
    }

    fn list(&mut self, id: &str, path: &str) -> Answer {
        let library = self.library(id)?;
        let prefix = if path.is_empty() {
            String::new()
        } else {
            format!("{path}/")
        };
        let mut entries: BTreeMap<String, Option<u64>> = BTreeMap::new();
        for (file, text) in &library.files {
            let Some(rest) = file.strip_prefix(&prefix) else {
                continue;
            };
            match rest.split_once('/') {
                Some((directory, _)) => entries.insert(format!("{prefix}{directory}"), None),
                None => entries.insert(file.clone(), Some(text.len() as u64)),
            };
        }
        let mut items: Vec<KnowledgeEntry> = entries
            .into_iter()
            .map(|(path, size)| KnowledgeEntry {
                kind: if size.is_none() {
                    KnowledgeEntryKind::Directory
                } else {
                    KnowledgeEntryKind::File
                },
                path,
                size,
            })
            .collect();
        items.sort_by_key(|entry| (entry.kind == KnowledgeEntryKind::File, entry.path.clone()));
        Ok(Outcome::KnowledgeEntries {
            library: id.into(),
            commit: library.commits.first().map(|c| c.id.clone()),
            path: path.into(),
            page: Self::page(items),
        })
    }

    fn search(&self, scope: Option<&str>, query: &str) -> Outcome {
        let needle = query.to_lowercase();
        let mut items = Vec::new();
        for (id, library) in self
            .libraries
            .iter()
            .filter(|(id, _)| scope.is_none_or(|s| s == id))
        {
            let commit = library
                .commits
                .first()
                .map(|c| c.id.clone())
                .unwrap_or_default();
            for (path, text) in &library.files {
                if path.to_lowercase().contains(&needle) {
                    items.push(KnowledgeHit {
                        library: id.clone(),
                        path: path.clone(),
                        commit: commit.clone(),
                        line: None,
                        snippet: None,
                    });
                } else if let Some((number, line)) = text
                    .lines()
                    .enumerate()
                    .find(|(_, line)| line.to_lowercase().contains(&needle))
                {
                    items.push(KnowledgeHit {
                        library: id.clone(),
                        path: path.clone(),
                        commit: commit.clone(),
                        line: Some(number as u32 + 1),
                        snippet: Some(line.into()),
                    });
                }
            }
        }
        Outcome::KnowledgeSearch {
            page: Self::page(items),
        }
    }

    fn publish(&mut self, id: &str, message: &str) -> Outcome {
        self.next += 1;
        let next = self.next;
        let Ok(library) = self.library(id) else {
            return Outcome::Ok;
        };
        let mut added = commit(next, message, KnowledgeIdentity::User, None);
        added.parents = library
            .commits
            .first()
            .map(|c| vec![c.id.clone()])
            .unwrap_or_default();
        let id_out = added.id.clone();
        library.commits.insert(0, added);
        Outcome::KnowledgeSaved {
            library: id.into(),
            commit: id_out,
        }
    }

    fn save(
        &mut self,
        request: &str,
        id: &str,
        base: Option<&str>,
        changes: &[KnowledgeEdit],
    ) -> Answer {
        if let Some(done) = self.requests.get(request) {
            return Ok(clone_outcome(done));
        }
        let head = self.library(id)?.commits.first().map(|c| c.id.clone());
        let outcome = if head.as_deref() != base {
            self.next += 1;
            let pending = format!("00000000-0000-4000-b000-{:012x}", self.next);
            self.pending.insert(
                pending.clone(),
                Pending::new(id, KnowledgePendingKind::Conflict),
            );
            Outcome::KnowledgeNeedsResolution {
                library: id.into(),
                pending,
            }
        } else {
            let library = self.library(id)?;
            for change in changes {
                match change {
                    KnowledgeEdit::Write {
                        path,
                        content: KnowledgeContent::Inline { text },
                    } => {
                        library.files.insert(path.clone(), text.clone());
                    }
                    KnowledgeEdit::Write { .. } => {
                        return Err((ErrorCode::Invalid, "No staged fixture text"));
                    }
                    KnowledgeEdit::Delete { path } => {
                        library
                            .files
                            .remove(path)
                            .ok_or((ErrorCode::Missing, "Not found"))?;
                    }
                    KnowledgeEdit::Move { from, to } => {
                        let text = library
                            .files
                            .remove(from)
                            .ok_or((ErrorCode::Missing, "Not found"))?;
                        library.files.insert(to.clone(), text);
                    }
                }
            }
            self.publish(id, "Update from Mimir")
        };
        self.requests
            .insert(request.into(), clone_outcome(&outcome));
        Ok(outcome)
    }

    fn pending_page(&self) -> Outcome {
        let items = self
            .pending
            .iter()
            .map(|(id, pending)| KnowledgePendingItem {
                id: id.clone(),
                library: pending.library.clone(),
                kind: pending.kind,
                state: if !pending.draft.is_empty() {
                    KnowledgePendingState::Draft
                } else {
                    KnowledgePendingState::Open
                },
                origin: KnowledgeOrigin {
                    kind: KnowledgeIdentity::Agent,
                    name: Some("atlas-test".into()),
                },
                paths: 2,
                created_at: TIME + 9 * 3600,
            })
            .collect();
        Outcome::KnowledgePending {
            page: Self::page(items),
        }
    }

    fn conflict(&self, id: &str) -> Outcome {
        let draft = self.pending.get(id).map(|p| &p.draft);
        let resolved = |path: &str| draft.is_some_and(|d| d.contains_key(path));
        Outcome::KnowledgeConflict {
            id: id.into(),
            library: GLOBAL.into(),
            base: commit_id(CONFLICT_BASE),
            current: self.head(GLOBAL),
            candidate: commit_id(CANDIDATE),
            files: vec![
                KnowledgeConflictPath {
                    path: GATE.into(),
                    kind: KnowledgeConflictKind::Content,
                    resolved: resolved(GATE),
                },
                KnowledgeConflictPath {
                    path: "archive/README.md".into(),
                    kind: KnowledgeConflictKind::DeleteModify,
                    resolved: resolved("archive/README.md"),
                },
            ],
        }
    }

    fn keys(&self) -> Outcome {
        Outcome::KnowledgeKeys {
            keys: self.keys.iter().map(clone_key).collect(),
            host_keys: vec![KnowledgeHostKey {
                algorithm: "ssh-ed25519".into(),
                fingerprint: "SHA256:7mHq0vB2xT9cL4kR1sZ8nW3yP6dJ5fG0aE2uQ9iO1Xc".into(),
            }],
        }
    }
}

fn change(path: &str, change: KnowledgeChangeKind) -> KnowledgeChange {
    KnowledgeChange {
        path: path.into(),
        change,
        previous: None,
    }
}

fn line(kind: KnowledgeLineKind, text: &str) -> KnowledgeLine {
    KnowledgeLine {
        kind,
        text: text.into(),
    }
}

fn clone_outcome(outcome: &Outcome) -> Outcome {
    serde_json::to_value(outcome)
        .and_then(serde_json::from_value)
        .unwrap_or(Outcome::Ok)
}

fn clone_commit(commit: &KnowledgeCommit) -> KnowledgeCommit {
    serde_json::to_value(commit)
        .and_then(serde_json::from_value)
        .unwrap_or_else(|_| self_commit(&commit.id))
}

fn self_commit(id: &str) -> KnowledgeCommit {
    KnowledgeCommit {
        id: id.into(),
        parents: Vec::new(),
        author: String::new(),
        pusher: None,
        message: String::new(),
        committed_at: TIME,
    }
}

fn clone_key(key: &KnowledgeKey) -> KnowledgeKey {
    KnowledgeKey {
        id: key.id.clone(),
        algorithm: key.algorithm.clone(),
        fingerprint: key.fingerprint.clone(),
        comment: key.comment.clone(),
        added_at: key.added_at,
    }
}

fn clone_draft(draft: &KnowledgeDraft) -> KnowledgeDraft {
    match draft {
        KnowledgeDraft::Current => KnowledgeDraft::Current,
        KnowledgeDraft::Candidate => KnowledgeDraft::Candidate,
        KnowledgeDraft::Delete => KnowledgeDraft::Delete,
        KnowledgeDraft::Content {
            size,
            text,
            download,
        } => KnowledgeDraft::Content {
            size: *size,
            text: text.clone(),
            download: download.clone(),
        },
        KnowledgeDraft::Regions {
            choices,
            size,
            text,
            download,
        } => KnowledgeDraft::Regions {
            choices: choices.clone(),
            size: *size,
            text: text.clone(),
            download: download.clone(),
        },
    }
}

/// Every knowledge request type, so unmatched ones are answered instead of falling through.
fn is_knowledge(request: &Request) -> bool {
    serde_json::to_value(request)
        .ok()
        .and_then(|value| {
            value["type"]
                .as_str()
                .map(|kind| kind.starts_with("knowledge_"))
        })
        .unwrap_or(false)
}
