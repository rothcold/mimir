//! Runtime messages are separate from device commands. The bearer selects one binding.
use super::{Approval, Backend, Feature, Mode};
use crate::v1::Attachment;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairStart {
    pub backend: Backend,
    pub host: String,
    pub features: Vec<Feature>,
}

#[derive(Serialize, Deserialize)]
pub struct Started {
    pub user_code: String,
    pub device_code: String,
    pub expires_in: u32,
    pub interval: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Poll {
    Pending,
    Denied,
    Expired,
    Consumed,
    Approved { integration_token: String },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delegation {
    pub id: String,
    pub agents: Vec<String>,
}

/// Metadata only. The binding and admitted delivery supply the actor and scope.
#[derive(Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkspaceAction {
    List {},
    ListCategories {
        #[serde(
            default,
            with = "listing_cursor",
            skip_serializing_if = "listing_cursor::initial"
        )]
        cursor: i64,
    },
    ListThreads {
        #[serde(deserialize_with = "workspace_id")]
        category_id: String,
        #[serde(
            default,
            with = "listing_cursor",
            skip_serializing_if = "listing_cursor::initial"
        )]
        cursor: i64,
    },
    CreateCategory {
        name: String,
    },
    RenameCategory {
        #[serde(deserialize_with = "workspace_id")]
        target_id: String,
        name: String,
    },
    ArchiveCategory {
        #[serde(deserialize_with = "workspace_id")]
        target_id: String,
    },
    CreateThread {
        #[serde(deserialize_with = "workspace_id")]
        target_id: String,
        name: String,
    },
    RenameThread {
        #[serde(deserialize_with = "workspace_id")]
        target_id: String,
        name: String,
    },
    ArchiveThread {
        #[serde(deserialize_with = "workspace_id")]
        target_id: String,
    },
}

// Self-hosted upgraded workspaces can have pre-UUID category and thread IDs.
fn workspace_id<'de, D: serde::Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    let id = String::deserialize(de)?;
    if !(1..=36).contains(&id.len())
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err(serde::de::Error::custom("Invalid workspace ID"));
    }
    Ok(id)
}

mod listing_cursor {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn initial(cursor: &i64) -> bool {
        *cursor == 0
    }

    pub fn serialize<S: Serializer>(cursor: &i64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(cursor)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(de: D) -> Result<i64, D::Error> {
        let text = String::deserialize(de)?;
        text.parse::<i64>()
            .ok()
            .filter(|&n| n > 0 && n.to_string() == text)
            .ok_or_else(|| D::Error::custom("Invalid workspace listing cursor"))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Call {
    Connect {
        features: Vec<Feature>,
    },
    PushConnect,
    Claim,
    Admit {
        delivery: String,
        claim: String,
    },
    Workspace {
        delivery: String,
        claim: String,
        action: WorkspaceAction,
    },
    Update {
        delivery: String,
        claim: String,
        id: String,
        text: String,
    },
    Approve {
        delivery: String,
        claim: String,
        request: Approval,
    },
    Finish {
        delivery: String,
        claim: String,
        result: Completion,
    },
    Push {
        chat: String,
        id: String,
        text: String,
    },
    History {
        chat: String,
        older: Option<String>,
    },
    Members {
        after: Option<String>,
    },
    Catalog {
        commands: Vec<String>,
    },
    Bio {
        job: String,
        about: String,
    },
    Title {
        job: String,
        title: String,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Completion {
    Reply {
        text: String,
        delegation: Option<Delegation>,
    },
    Declined,
    Failed,
    Handoff {
        title: String,
        summary: String,
        category: Option<String>,
        members: Vec<String>,
    },
}

#[derive(Serialize, Deserialize)]
pub struct Claim {
    pub delivery: String,
    pub claim: String,
    pub chat: String,
    pub round: String,
    /// Delegated rounds start at a published reply, not another owner input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub author: Option<String>,
    pub text: String,
    pub mode: Mode,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub handoff_summary: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub workspace: bool,
    pub attachments: Vec<Attachment>,
}

#[derive(Serialize, Deserialize)]
pub struct Member {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub about: String,
    pub features: Vec<Feature>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Answer {
    Connected {
        connection: String,
        agent: String,
        generation: String,
    },
    PushConnected {
        connection: String,
        agent: String,
        generation: String,
    },
    Idle,
    Task {
        task: Claim,
    },
    Workspace {
        result: serde_json::Value,
    },
    Bio {
        job: String,
    },
    Title {
        job: String,
        text: String,
    },
    Ok,
    Finished {
        fresh: bool,
        delegated: bool,
    },
    Decision {
        choice: super::Choice,
    },
    Members {
        items: Vec<Member>,
        next: Option<String>,
    },
    History {
        items: Vec<super::Entry>,
        older: Option<String>,
    },
}
