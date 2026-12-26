use super::super::{agent, conversation, ensure_idle, member_event, routable, save_conversation};
use super::{Db, Error, Result, Status, id, next, one};
use rothcold_noise_protocol::v1::multi_agent::{Conversation, MAX_MEMBERS, Response};

pub(super) fn open_dm(db: &mut impl Db, who: &str) -> Result<Response> {
    if let Some(chat) = one(db, "SELECT id FROM ma_conversations WHERE dm=?", &[who])? {
        let mut current = conversation(db, &chat)?;
        if current.hidden {
            current.hidden = false;
            save_conversation(db, &current)?;
        }
        return Ok(Response::Dm { chat });
    }
    let peer = agent(db, who)?;
    if peer.status == Status::Deleted {
        return Err(Error::Conflict("Agent has been deleted"));
    }
    let chat = id()?;
    let dm = Conversation {
        id: chat.clone(),
        title: peer.display_name,
        channel: None,
        dm: Some(peer.id.clone()),
        members: vec![peer.id],
        revision: next(db)?,
        activity_seq: "0".into(),
        archived: false,
        pinned: false,
        hidden: false,
    };
    save_conversation(db, &dm)?;
    Ok(Response::Dm { chat })
}

pub(super) fn preferences(db: &mut impl Db, chat: &str, pinned: bool, hidden: bool) -> Result<()> {
    let mut current = conversation(db, chat)?;
    if current.dm.is_none() {
        return Err(Error::Invalid("Expected a direct message"));
    }
    current.pinned = pinned;
    current.hidden = hidden;
    save_conversation(db, &current)
}

pub(super) fn replace(
    db: &mut impl Db,
    chat: &str,
    revision: &str,
    members: Vec<String>,
    now: i64,
) -> Result<()> {
    let current = conversation(db, chat)?;
    if current.dm.is_some() {
        return Err(Error::Invalid("Direct message membership is permanent"));
    }
    if current.revision != revision {
        return Err(Error::Conflict("Thread membership changed"));
    }
    if members.len() > MAX_MEMBERS {
        return Err(Error::Limit);
    }
    for (index, who) in members.iter().enumerate() {
        if members[..index].contains(who) {
            return Err(Error::Invalid("Duplicate thread member"));
        }
        // Unavailable members may remain in the thread, but cannot be invited.
        if !current.members.contains(who) && !routable(&agent(db, who)?) {
            return Err(Error::Conflict("Agent is unavailable"));
        }
    }
    for who in &current.members {
        if !members.contains(who) {
            ensure_idle(db, who, Some(chat))?;
        }
    }
    commit(db, current, members, now)
}

/// Deletion has already checked all of this agent's queues. Leave the permanent
/// DM and the author's identity in history intact, including a zero-member thread.
pub(super) fn remove_from_threads(db: &mut impl Db, who: &str, now: i64) -> Result<()> {
    let chats = db.query(
        "SELECT c.id FROM ma_participants p JOIN ma_conversations c ON c.id=p.chat
         WHERE p.agent=? AND c.dm IS NULL ORDER BY c.seq",
        &[who],
    )?;
    for chat in chats {
        let current = conversation(db, &chat)?;
        let mut members = current.members.clone();
        members.retain(|id| id != who);
        commit(db, current, members, now)?;
    }
    Ok(())
}

fn commit(
    db: &mut impl Db,
    mut current: Conversation,
    members: Vec<String>,
    now: i64,
) -> Result<()> {
    if current.members == members {
        return Ok(());
    }
    let previous = std::mem::replace(&mut current.members, members);
    current.revision = next(db)?;
    save_conversation(db, &current)?;
    for who in &previous {
        if !current.members.contains(who) {
            db.execute(
                "DELETE FROM ma_title_jobs WHERE chat=? AND agent=?",
                &[&current.id, who],
            )?;
            member_event(db, &current.id, who, false, now)?;
        }
    }
    for who in &current.members {
        if !previous.contains(who) {
            member_event(db, &current.id, who, true, now)?;
        }
    }
    Ok(())
}
