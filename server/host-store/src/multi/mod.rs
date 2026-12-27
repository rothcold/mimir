//! Workspace-local multi-agent operations. An error must roll back the caller's transaction.
mod agents;
pub mod db;
mod delivery;
pub mod files;
mod handoff;
mod hosted;
pub mod import;
mod messages;
pub mod pairing;
pub mod postgres;
mod reads;
mod workspace;

use self::db::{Db, decode, encode, id, next, one};
use crate::{Error, Result, auth::now};
use rothcold_noise_protocol::v1::multi_agent::{
    self as wire, Agent, Backend, Command, Conversation, Entry, Feature, Intent, Mode, Origin,
    Profile, Response, State, Status, Work,
    runtime::{Answer, Call},
};
use serde::{Deserialize, Serialize};

const INVALID: Error = Error::Invalid("Invalid multi-agent request");
const CHANGED: Error = Error::Conflict("The workspace changed. Refresh and try again.");
const DISABLED: Error = Error::Conflict("Multi-agent access is unavailable.");

pub fn enabled() -> bool {
    std::env::var_os("ROTHCOLD_MULTI_AGENT").is_some_and(|v| v == "1")
}

/// Check before any workspace can cross the one-way migration boundary.
pub fn validate_config() -> std::io::Result<()> {
    match std::env::var("ROTHCOLD_MULTI_AGENT") {
        Err(std::env::VarError::NotPresent) => return Ok(()),
        Ok(v) if v == "0" => return Ok(()),
        Ok(v) if v == "1" => (),
        _ => return Err(std::io::Error::other("ROTHCOLD_MULTI_AGENT must be 0 or 1")),
    }
    let list = std::env::var("ROTHCOLD_MULTI_AGENT_BACKENDS").unwrap_or_default();
    if supported().len() != list.split(',').count() {
        return Err(std::io::Error::other(
            "Set ROTHCOLD_MULTI_AGENT_BACKENDS to a nonempty list of distinct supported backends",
        ));
    }
    Ok(())
}

pub fn supported() -> Vec<Backend> {
    [
        Backend::Hermes,
        Backend::OpenClaw,
        Backend::Acp,
        Backend::OpenAiCompatible,
    ]
    .into_iter()
    .filter(|backend| {
        let Ok(name) = serde_json::to_value(backend) else {
            return false;
        };
        std::env::var("ROTHCOLD_MULTI_AGENT_BACKENDS").is_ok_and(|list| {
            list.split(',')
                .any(|item| Some(item.trim()) == name.as_str())
        })
    })
    .collect()
}

#[derive(Serialize, Deserialize)]
struct Round {
    id: String,
    chat: String,
    root: String,
    depth: u8,
    text: String,
    author: Option<String>,
    parent: Option<String>,
    intent: Intent,
    attachments: Vec<String>,
    start: Option<(String, Vec<String>)>,
    #[serde(default)]
    handoff_summary: bool,
    at: Option<i64>,
}

#[derive(Serialize, Deserialize)]
struct Delivery {
    work: Work,
    claim: Option<String>,
    connection: Option<String>,
    completion: Option<String>,
    delegated: bool,
}

fn cursor(value: Option<&str>) -> Result<i64> {
    match value {
        None => Ok(0),
        Some(value) => value
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0 && n.to_string() == value)
            .ok_or(INVALID),
    }
}

fn routable(agent: &Agent) -> bool {
    agent.status == Status::Active
        && agent.features.contains(&Feature::Chat)
        && agent
            .backend
            .is_some_and(|kind| !enabled() || supported().contains(&kind))
}

fn short(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= max && !text.chars().any(char::is_control)
}

fn validate_profile(p: &Profile) -> Result<()> {
    let name = &p.username;
    if !(1..=32).contains(&name.len())
        || !name.as_bytes()[0].is_ascii_alphanumeric()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        || name.eq_ignore_ascii_case("all")
        || !short(&p.display_name, 80)
        || p.about.chars().count() > 1200
        || p.about.contains('\0')
    {
        return Err(INVALID);
    }
    Ok(())
}

fn exists(db: &mut impl Db, sql: &str, args: &[&str]) -> Result<bool> {
    Ok(one(db, sql, args)?.is_some())
}

fn ensure_idle(db: &mut impl Db, agent: &str, chat: Option<&str>) -> Result<()> {
    let filter = chat.unwrap_or_default();
    if exists(
        db,
        "SELECT id FROM ma_deliveries WHERE agent=? AND (?='' OR chat=?) AND state IN ('queued','reserved','accepted','unknown') LIMIT 1",
        &[agent, filter, filter],
    )? {
        return Err(Error::Conflict("Resolve open tasks first."));
    }
    Ok(())
}

fn agent(db: &mut impl Db, key: &str) -> Result<Agent> {
    let raw = one(db, "SELECT payload FROM ma_agents WHERE id=?", &[key])?.ok_or(Error::Missing)?;
    let mut a: Agent = decode(&raw)?;
    let time = now();
    a.online = routable(&a)
        && exists(
            db,
            "SELECT id FROM ma_agents WHERE id=? AND seen>=CAST(? AS BIGINT)",
            &[key, &(time - 45).to_string()],
        )?;
    if !routable(&a)
        || !a.features.contains(&Feature::Commands)
        || !exists(
            db,
            "SELECT id FROM ma_agents WHERE id=? AND catalog_at>=CAST(? AS BIGINT)",
            &[key, &(time - 300).to_string()],
        )?
    {
        a.commands.clear()
    }
    Ok(a)
}

fn save_agent(db: &mut impl Db, a: &Agent) -> Result<()> {
    let key = a.username.to_ascii_lowercase();
    if a.status != Status::Deleted
        && exists(
            db,
            "SELECT id FROM ma_agents WHERE username_key=? AND id<>?",
            &[&key, &a.id],
        )?
    {
        return Err(Error::Conflict("Username already taken."));
    }
    let username = if a.status == Status::Deleted {
        ""
    } else {
        key.as_str()
    };
    if db.execute(
        "UPDATE ma_agents SET username_key=NULLIF(?,''),generation=?,payload=? WHERE id=?",
        &[username, &a.generation, &encode(a)?, &a.id],
    )? != 1
    {
        return Err(Error::Missing);
    }
    Ok(())
}

fn insert_agent(db: &mut impl Db, a: &Agent) -> Result<()> {
    if exists(
        db,
        "SELECT id FROM ma_agents WHERE username_key=?",
        &[&a.username.to_ascii_lowercase()],
    )? {
        return Err(Error::Conflict("Username already taken."));
    }
    let seq = next(db)?;
    db.execute("INSERT INTO ma_agents(id,seq,username_key,generation,payload,bio_due) VALUES(?,CAST(? AS BIGINT),?,?,?,0)", &[&a.id,&seq,&a.username.to_ascii_lowercase(),&a.generation,&encode(a)?])?;
    Ok(())
}

fn conversation(db: &mut impl Db, key: &str) -> Result<Conversation> {
    let raw = one(
        db,
        "SELECT payload FROM ma_conversations WHERE id=?",
        &[key],
    )?
    .ok_or(Error::Missing)?;
    let mut c: Conversation = decode(&raw)?;
    if let Some(dm) = &c.dm {
        c.title = agent(db, dm)?.display_name;
    } else {
        let (title, channel, archived) = db.thread(key)?;
        c.title = title;
        c.channel = Some(channel);
        c.archived = archived;
    }
    Ok(c)
}

fn save_conversation(db: &mut impl Db, c: &Conversation) -> Result<()> {
    let payload = encode(c)?;
    if db.execute(
        "UPDATE ma_conversations SET payload=? WHERE id=?",
        &[&payload, &c.id],
    )? == 0
    {
        let seq = next(db)?;
        db.execute("INSERT INTO ma_conversations(id,seq,dm,payload) VALUES(?,CAST(? AS BIGINT),NULLIF(?,''),?)", &[&c.id,&seq,c.dm.as_deref().unwrap_or_default(),&payload])?;
    }
    db.execute("DELETE FROM ma_participants WHERE chat=?", &[&c.id])?;
    for key in &c.members {
        db.execute(
            "INSERT INTO ma_participants(chat,agent) VALUES(?,?)",
            &[&c.id, key],
        )?;
    }
    Ok(())
}

fn member_event(db: &mut impl Db, chat: &str, who: &str, added: bool, now: i64) -> Result<()> {
    let round = Round::event(id()?, chat, Some(who.into()), Some(now));
    let username = agent(db, who)?.username;
    let (origin, text) = if added {
        (Origin::Invited, format!("@{username} joined the thread."))
    } else {
        (Origin::Removed, format!("@{username} left the thread."))
    };
    messages::insert_round(db, &round)?;
    messages::append(
        db,
        &round,
        Entry {
            id: round.id.clone(),
            round: round.id.clone(),
            origin,
            author: Some(who.into()),
            text,
            parent: None,
            at: Some(now),
            attachments: vec![],
            has_activity: false,
        },
    )
}

fn must_be_active(db: &mut impl Db) -> Result<()> {
    if !exists(
        db,
        "SELECT 'yes' FROM ma_state WHERE singleton=1 AND enabled=1",
        &[],
    )? {
        return Err(DISABLED);
    }
    Ok(())
}

pub fn device(db: &mut impl Db, account: &str, device_id: &str, cmd: Command) -> Result<Response> {
    use Command::*;
    must_be_active(db)?;
    let time = now();
    match cmd {
        Roster { .. }
        | Conversations { .. }
        | DefaultAgent { .. }
        | Edit { .. }
        | RefreshBio { .. }
        | DismissBio { .. }
        | Manage { .. }
        | Dm { .. }
        | DmPreferences { .. }
        | Members { .. } => agents::device(db, account, cmd, time),
        PairPreview { .. } | PairDecide { .. } | PairProgress { .. } => {
            pairing::device(db, account, device_id, cmd, time)
        }
        Start {
            channel,
            members,
            message,
            intent,
        } => messages::send(
            db,
            message,
            intent,
            messages::Target::New { channel, members },
            time,
        ),
        Send {
            chat,
            revision,
            message,
            intent,
        } => messages::send(
            db,
            message,
            intent,
            messages::Target::Existing { chat, revision },
            time,
        ),
        History { .. }
        | Changes { .. }
        | Work { .. }
        | Activity { .. }
        | Inbox { .. }
        | Read { .. }
        | ReadThread { .. } => reads::device(db, cmd),
        Resolve {
            delivery,
            generation,
            expected,
        } => delivery::resolve(db, &delivery, &generation, expected),
        Decide { delivery, .. } => delivery::check_decision(db, &delivery),
        Handoffs { .. } | ConfirmHandoff { .. } | CancelHandoff { .. } | HandoffStatus { .. } => {
            handoff::device(db, cmd, time)
        }
        KnowledgeAccess { .. } => Err(DISABLED),
    }
}

pub fn scope(db: &mut impl Db, token: &str) -> Result<(String, String)> {
    active_scope(db, "local", token)
}

fn active_scope(db: &mut impl Db, account: &str, token: &str) -> Result<(String, String)> {
    let a = pairing::active(db, account, &pairing::digest(token))?.ok_or(Error::Unauthorized)?;
    Ok((account.to_owned(), a.id))
}

pub fn recover(db: &mut impl Db) -> Result<()> {
    import::recover_bios(db)?;
    for agent in db.query(
        "SELECT DISTINCT agent FROM ma_deliveries WHERE state IN ('reserved','accepted')",
        &[],
    )? {
        interrupt(db, &agent)?;
    }
    db.execute(
        "UPDATE ma_bindings SET connection=NULL,push_connection=NULL,push_expires=NULL",
        &[],
    )?;
    db.execute("UPDATE ma_agents SET seen=NULL,catalog_at=NULL", &[])?;
    db.execute("DELETE FROM ma_title_jobs WHERE claimed=1", &[])?;
    Ok(())
}

pub fn interrupt(db: &mut impl Db, agent_id: &str) -> Result<()> {
    delivery::interrupt(db, agent_id)
}

pub fn runtime(
    db: &mut impl Db,
    account: &str,
    token: &str,
    connection: Option<&str>,
    call: Call,
) -> Result<Answer> {
    must_be_active(db)?;
    let time = now();
    if let Call::Connect { features } = call {
        if connection.is_some() {
            return Err(INVALID);
        }
        return pairing::connect(db, account, token, features, time);
    }
    if matches!(call, Call::PushConnect) && connection.is_none() {
        return pairing::push_connect(db, account, token, time);
    }
    let handle = connection.ok_or(Error::Unauthorized)?;
    let a = if matches!(call, Call::Push { .. }) {
        pairing::push_authority(db, account, token, handle, time)?
    } else {
        pairing::authenticate(
            db,
            account,
            token,
            handle,
            matches!(call, Call::Finish { .. }),
        )?
    };
    if !routable(&a) {
        return Err(Error::Unauthorized);
    }
    let conn = pairing::digest(handle);
    match call {
        Call::History { chat, older } => {
            if !a.features.contains(&Feature::History)
                || !conversation(db, &chat)?.members.contains(&a.id)
            {
                return Err(Error::Unauthorized);
            }
            let Response::History { items, older, .. } = reads::history(db, &chat, older)? else {
                return Err(Error::Storage);
            };
            Ok(Answer::History { items, older })
        }
        Call::Members { .. } | Call::Catalog { .. } | Call::Bio { .. } => {
            agents::runtime(db, &a, call, time)
        }
        _ => delivery::runtime(db, &a, &conn, call, time),
    }
}
