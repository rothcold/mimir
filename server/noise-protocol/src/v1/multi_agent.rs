//! Negotiated multi_agent_v1. Routing identity is always an opaque ID, never a label.
pub mod runtime;

use crate::v1::{AgentPairProgress, Attachment, Message};
use serde::{Deserialize, Serialize};

pub const MAX_MEMBERS: usize = 16;
pub const MAX_AGENTS: usize = 64;
pub const MAX_DEPTH: u8 = 4;
pub const MAX_DELIVERIES: usize = 32;
pub const BIO_INTERVAL: i64 = 7 * 24 * 60 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    Hermes,
    OpenClaw,
    Acp,
    OpenAiCompatible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    Chat,
    Decide,
    Invite,
    Delegate,
    History,
    Approval,
    Knowledge,
    Commands,
    Handoff,
    Title,
    Bio,
    Attachments,
    Push,
    Resume,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Active,
    Archived,
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestion {
    pub id: String,
    pub about: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub avatar: Option<String>,
    pub about: String,
    pub manual: bool,
    pub suggestion: Option<Suggestion>,
    pub status: Status,
    pub revision: String,
    pub generation: String,
    pub backend: Option<Backend>,
    pub host: Option<String>,
    pub online: bool,
    pub features: Vec<Feature>,
    pub commands: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub knowledge_access: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub channel: Option<String>,
    pub dm: Option<String>,
    pub members: Vec<String>,
    pub revision: String,
    pub activity_seq: String,
    pub archived: bool,
    pub pinned: bool,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Intent {
    Auto,
    All,
    Mention {
        agents: Vec<String>,
    },
    Command {
        agent: String,
        generation: String,
        name: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Direct,
    Decide,
    Handoff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Queued,
    Reserved,
    Accepted,
    Unknown,
    Answered,
    Declined,
    Cancelled,
    Failed,
    Released,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Owner,
    Reply,
    Push,
    HandoffSummary,
    Invited,
    Removed,
    Silence,
    System,
}

#[derive(Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub round: String,
    pub origin: Origin,
    pub author: Option<String>,
    pub text: String,
    pub parent: Option<String>,
    pub at: Option<i64>,
    pub attachments: Vec<Attachment>,
    pub has_activity: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    pub id: String,
    pub chat: String,
    pub agent: String,
    pub preview: String,
    pub unread: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Work {
    pub delivery: String,
    pub generation: String,
    pub round: String,
    pub chat: String,
    pub agent: String,
    pub state: State,
    pub mode: Mode,
    pub at: Option<i64>,
    pub progress: Option<String>,
    pub approval: Option<Approval>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub id: String,
    pub text: String,
    pub choices: Vec<Choice>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    Once,
    Session,
    Deny,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    pub id: String,
    pub text: String,
    pub at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CategoryChoice {
    Existing { id: String },
    New { name: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub title: String,
    pub summary: String,
    pub category: CategoryChoice,
    pub members: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffState {
    Generating,
    Pending,
    Created,
    Cancelled,
    Expired,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handoff {
    pub id: String,
    pub dm: String,
    pub agent: String,
    pub revision: String,
    pub state: HandoffState,
    pub manual: bool,
    pub title: String,
    pub summary: String,
    pub category: Option<CategoryChoice>,
    pub members: Vec<String>,
    pub created_chat: Option<String>,
    pub expires_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lifecycle {
    Disconnect,
    Archive,
    Restore,
    Delete,
    Revoke,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub username: String,
    pub display_name: String,
    pub avatar: Option<String>,
    pub about: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairPreview {
    pub code: String,
    pub backend: Backend,
    pub host: String,
    pub features: Vec<Feature>,
    pub expires_at: i64,
    pub revision: String,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Roster {
        after: Option<String>,
    },
    Conversations {
        after: Option<String>,
    },
    KnowledgeAccess {
        agent: String,
        generation: String,
        enabled: bool,
    },
    DefaultAgent {
        agent: Option<String>,
        revision: String,
    },
    Edit {
        agent: String,
        revision: String,
        profile: Profile,
        suggestion: Option<String>,
    },
    RefreshBio {
        agent: String,
        revision: String,
    },
    DismissBio {
        agent: String,
        revision: String,
        suggestion: String,
    },
    Manage {
        agent: String,
        generation: String,
        revision: String,
        action: Lifecycle,
    },
    PairPreview {
        code: String,
    },
    PairProgress {
        code: String,
    },
    PairDecide {
        code: String,
        revision: String,
        allow: bool,
        target: Option<String>,
        generation: Option<String>,
        profile: Option<Profile>,
    },
    Dm {
        agent: String,
    },
    DmPreferences {
        chat: String,
        pinned: bool,
        hidden: bool,
    },
    Members {
        chat: String,
        revision: String,
        members: Vec<String>,
    },
    Start {
        channel: String,
        members: Vec<String>,
        message: Message,
        intent: Intent,
    },
    Send {
        chat: String,
        revision: String,
        message: Message,
        intent: Intent,
    },
    History {
        chat: String,
        older: Option<String>,
    },
    Changes {
        chat: String,
        since: String,
    },
    Work {
        chat: Option<String>,
        agent: Option<String>,
        after: Option<String>,
    },
    Activity {
        delivery: String,
        after: Option<String>,
    },
    Resolve {
        delivery: String,
        generation: String,
        expected: State,
    },
    Decide {
        delivery: String,
        request: String,
        choice: Choice,
    },
    Inbox {
        after: Option<String>,
    },
    Read {
        chat: String,
        delivery: String,
    },
    ReadThread {
        chat: String,
    },
    Handoffs {
        dm: String,
        after: Option<String>,
    },
    ConfirmHandoff {
        id: String,
        revision: String,
        draft: Draft,
    },
    CancelHandoff {
        id: String,
        revision: String,
    },
    HandoffStatus {
        id: String,
        revision: String,
        draft: Draft,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Response {
    Ok,
    Roster {
        items: Vec<Agent>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        supported: Vec<Backend>,
        default_agent: Option<String>,
        revision: String,
        next: Option<String>,
    },
    Conversations {
        items: Vec<Conversation>,
        next: Option<String>,
    },
    PairPreview {
        preview: PairPreview,
    },
    PairProgress {
        status: AgentPairProgress,
    },
    Dm {
        chat: String,
    },
    Sent {
        chat: String,
        round: String,
        fresh: bool,
    },
    History {
        items: Vec<Entry>,
        older: Option<String>,
        revision: String,
    },
    Changes {
        items: Vec<Entry>,
        revision: String,
        more: bool,
    },
    Reset,
    Work {
        items: Vec<Work>,
        next: Option<String>,
    },
    Activity {
        items: Vec<Activity>,
        next: Option<String>,
    },
    Inbox {
        items: Vec<Notice>,
        next: Option<String>,
    },
    Handoffs {
        items: Vec<Handoff>,
        next: Option<String>,
    },
    Handoff {
        proposal: Handoff,
    },
}
