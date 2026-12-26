//! One-way, transaction-scoped upgrade. A legacy notification is never inferred from an answer.
use super::*;
use rothcold_noise_protocol::v1::{
    Attachment,
    multi_agent::{Activity, Notice},
};

pub struct LegacyAgent {
    pub display_name: String,
    pub avatar: Option<String>,
    pub bound: bool,
}

pub struct LegacyThread {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub archived: bool,
    pub activity_seq: i64,
}

pub struct LegacyTurn {
    pub id: String,
    pub chat: String,
    pub text: String,
    pub answer: Option<String>,
    pub state: String,
    pub sent_at: Option<i64>,
    pub answered_at: Option<i64>,
    pub push: bool,
    pub system: bool,
    pub attachments: Vec<Attachment>,
}

// Older profile payloads may lack the protection flag. Only an explicit
// `manual: false` authorizes overwriting a nonempty bio during a refresh.
fn upgrade_bio(payload: &str) -> Result<Option<String>> {
    let mut profile: serde_json::Map<String, serde_json::Value> = decode(payload)?;
    if profile.get("manual").is_some_and(|v| v.is_boolean())
        && profile.get("about").is_some_and(|v| v.is_string())
    {
        return Ok(None);
    }
    if profile.get("about").is_none_or(|v| v.is_null()) {
        profile.insert("about".into(), "".into());
    }
    if profile.get("manual").is_none_or(|v| v.is_null()) {
        let about = profile["about"].as_str().ok_or(Error::Storage)?;
        profile.insert("manual".into(), (!about.is_empty()).into());
    }
    let updated = encode(&profile)?;
    decode::<Agent>(&updated)?;
    Ok(Some(updated))
}

pub(super) fn recover_bios(db: &mut impl Db) -> Result<()> {
    // Only non-deleted agents can refresh, and their count is capped at MAX_AGENTS.
    for row in db.query(
        "SELECT id || ':' || payload FROM ma_agents WHERE username_key IS NOT NULL",
        &[],
    )? {
        let (id, payload) = row.split_once(':').ok_or(Error::Storage)?;
        if let Some(updated) = upgrade_bio(payload)? {
            db.execute("UPDATE ma_agents SET payload=? WHERE id=?", &[&updated, id])?;
        }
    }
    Ok(())
}

pub fn import_agent(db: &mut impl Db, legacy: LegacyAgent) -> Result<String> {
    let a = Agent {
        id: id()?,
        username: "hermes".into(),
        display_name: if legacy.display_name.trim().is_empty() {
            "Hermes".into()
        } else {
            legacy.display_name
        },
        avatar: legacy.avatar,
        about: String::new(),
        manual: false,
        suggestion: None,
        status: Status::Active,
        revision: next(db)?,
        generation: id()?,
        backend: legacy.bound.then_some(Backend::Hermes),
        host: None,
        online: false,
        features: if legacy.bound {
            vec![Feature::Chat]
        } else {
            vec![]
        },
        commands: vec![],
        library: None,
        knowledge_access: None,
    };
    insert_agent(db, &a)?;
    let seq = next(db)?;
    db.execute(
        "UPDATE ma_state SET default_agent=?,preference_revision=? WHERE singleton=1",
        &[&a.id, &seq],
    )?;
    Ok(a.id)
}

pub fn import_thread(db: &mut impl Db, agent: &str, t: LegacyThread) -> Result<()> {
    let activity = t.activity_seq.to_string();
    db.execute(
        "UPDATE ma_state SET seq=CAST(? AS BIGINT) WHERE seq<CAST(? AS BIGINT)",
        &[&activity, &activity],
    )?;
    let c = Conversation {
        id: t.id,
        title: t.title,
        channel: Some(t.channel),
        dm: None,
        members: vec![agent.to_owned()],
        revision: next(db)?,
        activity_seq: activity,
        archived: t.archived,
        pinned: false,
        hidden: false,
    };
    save_conversation(db, &c)
}

pub fn import_turn(db: &mut impl Db, key: &str, t: LegacyTurn) -> Result<()> {
    let a = agent(db, key)?;
    let mut r = Round::event(t.id, &t.chat, None, t.sent_at);
    r.text = t.text.clone();
    r.attachments = t.attachments.iter().map(|f| f.id.clone()).collect();
    messages::insert_round(db, &r)?;
    if !t.push {
        messages::append(
            db,
            &r,
            Entry {
                id: r.id.clone(),
                round: r.id.clone(),
                origin: Origin::Owner,
                author: None,
                text: t.text,
                parent: None,
                at: t.sent_at,
                attachments: t.attachments,
                has_activity: false,
            },
        )?;
    }
    let state = match t.state.as_str() {
        "queued" => State::Queued,
        "reserved" | "accepted" | "unknown" => State::Unknown,
        "released" => State::Released,
        "answered" => State::Answered,
        _ => return Err(Error::Storage),
    };
    let d = Delivery {
        work: Work {
            round: r.id.clone(),
            delivery: r.id.clone(),
            chat: t.chat,
            agent: a.id.clone(),
            generation: a.generation,
            mode: Mode::Direct,
            state,
            at: t.sent_at,
            progress: None,
            approval: None,
        },
        claim: None,
        connection: None,
        completion: None,
        delegated: false,
    };
    delivery::insert(db, &d)?;
    if let Some(answer) = t.answer {
        let origin = if t.push {
            Origin::Push
        } else if t.system {
            Origin::System
        } else {
            Origin::Reply
        };
        messages::append(
            db,
            &r,
            Entry {
                id: r.id.clone(),
                round: r.id.clone(),
                origin,
                author: (!t.system).then_some(a.id),
                text: answer,
                parent: None,
                at: t.answered_at,
                attachments: vec![],
                has_activity: false,
            },
        )?;
    }
    Ok(())
}

pub fn import_activity(db: &mut impl Db, key: &str, item: Activity) -> Result<()> {
    let seq = next(db)?;
    db.execute(
        "INSERT INTO ma_updates(delivery,id,seq,payload) VALUES(?,?,CAST(? AS BIGINT),?)",
        &[key, &item.id, &seq, &encode(&item)?],
    )?;
    if let Some(s) = one(
        db,
        "SELECT payload FROM ma_entries WHERE round_id=? AND id=?",
        &[key, key],
    )? {
        let mut entry: Entry = decode(&s)?;
        if !entry.has_activity {
            entry.has_activity = true;
            db.execute(
                "UPDATE ma_entries SET payload=? WHERE round_id=? AND id=?",
                &[&encode(&entry)?, key, key],
            )?;
        }
    }
    Ok(())
}

pub fn import_inbox(
    db: &mut impl Db,
    agent: &str,
    chat: &str,
    delivery: &str,
    preview: &str,
    unread: bool,
) -> Result<()> {
    messages::notice(
        db,
        Notice {
            id: delivery.into(),
            chat: chat.into(),
            agent: agent.into(),
            preview: preview.into(),
            unread,
        },
    )
}

pub fn enable(db: &mut impl Db) -> Result<()> {
    db.execute("UPDATE ma_state SET enabled=1 WHERE singleton=1", &[])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn recover_bio_protects_unknown_text_without_changing_known_provenance() -> Result<()> {
        let mut profile = json!({"id":"a", "username":"atlas", "display_name":"Atlas",
            "status":"active", "revision":"7", "generation":"1", "online":false,
            "features":["chat"], "commands":[]});
        for about in [None, Some(""), Some("From an older profile")] {
            if let Some(about) = about {
                profile["about"] = json!(about);
            }
            let upgraded = upgrade_bio(&encode(&profile)?)?.ok_or(Error::Storage)?;
            let a: Agent = decode(&upgraded)?;
            assert_eq!(a.about, about.unwrap_or_default());
            assert_eq!(a.manual, !a.about.is_empty());
            assert!(upgrade_bio(&upgraded)?.is_none());
        }
        for manual in [false, true] {
            profile["manual"] = json!(manual);
            assert!(upgrade_bio(&encode(&profile)?)?.is_none());
        }
        Ok(())
    }
}
