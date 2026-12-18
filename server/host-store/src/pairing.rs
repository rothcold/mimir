use crate::{
    AccountId, DeviceScope, Error, Result, Store,
    auth::{hash, now},
    integration::{Integration, change_grant, verifier},
    new_id, random,
    workspaces::directory_lock,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use postgres::Transaction;
use rothcold_noise_protocol::{
    Key,
    v1::{AgentPairDecision, AgentPairProgress, AgentPresence, KnowledgePairChoice},
};
use std::net::IpAddr;
use uuid::Uuid;

pub const TTL: i64 = 600;
pub const INTERVAL: i64 = 5;
const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const PAIR_MISSING: Error = Error::Missing;
const CHANGED: Error = Error::Conflict("Agent connection changed; check the request again");

pub struct PairStart {
    pub device_code: String,
    pub user_code: String,
}

pub enum PairPoll {
    Pending,
    Denied,
    Expired,
    Consumed,
    Approved(String),
}

pub struct PairPreview {
    pub instance_name: String,
    pub expires_at: i64,
    pub workspace: String,
    pub replacing: bool,
    pub generation: String,
}

pub struct AgentConnection {
    pub generation: String,
    pub bound: bool,
    pub instance_name: Option<String>,
    pub last_seen: Option<i64>,
    pub presence: AgentPresence,
    pub source_ip: Option<IpAddr>,
}

impl Store {
    pub fn install_pairing_schema(&mut self) -> Result<()> {
        self.control(|tx| {
            directory_lock(tx)?;
            if schema_present(tx)? {
                if tx
                    .query_one(
                        "SELECT version FROM rothcold_host.agent_pairing_version",
                        &[],
                    )?
                    .get::<_, i32>(0)
                    != 1
                {
                    return Err(Error::Conflict("Unsupported agent pairing schema"));
                }
            } else {
                tx.batch_execute(include_str!("../pairing/001.sql"))?;
            }
            tx.batch_execute(include_str!("../pairing/002.sql"))?;
            Ok(())
        })?;
        self.pairing = true;
        Ok(())
    }

    fn pairing_enabled(&self) -> Result<()> {
        if self.pairing {
            Ok(())
        } else {
            Err(Error::Unauthorized)
        }
    }

    pub fn rate_pair_connector(&mut self, source: IpAddr, start: bool) -> Result<()> {
        self.pairing_enabled()?;
        let operation = if start { "start" } else { "poll" };
        let source =
            URL_SAFE_NO_PAD.encode(hash(b"pairing-source", &[source.to_string().as_bytes()]));
        self.pair_limit(
            operation,
            &source,
            if start { 16 } else { 240 },
            if start { 160 } else { 4800 },
        )
    }

    fn pair_limit(
        &mut self,
        operation: &str,
        source: &str,
        per_source: i32,
        total: i32,
    ) -> Result<()> {
        self.control(|tx| {
            tx.query_one("SELECT pg_advisory_xact_lock($1)", &[&match operation { "start" => 41351329266232511_i64, "poll" => 41351329266232512, _ => 41351329266232513 }])?;
            let time = now();
            tx.execute("DELETE FROM rothcold_host.agent_pair_limits WHERE expires_at<=$1 AND bucket LIKE $2", &[&time, &format!("{operation}:%")])?;
            if !charge(tx, &format!("{operation}:source:{source}"), time, per_source)?
                || !charge(tx, &format!("{operation}:global"), time, total)?
            {
                return Err(Error::RateLimited);
            }
            Ok(())
        })
    }

    pub fn start_pair(&mut self, name: &str) -> Result<PairStart> {
        self.start_or_replace_pair(name, None)
    }

    pub fn start_or_replace_pair(
        &mut self,
        name: &str,
        previous_device: Option<&str>,
    ) -> Result<PairStart> {
        self.pairing_enabled()?;
        let previous = previous_device
            .map(|v| verifier(b"pairing-device", v))
            .transpose()?;
        let name = name.trim();
        if name.is_empty()
            || name.chars().count() > 80
            || name.chars().any(|c| {
                c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
        {
            return Err(Error::Invalid("Invalid agent instance name"));
        }
        self.control(|tx| {
            // Serialize the capacity check independently of account and device transactions.
            tx.query_one("SELECT pg_advisory_xact_lock(41351329266232510)", &[])?;
            let time = now();
            tx.execute("DELETE FROM rothcold_host.agent_pairs WHERE expires_at<=$1", &[&(time - 3600)])?;
            if let Some(previous) = previous {
                // Serialize with poll/approval/activation. Never rotate an activated grant, even
                // if the activation response has not yet reached Hermes. A retained expired row
                // lets a later deliberate retry recover from a lost replacement response.
                let row = tx.query_opt("SELECT id,status FROM rothcold_host.agent_pairs WHERE device_verifier=$1 FOR UPDATE", &[&&previous[..]])?.ok_or(Error::Unauthorized)?;
                if row.get::<_, &str>(1) == "activated" { return Err(CHANGED); }
                let id: Uuid = row.get(0);
                tx.execute("DELETE FROM rothcold_host.agent_pair_previews WHERE pair=$1", &[&id])?;
                tx.execute("UPDATE rothcold_host.agent_pairs SET expires_at=LEAST(expires_at,$2), status=CASE WHEN account IS NULL THEN 'pending' ELSE 'superseded' END, candidate_verifier=NULL WHERE id=$1", &[&id,&time])?;
            }
            let count: i64 = tx.query_one("SELECT count(*) FROM rothcold_host.agent_pairs WHERE expires_at>$1 AND status IN ('pending','approved','claimed')", &[&time])?.get(0);
            if count >= 512 { return Err(Error::RateLimited); }
            for _ in 0..4 {
                let user_code = make_code()?;
                let raw = random::<32>()?;
                let device = hash(b"pairing-device", &[&raw]);
                if tx.execute("INSERT INTO rothcold_host.agent_pairs (id,code_verifier,device_verifier,instance_name,expires_at,next_poll) VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT DO NOTHING", &[&new_id()?, &&code_verifier(&user_code)?[..], &&device[..], &name, &(time+TTL), &(time+INTERVAL)])? == 1 {
                    return Ok(PairStart { device_code: URL_SAFE_NO_PAD.encode(raw), user_code });
                }
            }
            Err(Error::Storage)
        })
    }

    pub fn poll_pair(&mut self, device_code: &str) -> Result<PairPoll> {
        self.pairing_enabled()?;
        let device = verifier(b"pairing-device", device_code)?;
        self.control(|tx| {
            let Some(row) = tx.query_opt("SELECT id,status,expires_at,next_poll,poll_interval FROM rothcold_host.agent_pairs WHERE device_verifier=$1 FOR UPDATE", &[&&device[..]])? else { return Ok(Some(PairPoll::Expired)); };
            let time = now();
            let id: Uuid = row.get(0);
            if row.get::<_, i64>(2) <= time { return Ok(Some(PairPoll::Expired)); }
            let mut interval: i64 = row.get(4);
            if row.get::<_, i64>(3) > time {
                interval = (interval + INTERVAL).min(60);
                tx.execute("UPDATE rothcold_host.agent_pairs SET next_poll=$2,poll_interval=$3 WHERE id=$1", &[&id, &(time+interval), &interval])?;
                return Ok(None);
            }
            tx.execute("UPDATE rothcold_host.agent_pairs SET next_poll=$2 WHERE id=$1", &[&id, &(time+interval)])?;
            Ok(Some(match row.get::<_, &str>(1) {
                "pending" => PairPoll::Pending,
                "denied" | "superseded" => PairPoll::Denied,
                "claimed" | "activated" => PairPoll::Consumed,
                "approved" => {
                    let raw = random::<32>()?;
                    let candidate = hash(b"integration-token", &[&raw]);
                    tx.execute("UPDATE rothcold_host.agent_pairs SET status='claimed',candidate_verifier=$2 WHERE id=$1", &[&id, &&candidate[..]])?;
                    PairPoll::Approved(URL_SAFE_NO_PAD.encode(raw))
                }
                _ => return Err(Error::Storage),
            }))
        })?.ok_or(Error::RateLimited)
    }

    pub fn pair_preview(&mut self, scope: &DeviceScope, code: &str) -> Result<PairPreview> {
        self.pairing_enabled()?;
        self.check_device(scope)?;
        self.pair_limit("preview", &scope.account().as_uuid().to_string(), 12, 400)?;
        let code = code_verifier(code)?;
        self.with_device(scope, |tx| {
            let row = tx.query_opt("SELECT id,instance_name,expires_at FROM rothcold_host.agent_pairs WHERE code_verifier=$1 AND status='pending' AND expires_at>$2 FOR UPDATE", &[&&code[..], &now()])?.ok_or(PAIR_MISSING)?;
            let pair: Uuid = row.get(0);
            let (generation, bound, _) = grant_state(tx)?;
            let account = scope.account().as_uuid();
            let ticket: Uuid = tx.query_one("INSERT INTO rothcold_host.agent_pair_previews (pair,account,device,generation,ticket) VALUES ($1,$2,$3,$4,$5) ON CONFLICT(pair,account,device) DO UPDATE SET ticket=CASE WHEN agent_pair_previews.generation=EXCLUDED.generation THEN agent_pair_previews.ticket ELSE EXCLUDED.ticket END,generation=EXCLUDED.generation RETURNING ticket", &[&pair, &account, &scope.id, &generation, &new_id()?])?.get(0);
            let workspace = tx.query_one("SELECT username FROM host_account WHERE singleton", &[])?.get(0);
            Ok(PairPreview { instance_name: row.get(1), expires_at: row.get(2), workspace, replacing: bound, generation: ticket.to_string() })
        })
    }

    pub fn pair_decide(
        &mut self,
        scope: &DeviceScope,
        code: &str,
        ticket: &str,
        decision: AgentPairDecision,
    ) -> Result<()> {
        self.pair_decide_with_library(scope, code, ticket, decision, None)
    }

    /// With the knowledge base on, an approval must name the Agent library: a new empty one or
    /// an existing one. The choice binds only when this grant activates; cancellation, expiry
    /// or a failed activation leave the current binding unchanged.
    pub fn pair_decide_with_library(
        &mut self,
        scope: &DeviceScope,
        code: &str,
        ticket: &str,
        decision: AgentPairDecision,
        library: Option<&KnowledgePairChoice>,
    ) -> Result<()> {
        self.pairing_enabled()?;
        let knowledge = self.knowledge;
        match (knowledge, decision, library) {
            (true, AgentPairDecision::Allow, None) => {
                return Err(Error::Invalid("Choose a knowledge library for this Agent"));
            }
            (false, _, Some(_)) => return Err(Error::Invalid("Knowledge base is not enabled")),
            _ => (),
        }
        let code = code_verifier(code)?;
        let ticket = Uuid::parse_str(ticket).map_err(|_| CHANGED)?;
        self.with_device(scope, |tx| {
            let account = scope.account().as_uuid();
            let generation = grant_state(tx)?.0;
            let pair: Uuid = tx.query_opt("SELECT p.id FROM rothcold_host.agent_pairs p JOIN rothcold_host.agent_pair_previews v ON v.pair=p.id WHERE p.code_verifier=$1 AND v.account=$2 AND v.device=$3 AND v.ticket=$4 AND v.generation=$5 AND p.status='pending' AND p.expires_at>$6 FOR UPDATE OF p", &[&&code[..], &account, &scope.id, &ticket, &generation, &now()])?.ok_or(CHANGED)?.get(0);
            let status = match decision { AgentPairDecision::Allow => "approved", AgentPairDecision::Deny => "denied" };
            tx.execute("UPDATE rothcold_host.agent_pairs SET status=$2,account=$3,observed_generation=$4,approving_device=$5 WHERE id=$1", &[&pair, &status, &account, &generation, &scope.id])?;
            if let (AgentPairDecision::Allow, Some(choice)) = (decision, library) {
                crate::knowledge::agent::record_pair_choice(tx, pair, choice)?;
            }
            Ok(())
        })
    }

    pub fn pair_cancel(&mut self, scope: &DeviceScope, code: &str) -> Result<()> {
        self.pairing_enabled()?;
        let code = code_verifier(code)?;
        self.with_device(scope, |tx| {
            let account = scope.account().as_uuid();
            let generation = grant_state(tx)?.0;
            if tx.execute("UPDATE rothcold_host.agent_pairs p SET status='denied',account=$2,candidate_verifier=NULL WHERE p.code_verifier=$1 AND p.expires_at>$4 AND ((p.account=$2 AND p.status IN ('approved','claimed','denied')) OR (p.status='pending' AND EXISTS (SELECT 1 FROM rothcold_host.agent_pair_previews v WHERE v.pair=p.id AND v.account=$2 AND v.device=$3 AND v.generation=$5)))", &[&&code[..], &account, &scope.id, &now(), &generation])? != 1 {
                return Err(CHANGED);
            }
            Ok(())
        })
    }

    pub fn pair_progress(&mut self, scope: &DeviceScope, code: &str) -> Result<AgentPairProgress> {
        self.pairing_enabled()?;
        let code = code_verifier(code)?;
        self.with_device(scope, |tx| {
            let account = scope.account().as_uuid();
            let row = tx.query_opt("SELECT p.status,p.expires_at,COALESCE(p.observed_generation,v.generation) FROM rothcold_host.agent_pairs p LEFT JOIN rothcold_host.agent_pair_previews v ON v.pair=p.id AND v.account=$2 AND v.device=$3 WHERE p.code_verifier=$1 AND (p.account=$2 OR (p.status='pending' AND v.ticket IS NOT NULL))", &[&&code[..], &account, &scope.id])?.ok_or(PAIR_MISSING)?;
            let generation = row.get::<_, Option<i64>>(2);
            let current_grant = grant_state(tx)?.0;
            let progress = match row.get::<_, &str>(0) {
                "denied" => AgentPairProgress::Denied,
                "superseded" => AgentPairProgress::Superseded,
                _ if generation != Some(current_grant) => AgentPairProgress::Superseded,
                "activated" => {
                    let current = tx.query_opt("SELECT 1 FROM host_integration i JOIN rothcold_host.agent_pair_connections c ON c.account=$1 AND c.generation=i.generation WHERE i.singleton AND i.generation=$2 AND i.connection IS NOT NULL AND c.ready_epoch=i.epoch", &[&account, &row.get::<_, Option<i64>>(2)])?;
                    if current.is_some() { AgentPairProgress::Connected } else { AgentPairProgress::Connecting }
                }
                _ if row.get::<_, i64>(1) <= now() => AgentPairProgress::Expired,
                _ => AgentPairProgress::Waiting,
            };
            Ok(progress)
        })
    }

    pub fn agent_connection(&mut self, scope: &DeviceScope) -> Result<AgentConnection> {
        self.pairing_enabled()?;
        self.with_device(scope, |tx| {
            let time = now();
            let row = tx.query_one(
                "SELECT i.generation, i.verifier IS NOT NULL AS bound, i.last_seen, i.consumer_seen,
                        NULLIF(c.instance_name,'') AS name, c.polled_at, i.connection IS NOT NULL AS consumer,
                        COALESCE(c.ready_epoch=i.epoch,false) AS ready,
                        CASE WHEN c.ready_epoch=i.epoch THEN c.source_ip END AS ip,
                        EXISTS (SELECT 1 FROM rothcold_host.agent_pairs p JOIN host_devices d ON d.id=p.approving_device
                                WHERE p.account=$1 AND p.observed_generation=i.generation AND d.expires_at>$2
                                  AND p.status IN ('approved','claimed') AND p.expires_at>$2) AS waiting
                   FROM host_integration i LEFT JOIN rothcold_host.agent_pair_connections c
                     ON c.account=$1 AND c.generation=i.generation WHERE i.singleton",
                &[&scope.account().as_uuid(), &time],
            )?;
            let bound = row.get("bound");
            let recent = |key| row.get::<_, Option<i64>>(key).is_some_and(|at| at >= time - 30);
            let presence = match (bound, row.get("consumer"), row.get("ready")) {
                (false, _, _) if row.get("waiting") => AgentPresence::Waiting,
                (false, _, _) => AgentPresence::Disconnected,
                (true, true, true) if recent("polled_at") => AgentPresence::Connected,
                (true, true, false) if recent("consumer_seen") => AgentPresence::Connecting,
                _ => AgentPresence::Offline,
            };
            Ok(AgentConnection { generation: management_generation(scope, row.get("generation")), bound,
                instance_name: row.get("name"), last_seen: row.get("last_seen"), presence, source_ip: row.get("ip") })
        })
    }

    pub fn agent_disconnect(&mut self, scope: &DeviceScope, generation: &str) -> Result<()> {
        self.pairing_enabled()?;
        self.with_device(scope, |tx| {
            if generation != management_generation(scope, grant_state(tx)?.0) {
                return Err(CHANGED);
            }
            change_grant(tx, scope.account(), None)
        })
    }
}

fn management_generation(scope: &DeviceScope, generation: i64) -> String {
    URL_SAFE_NO_PAD.encode(hash(
        b"agent-management-generation",
        &[
            scope.account().as_uuid().as_bytes(),
            scope.id.as_bytes(),
            &generation.to_be_bytes(),
        ],
    ))
}

fn charge(tx: &mut Transaction<'_>, bucket: &str, time: i64, capacity: i32) -> Result<bool> {
    Ok(tx.query_opt("INSERT INTO rothcold_host.agent_pair_limits VALUES ($1,$2,1) ON CONFLICT(bucket) DO UPDATE SET attempts=agent_pair_limits.attempts+1 WHERE agent_pair_limits.attempts<$3 RETURNING attempts", &[&bucket, &(time+60), &capacity])?.is_some())
}

fn make_code() -> Result<String> {
    let raw = random::<8>()?;
    let mut code = String::with_capacity(9);
    for (i, byte) in raw.into_iter().enumerate() {
        if i == 4 {
            code.push('-');
        }
        code.push(char::from(ALPHABET[usize::from(byte & 31)]));
    }
    Ok(code)
}

fn code_verifier(code: &str) -> Result<Key> {
    if code.len() != 9
        || code.bytes().enumerate().any(|(i, b)| {
            if i == 4 {
                b != b'-'
            } else {
                !ALPHABET.contains(&b)
            }
        })
    {
        return Err(PAIR_MISSING);
    }
    Ok(hash(b"pairing-user-code", &[code.as_bytes()]))
}

fn schema_present(tx: &mut Transaction<'_>) -> Result<bool> {
    Ok(tx
        .query_one(
            "SELECT to_regclass('rothcold_host.agent_pairing_version') IS NOT NULL",
            &[],
        )?
        .get(0))
}

fn grant_state(tx: &mut Transaction<'_>) -> Result<(i64, bool, Option<i64>)> {
    let row = tx.query_one(
        "SELECT generation,verifier IS NOT NULL,last_seen FROM host_integration WHERE singleton",
        &[],
    )?;
    Ok((row.get(0), row.get(1), row.get(2)))
}

pub(crate) fn invalidate_pairs(tx: &mut Transaction<'_>, account: AccountId) -> Result<()> {
    if schema_present(tx)? {
        let account = account.as_uuid();
        tx.execute("UPDATE rothcold_host.agent_pairs SET status='superseded',candidate_verifier=NULL WHERE account=$1 AND status IN ('approved','claimed','activated')", &[&account])?;
        tx.execute(
            "DELETE FROM rothcold_host.agent_pair_connections WHERE account=$1",
            &[&account],
        )?;
    }
    Ok(())
}

pub(crate) fn candidate_account(
    tx: &mut Transaction<'_>,
    token: &Key,
) -> Result<Option<AccountId>> {
    Ok(tx.query_opt("SELECT account FROM rothcold_host.agent_pairs WHERE candidate_verifier=$1 AND status='claimed'", &[&&token[..]])?.map(|r| AccountId::from_database(r.get(0))))
}

pub(crate) fn activate_candidate(
    tx: &mut Transaction<'_>,
    account: AccountId,
    token: &Key,
    knowledge: bool,
) -> Result<()> {
    let time = now();
    let account_uuid = account.as_uuid();
    let (generation, _, _) = grant_state(tx)?;
    let row = tx.query_opt("SELECT p.id,p.instance_name FROM rothcold_host.agent_pairs p JOIN host_devices d ON d.id=p.approving_device AND d.expires_at>$4 WHERE p.candidate_verifier=$1 AND p.account=$2 AND p.status='claimed' AND p.observed_generation=$3 AND p.expires_at>$4 FOR UPDATE OF p", &[&&token[..], &account_uuid, &generation, &time])?.ok_or(Error::Unauthorized)?;
    let id: Uuid = row.get(0);
    let name: &str = row.get(1);
    change_grant(tx, account, Some(token))?;
    let generation = grant_state(tx)?.0;
    tx.execute("UPDATE rothcold_host.agent_pairs SET status='activated',observed_generation=$2 WHERE id=$1", &[&id, &generation])?;
    tx.execute("INSERT INTO rothcold_host.agent_pair_connections (account,generation,instance_name) VALUES ($1,$2,$3)", &[&account_uuid, &generation, &name])?;
    crate::knowledge::agent::apply_pair_choice(tx, id, generation, name, knowledge)?;
    Ok(())
}

pub(crate) fn ready(tx: &mut Transaction<'_>, integration: &Integration) -> Result<()> {
    // Only the successful normal claim transaction can publish presence. A manual grant has no pairing label.
    tx.execute(
        "INSERT INTO rothcold_host.agent_pair_connections AS c
             (account,generation,instance_name,ready_epoch,polled_at,source_ip) VALUES ($1,$2,'',$3,$4,$5)
         ON CONFLICT (account) DO UPDATE SET ready_epoch=EXCLUDED.ready_epoch,
             polled_at=EXCLUDED.polled_at, source_ip=EXCLUDED.source_ip
         WHERE c.generation=EXCLUDED.generation AND (c.ready_epoch,c.polled_at,c.source_ip)
             IS DISTINCT FROM (EXCLUDED.ready_epoch,EXCLUDED.polled_at,EXCLUDED.source_ip)",
        &[&integration.account().as_uuid(), &integration.generation, &integration.epoch, &now(), &integration.source_ip],
    )?;
    Ok(())
}
