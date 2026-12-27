//! Workspace directory, device preferences and runtime-visible agent metadata.
mod bio;
mod membership;

use super::db::{Db, id, next, one};
use super::{agent, conversation, cursor, ensure_idle, routable, save_agent};
use crate::{Error, Result};
use rothcold_noise_protocol::v1::multi_agent::{
    Agent, Command, Feature, Lifecycle, Response, Status, runtime,
};

pub(super) fn device(
    db: &mut impl Db,
    account: &str,
    command: Command,
    now: i64,
) -> Result<Response> {
    match command {
        Command::Roster { after } => {
            let (ids, next) = directory(db, AGENTS, after.as_deref())?;
            let mut items = Vec::new();
            for id in ids {
                let mut item = agent(db, &id)?;
                if !routable(&item) {
                    item.features.clear();
                }
                items.push(item);
            }
            let default_agent = one(
                db,
                "SELECT default_agent FROM ma_state WHERE singleton=1 AND default_agent IS NOT NULL",
                &[],
            )?;
            let revision = one(
                db,
                "SELECT preference_revision FROM ma_state WHERE singleton=1",
                &[],
            )?
            .ok_or(Error::Storage)?;
            return Ok(Response::Roster {
                items,
                supported: super::supported(),
                default_agent,
                revision,
                next,
            });
        }
        Command::Conversations { after } => {
            let (ids, next) = directory(db, CONVERSATIONS, after.as_deref())?;
            let items = ids
                .iter()
                .map(|id| conversation(db, id))
                .collect::<Result<_>>()?;
            return Ok(Response::Conversations { items, next });
        }
        Command::DefaultAgent {
            agent: target,
            revision,
        } => {
            let selection = match target.as_deref() {
                Some(who) if routable(&agent(db, who)?) => who,
                Some(_) => return Err(Error::Conflict("Agent is unavailable")),
                None => "",
            };
            let new_revision = next(db)?;
            if db.execute(
                "UPDATE ma_state SET default_agent=NULLIF(?, ''), preference_revision=? WHERE singleton=1 AND preference_revision=?",
                &[selection, &new_revision, &revision],
            )? != 1 {
                return Err(Error::Conflict("Default agent changed"));
            }
        }
        Command::Edit {
            agent,
            revision,
            profile,
            suggestion,
        } => {
            let current = checked_agent(db, &agent, &revision)?;
            bio::edit(db, current, profile, suggestion.as_deref())?;
        }
        Command::RefreshBio { agent, revision } => {
            let current = checked_agent(db, &agent, &revision)?;
            bio::refresh(db, &current, now)?;
        }
        Command::DismissBio {
            agent,
            revision,
            suggestion,
        } => {
            let current = checked_agent(db, &agent, &revision)?;
            bio::dismiss(db, current, &suggestion)?;
        }
        Command::Manage {
            agent,
            revision,
            generation,
            action,
        } => {
            let current = checked_agent(db, &agent, &revision)?;
            if current.generation != generation {
                return Err(Error::Conflict("Agent binding changed"));
            }
            manage(db, account, current, action, now)?;
        }
        Command::Dm { agent } => return membership::open_dm(db, &agent),
        Command::DmPreferences {
            chat,
            pinned,
            hidden,
        } => {
            membership::preferences(db, &chat, pinned, hidden)?;
        }
        Command::Members {
            chat,
            revision,
            members,
        } => {
            membership::replace(db, &chat, &revision, members, now)?;
        }
        _ => return Err(Error::Invalid("Invalid agent command")),
    }
    Ok(Response::Ok)
}

// Bound even a directory of full command catalogs. Page on immutable creation
// sequence, never on a profile revision, display name or conversation activity.
const PAGE: usize = 10;
const AGENTS: &str = "SELECT CAST(seq AS TEXT) || ':' || id FROM ma_agents
    WHERE seq>CAST(? AS BIGINT) ORDER BY seq LIMIT CAST(? AS BIGINT)";
const CONVERSATIONS: &str = "SELECT CAST(seq AS TEXT) || ':' || id FROM ma_conversations
    WHERE seq>CAST(? AS BIGINT) ORDER BY seq LIMIT CAST(? AS BIGINT)";

fn directory(
    db: &mut impl Db,
    sql: &str,
    after: Option<&str>,
) -> Result<(Vec<String>, Option<String>)> {
    let rows = db.query(sql, &[&cursor(after)?.to_string(), &(PAGE + 1).to_string()])?;
    let more = rows.len() > PAGE;
    let mut ids = Vec::with_capacity(rows.len());
    let mut next = None;
    for row in rows.into_iter().take(PAGE) {
        let (seq, id) = row.split_once(':').ok_or(Error::Storage)?;
        ids.push(id.to_owned());
        if more && ids.len() == PAGE {
            next = Some(seq.to_owned());
        }
    }
    Ok((ids, next))
}

fn checked_agent(db: &mut impl Db, who: &str, revision: &str) -> Result<Agent> {
    let current = agent(db, who)?;
    if current.status == Status::Deleted || current.revision != revision {
        return Err(Error::Conflict("Agent profile changed"));
    }
    Ok(current)
}

fn manage(
    db: &mut impl Db,
    account: &str,
    mut a: Agent,
    action: Lifecycle,
    now: i64,
) -> Result<()> {
    match action {
        Lifecycle::Restore if a.status == Status::Archived => a.status = Status::Active,
        Lifecycle::Restore => return Err(Error::Conflict("Agent is not archived")),
        Lifecycle::Archive if a.status == Status::Archived => {
            return Err(Error::Conflict("Agent is already archived"));
        }
        Lifecycle::Archive | Lifecycle::Disconnect | Lifecycle::Delete | Lifecycle::Revoke => {
            if action == Lifecycle::Revoke {
                super::interrupt(db, &a.id)?;
            } else {
                ensure_idle(db, &a.id, None)?;
            }
            if action == Lifecycle::Archive {
                a.status = Status::Archived;
                // Restore keeps the active generation. Do not let an earlier
                // replacement silently activate once the agent is restored.
                super::pairing::cancel_replacements(db, account, &a.id)?;
                db.execute("UPDATE ma_bindings SET connection=NULL,push_connection=NULL,push_expires=NULL WHERE agent=?", &[&a.id])?;
            } else {
                super::pairing::revoke(db, account, &a.id)?;
                db.execute("UPDATE ma_agents SET bio_due=0 WHERE id=?", &[&a.id])?;
                a.generation = id()?;
                a.backend = None;
                a.host = None;
                a.features.clear();
                a.suggestion = None;
                a.knowledge_access = a.knowledge_access.map(|_| false);
            }
            a.commands.clear();
            a.online = false;
            db.execute("UPDATE ma_agents SET seen=NULL, catalog_at=NULL, bio_job=NULL, bio_start=NULL, bio_base=NULL WHERE id=?", &[&a.id])?;
            db.execute("DELETE FROM ma_title_jobs WHERE agent=?", &[&a.id])?;
            if action == Lifecycle::Delete {
                a.status = Status::Deleted;
                a.knowledge_access = None;
                a.library = None;
                membership::remove_from_threads(db, &a.id, now)?;
                let preference_revision = next(db)?;
                db.execute("UPDATE ma_state SET default_agent=NULL, preference_revision=? WHERE singleton=1 AND default_agent=?", &[&preference_revision, &a.id])?;
            }
        }
    }
    a.revision = next(db)?;
    save_agent(db, &a)
}

pub(super) fn job(db: &mut impl Db, agent: &Agent, now: i64) -> Result<Option<runtime::Answer>> {
    bio::claim(db, agent, now)
}

pub(super) fn runtime(
    db: &mut impl Db,
    agent: &Agent,
    call: runtime::Call,
    now: i64,
) -> Result<runtime::Answer> {
    if !routable(agent) {
        return Err(Error::Unauthorized);
    }
    match call {
        runtime::Call::Members { after } => {
            let (ids, next) = directory(db, AGENTS, after.as_deref())?;
            let mut items = Vec::new();
            for id in ids {
                if id == agent.id {
                    continue;
                }
                let peer = super::agent(db, &id)?;
                if routable(&peer) {
                    items.push(runtime::Member {
                        id: peer.id,
                        username: peer.username,
                        display_name: peer.display_name,
                        about: peer.about,
                        features: peer.features,
                    });
                }
            }
            return Ok(runtime::Answer::Members { items, next });
        }
        runtime::Call::Catalog { commands } if agent.features.contains(&Feature::Commands) => {
            let mut updated = agent.clone();
            updated.commands = command_names(commands)?;
            save_agent(db, &updated)?;
            db.execute(
                "UPDATE ma_agents SET catalog_at=CAST(? AS BIGINT) WHERE id=?",
                &[&now.to_string(), &agent.id],
            )?;
        }
        runtime::Call::Bio { job, about } if agent.features.contains(&Feature::Bio) => {
            bio::complete(db, agent, &job, about, now)?;
        }
        _ => return Err(Error::Unauthorized),
    }
    Ok(runtime::Answer::Ok)
}

fn command_names(mut commands: Vec<String>) -> Result<Vec<String>> {
    // The runtime merges the existing command and skill directories.
    if commands.len() > 128 + 256
        || commands.iter().any(|s| {
            s.is_empty()
                || s.len() > 64
                || !s.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_')
                })
        })
    {
        return Err(Error::Invalid("Invalid command catalog"));
    }
    commands.sort_unstable();
    commands.dedup();
    Ok(commands)
}

#[cfg(test)]
mod tests;
