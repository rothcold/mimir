//! Pairing runs in caller-owned transactions. Start and poll have no workspace;
//! only an authenticated device decision can place a candidate in an account.
use super::{
    CHANGED, INVALID, agent,
    db::{Db, decode, encode, id, next, one},
    ensure_idle, exists, insert_agent, interrupt, routable, save_agent, short, supported,
    validate_profile,
};
use crate::{Error, Result, random};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::digest::{SHA256, digest as hash};
use rothcold_noise_protocol::v1::{
    AgentPairProgress as Progress,
    multi_agent::{
        Agent, Backend, Command, Feature, MAX_AGENTS, PairPreview, Profile, Response, Status,
        runtime,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const TTL: u32 = 600;
const INTERVAL: u32 = 5;

// Only static identifiers and casts differ. All values are bound as text by Db.
fn sql(hosted: bool, statement: &str) -> String {
    if hosted {
        statement
            .replace("{pairs}", "rothcold_host.ma_pairs")
            .replace("{routes}", "rothcold_host.ma_routes")
            .replace("{account}", "CAST(? AS UUID)")
            .replace("{lock}", "FOR UPDATE")
    } else {
        statement
            .replace("{pairs}", "ma_pairs")
            .replace("{routes}", "ma_routes")
            .replace("{account}", "?")
            .replace("{lock}", "")
    }
}

pub fn digest(value: &str) -> String {
    URL_SAFE_NO_PAD.encode(hash(&SHA256, value.as_bytes()))
}

fn secret() -> Result<String> {
    Ok(URL_SAFE_NO_PAD.encode(random::<32>()?))
}

fn verifier(value: &str) -> Result<String> {
    if value.len() != 43 || URL_SAFE_NO_PAD.decode(value).is_err() {
        return Err(Error::Unauthorized);
    }
    Ok(digest(value))
}

fn user_code() -> Result<String> {
    let mut code = String::with_capacity(9);
    for byte in random::<8>()? {
        if code.len() == 4 {
            code.push('-');
        }
        code.push(ALPHABET[usize::from(byte & 31)] as char);
    }
    Ok(code)
}

fn check_features(features: &[Feature], ceiling: &[Feature]) -> Result<()> {
    if !features.contains(&Feature::Chat)
        || features.iter().enumerate().any(|(i, f)| {
            *f == Feature::Unknown || features[..i].contains(f) || !ceiling.contains(f)
        })
    {
        return Err(INVALID);
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Pair {
    backend: Backend,
    host: String,
    features: Vec<Feature>,
    expires_at: i64,
    next_poll: i64,
    previews: HashMap<String, String>,
    approval: Option<Approval>,
}

#[derive(Serialize, Deserialize)]
struct Approval {
    device: String,
    agent: String,
    action: Action,
}

#[derive(Serialize, Deserialize)]
enum Action {
    Add(Profile),
    Replace { generation: String },
}

pub fn start(
    db: &mut impl Db,
    hosted: bool,
    request: runtime::PairStart,
    now: i64,
) -> Result<runtime::Started> {
    let host = request.host.trim();
    if !supported().contains(&request.backend)
        || !short(host, 80)
        || host
            .chars()
            .any(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        return Err(INVALID);
    }
    check_features(&request.features, &request.features)?;
    if hosted {
        // Serialize the global capacity check independently of the workspace locks.
        db.query(
            "SELECT 'locked' FROM pg_advisory_xact_lock(41351329266232514)",
            &[],
        )?;
    }
    db.execute(
        &sql(
            hosted,
            "DELETE FROM {pairs} WHERE expires<=CAST(? AS BIGINT)",
        ),
        &[&(now - 3600).to_string()],
    )?;
    if exists(
        db,
        &sql(
            hosted,
            "SELECT 'full' FROM {pairs} WHERE expires>CAST(? AS BIGINT) AND state IN ('pending','approved','claimed') LIMIT 1 OFFSET 511",
        ),
        &[&now.to_string()],
    )? {
        return Err(Error::RateLimited);
    }
    let pair = Pair {
        backend: request.backend,
        host: host.to_owned(),
        features: request.features,
        expires_at: now + i64::from(TTL),
        next_poll: now + i64::from(INTERVAL),
        previews: HashMap::new(),
        approval: None,
    };
    for _ in 0..4 {
        let user_code = user_code()?;
        let device_code = secret()?;
        if db.execute(&sql(hosted, "INSERT INTO {pairs}(code,verifier,expires,state,payload) VALUES(?,?,CAST(? AS BIGINT),'pending',?) ON CONFLICT DO NOTHING"),
            &[&digest(&user_code), &digest(&device_code), &pair.expires_at.to_string(), &encode(&pair)?])? == 1 {
            return Ok(runtime::Started {user_code, device_code, expires_in: TTL, interval: INTERVAL});
        }
    }
    Err(Error::Storage)
}

pub fn poll(db: &mut impl Db, hosted: bool, device_code: &str, now: i64) -> Result<runtime::Poll> {
    use runtime::Poll;
    let key = verifier(device_code)?;
    let Some(state) = one(
        db,
        &sql(
            hosted,
            "SELECT state FROM {pairs} WHERE verifier=? AND expires>CAST(? AS BIGINT) {lock}",
        ),
        &[&key, &now.to_string()],
    )?
    else {
        return Ok(Poll::Expired);
    };
    match state.as_str() {
        "denied" | "superseded" => return Ok(Poll::Denied),
        "claimed" | "activated" => return Ok(Poll::Consumed),
        "pending" | "approved" => (),
        _ => return Err(Error::Storage),
    }
    let mut pair: Pair = decode(
        &one(
            db,
            &sql(hosted, "SELECT payload FROM {pairs} WHERE verifier=?"),
            &[&key],
        )?
        .ok_or(Error::Storage)?,
    )?;
    if now < pair.next_poll {
        return Err(Error::RateLimited);
    }
    if state == "pending" {
        pair.next_poll = now + i64::from(INTERVAL);
        db.execute(
            &sql(hosted, "UPDATE {pairs} SET payload=? WHERE verifier=?"),
            &[&encode(&pair)?, &key],
        )?;
        return Ok(Poll::Pending);
    }
    let integration_token = secret()?;
    if db.execute(
        &sql(
            hosted,
            "UPDATE {pairs} SET state='claimed',candidate=? WHERE verifier=? AND state='approved'",
        ),
        &[&digest(&integration_token), &key],
    )? != 1
    {
        return Err(CHANGED);
    }
    Ok(Poll::Approved { integration_token })
}

// Failed requests roll their database transaction back. Account and global
// attempt counters therefore live outside it, bounded by the global allowance.
#[derive(Default)]
struct PreviewLimits {
    until: i64,
    total: usize,
    accounts: HashMap<String, usize>,
}

fn charge_preview(account: &str, now: i64) -> Result<()> {
    static LIMITS: LazyLock<Mutex<PreviewLimits>> = LazyLock::new(Mutex::default);
    let mut limits = LIMITS.lock().map_err(|_| Error::Storage)?;
    if now >= limits.until {
        *limits = PreviewLimits {
            until: now + 60,
            ..Default::default()
        };
    }
    if limits.total >= 400 || limits.accounts.get(account).is_some_and(|n| *n >= 12) {
        return Err(Error::RateLimited);
    }
    *limits.accounts.entry(account.to_owned()).or_default() += 1;
    limits.total += 1;
    Ok(())
}

fn check_add(db: &mut impl Db, profile: &Profile) -> Result<()> {
    validate_profile(profile)?;
    if exists(
        db,
        "SELECT id FROM ma_agents WHERE username_key=?",
        &[&profile.username.to_ascii_lowercase()],
    )? {
        return Err(Error::Conflict("Username already taken."));
    }
    if exists(
        db,
        "SELECT id FROM ma_agents WHERE username_key IS NOT NULL LIMIT 1 OFFSET CAST(? AS BIGINT)",
        &[&(MAX_AGENTS - 1).to_string()],
    )? {
        return Err(Error::Limit);
    }
    Ok(())
}

fn check_replace(db: &mut impl Db, target: &str, generation: &str) -> Result<Agent> {
    let current = agent(db, target)?;
    if current.status != Status::Active || current.generation != generation {
        return Err(CHANGED);
    }
    ensure_idle(db, target, None)?;
    Ok(current)
}

pub fn device(
    db: &mut impl Db,
    account: &str,
    device_id: &str,
    command: Command,
    now: i64,
) -> Result<Response> {
    let hosted = account != "local";
    let scope = digest(&format!("{account}:{device_id}"));
    let code = match &command {
        Command::PairPreview { code } => {
            charge_preview(account, now)?;
            code
        }
        Command::PairDecide { code, .. } => code,
        Command::PairProgress { code } => return progress(db, account, &scope, &digest(code), now),
        _ => return Err(INVALID),
    };
    let key = digest(code);
    let mut pair: Pair = decode(&one(db, &sql(hosted, "SELECT payload FROM {pairs} WHERE code=? AND state='pending' AND expires>CAST(? AS BIGINT) {lock}"),
        &[&key, &now.to_string()])?.ok_or(Error::Missing)?)?;
    if !supported().contains(&pair.backend) {
        return Err(INVALID);
    }
    match command {
        Command::PairPreview { code } => {
            if pair.previews.len() >= 16 && !pair.previews.contains_key(&scope) {
                return Err(Error::RateLimited);
            }
            let revision = secret()?;
            pair.previews.insert(scope, digest(&revision));
            db.execute(
                &sql(hosted, "UPDATE {pairs} SET payload=? WHERE code=?"),
                &[&encode(&pair)?, &key],
            )?;
            Ok(Response::PairPreview {
                preview: PairPreview {
                    code,
                    backend: pair.backend,
                    host: pair.host,
                    features: pair.features,
                    expires_at: pair.expires_at,
                    revision,
                },
            })
        }
        Command::PairDecide {
            revision,
            allow,
            target,
            generation,
            profile,
            ..
        } => {
            if pair.previews.get(&scope) != Some(&digest(&revision)) {
                return Err(Error::Missing);
            }
            pair.previews.clear();
            if !allow {
                db.execute(&sql(hosted, "UPDATE {pairs} SET payload='',account={account},state='denied' WHERE code=?"), &[account, &key])?;
                return Ok(Response::Ok);
            }
            let (agent, action) = match (target, generation, profile) {
                (Some(target), Some(generation), None) => {
                    check_replace(db, &target, &generation)?;
                    (target, Action::Replace { generation })
                }
                (None, None, Some(profile)) => {
                    check_add(db, &profile)?;
                    if let Some(avatar) = &profile.avatar {
                        db.check_avatar(avatar)?;
                    }
                    (id()?, Action::Add(profile))
                }
                _ => return Err(INVALID),
            };
            let generation = match &action {
                Action::Replace { generation } => generation.clone(),
                Action::Add(_) => String::new(),
            };
            pair.approval = Some(Approval {
                device: device_id.to_owned(),
                agent: agent.clone(),
                action,
            });
            if db.execute(&sql(hosted, "UPDATE {pairs} SET account={account},target=?,generation=?,state='approved',payload=? WHERE code=? AND state='pending'"),
                &[account, &agent, &generation, &encode(&pair)?, &key])? != 1 { return Err(CHANGED); }
            Ok(Response::Ok)
        }
        _ => Err(INVALID),
    }
}

fn progress(db: &mut impl Db, account: &str, scope: &str, key: &str, now: i64) -> Result<Response> {
    let hosted = account != "local";
    let state = one(db, &sql(hosted, "SELECT state FROM {pairs} WHERE code=? AND (account={account} OR state='pending') {lock}"), &[key, account])?.ok_or(Error::Missing)?;
    let status = match state.as_str() {
        "denied" => Progress::Denied,
        "superseded" => Progress::Superseded,
        "activated" => {
            let seen = one(db, &sql(hosted, "SELECT CASE WHEN a.seen>=CAST(? AS BIGINT) THEN 'yes' ELSE 'no' END
                FROM {pairs} p JOIN ma_bindings b ON b.agent=p.target AND b.generation=p.generation
                JOIN ma_agents a ON a.id=b.agent AND a.generation=b.generation WHERE p.code=? AND p.account={account}"),
                &[&(now-45).to_string(),key,account])?;
            match seen.as_deref() {
                Some("yes") => Progress::Connected,
                Some(_) => Progress::Connecting,
                None => Progress::Superseded,
            }
        }
        "pending" | "approved" | "claimed" => {
            let pair: Pair = decode(
                &one(
                    db,
                    &sql(hosted, "SELECT payload FROM {pairs} WHERE code=?"),
                    &[key],
                )?
                .ok_or(Error::Missing)?,
            )?;
            if state == "pending" && !pair.previews.contains_key(scope) {
                return Err(Error::Missing);
            }
            if now >= pair.expires_at {
                Progress::Expired
            } else if state == "pending" {
                Progress::Waiting
            } else {
                Progress::Connecting
            }
        }
        _ => return Err(Error::Storage),
    };
    Ok(Response::PairProgress { status })
}

pub(super) fn imported_key(value: &[u8]) -> String {
    format!("import:{}", URL_SAFE_NO_PAD.encode(value))
}

fn previous_key(bearer: &str) -> Result<String> {
    Ok(imported_key(&crate::integration::verifier(
        b"integration-token",
        bearer,
    )?))
}

/// Routing hint only. Connect and every authenticated call recheck their own
/// authority in the selected workspace under its writer lock.
pub fn lookup(db: &mut impl Db, hosted: bool, bearer: &str) -> Result<String> {
    let key = verifier(bearer)?;
    one(db, &sql(hosted, "SELECT CAST(account AS TEXT) FROM {routes} WHERE verifier IN (?,?) UNION ALL
        SELECT CAST(account AS TEXT) FROM {pairs} WHERE candidate=? AND state='claimed' AND account IS NOT NULL AND expires>CAST(? AS BIGINT)"),
        &[&key, &previous_key(bearer)?, &key, &crate::auth::now().to_string()])?.ok_or(Error::Unauthorized)
}

pub(super) fn active(db: &mut impl Db, account: &str, key: &str) -> Result<Option<Agent>> {
    let Some(target) = one(db, &sql(account != "local", "SELECT b.agent FROM ma_bindings b
        JOIN {routes} r ON r.verifier=b.verifier AND r.agent=b.agent AND r.generation=b.generation
        JOIN ma_agents a ON a.id=b.agent AND a.generation=b.generation WHERE r.account={account} AND b.verifier=?"),
        &[account, key])? else {return Ok(None)};
    let a = agent(db, &target)?;
    if !routable(&a) || !a.backend.is_some_and(|kind| supported().contains(&kind)) {
        return Err(Error::Unauthorized);
    }
    Ok(Some(a))
}

/// A standalone sender can neither activate a candidate nor replace the poller's lease.
pub(super) fn push_connect(
    db: &mut impl Db,
    account: &str,
    bearer: &str,
    now: i64,
) -> Result<runtime::Answer> {
    let key = verifier(bearer)?;
    let a = active(db, account, &key)?.ok_or(Error::Unauthorized)?;
    if !a.features.contains(&Feature::Push) {
        return Err(Error::Unauthorized);
    }
    let connection = secret()?;
    db.execute(
        "UPDATE ma_bindings SET push_connection=?,push_expires=CAST(? AS BIGINT) WHERE verifier=?",
        &[&digest(&connection), &(now + 300).to_string(), &key],
    )?;
    Ok(runtime::Answer::PushConnected {
        connection,
        agent: a.id,
        generation: a.generation,
    })
}

pub(super) fn push_authority(
    db: &mut impl Db,
    account: &str,
    bearer: &str,
    handle: &str,
    now: i64,
) -> Result<Agent> {
    let key = verifier(bearer)?;
    let conn = verifier(handle)?;
    let a = active(db, account, &key)?.ok_or(Error::Unauthorized)?;
    if !exists(
        db,
        "SELECT agent FROM ma_bindings WHERE verifier=? AND (connection=? OR (push_connection=? AND push_expires>CAST(? AS BIGINT)))",
        &[&key, &conn, &conn, &now.to_string()],
    )? {
        return Err(Error::Unauthorized);
    }
    Ok(a)
}

pub fn authenticate(
    db: &mut impl Db,
    account: &str,
    bearer: &str,
    connection: &str,
    late: bool,
) -> Result<Agent> {
    let key = verifier(bearer)?;
    let connection = verifier(connection)?;
    let a = active(db, account, &key)?.ok_or(Error::Unauthorized)?;
    // A late finish still has to match its original claim and connection in the
    // delivery store. It never bypasses the live grant and generation check.
    if !late
        && !exists(
            db,
            "SELECT agent FROM ma_bindings WHERE verifier=? AND connection=?",
            &[&key, &connection],
        )?
    {
        return Err(Error::Unauthorized);
    }
    Ok(a)
}

pub(super) fn cancel_replacements(db: &mut impl Db, account: &str, agent: &str) -> Result<()> {
    db.execute(
        &sql(
            account != "local",
            "UPDATE {pairs} SET state='superseded',candidate=NULL,payload=''
             WHERE account={account} AND target=? AND state IN ('approved','claimed')",
        ),
        &[account, agent],
    )?;
    Ok(())
}

fn retire(db: &mut impl Db, account: &str, agent: &str, winner: &str) -> Result<()> {
    let hosted = account != "local";
    db.execute(&sql(hosted, "UPDATE {pairs} SET state='superseded',candidate=NULL,payload='' WHERE account={account} AND target=?
        AND state IN ('approved','claimed','activated') AND (candidate IS NULL OR candidate<>?)"), &[account, agent, winner])?;
    db.execute(
        &sql(
            hosted,
            "DELETE FROM {routes} WHERE account={account} AND agent=?",
        ),
        &[account, agent],
    )?;
    db.execute("DELETE FROM ma_bindings WHERE agent=?", &[agent])?;
    Ok(())
}

pub fn revoke(db: &mut impl Db, account: &str, agent: &str) -> Result<()> {
    retire(db, account, agent, "")
}

fn activate(
    db: &mut impl Db,
    account: &str,
    key: &str,
    features: Vec<Feature>,
    now: i64,
) -> Result<Agent> {
    let hosted = account != "local";
    let pair: Pair = decode(
        &one(
            db,
            &sql(
                hosted,
                "SELECT payload FROM {pairs} WHERE account={account} AND candidate=?
        AND state='claimed' AND expires>CAST(? AS BIGINT) {lock}",
            ),
            &[account, key, &now.to_string()],
        )?
        .ok_or(Error::Unauthorized)?,
    )?;
    let approval = pair.approval.ok_or(Error::Unauthorized)?;
    let live_device = if hosted {
        exists(
            db,
            "SELECT 'live' FROM host_devices d JOIN rothcold_host.device_routes r ON r.id=d.id AND r.pin=d.pin
             WHERE r.account=CAST(? AS UUID) AND d.id=CAST(? AS UUID) AND d.expires_at>CAST(? AS BIGINT)
             AND ((d.connector='native' AND r.native_verifier=d.verifier) OR (d.connector='browser' AND r.native_verifier IS NULL))",
            &[account, &approval.device, &now.to_string()],
        )?
    } else {
        exists(
            db,
            "SELECT 'live' FROM device_sessions WHERE id=? AND expires_at>CAST(? AS BIGINT)",
            &[&approval.device, &now.to_string()],
        )?
    };
    if !supported().contains(&pair.backend) || !live_device {
        return Err(Error::Unauthorized);
    }
    check_features(&features, &pair.features)?;
    let a = match approval.action {
        Action::Add(profile) => {
            check_add(db, &profile)?;
            let a = Agent {
                id: approval.agent,
                username: profile.username,
                display_name: profile.display_name,
                avatar: profile.avatar,
                manual: !profile.about.is_empty(),
                about: profile.about,
                suggestion: None,
                status: Status::Active,
                generation: id()?,
                revision: next(db)?,
                backend: Some(pair.backend),
                host: Some(pair.host),
                online: false,
                features,
                commands: Vec::new(),
                library: None,
                knowledge_access: None,
            };
            insert_agent(db, &a)?;
            a
        }
        Action::Replace { generation } => {
            let mut a = check_replace(db, &approval.agent, &generation)?;
            retire(db, account, &a.id, key)?;
            a.generation = id()?;
            a.revision = next(db)?;
            a.backend = Some(pair.backend);
            a.host = Some(pair.host);
            a.features = features;
            a.online = false;
            a.commands.clear();
            a.suggestion = None;
            db.execute("UPDATE ma_agents SET bio_due=0,bio_job=NULL,bio_base=NULL,bio_start=NULL WHERE id=?", &[&a.id])?;
            db.execute("DELETE FROM ma_title_jobs WHERE agent=?", &[&a.id])?;
            save_agent(db, &a)?;
            a
        }
    };
    // Consume the candidate in the same transaction as the grant switch. The
    // approved ceiling survives pair cleanup and a temporary capability loss.
    if db.execute(&sql(hosted, "UPDATE {pairs} SET state='activated',generation=?,candidate=NULL,payload='' WHERE account={account} AND candidate=? AND state='claimed' AND target=?"),
        &[&a.generation, account, key, &a.id])? != 1 {return Err(CHANGED);}
    db.execute(
        "INSERT INTO ma_bindings(agent,generation,verifier,features) VALUES(?,?,?,?)",
        &[&a.id, &a.generation, key, &encode(&pair.features)?],
    )?;
    db.execute(
        &sql(
            hosted,
            "INSERT INTO {routes}(verifier,account,agent,generation) VALUES(?,{account},?,?)",
        ),
        &[key, account, &a.id, &a.generation],
    )?;
    Ok(a)
}

pub fn connect(
    db: &mut impl Db,
    account: &str,
    bearer: &str,
    features: Vec<Feature>,
    now: i64,
) -> Result<runtime::Answer> {
    let key = verifier(bearer)?;
    // The existing verifier cannot be converted without the token. Only a
    // successful v2 handshake may upgrade the exact migrated grant, once.
    if account != "local" {
        let previous = previous_key(bearer)?;
        if let Some(a) = active(db, account, &previous)? {
            let routes = db.execute(
                "UPDATE rothcold_host.ma_routes SET verifier=? WHERE account=CAST(? AS UUID)
                 AND verifier=? AND agent=? AND generation=?",
                &[&key, account, &previous, &a.id, &a.generation],
            )?;
            let bindings = db.execute(
                "UPDATE ma_bindings SET verifier=? WHERE verifier=? AND agent=? AND generation=?",
                &[&key, &previous, &a.id, &a.generation],
            )?;
            if routes != 1 || bindings != 1 {
                return Err(CHANGED);
            }
        }
    }
    let a = if let Some(mut a) = active(db, account, &key)? {
        let ceiling: Vec<Feature> = decode(
            &one(
                db,
                "SELECT features FROM ma_bindings WHERE verifier=?",
                &[&key],
            )?
            .ok_or(Error::Unauthorized)?,
        )?;
        check_features(&features, &ceiling)?;
        interrupt(db, &a.id)?;
        a.online = false;
        a.commands.clear();
        if a.features != features {
            a.features = features;
            a.revision = next(db)?;
        }
        save_agent(db, &a)?;
        a
    } else {
        activate(db, account, &key, features, now)?
    };
    let connection = secret()?;
    if db.execute(
        "UPDATE ma_bindings SET connection=?,push_connection=NULL,push_expires=NULL WHERE verifier=? AND agent=? AND generation=?",
        &[&digest(&connection), &key, &a.id, &a.generation],
    )? != 1
    {
        return Err(Error::Unauthorized);
    }
    db.execute(
        "UPDATE ma_agents SET seen=NULL,catalog_at=NULL WHERE id=?",
        &[&a.id],
    )?;
    Ok(runtime::Answer::Connected {
        connection,
        agent: a.id,
        generation: a.generation,
    })
}

#[cfg(test)]
mod tests;
