use super::messages::{self, append, insert_round, notice, round, touch};
use super::*;
use wire::{
    Activity, Notice,
    runtime::{Claim, Completion, Delegation},
};

fn load(db: &mut impl Db, key: &str) -> Result<Delivery> {
    decode(&one(db, "SELECT payload FROM ma_deliveries WHERE id=?", &[key])?.ok_or(Error::Missing)?)
}

fn name(s: State) -> Result<String> {
    serde_json::to_value(s)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .ok_or(Error::Storage)
}

pub(super) fn insert(db: &mut impl Db, d: &Delivery) -> Result<()> {
    let w = &d.work;
    let seq = next(db)?;
    db.execute("INSERT INTO ma_deliveries(id,round_id,chat,agent,generation,seq,state,payload) VALUES(?,?,?,?,?,CAST(? AS BIGINT),?,?)", &[&w.delivery,&w.round,&w.chat,&w.agent,&w.generation,&seq,&name(w.state)?,&encode(d)?])?;
    Ok(())
}

fn save(db: &mut impl Db, d: &Delivery) -> Result<()> {
    if db.execute(
        "UPDATE ma_deliveries SET state=?,payload=? WHERE id=?",
        &[&name(d.work.state)?, &encode(d)?, &d.work.delivery],
    )? != 1
    {
        return Err(Error::Missing);
    }
    // Work-only transitions need a new refresh cursor, not a new queue position
    // or conversation activity sequence.
    next(db)?;
    Ok(())
}

fn fresh(r: &Round, a: &Agent, key: String, mode: Mode) -> Delivery {
    Delivery {
        work: Work {
            delivery: key,
            round: r.id.clone(),
            chat: r.chat.clone(),
            agent: a.id.clone(),
            generation: a.generation.clone(),
            mode,
            state: State::Queued,
            at: r.at,
            progress: None,
            approval: None,
        },
        connection: None,
        claim: None,
        completion: None,
        delegated: false,
    }
}

pub(super) fn queue(db: &mut impl Db, r: &Round, a: &Agent, mode: Mode) -> Result<()> {
    insert(db, &fresh(r, a, id()?, mode))
}

pub(super) fn interrupt(db: &mut impl Db, agent: &str) -> Result<()> {
    for line in db.query(
        "SELECT payload FROM ma_deliveries WHERE agent=? AND state IN ('reserved','accepted')",
        &[agent],
    )? {
        let mut d: Delivery = decode(&line)?;
        d.work.state = State::Unknown;
        save(db, &d)?;
    }
    Ok(())
}

pub(super) fn resolve(
    db: &mut impl Db,
    key: &str,
    generation: &str,
    expected: State,
) -> Result<Response> {
    let mut d = load(db, key)?;
    if d.work.generation != generation || d.work.state != expected {
        return Err(CHANGED);
    }
    d.work.state = match expected {
        State::Queued => State::Cancelled,
        State::Reserved | State::Accepted | State::Unknown => State::Released,
        _ => return Err(CHANGED),
    };
    save(db, &d)?;
    if d.work.mode == Mode::Handoff {
        let r = round(db, &d.work.round)?;
        handoff::generated(db, &r, &Completion::Failed, now())?;
    }
    Ok(Response::Ok)
}

pub(super) fn cancel_unclaimed_handoff(db: &mut impl Db, round: &str) -> Result<()> {
    if let Some(raw) = one(
        db,
        "SELECT payload FROM ma_deliveries WHERE round_id=? AND state='queued'",
        &[round],
    )? {
        let mut d: Delivery = decode(&raw)?;
        d.work.state = State::Cancelled;
        save(db, &d)?;
    }
    Ok(())
}

pub(super) fn check_decision(db: &mut impl Db, key: &str) -> Result<Response> {
    let d = load(db, key)?;
    if d.work.state != State::Accepted
        || !agent(db, &d.work.agent)?
            .features
            .contains(&Feature::Approval)
    {
        return Err(CHANGED);
    }
    Ok(Response::Ok)
}

pub(super) fn workspace_eligible(a: &Agent, c: &Conversation, r: &Round, mode: Mode) -> bool {
    a.backend == Some(Backend::Hermes)
        && mode == Mode::Direct
        && routable(a)
        && a.features.contains(&Feature::Chat)
        && c.dm.is_none()
        && c.members.contains(&a.id)
        && c.id == r.chat
        && r.author.is_none()
        && r.parent.is_none()
        && r.root == r.id
        && r.depth == 0
        && !r.handoff_summary
        && !matches!(r.intent, Intent::Command { .. })
        && !r.text.trim_start().starts_with('/')
}

fn claim(db: &mut impl Db, a: &Agent, conn: &str, time: i64) -> Result<Answer> {
    db.execute(
        "UPDATE ma_agents SET seen=CAST(? AS BIGINT) WHERE id=?",
        &[&time.to_string(), &a.id],
    )?;
    // No cross-agent or cross-chat wait. The same locked transaction also reserves the item.
    let row = one(
        db,
        "SELECT d.payload FROM ma_deliveries d WHERE d.agent=? AND d.generation=? AND d.state='queued' AND NOT EXISTS (SELECT 1 FROM ma_deliveries p WHERE p.chat=d.chat AND p.agent=d.agent AND p.seq<d.seq AND p.state IN ('queued','reserved','accepted','unknown')) ORDER BY d.seq LIMIT 1",
        &[&a.id, &a.generation],
    )?;
    let Some(raw) = row else {
        if let Some(job) = agents::job(db, a, time)? {
            return Ok(job);
        }
        return title_job(db, a);
    };
    let mut d: Delivery = decode(&raw)?;
    let r = round(db, &d.work.round)?;
    let c = conversation(db, &r.chat)?;
    if d.work.mode == Mode::Handoff && !handoff::generating(db, &r.id, time)? {
        d.work.state = State::Cancelled;
        save(db, &d)?;
        return Ok(Answer::Idle);
    }
    if !c.members.contains(&a.id)
        || (d.work.mode == Mode::Decide && !a.features.contains(&Feature::Decide))
        || (d.work.mode == Mode::Handoff && !a.features.contains(&Feature::Handoff))
        || (!r.attachments.is_empty() && !a.features.contains(&Feature::Attachments))
        || matches!(&r.intent, Intent::Command{name,..} if !a.commands.contains(name))
    {
        d.work.state = State::Failed;
        save(db, &d)?;
        if d.work.mode == Mode::Handoff {
            handoff::generated(db, &r, &Completion::Failed, time)?;
        } else {
            event(
                db,
                &r,
                &d,
                time,
                format!("@{} can no longer handle this request.", a.username),
            )?;
        }
        return Ok(Answer::Idle);
    }
    let attachments = if r.attachments.is_empty() {
        vec![]
    } else {
        let e: Entry = decode(
            &one(
                db,
                "SELECT payload FROM ma_entries WHERE round_id=? AND id=?",
                &[&r.id, &format!("input:{}", r.id)],
            )?
            .ok_or(Error::Storage)?,
        )?;
        e.attachments
    };
    let workspace = workspace_eligible(a, &c, &r, d.work.mode);
    let claim = id()?;
    d.work.state = State::Reserved;
    d.claim = Some(claim.clone());
    d.connection = Some(conn.into());
    save(db, &d)?;
    Ok(Answer::Task {
        task: Claim {
            claim,
            delivery: d.work.delivery,
            chat: r.chat,
            round: r.id,
            parent: r.parent,
            author: r.author,
            text: r.text,
            mode: d.work.mode,
            handoff_summary: r.handoff_summary,
            workspace,
            attachments,
        },
    })
}

fn title_job(db: &mut impl Db, a: &Agent) -> Result<Answer> {
    if !a.features.contains(&Feature::Title) {
        return Ok(Answer::Idle);
    }
    let Some(job) = one(
        db,
        "SELECT job FROM ma_title_jobs j WHERE agent=? AND generation=? AND claimed=0 AND EXISTS(SELECT 1 FROM ma_participants p WHERE p.agent=j.agent AND p.chat=j.chat) ORDER BY chat LIMIT 1",
        &[&a.id, &a.generation],
    )?
    else {
        return Ok(Answer::Idle);
    };
    let text = one(
        db,
        "UPDATE ma_title_jobs SET claimed=1 WHERE job=? AND claimed=0 RETURNING opener",
        &[&job],
    )?
    .ok_or(CHANGED)?;
    Ok(Answer::Title { job, text })
}

pub(super) fn checked(
    db: &mut impl Db,
    a: &Agent,
    conn: &str,
    key: &str,
    claim: &str,
) -> Result<Delivery> {
    let d = load(db, key)?;
    if d.work.agent != a.id
        || d.work.generation != a.generation
        || d.connection.as_deref() != Some(conn)
        || d.claim.as_deref() != Some(claim)
        || !conversation(db, &d.work.chat)?.members.contains(&a.id)
    {
        return Err(Error::Unauthorized);
    }
    Ok(d)
}

fn update(
    db: &mut impl Db,
    d: &mut Delivery,
    key: String,
    text: String,
    time: i64,
) -> Result<Answer> {
    if d.work.state != State::Accepted
        || !short(&key, 64)
        || text.is_empty()
        || text.chars().count() > 4000
        || text.contains('\0')
    {
        return Err(INVALID);
    }
    let value = Activity {
        id: key,
        text,
        at: Some(time),
    };
    let target = &d.work.delivery;
    if let Some(raw) = one(
        db,
        "SELECT payload FROM ma_updates WHERE delivery=? AND id=?",
        &[target, &value.id],
    )? {
        let old: Activity = decode(&raw)?;
        if old.text != value.text {
            return Err(CHANGED);
        }
        return Ok(Answer::Ok);
    }
    if exists(
        db,
        "SELECT 'full' FROM ma_updates WHERE delivery=? GROUP BY delivery HAVING count(*)>=256",
        &[target],
    )? {
        return Err(Error::Limit);
    }
    let seq = next(db)?;
    db.execute(
        "INSERT INTO ma_updates(delivery,id,seq,payload) VALUES(?,?,CAST(? AS BIGINT),?)",
        &[target, &value.id, &seq, &encode(&value)?],
    )?;
    d.work.progress = Some(value.text);
    save(db, d)?;
    Ok(Answer::Ok)
}

fn valid_text(text: &str) -> Result<()> {
    if text.trim().is_empty() || text.contains('\0') || text.chars().count() > 32000 {
        return Err(INVALID);
    }
    Ok(())
}

fn output(
    db: &mut impl Db,
    r: &Round,
    d: &Delivery,
    text: String,
    origin: Origin,
    time: i64,
) -> Result<()> {
    let w = &d.work;
    let has_activity = exists(
        db,
        "SELECT id FROM ma_updates WHERE delivery=? LIMIT 1",
        &[&w.delivery],
    )?;
    let item = Notice {
        id: w.delivery.clone(),
        chat: r.chat.clone(),
        agent: w.agent.clone(),
        preview: crate::inbox::preview(&text),
        unread: true,
    };
    append(
        db,
        r,
        Entry {
            id: w.delivery.clone(),
            round: r.id.clone(),
            origin,
            author: Some(w.agent.clone()),
            text,
            parent: r.parent.clone(),
            at: Some(time),
            attachments: vec![],
            has_activity,
        },
    )?;
    notice(db, item)?;
    let mut c = conversation(db, &r.chat)?;
    touch(db, &mut c)
}

fn event(db: &mut impl Db, r: &Round, d: &Delivery, time: i64, text: String) -> Result<()> {
    append(
        db,
        r,
        Entry {
            id: id()?,
            round: r.id.clone(),
            origin: Origin::System,
            author: None,
            text,
            parent: Some(d.work.delivery.clone()),
            at: Some(time),
            attachments: vec![],
            has_activity: false,
        },
    )
}

fn delegate(
    db: &mut impl Db,
    r: &Round,
    d: &Delivery,
    a: &Agent,
    mut action: Delegation,
    text: &str,
    time: i64,
) -> Result<bool> {
    if !a.features.contains(&Feature::Delegate)
        || !short(&action.id, 64)
        || action.agents.contains(&a.id)
        || messages::dedup(&mut action.agents).is_err()
        || r.depth >= wire::MAX_DEPTH
    {
        return Ok(false);
    }
    let count=one(db,"SELECT CAST(count(*) AS TEXT) FROM ma_deliveries d JOIN ma_rounds r ON r.id=d.round_id WHERE r.root=?", &[&r.root])?.ok_or(Error::Storage)?.parse::<usize>().map_err(|_|Error::Storage)?;
    if count + action.agents.len() > wire::MAX_DELIVERIES {
        return Ok(false);
    }
    let mut c = conversation(db, &r.chat)?;
    let joining = action
        .agents
        .iter()
        .filter(|key| !c.members.contains(key))
        .count();
    if c.archived
        || (joining != 0 && !a.features.contains(&Feature::Invite))
        || c.members.len() + joining > wire::MAX_MEMBERS
    {
        return Ok(false);
    }
    let targets = match messages::checked_agents(db, &action.agents) {
        Ok(v) => v,
        Err(Error::Missing | Error::Conflict(_)) => return Ok(false),
        Err(e) => return Err(e),
    };
    let mut child = Round::event(id()?, &r.chat, Some(a.id.clone()), Some(time));
    child.text = text.to_owned();
    child.parent = Some(d.work.delivery.clone());
    child.intent = Intent::Mention {
        agents: action.agents,
    };
    child.depth = r.depth + 1;
    child.root = r.root.clone();
    messages::insert_round(db, &child)?;
    if c.dm.is_some() {
        handoff::begin(db, &child, a, time)?;
    } else {
        messages::join(db, &mut c, &targets, time)?;
        for target in targets {
            queue(db, &child, &target, Mode::Direct)?;
        }
    }
    Ok(true)
}

fn finish(
    db: &mut impl Db,
    mut d: Delivery,
    a: &Agent,
    result: Completion,
    time: i64,
) -> Result<Answer> {
    let receipt = pairing::digest(&encode(&result)?);
    if let Some(previous) = &d.completion {
        return if previous == &receipt {
            Ok(Answer::Finished {
                fresh: false,
                delegated: d.delegated,
            })
        } else {
            Err(CHANGED)
        };
    }
    if !matches!(
        d.work.state,
        State::Reserved | State::Accepted | State::Unknown | State::Released
    ) {
        return Err(CHANGED);
    }
    let released = d.work.state == State::Released;
    let r = round(db, &d.work.round)?;
    if d.work.mode == Mode::Handoff {
        if released {
            return Err(CHANGED);
        }
        handoff::generated(db, &r, &result, time)?;
        d.work.state = if matches!(result, Completion::Failed) {
            State::Failed
        } else {
            State::Answered
        };
    } else {
        match result {
            Completion::Declined if !released && d.work.mode == Mode::Decide => {
                d.work.state = State::Declined;
            }
            Completion::Failed if !released => {
                d.work.state = State::Failed;
                event(
                    db,
                    &r,
                    &d,
                    time,
                    format!("@{} could not complete this request.", a.username),
                )?;
            }
            Completion::Reply { text, delegation } => {
                valid_text(&text)?;
                if !released {
                    d.work.state = State::Answered;
                }
                output(db, &r, &d, text.clone(), Origin::Reply, time)?;
                if let Some(action) = delegation {
                    d.delegated = !released && delegate(db, &r, &d, a, action, &text, time)?;
                    if !d.delegated {
                        event(
                            db,
                            &r,
                            &d,
                            time,
                            format!("@{}’s request was not forwarded.", a.username),
                        )?;
                    }
                }
            }
            _ => return Err(INVALID),
        }
    }
    d.completion = Some(receipt);
    save(db, &d)?;
    if d.work.state == State::Declined
        && !exists(
            db,
            "SELECT id FROM ma_deliveries WHERE round_id=? AND state<>'declined' LIMIT 1",
            &[&r.id],
        )?
    {
        append(
            db,
            &r,
            Entry {
                id: id()?,
                round: r.id.clone(),
                origin: Origin::Silence,
                author: None,
                text: "No agents responded".into(),
                parent: None,
                at: Some(time),
                attachments: vec![],
                has_activity: false,
            },
        )?;
    }
    Ok(Answer::Finished {
        fresh: true,
        delegated: d.delegated,
    })
}

fn push(
    db: &mut impl Db,
    a: &Agent,
    chat: String,
    key: String,
    text: String,
    time: i64,
) -> Result<Answer> {
    valid_text(&text)?;
    if !a.features.contains(&Feature::Push) || !conversation(db, &chat)?.members.contains(&a.id) {
        return Err(Error::Unauthorized);
    }
    if uuid::Uuid::parse_str(&key)
        .map(|v| v.get_version_num() != 4 || v.to_string() != key)
        .unwrap_or(true)
    {
        return Err(INVALID);
    }
    let hash = pairing::digest(&text);
    if exists(db, "SELECT id FROM ma_rounds WHERE id=?", &[&key])? {
        let d = load(db, &key)?;
        if d.work.chat != chat
            || d.work.agent != a.id
            || d.work.generation != a.generation
            || d.completion.as_ref() != Some(&hash)
        {
            return Err(CHANGED);
        }
        return Ok(Answer::Finished {
            fresh: false,
            delegated: false,
        });
    }
    let r = Round::event(key.clone(), &chat, Some(a.id.clone()), Some(time));
    insert_round(db, &r)?;
    let mut d = fresh(&r, a, key, Mode::Direct);
    d.work.state = State::Answered;
    d.completion = Some(hash);
    insert(db, &d)?;
    output(db, &r, &d, text, Origin::Push, time)?;
    Ok(Answer::Finished {
        fresh: true,
        delegated: false,
    })
}

pub(super) fn runtime(
    db: &mut impl Db,
    a: &Agent,
    conn: &str,
    call: Call,
    time: i64,
) -> Result<Answer> {
    match call {
        Call::Claim => claim(db, a, conn, time),
        Call::Workspace {
            delivery,
            claim,
            action,
        } => workspace::apply(db, a, conn, delivery, claim, action),
        Call::Admit { delivery, claim } => {
            let mut d = checked(db, a, conn, &delivery, &claim)?;
            if d.work.state != State::Reserved {
                return Err(CHANGED);
            }
            d.work.state = State::Accepted;
            save(db, &d)?;
            Ok(Answer::Ok)
        }
        Call::Update {
            delivery,
            claim,
            id,
            text,
        } => {
            let mut d = checked(db, a, conn, &delivery, &claim)?;
            update(db, &mut d, id, text, time)
        }
        Call::Finish {
            delivery,
            claim,
            result,
        } => {
            let d = checked(db, a, conn, &delivery, &claim)?;
            finish(db, d, a, result, time)
        }
        Call::Approve {
            delivery, claim, ..
        } => {
            let d = checked(db, a, conn, &delivery, &claim)?;
            if d.work.state != State::Accepted || !a.features.contains(&Feature::Approval) {
                return Err(CHANGED);
            }
            Ok(Answer::Ok)
        }
        Call::Push { chat, id, text } => push(db, a, chat, id, text, time),
        Call::Title { job, title } => {
            if !short(&title, 80) {
                return Err(INVALID);
            }
            let chat=one(db,"SELECT chat FROM ma_title_jobs WHERE job=? AND agent=? AND generation=? AND claimed=1", &[&job,&a.id,&a.generation])?.ok_or(CHANGED)?;
            if !conversation(db, &chat)?.members.contains(&a.id) {
                return Err(Error::Unauthorized);
            }
            db.set_title(&chat, title.trim())?;
            db.execute("DELETE FROM ma_title_jobs WHERE job=?", &[&job])?;
            Ok(Answer::Ok)
        }
        _ => Err(INVALID),
    }
}
