use super::*;
use wire::{CategoryChoice, Draft, Handoff, HandoffState};

const TTL: i64 = 3600;

pub(super) fn begin(db: &mut impl Db, r: &Round, a: &Agent, time: i64) -> Result<()> {
    let Intent::Mention { agents } = &r.intent else {
        return Err(INVALID);
    };
    let mut members = vec![a.id.clone()];
    members.extend(agents.iter().cloned());
    messages::dedup(&mut members)?;
    let manual = !a.features.contains(&Feature::Handoff);
    let h = Handoff {
        id: r.id.clone(),
        dm: r.chat.clone(),
        agent: a.id.clone(),
        revision: next(db)?,
        state: if manual {
            HandoffState::Pending
        } else {
            HandoffState::Generating
        },
        manual,
        title: String::new(),
        summary: String::new(),
        category: None,
        members,
        created_chat: None,
        expires_at: time + TTL,
    };
    db.execute(
        "INSERT INTO ma_handoffs(id,dm,seq,payload) VALUES(?,?,CAST(? AS BIGINT),?)",
        &[&h.id, &h.dm, &h.revision, &encode(&h)?],
    )?;
    if !manual {
        delivery::queue(db, r, a, Mode::Handoff)?;
    }
    Ok(())
}

pub(super) fn generating(db: &mut impl Db, key: &str, time: i64) -> Result<bool> {
    Ok(get(db, key, time)?.state == HandoffState::Generating)
}

fn get(db: &mut impl Db, key: &str, time: i64) -> Result<Handoff> {
    let mut h: Handoff = decode(
        &one(db, "SELECT payload FROM ma_handoffs WHERE id=?", &[key])?.ok_or(Error::Missing)?,
    )?;
    if time >= h.expires_at && matches!(h.state, HandoffState::Generating | HandoffState::Pending) {
        h.state = HandoffState::Expired;
    }
    Ok(h)
}

fn save(db: &mut impl Db, h: &Handoff) -> Result<()> {
    db.execute(
        "UPDATE ma_handoffs SET payload=? WHERE id=?",
        &[&encode(h)?, &h.id],
    )?;
    Ok(())
}

pub(super) fn generated(
    db: &mut impl Db,
    r: &Round,
    answer: &wire::runtime::Completion,
    time: i64,
) -> Result<()> {
    let mut h = get(db, &r.id, time)?;
    if h.state != HandoffState::Generating {
        return Ok(());
    }
    h.revision = next(db)?;
    match answer {
        wire::runtime::Completion::Handoff {
            title,
            summary,
            category,
            members,
        } => {
            if !short(title, 80)
                || summary.trim().is_empty()
                || summary.chars().count() > 8000
                || summary.contains('\0')
                || members.len() > wire::MAX_MEMBERS
                || category.as_ref().is_some_and(|id| !short(id, 36))
            {
                return Err(INVALID);
            }
            if members.iter().any(|id| !h.members.contains(id))
                && !agent(db, &h.agent)?.features.contains(&Feature::Invite)
            {
                return Err(INVALID);
            }
            messages::checked_agents(db, members)?;
            h.state = HandoffState::Pending;
            h.title = title.trim().into();
            h.summary = summary.clone();
            h.category = category
                .as_ref()
                .map(|v| CategoryChoice::Existing { id: v.clone() });
            h.members.extend(members.iter().cloned());
            messages::dedup(&mut h.members)?;
        }
        wire::runtime::Completion::Failed => h.state = HandoffState::Failed,
        _ => return Err(INVALID),
    }
    save(db, &h)
}

fn confirm(
    db: &mut impl Db,
    key: &str,
    revision: &str,
    mut draft: Draft,
    write: bool,
    time: i64,
) -> Result<Response> {
    let mut h = get(db, key, time)?;
    messages::dedup(&mut draft.members)?;
    draft.members.sort();
    let content = encode(&draft)?;
    if h.revision != revision {
        return Err(CHANGED);
    }
    if h.state == HandoffState::Created {
        let saved = one(
            db,
            "SELECT confirmation FROM ma_handoffs WHERE id=? AND confirmation IS NOT NULL",
            &[key],
        )?;
        if saved.as_deref() != Some(&content) {
            return Err(CHANGED);
        }
    } else if write {
        if h.state != HandoffState::Pending
            || draft.members.len() < 2
            || !draft.members.contains(&h.agent)
            || conversation(db, &h.dm)?.dm.as_ref() != Some(&h.agent)
        {
            return Err(CHANGED);
        }
        if !short(&draft.title, 80)
            || draft.summary.trim().is_empty()
            || draft.summary.chars().count() > 8000
            || draft.summary.contains('\0')
        {
            return Err(INVALID);
        }
        let members = messages::checked_agents(db, &draft.members)?;
        let channel = match &draft.category {
            CategoryChoice::Existing { id } => id.clone(),
            CategoryChoice::New { name } if short(name, 80) => db.category(name.trim())?,
            _ => return Err(INVALID),
        };
        let chat = id()?;
        messages::create(
            db,
            &chat,
            &channel,
            draft.title.trim(),
            draft.members.clone(),
        )?;
        let author = (!h.manual).then(|| h.agent.clone());
        let mut r = Round::event(id()?, &chat, author.clone(), Some(time));
        r.text = draft.summary.clone();
        r.handoff_summary = true;
        r.intent = Intent::Mention {
            agents: draft
                .members
                .iter()
                .filter(|k| **k != h.agent)
                .cloned()
                .collect(),
        };
        messages::insert_round(db, &r)?;
        messages::append(
            db,
            &r,
            Entry {
                id: r.id.clone(),
                round: r.id.clone(),
                origin: Origin::HandoffSummary,
                author,
                text: r.text.clone(),
                parent: None,
                at: r.at,
                attachments: vec![],
                has_activity: false,
            },
        )?;
        for a in members.iter().filter(|a| a.id != h.agent) {
            delivery::queue(db, &r, a, Mode::Direct)?;
        }
        h.state = HandoffState::Created;
        h.category = Some(CategoryChoice::Existing { id: channel });
        h.members = draft.members;
        h.created_chat = Some(chat);
        h.summary = draft.summary;
        h.title = draft.title;
        if db.execute(
            "UPDATE ma_handoffs SET payload=?,confirmation=? WHERE id=? AND confirmation IS NULL",
            &[&encode(&h)?, &content, key],
        )? != 1
        {
            return Err(CHANGED);
        }
    }
    Ok(Response::Handoff { proposal: h })
}

pub(super) fn device(db: &mut impl Db, cmd: Command, time: i64) -> Result<Response> {
    match cmd {
        Command::Handoffs { dm, after } => {
            if conversation(db, &dm)?.dm.is_none() {
                return Err(INVALID);
            }
            let after = cursor(after.as_deref())?.to_string();
            let keys=db.query("SELECT id FROM ma_handoffs WHERE dm=? AND seq>CAST(? AS BIGINT) ORDER BY seq LIMIT 4", &[&dm,&after])?;
            let mut items = Vec::new();
            let mut next = None;
            for key in keys.iter().take(3) {
                items.push(get(db, key, time)?);
            }
            if keys.len() > 3 {
                next = one(
                    db,
                    "SELECT CAST(seq AS TEXT) FROM ma_handoffs WHERE id=?",
                    &[&keys[2]],
                )?;
            }
            Ok(Response::Handoffs { items, next })
        }
        Command::ConfirmHandoff {
            id,
            revision,
            draft,
        } => confirm(db, &id, &revision, draft, true, time),
        Command::HandoffStatus {
            id,
            revision,
            draft,
        } => confirm(db, &id, &revision, draft, false, time),
        Command::CancelHandoff { id, revision } => {
            let mut h = get(db, &id, time)?;
            if h.revision != revision
                || !matches!(
                    h.state,
                    HandoffState::Generating | HandoffState::Pending | HandoffState::Cancelled
                )
            {
                return Err(CHANGED);
            }
            if h.state == HandoffState::Generating {
                delivery::cancel_unclaimed_handoff(db, &id)?;
            }
            h.state = HandoffState::Cancelled;
            save(db, &h)?;
            Ok(Response::Handoff { proposal: h })
        }
        _ => Err(INVALID),
    }
}
