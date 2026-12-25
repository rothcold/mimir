use crate::integration::{grant, touch, verifier};
use crate::{
    DeviceScope, DirectoryCommand, DirectoryResult, Error, Integration, Result, Store,
    auth::{constant_eq, now},
    directory::{check_thread, create_thread, directory, record_activity},
    files::{attachments, link},
    inbox::notify,
    limit, new_id, random,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use postgres::{Row, Transaction};
use ring::hmac;
use rothcold_noise_protocol::{
    Attachment,
    v1::{TurnUpdate, UpdateKind},
};
use std::sync::OnceLock;
use uuid::Uuid;

pub enum Enqueue<'a> {
    Start { channel: &'a str },
    Send { chat: Uuid },
}
pub struct Receipt {
    pub chat: Uuid,
    pub title: String,
    pub channel: String,
    pub id: Uuid,
    pub fresh: bool,
    pub sent_at: Option<i64>,
}
pub struct Claim {
    pub id: Uuid,
    pub claim_id: Uuid,
    pub chat: Uuid,
    pub title: String,
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub workspace_capability: String,
    /// The knowledge base is on and the Agent has access: the adapter adds the usage hint.
    pub knowledge: bool,
}
pub struct TitleJob {
    pub id: Uuid,
    pub chat: Uuid,
    pub text: String,
}

pub enum IntegrationPoll {
    Profile(crate::profile::ProfileRequest),
    /// D9 control row, only for a consumer that declared knowledge_v1 in hello.
    KnowledgeKey(crate::knowledge::agent::KeyRequest),
    Turn(Option<Claim>),
}

fn reserve_turn(tx: &mut Transaction<'_>, i: &Integration) -> Result<Option<Claim>> {
    let Some(row) = tx.query_opt("SELECT t.id,t.chat,t.text,c.title FROM host_turns t JOIN host_threads c ON c.id=t.chat WHERE t.state='queued' AND NOT EXISTS(SELECT 1 FROM host_turns p WHERE p.chat=t.chat AND ((p.seq<t.seq AND p.state='queued') OR p.state IN ('reserved','accepted','unknown'))) ORDER BY t.seq LIMIT 1", &[])? else { return Ok(None); };
    let id: Uuid = row.get(0);
    let chat = row.get(1);
    let claim_id = new_id()?;
    tx.execute("UPDATE host_turns SET state='reserved',claim_id=$1,claim_generation=$2,claim_epoch=$3,claim_handle=$4,revision=nextval('host_revision') WHERE id=$5", &[&claim_id,&i.generation,&i.epoch,&&i.connection[..],&id])?;
    let workspace_capability =
        URL_SAFE_NO_PAD.encode(owner_capability(i, chat, id, claim_id)?.as_ref());
    Ok(Some(Claim {
        id,
        claim_id,
        chat,
        text: row.get(2),
        title: row.get(3),
        attachments: attachments(tx, id)?,
        workspace_capability,
        knowledge: false,
    }))
}

impl Store {
    pub fn enqueue(
        &mut self,
        scope: &DeviceScope,
        target: Enqueue<'_>,
        id: Uuid,
        text: &str,
        files: &[Uuid],
    ) -> Result<Receipt> {
        if id.get_version_num() != 4
            || text.chars().count() > 8000
            || text.contains('\0')
            || (text.trim().is_empty() && files.is_empty())
            || files.len() > 8
        {
            return Err(Error::Invalid("Invalid message"));
        }
        let command = text
            .split_whitespace()
            .next()
            .unwrap_or("")
            .split('@')
            .next()
            .unwrap_or("");
        if command.eq_ignore_ascii_case("/approve") || command.eq_ignore_ascii_case("/deny") {
            return Err(Error::Conflict("Approval requires a live decision"));
        }
        self.with_device(scope, |tx| {
            if let Some(row) = tx.query_opt("SELECT chat,text,origin,origin_channel FROM host_turns WHERE id=$1", &[&id])? {
                let chat = row.get("chat");
                let origin: &str = row.get("origin");
                let same_target = match target {
                    Enqueue::Start { channel } => origin == "start" && row.get::<_, Option<&str>>("origin_channel") == Some(channel),
                    Enqueue::Send { chat: expected } => origin == "send" && chat == expected,
                };
                let staged = attachments(tx,id)?;
                if !same_target || row.get::<_, &str>("text") != text || staged.len() != files.len() || !staged.iter().zip(files).all(|(a,b)| a.id == b.to_string()) {
                    return Err(Error::Conflict("Request already exists with different input"));
                }
                return receipt(tx, chat, id, false);
            }
            let (chat, origin, channel) = match target {
                Enqueue::Start { channel } => {
                    let chat = id;
                    let filename = if text.trim().is_empty() {
                        tx.query_opt("SELECT filename FROM host_attachments WHERE id=$1 AND device=$2 AND purpose='turn' AND turn IS NULL", &[&files[0],&scope.id])?.ok_or(Error::Conflict("Attachment is not staged for this device"))?.get::<_, String>(0)
                    } else { String::new() };
                    let preview = temporary_title(if filename.is_empty() { text } else { &filename });
                    create_thread(tx, chat, channel, &preview)?;
                    if !text.trim().is_empty() {
                        tx.execute("INSERT INTO host_title_jobs(chat,opener) VALUES($1,$2)", &[&chat,&text])?;
                    }
                    (chat, "start", Some(channel))
                }
                Enqueue::Send { chat } => {
                    check_thread(tx, chat, true)?;
                    record_activity(tx, chat)?;
                    (chat, "send", None)
                }
            };
            tx.execute("INSERT INTO host_turns(id,chat,text,state,origin,origin_channel) VALUES($1,$2,$3,'queued',$4,$5)", &[&id,&chat,&text,&origin,&channel])?;
            link(tx, scope.id, id, files)?;
            receipt(tx, chat, id, true)
        })
    }

    pub fn release_turn(&mut self, scope: &DeviceScope, chat: Uuid, id: Uuid) -> Result<()> {
        self.with_device(scope, |tx| {
            if tx.execute("UPDATE host_turns SET state='released',revision=CASE WHEN state='unknown' THEN nextval('host_revision') ELSE revision END WHERE chat=$1 AND id=$2 AND state IN ('unknown','released')", &[&chat,&id])? == 0 {
                return Err(Error::Conflict("Turn is not waiting for recovery"));
            }
            Ok(())
        })
    }

    pub fn claim(&mut self, integration: &Integration) -> Result<Option<Claim>> {
        self.with_integration(integration, false, reserve_turn)
    }

    /// Commit the selected delivery and this consumer's successful poll together.
    pub fn poll_integration(&mut self, integration: &Integration) -> Result<IntegrationPoll> {
        let knowledge = self.knowledge;
        self.with_integration_poll(integration, |tx, i| {
            if let Some(sync) = crate::profile::send_profile_sync(tx, i)? {
                return Ok(IntegrationPoll::Profile(sync));
            }
            if knowledge && let Some(request) = Store::due_key_request(tx, i.epoch, i.generation)? {
                return Ok(IntegrationPoll::KnowledgeKey(request));
            }
            let mut claim = reserve_turn(tx, i)?;
            if knowledge && let Some(claim) = claim.as_mut() {
                claim.knowledge = tx
                    .query_one(
                        "SELECT access FROM host_knowledge_agent WHERE singleton",
                        &[],
                    )?
                    .get(0);
            }
            Ok(IntegrationPoll::Turn(claim))
        })
    }

    /// Persist poll readiness only if the decision is still authorized on this exact lease.
    /// The caller must not consume its transient decision until this transaction commits.
    pub fn confirm_approval_poll(
        &mut self,
        integration: &Integration,
        owner: &DeviceScope,
        chat: Uuid,
        turn: Uuid,
    ) -> Result<()> {
        if integration.account() != owner.account() {
            return Err(Error::Unauthorized);
        }
        self.with_integration_poll(integration, |tx, i| {
            crate::auth::check_device(tx, owner)?;
            if wire_active_claim(tx, i, turn, true)?.get::<_, Uuid>("chat") != chat {
                return Err(Error::Unauthorized);
            }
            Ok(())
        })
    }

    pub fn admit(
        &mut self,
        integration: &Integration,
        chat: Uuid,
        turn: Uuid,
        claim: Uuid,
        accepted: bool,
    ) -> Result<()> {
        self.with_integration(integration, false, |tx, i| {
            let row = originating_claim(tx, i, turn)?;
            if row.get::<_, Uuid>("chat") != chat || row.get::<_, Uuid>("claim_id") != claim {
                return Err(Error::Unauthorized);
            }
            admit_turn(tx, turn, row.get("state"), accepted)
        })
    }

    pub fn admit_wire(
        &mut self,
        integration: &Integration,
        turn: Uuid,
        accepted: bool,
    ) -> Result<()> {
        self.with_integration(integration, false, |tx, i| {
            let row = originating_claim(tx, i, turn)?;
            admit_turn(tx, turn, row.get("state"), accepted)
        })
    }

    // Keep the connector correlation tuple explicit on every request.
    #[allow(clippy::too_many_arguments)]
    pub fn record_update(
        &mut self,
        integration: &Integration,
        chat: Uuid,
        turn: Uuid,
        claim: Uuid,
        id: &str,
        kind: UpdateKind,
        text: &str,
    ) -> Result<()> {
        self.with_integration(integration, false, |tx, i| {
            if active_claim(tx, i, turn, claim, false)?.get::<_, Uuid>("chat") != chat {
                return Err(Error::Unauthorized);
            }
            add_update(tx, turn, id, kind, text)
        })
    }

    pub fn update_wire(
        &mut self,
        integration: &Integration,
        chat: Uuid,
        turn: Uuid,
        id: &str,
        kind: UpdateKind,
        text: &str,
    ) -> Result<()> {
        self.with_integration(integration, false, |tx, i| {
            if wire_active_claim(tx, i, turn, false)?.get::<_, Uuid>("chat") != chat {
                return Err(Error::Unauthorized);
            }
            add_update(tx, turn, id, kind, text)
        })
    }

    /// Current-consumer final with an explicit internal claim correlation.
    pub fn final_reply(
        &mut self,
        integration: &Integration,
        chat: Uuid,
        turn: Uuid,
        claim: Uuid,
        text: &str,
    ) -> Result<bool> {
        valid_delivery(text)?;
        self.with_integration(integration, false, |tx, i| {
            commit_final(
                tx,
                chat,
                turn,
                Some(claim),
                i.generation,
                &i.connection,
                text,
            )
        })
    }

    /// Only the handle that reserved this turn may settle it, even after a consumer reconnect.
    /// The token must still be the same active grant. Superseded handles get no other authority.
    pub fn final_claim(
        &mut self,
        token: &str,
        original_connection: &str,
        chat: Uuid,
        turn: Uuid,
        text: &str,
    ) -> Result<bool> {
        valid_delivery(text)?;
        let token = verifier(b"integration-token", token)?;
        let handle = verifier(b"integration-connection", original_connection)?;
        self.grant_transaction(&token, |tx, _| {
            let (generation, _, current) = grant(tx, &token)?;
            let fresh = commit_final(tx, chat, turn, None, generation, &handle, text)?;
            touch(tx, current.is_some_and(|v| constant_eq(&v, &handle)))?;
            Ok(fresh)
        })
    }

    /// An explicit UUID is required for standalone push. No claim, replay or implicit chat creation.
    pub fn push(
        &mut self,
        integration: &Integration,
        chat: Uuid,
        id: Uuid,
        text: &str,
    ) -> Result<bool> {
        valid_delivery(text)?;
        if id.get_version_num() != 4 {
            return Err(Error::Invalid("Invalid push identifier"));
        }
        self.with_integration(integration,true,|tx,_| {
            if let Some(row) = tx.query_opt("SELECT chat,origin,answer FROM host_turns WHERE id=$1", &[&id])? {
                if row.get::<_, Uuid>(0) == chat && row.get::<_, &str>(1) == "push" && row.get::<_, Option<&str>>(2) == Some(text) { return Ok(false); }
                return Err(Error::Conflict("Push identifier has different input"));
            }
            check_thread(tx,chat,false)?;
            tx.execute("INSERT INTO host_turns(id,chat,text,state,answer,origin,sent_at,answered_at) VALUES($1,$2,'','answered',$3,'push',NULL,floor(extract(epoch FROM clock_timestamp()))::bigint)", &[&id,&chat,&text])?;
            notify(tx,chat,id,text)?;
            Ok(true)
        })
    }

    pub fn turn_updates(
        &mut self,
        scope: &DeviceScope,
        chat: Uuid,
        turn: Uuid,
        after: i64,
        amount: u16,
    ) -> Result<Vec<(i64, TurnUpdate)>> {
        self.with_device(scope,|tx| {
            if tx.query_opt("SELECT 1 FROM host_turns WHERE id=$1 AND chat=$2", &[&turn,&chat])?.is_none() { return Err(Error::Missing); }
            tx.query("SELECT seq,id,kind,text,recorded_at FROM host_updates WHERE turn=$1 AND seq>$2 ORDER BY seq LIMIT $3", &[&turn,&after,&limit(amount)])?.into_iter().map(|r| {
                Ok((r.get(0), TurnUpdate {
                    id: r.get(1),
                    kind: if r.get::<_, &str>(2) == "progress" { UpdateKind::Progress } else { UpdateKind::Commentary },
                    text: r.get(3),
                    recorded_at: r.try_get(4)?,
                    choices: Vec::new(),
                }))
            }).collect()
        })
    }

    /// Call after checking the verified, admitted owner actor and its event provenance.
    pub fn issue_owner_capability(
        &mut self,
        integration: &Integration,
        chat: Uuid,
        turn: Uuid,
        claim: Uuid,
    ) -> Result<String> {
        self.with_integration(integration, false, |tx, i| {
            let row = active_claim(tx, i, turn, claim, true)?;
            if row.get::<_, Uuid>(0) != chat {
                return Err(Error::Unauthorized);
            }
            Ok(URL_SAFE_NO_PAD.encode(owner_capability(i, chat, turn, claim)?.as_ref()))
        })
    }

    pub fn owner_directory(
        &mut self,
        integration: &Integration,
        chat: Uuid,
        turn: Uuid,
        claim: Uuid,
        capability: &str,
        command: DirectoryCommand<'_>,
    ) -> Result<DirectoryResult> {
        self.with_integration(integration, false, |tx, i| {
            let row = active_claim(tx, i, turn, claim, true)?;
            checked_directory(tx, i, chat, turn, &row, capability, command)
        })
    }

    pub fn owner_directory_wire(
        &mut self,
        integration: &Integration,
        chat: Uuid,
        turn: Uuid,
        capability: &str,
        command: DirectoryCommand<'_>,
    ) -> Result<DirectoryResult> {
        self.with_integration(integration, false, |tx, i| {
            let row = wire_active_claim(tx, i, turn, true)?;
            checked_directory(tx, i, chat, turn, &row, capability, command)
        })
    }

    /// Resolve an approval card only by its exact persisted progress update on a live claim.
    /// This is correlation, not approval authority; recheck at decision and consumption.
    pub fn live_approval_update(
        &mut self,
        integration: &Integration,
        chat: Uuid,
        id: &str,
    ) -> Result<Option<(Uuid, TurnUpdate)>> {
        self.inspect_integration(integration, |tx, i| {
            if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) { return Ok(None); }
            let rows = tx.query("SELECT u.turn,u.id,u.text,u.recorded_at FROM host_updates u JOIN host_turns t ON t.id=u.turn WHERE u.id=$1 AND u.kind='progress' AND t.chat=$2 AND t.state='accepted' AND t.claim_generation=$3 AND t.claim_epoch=$4 AND t.claim_handle=$5 LIMIT 2", &[&id,&chat,&i.generation,&i.epoch,&&i.connection[..]])?;
            let [row] = rows.as_slice() else { return Ok(None); };
            Ok(Some((row.get(0),TurnUpdate {id:row.get(1), kind:UpdateKind::Progress,text:row.get(2),recorded_at:row.try_get(3)?,choices:Vec::new()})))
        })
    }

    /// The callback may update only the handler's transient approval mailbox; do not persist decisions.
    pub fn with_device_live_claim<T>(
        &mut self,
        scope: &DeviceScope,
        chat: Uuid,
        turn: Uuid,
        f: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        self.with_device(scope,|tx| {
            if tx.query_opt("SELECT 1 FROM host_turns t JOIN host_integration i ON i.singleton AND i.connection=t.claim_handle AND i.generation=t.claim_generation AND i.epoch=t.claim_epoch WHERE t.id=$1 AND t.chat=$2 AND t.state='accepted'", &[&turn,&chat])?.is_none() { return Err(Error::Unauthorized); }
            f()
        })
    }

    /// Fence each advertised or delivered approval against its exact accepted live turn.
    pub fn with_integration_live_claim<T>(
        &mut self,
        integration: &Integration,
        chat: Uuid,
        turn: Uuid,
        f: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        self.with_integration(integration, false, |tx, i| {
            if wire_active_claim(tx, i, turn, true)?.get::<_, Uuid>("chat") != chat {
                return Err(Error::Unauthorized);
            }
            f()
        })
    }

    pub fn claim_title(&mut self, integration: &Integration) -> Result<Option<TitleJob>> {
        self.with_integration(integration,false,|tx,i| {
            let time = now();
            tx.execute("UPDATE host_title_jobs SET state='done' WHERE state='claimed' AND deadline<=$1", &[&time])?;
            if tx.query_opt("SELECT 1 FROM host_title_jobs WHERE state='claimed'", &[])?.is_some() { return Ok(None); }
            let Some(row) = tx.query_opt("SELECT j.chat,j.opener FROM host_title_jobs j JOIN host_threads t ON t.id=j.chat WHERE j.state='pending' ORDER BY t.seq LIMIT 1", &[])? else { return Ok(None); };
            let chat: Uuid = row.get(0);
            let id = new_id()?;
            tx.execute("UPDATE host_title_jobs SET state='claimed',job_id=$1,generation=$2,epoch=$3,deadline=$4 WHERE chat=$5", &[&id,&i.generation,&i.epoch,&(time+20),&chat])?;
            Ok(Some(TitleJob { id, chat, text: row.get(1) }))
        })
    }

    pub fn finish_title(
        &mut self,
        integration: &Integration,
        job: Uuid,
        title: Option<&str>,
    ) -> Result<bool> {
        self.with_integration(integration,false,|tx,i| {
            let Some(row) = tx.query_opt("UPDATE host_title_jobs SET state='done' WHERE job_id=$1 AND generation=$2 AND epoch=$3 AND state='claimed' RETURNING chat,deadline", &[&job,&i.generation,&i.epoch])? else { return Ok(false); };
            if let Some(title) = title.filter(|t| !t.trim().is_empty() && t.chars().count() <= 80 && !t.chars().any(char::is_control)) && row.get::<_,i64>(1) > now() {
                tx.execute("UPDATE host_threads SET title=$1 WHERE id=$2", &[&title.trim(),&row.get::<_,Uuid>(0)])?;
                return Ok(true);
            }
            Ok(false)
        })
    }
}

pub(crate) fn active_claim(
    tx: &mut Transaction<'_>,
    integration: &Integration,
    turn: Uuid,
    claim: Uuid,
    accepted_only: bool,
) -> Result<Row> {
    let row = wire_active_claim(tx, integration, turn, accepted_only)?;
    if row.get::<_, Uuid>("claim_id") != claim {
        return Err(Error::Unauthorized);
    }
    Ok(row)
}
pub(crate) fn wire_active_claim(
    tx: &mut Transaction<'_>,
    integration: &Integration,
    turn: Uuid,
    accepted_only: bool,
) -> Result<Row> {
    let row = originating_claim(tx, integration, turn)?;
    match row.get::<_, &str>("state") {
        "accepted" => Ok(row),
        "reserved" if !accepted_only => Ok(row),
        _ => Err(Error::Unauthorized),
    }
}
fn originating_claim(
    tx: &mut Transaction<'_>,
    integration: &Integration,
    turn: Uuid,
) -> Result<Row> {
    tx.query_opt("SELECT chat,claim_id,state FROM host_turns WHERE id=$1 AND claim_generation=$2 AND claim_epoch=$3 AND claim_handle=$4", &[&turn,&integration.generation,&integration.epoch,&&integration.connection[..]])?.ok_or(Error::Unauthorized)
}
fn checked_directory(
    tx: &mut Transaction<'_>,
    integration: &Integration,
    chat: Uuid,
    turn: Uuid,
    row: &Row,
    capability: &str,
    command: DirectoryCommand<'_>,
) -> Result<DirectoryResult> {
    if capability.len() != 43
        || matches!(
            command,
            DirectoryCommand::List {
                include_archived: true,
                ..
            } | DirectoryCommand::MoveThread { .. }
        )
        || row.get::<_, Uuid>("chat") != chat
    {
        return Err(Error::Unauthorized);
    }
    let raw = URL_SAFE_NO_PAD
        .decode(capability)
        .map_err(|_| Error::Unauthorized)?;
    if !constant_eq(
        owner_capability(integration, chat, turn, row.get("claim_id"))?.as_ref(),
        &raw,
    ) {
        return Err(Error::Unauthorized);
    }
    directory(tx, command)
}
fn admit_turn(tx: &mut Transaction<'_>, turn: Uuid, state: &str, accepted: bool) -> Result<()> {
    match (state, accepted) {
        // An early final can win the race with admission. ACK without reopening the claim.
        ("answered", _) | ("accepted", true) | ("unknown" | "released", false) => Ok(()),
        ("reserved", _) => {
            tx.execute("UPDATE host_turns SET state=$1,revision=nextval('host_revision') WHERE id=$2 AND state='reserved'", &[&if accepted {"accepted"} else {"unknown"}, &turn])?;
            Ok(())
        }
        _ => Err(Error::Conflict("Claim is no longer awaiting admission")),
    }
}
fn add_update(
    tx: &mut Transaction<'_>,
    turn: Uuid,
    id: &str,
    kind: UpdateKind,
    text: &str,
) -> Result<()> {
    valid_delivery(text)?;
    if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
        return Err(Error::Invalid("Invalid update identifier"));
    }
    let kind = match kind {
        UpdateKind::Progress => "progress",
        UpdateKind::Commentary => "commentary",
    };
    if let Some(row) = tx.query_opt(
        "SELECT kind,text FROM host_updates WHERE turn=$1 AND id=$2",
        &[&turn, &id],
    )? {
        if row.get::<_, &str>(0) == kind && row.get::<_, &str>(1) == text {
            return Ok(());
        }
        return Err(Error::Conflict("Update identifier has different input"));
    }
    tx.execute(
        "INSERT INTO host_updates(turn,id,kind,text) VALUES($1,$2,$3,$4)",
        &[&turn, &id, &kind, &text],
    )?;
    tx.execute(
        "UPDATE host_turns SET revision=nextval('host_revision') WHERE id=$1",
        &[&turn],
    )?;
    Ok(())
}
fn commit_final(
    tx: &mut Transaction<'_>,
    chat: Uuid,
    turn: Uuid,
    claim: Option<Uuid>,
    generation: i64,
    handle: &[u8],
    text: &str,
) -> Result<bool> {
    let row = tx.query_opt("SELECT state,answer,claim_handle FROM host_turns WHERE chat=$1 AND id=$2 AND claim_generation=$3 AND ($4::uuid IS NULL OR claim_id=$4)", &[&chat,&turn,&generation,&claim])?.ok_or(Error::Unauthorized)?;
    if !row
        .get::<_, Option<Vec<u8>>>(2)
        .is_some_and(|v| constant_eq(handle, &v))
    {
        return Err(Error::Unauthorized);
    }
    if let Some(previous) = row.get::<_, Option<&str>>(1) {
        return if previous == text {
            Ok(false)
        } else {
            Err(Error::Conflict("Claim cannot accept this final"))
        };
    }
    if !matches!(
        row.get::<_, &str>(0),
        "reserved" | "accepted" | "unknown" | "released"
    ) {
        return Err(Error::Conflict("Claim cannot accept this final"));
    }
    tx.execute("UPDATE host_turns SET state=CASE WHEN state='released' THEN 'released' ELSE 'answered' END,answer=$1,answered_at=floor(extract(epoch FROM clock_timestamp()))::bigint,revision=nextval('host_revision') WHERE id=$2", &[&text,&turn])?;
    notify(tx, chat, turn, text)?;
    Ok(true)
}
fn temporary_title(text: &str) -> String {
    let title = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let title: String = title.chars().filter(|c| !c.is_control()).take(80).collect();
    if title.trim().is_empty() {
        "New thread".to_owned()
    } else {
        title
    }
}
fn valid_delivery(text: &str) -> Result<()> {
    if text.trim().is_empty() || text.contains('\0') || text.chars().count() > 65_536 {
        return Err(Error::Invalid("Invalid delivery text"));
    }
    Ok(())
}

// This process-only key seals authority to the current consumer and exact admitted claim.
fn owner_capability(
    integration: &Integration,
    chat: Uuid,
    turn: Uuid,
    claim: Uuid,
) -> Result<hmac::Tag> {
    static KEY: OnceLock<hmac::Key> = OnceLock::new();
    if KEY.get().is_none() {
        let _ = KEY.set(hmac::Key::new(hmac::HMAC_SHA256, &random::<32>()?));
    }
    let mut context = hmac::Context::with_key(KEY.get().ok_or(Error::Storage)?);
    context.update(b"rothcold-agent/host-store/owner-capability/v1\0");
    context.update(&integration.generation.to_be_bytes());
    context.update(&integration.epoch.to_be_bytes());
    context.update(&integration.connection);
    context.update(chat.as_bytes());
    context.update(turn.as_bytes());
    context.update(claim.as_bytes());
    Ok(context.sign())
}

fn receipt(tx: &mut Transaction<'_>, chat: Uuid, id: Uuid, fresh: bool) -> Result<Receipt> {
    let row = tx.query_one(
        "SELECT c.title,c.channel,t.sent_at FROM host_threads c JOIN host_turns t ON t.chat=c.id WHERE t.id=$1",
        &[&id],
    )?;
    Ok(Receipt {
        chat,
        id,
        fresh,
        title: row.get(0),
        channel: row.get(1),
        sent_at: row.try_get(2)?,
    })
}
