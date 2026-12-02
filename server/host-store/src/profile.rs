use crate::{DeviceScope, Error, Integration, Result, Store, auth::now, limit, new_id};
use postgres::{Row, Transaction};
use rothcold_noise_protocol::v1::{
    AvatarPatch, BackendProfile, Identity, IdentityPatch, Profile, ProfileSync, Refresh,
};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const HERMES_BACKEND: &str = "hermes";
const SYNC_WAIT_MS: i64 = 3_000;

pub enum ProfileSyncStart {
    Ready(Profile),
    Waiting { id: Uuid, deadline_ms: i64 },
}
pub struct ProfileRequest {
    pub id: Uuid,
    pub backend: String,
}

pub(crate) fn send_profile_sync(
    tx: &mut Transaction<'_>,
    i: &Integration,
) -> Result<Option<ProfileRequest>> {
    Ok(tx.query_opt("UPDATE host_profile_sync SET state='sent' WHERE state='pending' AND generation=$1 AND epoch=$2 AND deadline>$3 RETURNING id,backend", &[&i.generation,&i.epoch,&millis()])?.map(|r| ProfileRequest {id:r.get(0),backend:r.get(1)}))
}

impl Store {
    pub fn profile(&mut self, scope: &DeviceScope) -> Result<Profile> {
        self.with_device(scope, |tx| profile(tx, None))
    }
    pub fn profile_backends(
        &mut self,
        scope: &DeviceScope,
        after: i64,
        amount: u16,
    ) -> Result<Vec<(i64, BackendProfile)>> {
        self.with_device(scope, |tx| Ok(tx.query("SELECT seq,backend,kind,name,avatar,updated_at FROM host_backend_profiles WHERE seq>$1 ORDER BY seq LIMIT $2", &[&after,&limit(amount)])?.into_iter().map(|r| (r.get("seq"), BackendProfile { id:r.get("backend"), kind:r.get("kind"), name:r.get("name"), avatar:uuid_string(&r,"avatar"),updated_at:r.get("updated_at") })).collect()))
    }
    pub fn update_profile(
        &mut self,
        scope: &DeviceScope,
        owner: Option<IdentityPatch>,
        agent: Option<IdentityPatch>,
    ) -> Result<Profile> {
        self.with_device(scope, |tx| {
            for (role,patch) in [("owner",owner),("agent",agent)] {
                let Some(patch) = patch else { continue; };
                let name = patch.name.as_deref().map(valid_name).transpose()?;
                let change_avatar = patch.avatar.is_some();
                let avatar = match patch.avatar {
                    Some(AvatarPatch::Set { id }) => {
                        let id: Uuid = id.parse().map_err(|_| Error::Invalid("Invalid avatar identifier"))?;
                        let accessible = tx.query_opt("SELECT 1 FROM host_attachments a WHERE a.id=$1 AND a.kind='image' AND a.purpose IN ('avatar','backend_avatar') AND (a.device=$2 OR EXISTS(SELECT 1 FROM host_identities i WHERE i.avatar=a.id) OR EXISTS(SELECT 1 FROM host_backend_profiles b WHERE b.avatar=a.id))", &[&id,&scope.id])?.is_some();
                        if !accessible { return Err(Error::Missing); }
                        Some(id)
                    }
                    Some(AvatarPatch::Clear) | None => None,
                };
                if name.is_some() || change_avatar {
                    tx.execute("UPDATE host_identities SET name=COALESCE($1,name),avatar=CASE WHEN $2 THEN $3 ELSE avatar END,revision=revision+1 WHERE role=$4", &[&name,&change_avatar,&avatar,&role])?;
                }
            }
            profile(tx,None)
        })
    }

    /// Begin a bounded single flight; the handler may wait outside the database transaction.
    pub fn request_profile_sync(
        &mut self,
        scope: &DeviceScope,
        requested: Option<&str>,
    ) -> Result<ProfileSyncStart> {
        if let Some(backend) = requested {
            valid_backend(backend)?;
        }
        self.with_device(scope, |tx| {
            let row = tx.query_one("SELECT generation,epoch,connection IS NOT NULL AND COALESCE(consumer_seen >= $1,false) FROM host_integration WHERE singleton", &[&(now()-3)])?;
            let online: bool = row.get(2);
            let backend = if let Some(id) = requested { id.to_owned() } else if online { HERMES_BACKEND.to_owned() } else {
                tx.query_opt("SELECT backend FROM host_backend_profiles ORDER BY updated_at DESC,seq DESC LIMIT 1", &[])?.ok_or(Error::Missing)?.get(0)
            };
            if !online {
                return Ok(ProfileSyncStart::Ready(apply_saved(tx,&backend,Refresh::Offline)?));
            }
            let time = millis();
            // Keep a brief completion window for the initiating device to collect timeout/fresh data.
            tx.execute("DELETE FROM host_profile_sync WHERE deadline + $1 < $2", &[&SYNC_WAIT_MS,&time])?;
            if tx.query_opt("SELECT 1 FROM host_profile_sync", &[])?.is_some() { return Err(Error::Conflict("A profile refresh is already pending")); }
            let id = new_id()?;
            let deadline_ms = time + SYNC_WAIT_MS;
            let revision: i64 = tx.query_one("SELECT revision FROM host_identities WHERE role='agent'", &[])?.get(0);
            tx.execute("INSERT INTO host_profile_sync(singleton,id,requester,backend,revision,generation,epoch,deadline,state) VALUES(true,$1,$2,$3,$4,$5,$6,$7,'pending')", &[&id,&scope.id,&backend,&revision,&row.get::<_,i64>(0),&row.get::<_,i64>(1),&deadline_ms])?;
            Ok(ProfileSyncStart::Waiting { id,deadline_ms })
        })
    }
    pub fn claim_profile_sync(
        &mut self,
        integration: &Integration,
    ) -> Result<Option<ProfileRequest>> {
        self.with_integration(integration, false, send_profile_sync)
    }
    pub fn report_profile(
        &mut self,
        integration: &Integration,
        backend: &str,
        kind: &str,
        name: &str,
        avatar: Option<Uuid>,
        request: Option<Uuid>,
    ) -> Result<()> {
        valid_backend(backend)?;
        valid_backend(kind)?;
        let name = valid_name(name)?;
        self.with_integration(integration,false,|tx,i| {
            if let Some(avatar) = avatar
                && tx.query_opt("SELECT 1 FROM host_attachments WHERE id=$1 AND purpose='backend_avatar' AND generation=$2 AND upload_epoch=$3", &[&avatar,&i.generation,&i.epoch])?.is_none() { return Err(Error::Missing); }
            if let Some(request) = request
                && tx.execute("UPDATE host_profile_sync SET state='reported',name=$1,avatar=$2 WHERE id=$3 AND backend=$4 AND generation=$5 AND epoch=$6 AND state='sent' AND deadline>$7", &[&name,&avatar,&request,&backend,&i.generation,&i.epoch,&millis()])? == 0 { return Err(Error::Conflict("Profile refresh is no longer awaiting this report")); }
            tx.execute("INSERT INTO host_backend_profiles(backend,kind,name,avatar,updated_at) VALUES($1,$2,$3,$4,$5) ON CONFLICT(backend) DO UPDATE SET kind=excluded.kind,name=excluded.name,avatar=excluded.avatar,updated_at=excluded.updated_at", &[&backend,&kind,&name,&avatar,&now()])?;
            if request.is_none() {
                tx.execute("UPDATE host_identities SET name=CASE WHEN name='' THEN $1 ELSE name END,avatar=COALESCE(avatar,$2) WHERE role='agent'", &[&name,&avatar])?;
            }
            Ok(())
        })
    }
    pub fn finish_profile_sync(
        &mut self,
        scope: &DeviceScope,
        id: Uuid,
    ) -> Result<Option<Profile>> {
        self.with_device(scope, |tx| {
            let row = tx.query_opt("SELECT s.backend,s.name,s.avatar,s.deadline,s.state,s.revision=i.revision FROM host_profile_sync s JOIN host_identities i ON i.role='agent' WHERE s.id=$1 AND s.requester=$2", &[&id,&scope.id])?.ok_or(Error::Missing)?;
            if !row.get::<_,bool>(5) { return Err(Error::Conflict("Manual agent edit was kept")); }
            let backend: &str = row.get(0);
            let result = if row.get::<_,&str>(4) == "reported" {
                let name: &str = row.get(1);
                apply(tx,backend,Refresh::Refreshed,name,row.get(2))?
            } else if millis() >= row.get::<_,i64>(3) {
                apply_saved(tx,backend,Refresh::TimedOut)?
            } else {
                return Ok(None);
            };
            tx.execute("DELETE FROM host_profile_sync WHERE id=$1", &[&id])?;
            Ok(Some(result))
        })
    }
}

fn apply_saved(tx: &mut Transaction<'_>, backend: &str, refresh: Refresh) -> Result<Profile> {
    let row = tx
        .query_opt(
            "SELECT name,avatar FROM host_backend_profiles WHERE backend=$1",
            &[&backend],
        )?
        .ok_or(Error::Missing)?;
    apply(tx, backend, refresh, row.get(0), row.get(1))
}
fn apply(
    tx: &mut Transaction<'_>,
    backend: &str,
    refresh: Refresh,
    name: &str,
    avatar: Option<Uuid>,
) -> Result<Profile> {
    tx.execute("UPDATE host_identities SET name=COALESCE(NULLIF($1,''),name),avatar=COALESCE($2,avatar) WHERE role='agent'", &[&name,&avatar])?;
    profile(
        tx,
        Some(ProfileSync {
            backend: backend.into(),
            refresh,
            name: !name.is_empty(),
            avatar: avatar.is_some(),
        }),
    )
}
fn profile(tx: &mut Transaction<'_>, sync: Option<ProfileSync>) -> Result<Profile> {
    let owner = tx.query_one(
        "SELECT name,avatar FROM host_identities WHERE role='owner'",
        &[],
    )?;
    let agent = tx.query_one(
        "SELECT name,avatar FROM host_identities WHERE role='agent'",
        &[],
    )?;
    Ok(Profile {
        owner: identity(&owner),
        agent: identity(&agent),
        sync,
    })
}
fn identity(row: &Row) -> Identity {
    Identity {
        name: row.get("name"),
        avatar: uuid_string(row, "avatar"),
    }
}
fn uuid_string(row: &Row, column: &str) -> Option<String> {
    row.get::<_, Option<Uuid>>(column).map(|id| id.to_string())
}
fn valid_name(name: &str) -> Result<&str> {
    if name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(Error::Invalid("Invalid profile name"));
    }
    Ok(name)
}
fn valid_backend(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err(Error::Invalid("Invalid backend identifier"));
    }
    Ok(())
}
fn millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
