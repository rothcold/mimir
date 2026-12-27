use super::*;
use rothcold_noise_protocol::v1::{Attachment, Message, multi_agent::Notice};
use std::collections::HashSet;

pub(super) enum Target {
    New {
        channel: String,
        members: Vec<String>,
    },
    Existing {
        chat: String,
        revision: String,
    },
}

impl Round {
    pub(super) fn event(id: String, chat: &str, author: Option<String>, at: Option<i64>) -> Self {
        Self {
            id: id.clone(),
            chat: chat.into(),
            root: id,
            depth: 0,
            text: String::new(),
            author,
            parent: None,
            intent: Intent::Auto,
            attachments: vec![],
            start: None,
            handoff_summary: false,
            at,
        }
    }
}

pub(super) fn round(db: &mut impl Db, key: &str) -> Result<Round> {
    decode(&one(db, "SELECT payload FROM ma_rounds WHERE id=?", &[key])?.ok_or(Error::Missing)?)
}

pub(super) fn insert_round(db: &mut impl Db, r: &Round) -> Result<()> {
    let seq = next(db)?;
    db.execute("INSERT INTO ma_rounds(id,chat,seq,root,depth,payload) VALUES(?,?,CAST(? AS BIGINT),?,CAST(? AS BIGINT),?)", &[&r.id,&r.chat,&seq,&r.root,&r.depth.to_string(),&encode(r)?])?;
    Ok(())
}

pub(super) fn append(db: &mut impl Db, r: &Round, entry: Entry) -> Result<()> {
    let seq = next(db)?;
    let key = if matches!(entry.origin, Origin::Owner | Origin::HandoffSummary) {
        format!("input:{}", entry.id)
    } else {
        entry.id.clone()
    };
    let changed=db.execute("INSERT INTO ma_entries(id,chat,round_id,position,seq,payload) SELECT ?,chat,id,seq,CAST(? AS BIGINT),? FROM ma_rounds WHERE id=?", &[&key,&seq,&encode(&entry)?,&r.id])?;
    if changed != 1 {
        return Err(Error::Storage);
    }
    Ok(())
}

pub(super) fn notice(db: &mut impl Db, item: Notice) -> Result<()> {
    let seq = next(db)?;
    db.execute("INSERT INTO ma_notices(delivery,chat,seq,unread,payload) VALUES(?,?,CAST(? AS BIGINT),CAST(? AS BIGINT),?)", &[&item.id,&item.chat,&seq,if item.unread {"1"}else{"0"},&encode(&item)?])?;
    Ok(())
}

pub(super) fn touch(db: &mut impl Db, c: &mut Conversation) -> Result<()> {
    c.activity_seq = next(db)?;
    c.hidden = false;
    if db.execute(
        "UPDATE ma_conversations SET payload=? WHERE id=?",
        &[&encode(c)?, &c.id],
    )? != 1
    {
        return Err(Error::Missing);
    }
    Ok(())
}

pub(super) fn dedup(values: &mut Vec<String>) -> Result<()> {
    let mut seen = HashSet::new();
    values.retain(|v| seen.insert(v.clone()));
    if values.is_empty() || values.len() > wire::MAX_MEMBERS {
        return Err(INVALID);
    }
    Ok(())
}

pub(super) fn checked_agents(db: &mut impl Db, ids: &[String]) -> Result<Vec<Agent>> {
    ids.iter()
        .map(|key| {
            let a = agent(db, key)?;
            if !routable(&a) {
                return Err(CHANGED);
            }
            Ok(a)
        })
        .collect()
}

pub(super) fn create(
    db: &mut impl Db,
    chat: &str,
    channel: &str,
    title: &str,
    members: Vec<String>,
) -> Result<Conversation> {
    if exists(db, "SELECT id FROM ma_conversations WHERE id=?", &[chat])? {
        return Err(CHANGED);
    }
    db.create_thread(chat, channel, title)?;
    let seq = next(db)?;
    let c = Conversation {
        id: chat.into(),
        title: title.into(),
        channel: Some(channel.into()),
        dm: None,
        members,
        revision: seq.clone(),
        activity_seq: seq,
        archived: false,
        pinned: false,
        hidden: false,
    };
    save_conversation(db, &c)?;
    Ok(c)
}

pub(super) fn join(
    db: &mut impl Db,
    c: &mut Conversation,
    targets: &[Agent],
    time: i64,
) -> Result<()> {
    if c.dm.is_some() {
        return Err(INVALID);
    }
    let mut changed = false;
    for a in targets {
        if !c.members.contains(&a.id) {
            if c.members.len() >= wire::MAX_MEMBERS {
                return Err(Error::Limit);
            }
            c.members.push(a.id.clone());
            changed = true;
            member_event(db, &c.id, &a.id, true, time)?;
        }
    }
    if changed {
        c.revision = next(db)?;
        save_conversation(db, c)?;
    }
    Ok(())
}

fn recipients(
    db: &mut impl Db,
    c: &mut Conversation,
    intent: &Intent,
    text: &str,
    time: i64,
) -> Result<(Vec<Agent>, Mode)> {
    let mut active = Vec::new();
    for key in &c.members {
        let a = agent(db, key)?;
        if routable(&a) {
            active.push(a)
        }
    }
    if active.is_empty() {
        return Err(Error::Conflict("Add an available agent before sending."));
    }
    let group = active.len() > 1;
    let command = text
        .split_whitespace()
        .next()
        .and_then(|word| word.strip_prefix('/'));
    if let Some(name) = command {
        let verb = name.split('@').next().unwrap_or_default();
        if verb.eq_ignore_ascii_case("approve") || verb.eq_ignore_ascii_case("deny") {
            return Err(Error::Invalid("Use the live approval request instead."));
        }
        if !matches!(intent, Intent::Command { .. }) && (group || !matches!(intent, Intent::Auto)) {
            return Err(Error::Invalid("Select a command and one agent."));
        }
    }
    match intent {
        Intent::Command {
            agent: key,
            generation,
            name,
        } => {
            let a = active.into_iter().find(|a| a.id == *key).ok_or(CHANGED)?;
            if a.generation != *generation || command != Some(name) || !a.commands.contains(name) {
                return Err(CHANGED);
            }
            Ok((vec![a], Mode::Direct))
        }
        Intent::Mention { agents } => {
            let targets = checked_agents(db, agents)?;
            if let Some(dm) = &c.dm {
                if agents.iter().any(|key| key != dm) {
                    return Ok((active, Mode::Handoff));
                }
            } else {
                join(db, c, &targets, time)?;
            }
            Ok((targets, Mode::Direct))
        }
        Intent::All => Ok((active, Mode::Direct)),
        Intent::Auto if group => {
            active.retain(|a| a.features.contains(&Feature::Decide));
            if active.is_empty() {
                return Err(Error::Invalid("Mention an agent or use @all to send."));
            }
            Ok((active, Mode::Decide))
        }
        Intent::Auto => Ok((active, Mode::Direct)),
    }
}

pub(super) fn send(
    db: &mut impl Db,
    msg: Message,
    mut intent: Intent,
    mut target: Target,
    time: i64,
) -> Result<Response> {
    if uuid::Uuid::parse_str(&msg.id)
        .map(|v| v.get_version_num() != 4 || v.to_string() != msg.id)
        .unwrap_or(true)
        || msg.text.chars().count() > 8000
        || msg.text.contains('\0')
        || (msg.text.trim().is_empty() && msg.attachments.is_empty())
        || msg.attachments.len() > 8
        || msg.attachments.iter().collect::<HashSet<_>>().len() != msg.attachments.len()
    {
        return Err(INVALID);
    }
    if let Intent::Mention { agents } = &mut intent {
        dedup(agents)?;
    }
    let (chat, start) = match &mut target {
        Target::New { channel, members } => {
            dedup(members)?;
            (msg.id.clone(), Some((channel.clone(), members.clone())))
        }
        Target::Existing { chat, .. } => (chat.clone(), None),
    };
    if let Some(payload) = one(db, "SELECT payload FROM ma_rounds WHERE id=?", &[&msg.id])? {
        let r: Round = decode(&payload)?;
        if r.author.is_some()
            || r.handoff_summary
            || r.parent.is_some()
            || r.start != start
            || r.chat != chat
            || r.text != msg.text
            || r.intent != intent
            || r.attachments != msg.attachments
            || !exists(
                db,
                "SELECT id FROM ma_entries WHERE round_id=? AND id=?",
                &[&r.id, &format!("input:{}", r.id)],
            )?
        {
            return Err(Error::Conflict("Message ID already used."));
        }
        return Ok(Response::Sent {
            chat,
            round: r.id,
            fresh: false,
        });
    }
    let mut c = match target {
        Target::New { channel, members } => {
            checked_agents(db, &members)?;
            let mut title = msg
                .text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(80)
                .collect::<String>();
            if title.is_empty() {
                title = "Attachment".into()
            }
            create(db, &chat, &channel, &title, members)?
        }
        Target::Existing { revision, .. } => {
            let c = conversation(db, &chat)?;
            if c.archived || c.revision != revision {
                return Err(CHANGED);
            }
            c
        }
    };
    let (targets, mode) = recipients(db, &mut c, &intent, &msg.text, time)?;
    let mut r = Round::event(msg.id, &chat, None, Some(time));
    r.start = start;
    r.text = msg.text;
    r.intent = intent;
    r.attachments = msg.attachments;
    insert_round(db, &r)?;
    let files = if r.attachments.is_empty() {
        Vec::<Attachment>::new()
    } else {
        if targets
            .iter()
            .any(|a| !a.features.contains(&Feature::Attachments))
        {
            return Err(Error::Conflict("An agent cannot receive files."));
        }
        db.attach(&chat, &r.id, &r.attachments)?
    };
    append(
        db,
        &r,
        Entry {
            id: r.id.clone(),
            round: r.id.clone(),
            origin: Origin::Owner,
            author: None,
            text: r.text.clone(),
            parent: None,
            at: r.at,
            attachments: files,
            has_activity: false,
        },
    )?;
    if mode == Mode::Handoff {
        handoff::begin(db, &r, &targets[0], time)?;
    } else {
        for a in &targets {
            delivery::queue(db, &r, a, mode)?;
        }
    }
    if r.start.is_some()
        && !r.text.trim().is_empty()
        && let Some(a) = targets
            .iter()
            .find(|a| a.features.contains(&Feature::Title))
    {
        db.execute("INSERT INTO ma_title_jobs(chat,agent,generation,job,opener,original_title) VALUES(?,?,?,?,?,?)", &[&chat,&a.id,&a.generation,&id()?,&r.text,&c.title])?;
    }
    if r.start.is_none() {
        touch(db, &mut c)?;
    }
    Ok(Response::Sent {
        chat,
        round: r.id,
        fresh: true,
    })
}
