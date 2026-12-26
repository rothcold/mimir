//! The Agent side of the knowledge base: library binding at pairing activation, the
//! independently revocable access, Agent Git keys (D8, D9), upgrade steps 2 and 3, and the
//! token-only integration context (D6). Bindings change only with grant activation.
use super::{Library, LibraryKind, MAX_OPEN_CONFLICTS, MAX_OPEN_PROPOSALS, PublicKey, libraries};
use crate::{
    AccountId, DeviceScope, Error, Result, Store,
    auth::{hash, now},
    integration::{grant, verifier},
    new_id,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use postgres::Transaction;
use rothcold_noise_protocol::v1::{KnowledgeKeyState, KnowledgePairChoice};
use uuid::Uuid;

/// Resend an undelivered key request after this many seconds (D9).
pub const KEY_RESEND: i64 = 60;
pub(super) const CHANGED: Error =
    Error::Conflict("Agent connection changed; check the request again");

/// What the Agent's integration token may currently do with the knowledge base.
#[derive(Clone, Debug)]
pub struct AgentContext {
    pub account: AccountId,
    pub generation: i64,
    pub access: bool,
    pub global: Uuid,
    /// The bound Agent library and the binding ID used as the Agent's ref prefix.
    pub library: Option<(Uuid, Uuid)>,
    pub key: KnowledgeKeyState,
    /// Changes on access transitions and multi-agent key rotation; cursors bind to it (D6).
    pub access_epoch: i64,
}

#[derive(Clone, Debug)]
pub struct AgentState {
    pub generation: String,
    pub access: bool,
    pub library: Option<Uuid>,
    pub key: KnowledgeKeyState,
    pub updated_at: Option<i64>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Registered {
    Fingerprint([u8; 32]),
    Stale,
}

/// A pending key request to deliver on this poll (D9 control row).
pub struct KeyRequest {
    pub request: Uuid,
    pub regenerate: bool,
}

fn key_state(value: &str) -> KnowledgeKeyState {
    match value {
        "waiting" => KnowledgeKeyState::Waiting,
        "registered" => KnowledgeKeyState::Registered,
        "failed" => KnowledgeKeyState::Failed,
        _ => KnowledgeKeyState::None,
    }
}

/// Same derivation as the Connect panel's disconnect generation: bound to account, device
/// and grant generation, so a stale panel cannot act on a newer grant.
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

fn generation(tx: &mut Transaction<'_>) -> Result<(i64, bool)> {
    let row = tx.query_one(
        "SELECT generation,verifier IS NOT NULL FROM host_integration WHERE singleton",
        &[],
    )?;
    Ok((row.get(0), row.get(1)))
}

/// Records the owner's library choice for an approved pairing. Nothing is bound yet.
pub(crate) fn record_pair_choice(
    tx: &mut Transaction<'_>,
    pair: Uuid,
    choice: &KnowledgePairChoice,
) -> Result<()> {
    super::multi::require_legacy(tx)?;
    let library = match choice {
        KnowledgePairChoice::New => None,
        KnowledgePairChoice::Existing { id, replace } => {
            let id = Uuid::parse_str(id).map_err(|_| Error::Invalid("Invalid library"))?;
            let library = libraries(tx, Some(id))?
                .into_iter()
                .next()
                .ok_or(Error::Missing)?;
            if library.kind != LibraryKind::Agent {
                return Err(Error::Invalid("Choose an Agent library"));
            }
            if library.binding.is_some() && !replace {
                return Err(Error::Conflict(
                    "This library is bound to the current Agent; confirm replacing it",
                ));
            }
            Some(id)
        }
    };
    tx.execute(
        "INSERT INTO host_knowledge_pair_choices (pair,library,created_at) VALUES ($1,$2,$3) ON CONFLICT (pair) DO UPDATE SET library=EXCLUDED.library,created_at=EXCLUDED.created_at",
        &[&pair, &library, &now()],
    )?;
    Ok(())
}

/// Ends every binding, revokes every Agent Git key of the account and clears key requests.
/// Runs in the same transaction as each grant change (rotation, disconnect, activation).
pub(crate) fn grant_changed(
    tx: &mut Transaction<'_>,
    account: AccountId,
    keys: bool,
) -> Result<()> {
    if super::multi::active(tx)? {
        return Ok(());
    }
    tx.execute("UPDATE host_knowledge_libraries SET binding=NULL,bound_generation=NULL WHERE binding IS NOT NULL", &[])?;
    tx.execute(
        "UPDATE host_knowledge_agent SET key_request=NULL,key_reason=NULL,key_generation=NULL,key_state='none',key_sent_at=NULL,key_updated_at=$1,declared_epoch=NULL WHERE singleton",
        &[&now()],
    )?;
    if keys {
        tx.execute(
            "UPDATE rothcold_host.knowledge_keys SET revoked_at=$2 WHERE account=$1 AND owner='agent' AND revoked_at IS NULL",
            &[&account.as_uuid(), &now()],
        )?;
    }
    Ok(())
}

/// In the activation transaction, after the grant changed: binds the chosen library (or a
/// new empty one) to the new generation and asks the Agent for its first Git key. Without a
/// recorded choice nothing is bound when the knowledge base is off; when it is on (the pairing
/// was approved before it was turned on) the grant gets a new empty library at once.
pub(crate) fn apply_pair_choice(
    tx: &mut Transaction<'_>,
    pair: Uuid,
    generation: i64,
    instance: &str,
    knowledge: bool,
) -> Result<()> {
    super::multi::require_legacy(tx)?;
    let choice = tx
        .query_opt(
            "DELETE FROM host_knowledge_pair_choices WHERE pair=$1 RETURNING library",
            &[&pair],
        )?
        .map(|row| row.get::<_, Option<Uuid>>(0));
    let choice = match choice {
        Some(choice) => choice,
        None if knowledge => None,
        None => return Ok(()),
    };
    let binding = new_id()?;
    match choice {
        Some(library) => {
            if tx.execute(
                "UPDATE host_knowledge_libraries SET binding=$2,bound_generation=$3 WHERE id=$1 AND kind='agent'",
                &[&library, &binding, &generation],
            )? != 1
            {
                return Err(Error::Conflict("The chosen library no longer exists"));
            }
        }
        None => {
            let name: String = instance.chars().take(80).collect();
            let name = if name.trim().is_empty() { "Agent".to_owned() } else { name };
            let git_name = super::git_names::for_agent(tx, &name)?;
            tx.execute(
                "INSERT INTO host_knowledge_libraries (id,kind,name,created_at,binding,bound_generation,git_name) VALUES ($1,'agent',$2,$3,$4,$5,$6)",
                &[&new_id()?, &name, &now(), &binding, &generation, &git_name],
            )?;
        }
    }
    tx.execute(
        "UPDATE host_knowledge_agent SET access=true,access_epoch=access_epoch+1 WHERE singleton",
        &[],
    )?;
    request_key(tx, generation, false)
}

/// In the transaction that issues a grant by hand, with the knowledge base on: a manual grant
/// has no library choice, so it gets a new empty Agent library and a first key request at
/// once, as a pairing does. Nothing waits for the next start.
pub(crate) fn bind_manual_grant(tx: &mut Transaction<'_>) -> Result<()> {
    super::multi::require_legacy(tx)?;
    let (generation, active) = generation(tx)?;
    if !active || bound(tx, generation)?.is_some() {
        return Ok(());
    }
    let git_name = super::git_names::for_agent(tx, "Agent")?;
    tx.execute(
        "INSERT INTO host_knowledge_libraries (id,kind,name,created_at,binding,bound_generation,git_name) VALUES ($1,'agent','Agent',$2,$3,$4,$5)",
        &[&new_id()?, &now(), &new_id()?, &generation, &git_name],
    )?;
    tx.execute(
        "UPDATE host_knowledge_agent SET access=true,access_epoch=access_epoch+1 WHERE singleton",
        &[],
    )?;
    request_key(tx, generation, false)
}

fn request_key(tx: &mut Transaction<'_>, generation: i64, regenerate: bool) -> Result<()> {
    tx.execute(
        "UPDATE host_knowledge_agent SET key_request=$1,key_reason=$2,key_generation=$3,key_state='waiting',key_sent_at=NULL,key_updated_at=$4 WHERE singleton",
        &[&new_id()?, &if regenerate { "regenerate" } else { "initial" }, &generation, &now()],
    )?;
    Ok(())
}

fn bound(tx: &mut Transaction<'_>, generation: i64) -> Result<Option<(Uuid, Uuid)>> {
    Ok(tx
        .query_opt("SELECT id,binding FROM host_knowledge_libraries WHERE binding IS NOT NULL AND bound_generation=$1", &[&generation])?
        .map(|row| (row.get(0), row.get(1))))
}

fn context(tx: &mut Transaction<'_>, account: AccountId, generation: i64) -> Result<AgentContext> {
    let global = super::ensure_global(tx)?;
    let row = tx.query_one(
        "SELECT access,key_state,access_epoch FROM host_knowledge_agent WHERE singleton",
        &[],
    )?;
    let library = bound(tx, generation)?;
    Ok(AgentContext {
        account,
        generation,
        access: row.get(0),
        global,
        library,
        key: key_state(row.get(1)),
        access_epoch: row.get(2),
    })
}

impl Store {
    /// Agent libraries the owner may link while confirming a pairing.
    pub fn knowledge_pair_libraries(&mut self, scope: &DeviceScope) -> Result<Vec<Library>> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            super::multi::require_legacy(tx)?;
            Ok(libraries(tx, None)?
                .into_iter()
                .filter(|l| l.kind == LibraryKind::Agent)
                .collect())
        })
    }

    pub fn knowledge_agent(&mut self, scope: &DeviceScope) -> Result<AgentState> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            super::multi::require_legacy(tx)?;
            let (generation, active) = generation(tx)?;
            let row = tx.query_one(
                "SELECT access,key_state,key_updated_at FROM host_knowledge_agent WHERE singleton",
                &[],
            )?;
            let library = if active {
                bound(tx, generation)?.map(|(id, _)| id)
            } else {
                None
            };
            Ok(AgentState {
                generation: management_generation(scope, generation),
                access: row.get(0),
                library,
                key: if active {
                    key_state(row.get(1))
                } else {
                    KnowledgeKeyState::None
                },
                updated_at: row.get(2),
            })
        })
    }

    /// Revokes or restores the Agent's knowledge access without touching the chat grant.
    pub fn set_knowledge_access(
        &mut self,
        scope: &DeviceScope,
        expected: &str,
        enabled: bool,
    ) -> Result<()> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            super::multi::require_legacy(tx)?;
            if management_generation(scope, generation(tx)?.0) != expected {
                return Err(CHANGED);
            }
            tx.execute("UPDATE host_knowledge_agent SET access=$1,access_epoch=access_epoch+1 WHERE singleton AND access<>$1", &[&enabled])?;
            Ok(())
        })
    }

    /// Revoke the current Agent key and request a new one without changing the
    /// library, binding or grant. `expected` is a roster generation in multi-agent
    /// mode and a device-scoped management generation in legacy mode.
    pub fn regenerate_agent_key(&mut self, scope: &DeviceScope, expected: &str) -> Result<()> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            if super::multi::active(tx)? {
                return super::multi::regenerate_key(tx, expected);
            }
            let (current, active) = generation(tx)?;
            if !active || management_generation(scope, current) != expected {
                return Err(CHANGED);
            }
            if bound(tx, current)?.is_none() {
                return Err(Error::Conflict("The Agent has no knowledge library"));
            }
            tx.execute(
                "UPDATE rothcold_host.knowledge_keys SET revoked_at=$2 WHERE account=$1 AND owner='agent' AND revoked_at IS NULL",
                &[&scope.account().as_uuid(), &now()],
            )?;
            request_key(tx, current, true)
        })
    }

    /// First upgrade, step 2: a new empty Agent library for every workspace whose grant is still
    /// valid (including offline Agents) and has no bound library. Rerunnable; old unbound
    /// libraries are never touched.
    pub fn ensure_agent_libraries(&mut self) -> Result<Vec<(AccountId, Uuid)>> {
        self.knowledge_enabled()?;
        let mut created = Vec::new();
        let mut after = None;
        loop {
            let page = self.workspace_page(after)?;
            let Some(last) = page.last().copied() else {
                return Ok(created);
            };
            for account in page {
                let library = self.transaction(account, |tx| {
                    if super::multi::active(tx)? {
                        // The optional feature is installed after MA cutover. Reconcile
                        // all retained Agents now, including offline and archived ones.
                        for row in tx.query("SELECT id FROM ma_agents WHERE username_key IS NOT NULL", &[])? {
                            super::multi::sync(tx, row.get(0), true)?;
                        }
                        for row in tx.query("SELECT library FROM ma_knowledge", &[])? {
                            created.push((account, row.get(0)));
                        }
                        return Ok(None);
                    }
                    let (generation, active) = generation(tx)?;
                    if !active {
                        return Ok(None);
                    }
                    if let Some((id, _)) = bound(tx, generation)? {
                        return Ok(Some(id));
                    }
                    let pairing: bool = tx
                        .query_one("SELECT to_regclass('rothcold_host.agent_pair_connections') IS NOT NULL", &[])?
                        .get(0);
                    let instance = if pairing {
                        tx.query_opt(
                            "SELECT instance_name FROM rothcold_host.agent_pair_connections WHERE account=$1 AND generation=$2 AND instance_name<>''",
                            &[&account.as_uuid(), &generation],
                        )?
                        .map(|row| row.get::<_, String>(0))
                    } else {
                        None
                    };
                    let name: String = instance.map_or_else(|| "Agent".to_owned(), |n| n.chars().take(80).collect());
                    let id = new_id()?;
                    let git_name = super::git_names::for_agent(tx, &name)?;
                    if tx.execute(
                        "INSERT INTO host_knowledge_libraries (id,kind,name,created_at,binding,bound_generation,upgrade_generation,git_name) VALUES ($1,'agent',$2,$3,$4,$5,$5,$6) ON CONFLICT (upgrade_generation) DO NOTHING",
                        &[&id, &name, &now(), &new_id()?, &generation, &git_name],
                    )? == 0
                    {
                        // An earlier run created this generation's library; it was unbound since.
                        return Ok(None);
                    }
                    Ok(Some(id))
                })?;
                if let Some(id) = library {
                    created.push((account, id));
                }
            }
            after = Some(last);
        }
    }

    /// First upgrade, step 3, after steps 1 and 2: an initial key request for every bound
    /// Agent without a registered key or an open request. Rerunnable.
    pub fn request_initial_agent_keys(&mut self) -> Result<usize> {
        self.knowledge_enabled()?;
        let mut requested = 0;
        let mut after = None;
        loop {
            let page = self.workspace_page(after)?;
            let Some(last) = page.last().copied() else {
                return Ok(requested);
            };
            for account in page {
                if self.transaction(account, |tx| {
                    if super::multi::active(tx)? {
                        return Ok(false);
                    }
                    let (generation, active) = generation(tx)?;
                    if !active || bound(tx, generation)?.is_none() {
                        return Ok(false);
                    }
                    let state: String = tx
                        .query_one(
                            "SELECT key_state FROM host_knowledge_agent WHERE singleton",
                            &[],
                        )?
                        .get(0);
                    if state != "none" {
                        return Ok(false);
                    }
                    request_key(tx, generation, false)?;
                    Ok(true)
                })? {
                    requested += 1;
                }
            }
            after = Some(last);
        }
    }

    fn agent_transaction<T>(
        &mut self,
        token: &str,
        f: impl FnOnce(&mut Transaction<'_>, AccountId, i64) -> Result<T>,
    ) -> Result<T> {
        self.knowledge_enabled()?;
        let token = verifier(b"integration-token", token)?;
        self.grant_transaction(&token, |tx, account| {
            super::multi::require_legacy(tx)?;
            let (generation, _, _) = grant(tx, &token)?;
            f(tx, account, generation)
        })
    }

    /// Token-only knowledge context (D6): no connection or claim, so external cron workers can
    /// read. An invalid or rotated token is `Unauthorized`.
    pub fn knowledge_agent_context(&mut self, token: &str) -> Result<AgentContext> {
        self.agent_transaction(token, |tx, account, generation| {
            context(tx, account, generation)
        })
    }

    /// `hello`: with the current consumer's connection, records that this consumer accepts
    /// key rows (D9).
    pub fn knowledge_hello(
        &mut self,
        token: &str,
        connection: Option<&str>,
    ) -> Result<AgentContext> {
        let connection = connection
            .map(|c| verifier(b"integration-connection", c))
            .transpose()?;
        self.agent_transaction(token, |tx, account, generation| {
            if let Some(connection) = connection {
                let row = tx.query_one(
                    "SELECT epoch,connection FROM host_integration WHERE singleton",
                    &[],
                )?;
                if row
                    .get::<_, Option<Vec<u8>>>(1)
                    .is_some_and(|c| crate::auth::constant_eq(&connection, &c))
                {
                    tx.execute(
                        "UPDATE host_knowledge_agent SET declared_epoch=$1 WHERE singleton",
                        &[&row.get::<_, i64>(0)],
                    )?;
                }
            }
            context(tx, account, generation)
        })
    }

    /// `register_key`: accepts only the current request of the current grant, only an Ed25519
    /// key, and returns the original result on a retry. Late reports are `Stale`. A key that is
    /// already registered is refused, and the refusal stays visible as the `failed` state.
    pub fn register_agent_key(
        &mut self,
        token: &str,
        request: Uuid,
        key: &PublicKey,
    ) -> Result<Registered> {
        self.agent_transaction(token, |tx, account, generation| {
            let row = tx.query_one("SELECT key_request,key_generation FROM host_knowledge_agent WHERE singleton", &[])?;
            if row.get::<_, Option<Uuid>>(0) != Some(request) || row.get::<_, Option<i64>>(1) != Some(generation) {
                return Ok(Ok(Registered::Stale));
            }
            let Some((_, binding)) = bound(tx, generation)? else { return Ok(Ok(Registered::Stale)) };
            if let Some(existing) = tx.query_opt(
                "SELECT fingerprint FROM rothcold_host.knowledge_keys WHERE account=$1 AND request=$2 AND owner='agent'",
                &[&account.as_uuid(), &request],
            )? {
                let fingerprint: &[u8] = existing.get(0);
                return if fingerprint == key.fingerprint {
                    Ok(Ok(Registered::Fingerprint(key.fingerprint)))
                } else {
                    Err(Error::Conflict("A different key was already reported for this request"))
                };
            }
            let inserted = tx.execute(
                "INSERT INTO rothcold_host.knowledge_keys (id,fingerprint,account,owner,algorithm,blob,comment,added_at,request,generation,binding) VALUES ($1,$2,$3,'agent',$4,$5,'',$6,$7,$8,$9) ON CONFLICT DO NOTHING",
                &[&new_id()?, &&key.fingerprint[..], &account.as_uuid(), &key.algorithm, &key.blob, &now(), &request, &generation, &binding],
            )?;
            if inserted == 0 {
                tx.execute("UPDATE host_knowledge_agent SET key_state='failed',key_updated_at=$1 WHERE singleton", &[&now()])?;
                // Commit the failed state; an error here would roll it back.
                return Ok(Err(Error::Conflict("This key is already registered")));
            }
            tx.execute("UPDATE host_knowledge_agent SET key_state='registered',key_updated_at=$1 WHERE singleton", &[&now()])?;
            Ok(Ok(Registered::Fingerprint(key.fingerprint)))
        })?
    }

    #[allow(clippy::too_many_arguments)]
    /// Records a staged Agent conflict whose candidate is already under `refs/mimir/pending/<id>`.
    /// A retry with the same request returns the original item.
    pub fn stage_agent_conflict(
        &mut self,
        token: &str,
        request: Uuid,
        id: Uuid,
        library: Uuid,
        reference: &str,
        base: &str,
        candidate: &str,
    ) -> Result<Uuid> {
        self.agent_transaction(token, |tx, _, generation| {
            let ctx_access: bool = tx
                .query_one(
                    "SELECT access FROM host_knowledge_agent WHERE singleton",
                    &[],
                )?
                .get(0);
            let Some((_, binding)) = bound(tx, generation)? else {
                return Err(Error::Unauthorized);
            };
            if !ctx_access {
                return Err(Error::Unauthorized);
            }
            stage_conflict(
                tx, binding, request, id, library, reference, base, candidate,
            )
        })
    }

    /// The key request to deliver on this poll, if the consumer declared support and the last
    /// delivery is older than the resend interval. Marks it sent.
    pub(crate) fn due_key_request(
        tx: &mut Transaction<'_>,
        epoch: i64,
        generation: i64,
    ) -> Result<Option<KeyRequest>> {
        if super::multi::active(tx)? {
            return Ok(None);
        }
        let time = now();
        let Some(row) = tx.query_opt(
            "UPDATE host_knowledge_agent SET key_sent_at=$1 WHERE singleton AND key_state='waiting' AND key_request IS NOT NULL AND key_generation=$2 AND declared_epoch=$3 AND (key_sent_at IS NULL OR key_sent_at<=$4) RETURNING key_request,key_reason",
            &[&time, &generation, &epoch, &(time - KEY_RESEND)],
        )?
        else {
            return Ok(None);
        };
        Ok(Some(KeyRequest {
            request: row.get(0),
            regenerate: row.get::<_, &str>(1) == "regenerate",
        }))
    }

    /// Checks whether proposal-ref updates fit the per-library pending-item limit. This is a
    /// read-only pre-receive check; callers hold the library lock while checking and receiving.
    pub fn check_agent_proposal_limit(
        &mut self,
        account: AccountId,
        library: Uuid,
        binding: Uuid,
        updates: &[super::RefUpdate],
    ) -> Result<()> {
        self.knowledge_enabled()?;
        self.transaction(account, |tx| {
            check_proposal_capacity(tx, library, binding, updates)
        })
    }

    /// Opens Agent proposals for updates to its own `proposals/` refs in the global library,
    /// and closes items whose ref moved or was deleted. `head` is the formal commit then.
    pub fn record_agent_proposals(
        &mut self,
        account: AccountId,
        library: Uuid,
        binding: Uuid,
        head: Option<&str>,
        updates: &[super::RefUpdate],
    ) -> Result<()> {
        self.knowledge_enabled()?;
        self.transaction(account, |tx| {
            check_proposal_capacity(tx, library, binding, updates)?;
            let prefix = format!("refs/heads/proposals/{binding}/");
            for update in updates.iter().filter(|u| u.reference.starts_with(&prefix)) {
                let time = now();
                tx.execute(
                    "UPDATE host_knowledge_pending SET state='stale',updated_at=$3 WHERE library=$1 AND reference=$2 AND kind='proposal' AND state IN ('open','draft')",
                    &[&library, &update.reference, &time],
                )?;
                let Some(new) = &update.new else { continue };
                // An empty global library still shows the proposal; approving creates main.
                let head = head.unwrap_or("");
                tx.execute(
                    "INSERT INTO host_knowledge_pending (id,library,kind,origin,binding,reference,base,candidate,created_at,updated_at) VALUES ($1,$2,'proposal','agent',$3,$4,$5,$6,$7,$7) ON CONFLICT DO NOTHING",
                    &[&new_id()?, &library, &binding, &update.reference, &head, new, &time],
                )?;
            }
            Ok(())
        })
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn stage_conflict(
    tx: &mut Transaction<'_>,
    binding: Uuid,
    request: Uuid,
    id: Uuid,
    library: Uuid,
    reference: &str,
    base: &str,
    candidate: &str,
) -> Result<Uuid> {
    let input = hash(
        b"stage-conflict",
        &[
            library.as_bytes(),
            reference.as_bytes(),
            base.as_bytes(),
            candidate.as_bytes(),
        ],
    );
    if let Some(row) = tx.query_opt(
        "SELECT r.input,p.binding,p.id FROM host_knowledge_requests r
         LEFT JOIN host_knowledge_pending p ON p.id=r.pending WHERE r.request=$1",
        &[&request],
    )? {
        if row.get::<_, &[u8]>(0) != input || row.get::<_, Option<Uuid>>(1) != Some(binding) {
            return Err(Error::Conflict("This request ID was already used"));
        }
        return Ok(row.get(2));
    }
    // The same ref and candidate staged again (for example a retried tool call with a
    // new request ID) is the same item.
    if let Some(row) = tx.query_opt(
        "SELECT id FROM host_knowledge_pending WHERE library=$1 AND kind='conflict' AND reference=$2 AND candidate=$3 AND binding=$4 AND state IN ('open','draft')",
        &[&library, &reference, &candidate, &binding],
    )? {
        let existing: Uuid = row.get(0);
        tx.execute(
            "INSERT INTO host_knowledge_requests (request,library,input,pending,created_at) VALUES ($1,$2,$3,$4,$5)",
            &[&request, &library, &&input[..], &existing, &now()],
        )?;
        return Ok(existing);
    }
    let open: i64 = tx
        .query_one("SELECT count(*) FROM host_knowledge_pending WHERE library=$1 AND kind='conflict' AND state IN ('open','draft')", &[&library])?
        .get(0);
    if open >= MAX_OPEN_CONFLICTS {
        return Err(Error::Limit);
    }
    let time = now();
    // In the global library the staged conflict replaces the open proposal for the same
    // candidate; the owner resolves it in the conflict flow.
    tx.execute(
        "UPDATE host_knowledge_pending SET state='stale',updated_at=$4 WHERE library=$1 AND kind='proposal' AND reference=$2 AND candidate=$3 AND state IN ('open','draft')",
        &[&library, &reference, &candidate, &time],
    )?;
    tx.execute(
        "INSERT INTO host_knowledge_pending (id,library,kind,origin,binding,reference,base,candidate,created_at,updated_at) VALUES ($1,$2,'conflict','agent',$3,$4,$5,$6,$7,$7)",
        &[&id, &library, &binding, &reference, &base, &candidate, &time],
    )?;
    tx.execute(
        "INSERT INTO host_knowledge_requests (request,library,input,pending,created_at) VALUES ($1,$2,$3,$4,$5)",
        &[&request, &library, &&input[..], &id, &time],
    )?;
    Ok(id)
}

fn check_proposal_capacity(
    tx: &mut Transaction<'_>,
    library: Uuid,
    binding: Uuid,
    updates: &[super::RefUpdate],
) -> Result<()> {
    let prefix = format!("refs/heads/proposals/{binding}/");
    // A non-atomic push can fail a deletion independently, so never count it as space.
    let new_references: Vec<&str> = updates
        .iter()
        .filter(|update| update.reference.starts_with(&prefix) && update.new.is_some())
        .map(|update| update.reference.as_str())
        .collect();
    if new_references.is_empty() {
        return Ok(());
    }

    let total: i64 = tx
        .query_one(
            "SELECT count(*) FROM (
                SELECT reference FROM host_knowledge_pending
                 WHERE library=$1 AND kind='proposal' AND state IN ('open','draft')
                UNION SELECT unnest($2::text[])
            ) proposals",
            &[&library, &new_references],
        )?
        .get(0);
    if total > MAX_OPEN_PROPOSALS {
        return Err(Error::Limit);
    }
    Ok(())
}
