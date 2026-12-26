//! Hosted multi-agent Knowledge. Ownership lasts for the Agent's lifetime; a grant
//! and its Git prefix belong to one backend generation, never to a display name.
use super::{
    AgentAttachment, AttachmentAccess, PublicKey,
    agent::{AgentContext, CHANGED, Registered},
};
use crate::{
    AccountId, Error, Result, Store, auth::now, multi::pairing::digest, new_id,
    workspaces::lock_workspace,
};
use postgres::Transaction;
use rothcold_noise_protocol::v1::{
    KnowledgeKeyState,
    multi_agent::{Agent, Feature, Status},
};
use uuid::Uuid;

/// Installed after the portable workspace tables by the PG 012 migration. Keep
/// PG 009's singleton binding separate so no v1 grant can select a v2 library.
pub const SCHEMA: &str = "
CREATE TABLE ma_knowledge (
    agent text PRIMARY KEY REFERENCES ma_agents(id),
    library uuid UNIQUE NOT NULL REFERENCES host_knowledge_libraries(id),
    generation text NOT NULL,
    binding uuid UNIQUE NOT NULL,
    authority bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    granted boolean NOT NULL DEFAULT false,
    access boolean NOT NULL DEFAULT false CHECK (NOT access OR granted),
    access_epoch bigint NOT NULL DEFAULT 0,
    key_request uuid UNIQUE,
    CHECK (key_request IS NULL OR access)
);";

pub(super) fn active(tx: &mut Transaction<'_>) -> Result<bool> {
    Ok(tx
        .query_one("SELECT enabled=1 FROM ma_state WHERE singleton=1", &[])?
        .get(0))
}

pub(super) fn require_legacy(tx: &mut Transaction<'_>) -> Result<()> {
    if active(tx)? {
        return Err(Error::Unauthorized);
    }
    Ok(())
}

fn agent(tx: &mut Transaction<'_>, id: &str) -> Result<Agent> {
    let row = tx
        .query_opt(
            "SELECT generation,payload FROM ma_agents WHERE id=$1",
            &[&id],
        )?
        .ok_or(Error::Missing)?;
    let a: Agent = serde_json::from_str(row.get(1)).map_err(|_| Error::Storage)?;
    if a.id != id || a.generation != row.get::<_, &str>(0) {
        return Err(Error::Storage);
    }
    Ok(a)
}

/// Both the approved ceiling and the capabilities actually negotiated by the
/// current backend are required. Background reads do not need a live connection.
fn capable(tx: &mut Transaction<'_>, a: &Agent, token: Option<&str>) -> Result<bool> {
    if a.status != Status::Active
        || !a
            .backend
            .is_some_and(|backend| crate::multi::supported().contains(&backend))
        || !a.features.contains(&Feature::Knowledge)
    {
        return Ok(false);
    }
    let Some(row) = tx.query_opt(
        "SELECT b.features FROM ma_bindings b
         JOIN rothcold_host.ma_routes r USING(agent,generation,verifier)
         JOIN host_workspace w ON w.id AND w.account_id=r.account
         WHERE b.agent=$1 AND b.generation=$2 AND ($3::text IS NULL OR b.verifier=$3)",
        &[&a.id, &a.generation, &token],
    )?
    else {
        return Ok(false);
    };
    let features: Vec<Feature> = serde_json::from_str(row.get(0)).map_err(|_| Error::Storage)?;
    Ok(features.contains(&Feature::Knowledge))
}

fn revoke(tx: &mut Transaction<'_>, binding: Uuid) -> Result<()> {
    tx.execute(
        "UPDATE rothcold_host.knowledge_keys SET revoked_at=$2
         WHERE account=(SELECT account_id FROM host_workspace WHERE id)
           AND owner='agent' AND binding=$1 AND revoked_at IS NULL",
        &[&binding, &now()],
    )?;
    Ok(())
}

/// The device supplies the roster generation, not a library ID or a legacy
/// management token. Resolve exactly one binding under the workspace lock.
pub(super) fn regenerate_key(tx: &mut Transaction<'_>, generation: &str) -> Result<()> {
    let row = tx
        .query_opt(
            "SELECT agent,binding,access FROM ma_knowledge WHERE generation=$1",
            &[&generation],
        )?
        .ok_or(CHANGED)?;
    let a = agent(tx, row.get(0))?;
    if a.generation != generation {
        return Err(CHANGED);
    }
    if !row.get::<_, bool>(2) || !capable(tx, &a, None)? {
        return Err(Error::Unauthorized);
    }
    let binding: Uuid = row.get(1);
    revoke(tx, binding)?;
    tx.execute(
        "UPDATE ma_knowledge SET key_request=$2,access_epoch=access_epoch+1 WHERE binding=$1",
        &[&binding, &new_id()?],
    )?;
    Ok(())
}

fn provision(tx: &mut Transaction<'_>, a: &Agent) -> Result<Uuid> {
    if let Some(id) = &a.library {
        // The cutover seeds only the previously bound library. Do not let a
        // stale payload adopt an unbound library or one owned by another Agent.
        let id = Uuid::parse_str(id).map_err(|_| Error::Storage)?;
        let row = tx.query_opt(
            "SELECT binding FROM host_knowledge_libraries WHERE id=$1 AND kind='agent' AND binding IS NOT NULL",
            &[&id],
        )?.ok_or(Error::Storage)?;
        revoke(tx, row.get(0))?;
        tx.execute(
            "UPDATE host_knowledge_libraries SET binding=NULL,bound_generation=NULL WHERE id=$1",
            &[&id],
        )?;
        tx.execute("UPDATE host_knowledge_agent SET access=false,key_request=NULL,key_reason=NULL,key_generation=NULL,key_state='none',key_sent_at=NULL,declared_epoch=NULL WHERE singleton", &[])?;
        return Ok(id);
    }
    let id = new_id()?;
    let name: String = a.display_name.chars().take(80).collect();
    let git_name = super::git_names::for_agent(tx, &name)?;
    tx.execute(
        "INSERT INTO host_knowledge_libraries (id,kind,name,created_at,git_name) VALUES ($1,'agent',$2,$3,$4)",
        &[&id, &name, &now(), &git_name],
    )?;
    Ok(id)
}

/// Called under the workspace writer lock after activation, capability updates
/// and lifecycle changes. `enabled` is the actual Store feature, not table presence.
pub fn sync(tx: &mut Transaction<'_>, agent_id: &str, enabled: bool) -> Result<()> {
    let a = agent(tx, agent_id)?;
    reconcile(tx, a, enabled, None)
}

/// Device authentication and workspace locking precede this call.
pub fn set_access(
    tx: &mut Transaction<'_>,
    agent_id: &str,
    generation: &str,
    grant: bool,
    enabled: bool,
) -> Result<()> {
    if !enabled || !active(tx)? {
        return Err(Error::Unauthorized);
    }
    let a = agent(tx, agent_id)?;
    if a.generation != generation || a.status == Status::Deleted {
        return Err(CHANGED);
    }
    reconcile(tx, a, enabled, Some(grant))
}

fn reconcile(
    tx: &mut Transaction<'_>,
    mut a: Agent,
    enabled: bool,
    requested: Option<bool>,
) -> Result<()> {
    let eligible = enabled && capable(tx, &a, None)?;
    if requested == Some(true) && !eligible {
        return Err(Error::Unauthorized);
    }
    let old = tx.query_opt(
        "SELECT library,binding,generation,granted,access FROM ma_knowledge WHERE agent=$1",
        &[&a.id],
    )?;
    let keep = a.status != Status::Deleted;
    let same = old
        .as_ref()
        .is_some_and(|r| r.get::<_, &str>(2) == a.generation);
    let granted = requested.unwrap_or_else(|| same && old.as_ref().is_some_and(|r| r.get(3)));
    let access = granted && eligible;
    if let Some(row) = &old
        && row.get::<_, bool>(4)
        && (!same || !access)
    {
        revoke(tx, row.get(1))?;
    }
    let library = if !keep {
        tx.execute("DELETE FROM ma_knowledge WHERE agent=$1", &[&a.id])?;
        None
    } else if let Some(row) = &old {
        Some(row.get(0))
    } else if enabled || a.library.is_some() {
        Some(provision(tx, &a)?)
    } else {
        None
    };
    if let Some(id) = library {
        if !same {
            // A new generation has no implicit access. The negative authority
            // below keeps cursor and SSH generations disjoint from v1.
            tx.execute("DELETE FROM ma_knowledge WHERE agent=$1", &[&a.id])?;
            tx.execute(
                "INSERT INTO ma_knowledge(agent,library,generation,binding) VALUES($1,$2,$3,$4)",
                &[&a.id, &id, &a.generation, &new_id()?],
            )?;
        }
        if !same
            || old
                .as_ref()
                .is_some_and(|r| r.get::<_, bool>(3) != granted || r.get::<_, bool>(4) != access)
        {
            let request = if access { Some(new_id()?) } else { None };
            tx.execute("UPDATE ma_knowledge SET granted=$2,access=$3,access_epoch=access_epoch+1,key_request=$4 WHERE agent=$1",
                &[&a.id, &granted, &access, &request])?;
        }
    }
    let visible = library.filter(|_| enabled);
    let before = (a.library.take(), a.knowledge_access);
    a.library = visible.map(|id| id.to_string());
    a.knowledge_access = visible.map(|_| access);
    if before.0 != a.library || before.1 != a.knowledge_access {
        a.revision = tx
            .query_one(
                "UPDATE ma_state SET seq=seq+1 WHERE singleton=1 RETURNING seq::text",
                &[],
            )?
            .get(0);
        let payload = serde_json::to_string(&a).map_err(|_| Error::Storage)?;
        tx.execute(
            "UPDATE ma_agents SET payload=$2 WHERE id=$1",
            &[&a.id, &payload],
        )?;
    }
    Ok(())
}

/// Revalidate on each SSH operation, including a reused SSH connection. The
/// request join also fences a registration that raced revocation or restore.
pub(super) fn may_use_git(tx: &mut Transaction<'_>, key: Uuid) -> Result<bool> {
    let Some(row) = tx.query_opt(
        "SELECT k.agent,k.generation FROM ma_knowledge k
         JOIN rothcold_host.knowledge_keys p ON p.request=k.key_request AND p.binding=k.binding AND p.generation=-k.authority
         JOIN host_workspace w ON w.id AND w.account_id=p.account
         WHERE p.id=$1 AND p.revoked_at IS NULL AND p.owner='agent' AND k.access",
        &[&key],
    )? else { return Ok(false); };
    let a = agent(tx, row.get(0))?;
    Ok(a.generation == row.get::<_, &str>(1) && capable(tx, &a, None)?)
}

struct Scope {
    account: AccountId,
    library: Uuid,
    binding: Uuid,
    generation: i64,
    access_epoch: i64,
    request: Option<Uuid>,
    registered: bool,
    connection: Option<String>,
}

impl Scope {
    fn require_connection(&self, connection: &str) -> Result<()> {
        if connection.len() != 43 || self.connection.as_ref() != Some(&digest(connection)) {
            return Err(Error::Unauthorized);
        }
        Ok(())
    }
}

impl Store {
    fn multi_knowledge_transaction<T>(
        &mut self,
        token: &str,
        apply: impl FnOnce(&mut Transaction<'_>, Scope) -> Result<T>,
    ) -> Result<T> {
        self.knowledge_enabled()?;
        if token.len() != 43 {
            return Err(Error::Unauthorized);
        }
        let verifier = digest(token);
        self.control(|tx| {
            let route = tx.query_opt(
                "SELECT account,agent FROM rothcold_host.ma_routes WHERE verifier=$1",
                &[&verifier],
            )?.ok_or(Error::Unauthorized)?;
            let account = AccountId::from_database(route.get(0));
            lock_workspace(tx, account)?;
            let a = agent(tx, route.get(1))?;
            if !active(tx)? || !capable(tx, &a, Some(verifier.as_str()))? {
                return Err(Error::Unauthorized);
            }
            let row = tx.query_opt(
                "SELECT k.library,k.binding,-k.authority,k.access_epoch,k.key_request,p.id IS NOT NULL,b.connection
                 FROM ma_knowledge k JOIN ma_bindings b USING(agent,generation)
                 LEFT JOIN rothcold_host.knowledge_keys p
                 ON p.account=$3 AND p.request=k.key_request AND p.binding=k.binding AND p.generation=-k.authority AND p.revoked_at IS NULL
                 WHERE k.agent=$1 AND k.generation=$2 AND k.access",
                &[&a.id, &a.generation, &account.as_uuid()],
            )?.ok_or(Error::Unauthorized)?;
            apply(tx, Scope {
                account,
                library: row.get(0),
                binding: row.get(1),
                generation: row.get(2),
                access_epoch: row.get(3),
                request: row.get(4),
                registered: row.get(5),
                connection: row.get(6),
            })
        })
    }

    /// Token-only v2 read scope. The cursor input includes both the generation
    /// (unique across the workspace) and the independently revocable access epoch.
    pub fn multi_knowledge_context(&mut self, token: &str) -> Result<AgentContext> {
        self.multi_knowledge_transaction(token, |tx, scope| {
            Ok(AgentContext {
                account: scope.account,
                generation: scope.generation,
                access: true,
                global: super::ensure_global(tx)?,
                library: Some((scope.library, scope.binding)),
                key: if scope.registered {
                    KnowledgeKeyState::Registered
                } else if scope.request.is_some() {
                    KnowledgeKeyState::Waiting
                } else {
                    KnowledgeKeyState::Failed
                },
                access_epoch: scope.access_epoch,
            })
        })
    }

    pub fn multi_knowledge_key_request(
        &mut self,
        token: &str,
        connection: &str,
    ) -> Result<Option<Uuid>> {
        self.multi_knowledge_transaction(token, |_, scope| {
            scope.require_connection(connection)?;
            Ok(scope.request.filter(|_| !scope.registered))
        })
    }

    /// A retry of the same request and key is idempotent. Revoked fingerprints
    /// remain reserved globally; no replacement backend can reuse an old key.
    pub fn multi_register_agent_key(
        &mut self,
        token: &str,
        connection: &str,
        request: Uuid,
        key: &PublicKey,
    ) -> Result<Registered> {
        self.multi_knowledge_transaction(token, |tx, scope| {
            scope.require_connection(connection)?;
            if scope.request != Some(request) {
                return Ok(Registered::Stale);
            }
            let parsed = super::parse_public_key(&key.openssh(), super::KeyOwner::Agent)?;
            if parsed.fingerprint != key.fingerprint || parsed.algorithm != key.algorithm || parsed.blob != key.blob {
                return Err(Error::Invalid("Invalid Agent key"));
            }
            if !scope.registered {
                tx.execute(
                    "INSERT INTO rothcold_host.knowledge_keys (id,fingerprint,account,owner,algorithm,blob,added_at,request,generation,binding)
                     VALUES ($1,$2,$3,'agent',$4,$5,$6,$7,$8,$9) ON CONFLICT DO NOTHING",
                    &[&new_id()?, &&key.fingerprint[..], &scope.account.as_uuid(), &key.algorithm, &key.blob, &now(), &request, &scope.generation, &scope.binding],
                )?;
            }
            if tx.query_opt(
                "SELECT 1 FROM rothcold_host.knowledge_keys WHERE account=$1 AND owner='agent' AND request=$2 AND binding=$3 AND generation=$4 AND fingerprint=$5 AND revoked_at IS NULL",
                &[&scope.account.as_uuid(), &request, &scope.binding, &scope.generation, &&key.fingerprint[..]],
            )?.is_none() {
                return Err(Error::Conflict("This key or request is already registered"));
            }
            Ok(Registered::Fingerprint(key.fingerprint))
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn multi_stage_agent_conflict(
        &mut self,
        token: &str,
        expected_epoch: i64,
        request: Uuid,
        id: Uuid,
        library: Uuid,
        reference: &str,
        base: &str,
        candidate: &str,
    ) -> Result<Uuid> {
        self.multi_knowledge_transaction(token, |tx, scope| {
            let namespace = if library == scope.library {
                "work"
            } else if library == super::ensure_global(tx)? {
                "proposals"
            } else {
                return Err(Error::Unauthorized);
            };
            let prefix = format!("refs/heads/{namespace}/{}/", scope.binding);
            if scope.access_epoch != expected_epoch
                || !reference
                    .strip_prefix(&prefix)
                    .is_some_and(|s| !s.is_empty())
            {
                return Err(Error::Unauthorized);
            }
            super::agent::stage_conflict(
                tx,
                scope.binding,
                request,
                id,
                library,
                reference,
                base,
                candidate,
            )
        })
    }

    pub fn multi_knowledge_attachment(
        &mut self,
        token: &str,
        library: Uuid,
        commit: &str,
        path: &str,
        id: Uuid,
        usage: AttachmentAccess,
    ) -> Result<AgentAttachment> {
        self.multi_knowledge_transaction(token, |tx, scope| {
            if library != scope.library && library != super::ensure_global(tx)? {
                return Ok(AgentAttachment::Forbidden);
            }
            super::agent_attachment(tx, scope.account, library, commit, path, id, usage)
        })
    }
}

#[cfg(test)]
#[path = "multi_tests.rs"]
mod tests;
