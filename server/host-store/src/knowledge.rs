//! Knowledge base records (official Hosted only). Git's formal branch is the source of truth;
//! these rows hold ownership, bindings, Git keys, audit records and idempotent requests.
use crate::{
    AccountId, DeviceScope, Error, Result, Store, auth::now, new_id, workspaces::directory_lock,
};
use base64::{Engine, engine::general_purpose::STANDARD, engine::general_purpose::STANDARD_NO_PAD};
use postgres::Transaction;
use uuid::Uuid;

pub mod agent;
pub mod backup;
mod git_names;
pub mod multi;
pub use git_names::GitTarget;
pub(crate) use git_names::migrate_git_names;

pub const MAX_USER_KEYS: i64 = 10;
pub const MAX_OPEN_CONFLICTS: i64 = 20;
pub const MAX_OPEN_PROPOSALS: i64 = 50;
/// Shared with chat attachments: 1 GiB per workspace.
const WORKSPACE_FILES: i64 = 1024 * 1024 * 1024;
const AGENT_FILE: u64 = 25 * 1024 * 1024;
const AGENT_DAILY_BYTES: i64 = 2 * 1024 * 1024 * 1024;
const GLOBAL_NAME: &str = "Global";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryKind {
    Global,
    Agent,
}

#[derive(Clone, Debug)]
pub struct Library {
    pub id: Uuid,
    pub kind: LibraryKind,
    pub name: String,
    pub git_target: GitTarget,
    pub created_at: i64,
    /// The Agent identity bound to this library by the current grant.
    pub binding: Option<Uuid>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOwner {
    User,
    Agent,
}

/// An OpenSSH public key, parsed and checked. Never holds private key material.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKey {
    pub algorithm: String,
    pub blob: Vec<u8>,
    pub comment: String,
    pub fingerprint: [u8; 32],
}

impl PublicKey {
    /// `SHA256:` and unpadded base64, as printed by `ssh-keygen -l`.
    pub fn display_fingerprint(&self) -> String {
        format!("SHA256:{}", STANDARD_NO_PAD.encode(self.fingerprint))
    }

    pub fn openssh(&self) -> String {
        format!("{} {}", self.algorithm, STANDARD.encode(&self.blob))
    }
}

#[derive(Clone, Debug)]
pub struct Key {
    pub id: Uuid,
    pub algorithm: String,
    pub fingerprint: [u8; 32],
    pub comment: String,
    pub added_at: i64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AttachmentAccess {
    Metadata,
    Download,
}

/// Result of checking one attachment at the requested library commit.
pub enum AgentAttachment {
    Forbidden,
    NotIndexed,
    Linked(rothcold_noise_protocol::Attachment),
}

/// What a Git key may do in one library; resolved again for every Git command and push.
#[derive(Clone, Debug)]
pub struct GitAccess {
    pub account: AccountId,
    pub library: Uuid,
    pub kind: LibraryKind,
    pub owner: KeyOwner,
    /// `user`, or the Agent binding ID used as the ref prefix.
    pub prefix: String,
}

#[derive(Clone, Debug)]
pub struct RefUpdate {
    pub reference: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

/// A recorded idempotent request: the published commit or the pending item it created.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestResult {
    pub library: Uuid,
    pub commit: Option<String>,
    pub pending: Option<Uuid>,
}

/// Parses an OpenSSH public key line and enforces the D8 algorithms. Private key files are
/// refused before any decoding.
pub fn parse_public_key(line: &str, owner: KeyOwner) -> Result<PublicKey> {
    let invalid = Error::Invalid(
        "Paste one OpenSSH public key (ssh-ed25519, sk-ssh-ed25519, ecdsa-sha2-nistp256 or ssh-rsa of 3072 bits or more)",
    );
    if line.contains("PRIVATE KEY") || line.contains("openssh-key-v1") {
        return Err(Error::Invalid(
            "This is a private key. Upload only the public key (.pub)",
        ));
    }
    let line = line.trim();
    if line.len() > 16 * 1024 || line.contains('\n') {
        return Err(invalid);
    }
    let mut fields = line.splitn(3, [' ', '\t']);
    let algorithm = fields.next().ok_or(invalid)?;
    let encoded = fields.next().ok_or(invalid)?;
    let comment = fields.next().unwrap_or("").trim();
    let allowed = match owner {
        KeyOwner::Agent => matches!(algorithm, "ssh-ed25519"),
        KeyOwner::User => matches!(
            algorithm,
            "ssh-ed25519" | "sk-ssh-ed25519@openssh.com" | "ecdsa-sha2-nistp256" | "ssh-rsa"
        ),
    };
    if !allowed || comment.chars().count() > 200 || comment.chars().any(char::is_control) {
        return Err(invalid);
    }
    let blob = STANDARD.decode(encoded).map_err(|_| invalid)?;
    let mut reader = Wire(&blob);
    if reader.string().ok_or(invalid)? != algorithm.as_bytes() {
        return Err(invalid);
    }
    let valid = match algorithm {
        "ssh-ed25519" => reader.string().is_some_and(|k| k.len() == 32),
        "sk-ssh-ed25519@openssh.com" => {
            reader.string().is_some_and(|k| k.len() == 32) && reader.string().is_some()
        }
        "ecdsa-sha2-nistp256" => {
            reader.string() == Some(b"nistp256".as_slice())
                && reader.string().is_some_and(|q| q.len() == 65 && q[0] == 4)
        }
        "ssh-rsa" => {
            reader.string().is_some()
                && reader.string().is_some_and(|n| {
                    let n = n
                        .iter()
                        .skip_while(|b| **b == 0)
                        .copied()
                        .collect::<Vec<_>>();
                    n.first()
                        .map_or(0, |b| n.len() * 8 - b.leading_zeros() as usize)
                        >= 3072
                })
        }
        _ => false,
    };
    if !valid || !reader.0.is_empty() {
        return Err(invalid);
    }
    let fingerprint = ring::digest::digest(&ring::digest::SHA256, &blob)
        .as_ref()
        .try_into()
        .map_err(|_| Error::Storage)?;
    Ok(PublicKey {
        algorithm: algorithm.to_owned(),
        blob,
        comment: comment.to_owned(),
        fingerprint,
    })
}

struct Wire<'a>(&'a [u8]);

impl<'a> Wire<'a> {
    fn string(&mut self) -> Option<&'a [u8]> {
        let len = u32::from_be_bytes(self.0.get(..4)?.try_into().ok()?) as usize;
        let value = self.0.get(4..4 + len)?;
        self.0 = &self.0[4 + len..];
        Some(value)
    }
}

impl Store {
    /// Installs the optional site-wide knowledge schema before enabling operations.
    pub fn install_knowledge_schema(&mut self) -> Result<()> {
        self.control(|tx| {
            directory_lock(tx)?;
            if !tx
                .query_one(
                    "SELECT to_regclass('rothcold_host.knowledge_version') IS NOT NULL",
                    &[],
                )?
                .get::<_, bool>(0)
            {
                tx.batch_execute(include_str!("../knowledge/001.sql"))?;
            }
            match tx
                .query_one("SELECT version FROM rothcold_host.knowledge_version", &[])?
                .get::<_, i32>(0)
            {
                1 => tx.batch_execute(include_str!("../knowledge/002.sql"))?,
                2 => (),
                _ => return Err(Error::Conflict("Unsupported knowledge schema")),
            }
            Ok(())
        })?;
        self.knowledge = true;
        Ok(())
    }

    fn knowledge_enabled(&self) -> Result<()> {
        if self.knowledge {
            Ok(())
        } else {
            Err(Error::Unauthorized)
        }
    }

    /// First upgrade, step 1: one empty global library in every workspace, including those
    /// without an Agent. Safe to rerun; an existing library is reused, never cleared.
    pub fn ensure_global_libraries(&mut self) -> Result<Vec<(AccountId, Uuid)>> {
        self.knowledge_enabled()?;
        let mut libraries = Vec::new();
        let mut after = None;
        loop {
            let page = self.workspace_page(after)?;
            let Some(last) = page.last().copied() else {
                return Ok(libraries);
            };
            for account in page {
                let id = self.transaction(account, ensure_global)?;
                libraries.push((account, id));
            }
            after = Some(last);
        }
    }

    /// Every library of the account, the global library first.
    pub fn knowledge_libraries(&mut self, scope: &DeviceScope) -> Result<Vec<Library>> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            ensure_global(tx)?;
            libraries(tx, None)
        })
    }

    /// A library of the device's own account, or `Missing`.
    pub fn knowledge_library(&mut self, scope: &DeviceScope, id: Uuid) -> Result<Library> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            ensure_global(tx)?;
            libraries(tx, Some(id))?
                .into_iter()
                .next()
                .ok_or(Error::Missing)
        })
    }

    /// The original result of an idempotent request, if it was recorded with the same input.
    pub fn knowledge_request(
        &mut self,
        scope: &DeviceScope,
        request: Uuid,
        input: &[u8; 32],
    ) -> Result<Option<RequestResult>> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            let Some(row) = tx.query_opt(
                "SELECT library,input,commit_id,pending FROM host_knowledge_requests WHERE request=$1",
                &[&request],
            )?
            else {
                return Ok(None);
            };
            if row.get::<_, &[u8]>(1) != input {
                return Err(Error::Conflict("This request ID was already used for a different change"));
            }
            Ok(Some(RequestResult { library: row.get(0), commit: row.get(2), pending: row.get(3) }))
        })
    }

    /// Records a device request's result. A concurrent duplicate keeps the first result.
    pub fn record_knowledge_request(
        &mut self,
        scope: &DeviceScope,
        request: Uuid,
        input: &[u8; 32],
        result: &RequestResult,
        pusher_update: Option<RefUpdate>,
    ) -> Result<RequestResult> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            libraries(tx, Some(result.library))?.into_iter().next().ok_or(Error::Missing)?;
            let inserted = tx.execute(
                "INSERT INTO host_knowledge_requests (request,library,input,commit_id,pending,created_at) VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT (request) DO NOTHING",
                &[&request, &result.library, &&input[..], &result.commit, &result.pending, &now()],
            )?;
            if inserted == 0 {
                let row = tx.query_one("SELECT library,input,commit_id,pending FROM host_knowledge_requests WHERE request=$1", &[&request])?;
                if row.get::<_, &[u8]>(1) != input {
                    return Err(Error::Conflict("This request ID was already used for a different change"));
                }
                return Ok(RequestResult { library: row.get(0), commit: row.get(2), pending: row.get(3) });
            }
            if let Some(update) = pusher_update {
                record_push(tx, result.library, &update, KeyOwner::User, None)?;
            }
            Ok(result.clone())
        })
    }

    /// The identity recorded for each formal commit, newest record first.
    pub fn knowledge_pushers(
        &mut self,
        scope: &DeviceScope,
        library: Uuid,
        commits: &[String],
    ) -> Result<Vec<(String, KeyOwner)>> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            Ok(tx
                .query(
                    "SELECT DISTINCT ON (new_id) new_id,pusher FROM host_knowledge_pushes WHERE library=$1 AND reference='refs/heads/main' AND new_id=ANY($2) ORDER BY new_id,seq DESC",
                    &[&library, &commits],
                )?
                .into_iter()
                .map(|row| {
                    let owner = if row.get::<_, &str>(1) == "agent" { KeyOwner::Agent } else { KeyOwner::User };
                    (row.get(0), owner)
                })
                .collect())
        })
    }

    /// Display name for commits the editor writes on the user's behalf.
    pub fn knowledge_author(&mut self, scope: &DeviceScope) -> Result<String> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            Ok(tx
                .query_one("SELECT username FROM host_account WHERE singleton", &[])?
                .get(0))
        })
    }

    /// Records a conflict the editor could not merge. The candidate commit is already kept
    /// under `refs/mimir/pending/<id>`, so the item survives without the client.
    pub fn create_knowledge_conflict(
        &mut self,
        scope: &DeviceScope,
        id: Uuid,
        library: Uuid,
        base: &str,
        candidate: &str,
    ) -> Result<()> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            libraries(tx, Some(library))?.into_iter().next().ok_or(Error::Missing)?;
            let open: i64 = tx
                .query_one("SELECT count(*) FROM host_knowledge_pending WHERE library=$1 AND kind='conflict' AND state IN ('open','draft')", &[&library])?
                .get(0);
            if open >= MAX_OPEN_CONFLICTS {
                return Err(Error::Limit);
            }
            let time = now();
            tx.execute(
                "INSERT INTO host_knowledge_pending (id,library,kind,origin,base,candidate,created_at,updated_at) VALUES ($1,$2,'conflict','user',$3,$4,$5,$5)",
                &[&id, &library, &base, &candidate, &time],
            )?;
            Ok(())
        })
    }

    /// Open pending items, newest first.
    pub fn knowledge_pending(
        &mut self,
        scope: &DeviceScope,
        library: Option<Uuid>,
        after: Option<(i64, Uuid)>,
        limit: i64,
    ) -> Result<Vec<Pending>> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            let (time, id) = after.map_or((None, None), |(t, i)| (Some(t), Some(i)));
            tx.query(
                "SELECT id,library,kind,origin,state,base,candidate,reference,created_at FROM host_knowledge_pending
                  WHERE state IN ('open','draft') AND ($1::uuid IS NULL OR library=$1)
                    AND ($2::bigint IS NULL OR (created_at,id) < ($2,$3))
                  ORDER BY created_at DESC, id DESC LIMIT $4",
                &[&library, &time, &id, &limit],
            )?
            .into_iter()
            .map(|row| pending(&row))
            .collect()
        })
    }

    /// One pending item in any state, with its draft (conflicts only).
    pub fn knowledge_pending_item(
        &mut self,
        scope: &DeviceScope,
        id: Uuid,
    ) -> Result<(Pending, String, serde_json::Value)> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            let row = tx
                .query_opt(
                    "SELECT id,library,kind,origin,state,base,candidate,reference,created_at,draft::text AS draft FROM host_knowledge_pending WHERE id=$1",
                    &[&id],
                )?
                .ok_or(Error::Missing)?;
            let draft = serde_json::from_str(row.get::<_, &str>("draft")).map_err(|_| Error::Storage)?;
            Ok((pending(&row)?, row.get::<_, String>("state"), draft))
        })
    }

    /// Saves one file's resolution in an open conflict's server-side draft.
    pub fn save_knowledge_draft(
        &mut self,
        scope: &DeviceScope,
        id: Uuid,
        path: &str,
        resolution: serde_json::Value,
    ) -> Result<()> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            let updated = tx.execute(
                "UPDATE host_knowledge_pending SET draft=jsonb_set(draft,ARRAY[$2::text],$3::text::jsonb,true),state='draft',updated_at=$4 WHERE id=$1 AND kind='conflict' AND state IN ('open','draft')",
                &[&id, &path, &resolution.to_string(), &now()],
            )?;
            if updated == 0 {
                return Err(Error::Conflict("This item is no longer open"));
            }
            Ok(())
        })
    }

    /// Closes an open item exactly once, with the request record and, when the formal branch
    /// moved, the user as its pusher. A second decision is a conflict.
    pub fn close_knowledge_pending(
        &mut self,
        scope: &DeviceScope,
        id: Uuid,
        state: &str,
        request: Option<(Uuid, [u8; 32])>,
        update: Option<RefUpdate>,
    ) -> Result<()> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            let result = update.as_ref().and_then(|u| u.new.clone());
            let Some(row) = tx.query_opt(
                "UPDATE host_knowledge_pending SET state=$2,result=$3,updated_at=$4 WHERE id=$1 AND state IN ('open','draft') RETURNING library",
                &[&id, &state, &result, &now()],
            )?
            else {
                return Err(Error::Conflict("This item was already decided"));
            };
            let library: Uuid = row.get(0);
            if let Some((request, input)) = request {
                tx.execute(
                    "INSERT INTO host_knowledge_requests (request,library,input,commit_id,created_at) VALUES ($1,$2,$3,$4,$5)",
                    &[&request, &library, &&input[..], &result, &now()],
                )?;
            }
            if let Some(update) = update {
                record_push(tx, library, &update, KeyOwner::User, None)?;
            }
            Ok(())
        })
    }

    /// Stages an attachment uploaded for a library (D10). It becomes readable by the Agent only
    /// once a reference in that library's formal tree links it.
    pub fn stage_knowledge_attachment(
        &mut self,
        scope: &DeviceScope,
        library: Uuid,
        upload: crate::Upload<'_>,
        publish: impl FnOnce() -> Result<()>,
    ) -> Result<rothcold_noise_protocol::Attachment> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            libraries(tx, Some(library))?.into_iter().next().ok_or(Error::Missing)?;
            let used: i64 = tx.query_one("SELECT COALESCE(sum(size),0)::bigint FROM host_attachments", &[])?.get(0);
            if used + upload.size as i64 > WORKSPACE_FILES {
                return Err(Error::Limit);
            }
            let row = tx.query_one(
                "INSERT INTO host_attachments (id,device,purpose,filename,mime,kind,size,library,created_at) VALUES ($1,$2,'knowledge',$3,$4,$5,$6,$7,$8) RETURNING id,filename,mime,kind,size",
                &[&upload.id, &scope.id, &upload.filename, &upload.mime, &upload.kind, &(upload.size as i64), &library, &now()],
            )?;
            publish()?;
            Ok(crate::files::attachment(&row))
        })
    }

    /// Replaces the links derived from a library's formal commit and marks them ready. Only
    /// knowledge attachments uploaded for this library can be linked; anything else in the text
    /// stays an invalid reference.
    pub fn rebuild_knowledge_links(
        &mut self,
        account: AccountId,
        library: Uuid,
        commit: Option<&str>,
        references: &[(String, Uuid)],
    ) -> Result<()> {
        self.knowledge_enabled()?;
        self.transaction(account, |tx| {
            let time = now();
            let previous: Vec<Uuid> = tx
                .query("SELECT DISTINCT attachment FROM host_knowledge_links WHERE library=$1", &[&library])?
                .into_iter()
                .map(|r| r.get(0))
                .collect();
            tx.execute("DELETE FROM host_knowledge_links WHERE library=$1", &[&library])?;
            if let Some(commit) = commit {
                for (path, attachment) in references {
                    tx.execute(
                        "INSERT INTO host_knowledge_links (library,path,attachment,commit_id) SELECT $1,$2,id,$4 FROM host_attachments WHERE id=$3 AND purpose='knowledge' AND library=$1 ON CONFLICT DO NOTHING",
                        &[&library, path, attachment, &commit],
                    )?;
                }
            }
            // Linked again: keep. Newly unlinked: start the 30-day window. Never linked: the
            // 24-hour window from upload applies.
            tx.execute(
                "UPDATE host_attachments a SET unlinked_at=NULL WHERE a.library=$1 AND EXISTS (SELECT 1 FROM host_knowledge_links l WHERE l.attachment=a.id)",
                &[&library],
            )?;
            tx.execute(
                "UPDATE host_attachments a SET unlinked_at=$2 WHERE a.id=ANY($1) AND a.unlinked_at IS NULL AND NOT EXISTS (SELECT 1 FROM host_knowledge_links l WHERE l.attachment=a.id)",
                &[&previous, &time],
            )?;
            tx.execute(
                "INSERT INTO host_knowledge_link_state (library,commit_id,ready) VALUES ($1,$2,true) ON CONFLICT (library) DO UPDATE SET commit_id=EXCLUDED.commit_id,ready=true",
                &[&library, &commit],
            )?;
            Ok(())
        })
    }

    /// Marks every library's links as rebuilding, after a restart or restore.
    pub fn invalidate_knowledge_links(&mut self) -> Result<Vec<(AccountId, Uuid)>> {
        self.knowledge_enabled()?;
        let mut all = Vec::new();
        let mut after = None;
        loop {
            let page = self.workspace_page(after)?;
            let Some(last) = page.last().copied() else {
                return Ok(all);
            };
            for account in page {
                let ids = self.transaction(account, |tx| {
                    tx.execute("UPDATE host_knowledge_link_state SET ready=false", &[])?;
                    Ok(tx
                        .query("SELECT id FROM host_knowledge_libraries", &[])?
                        .into_iter()
                        .map(|r| r.get::<_, Uuid>(0))
                        .collect::<Vec<_>>())
                })?;
                all.extend(ids.into_iter().map(|id| (account, id)));
            }
            after = Some(last);
        }
    }

    /// Linked attachments of one file at the formal commit, or `None` while links rebuild.
    pub fn knowledge_references(
        &mut self,
        scope: &DeviceScope,
        library: Uuid,
        commit: &str,
        path: &str,
    ) -> Result<Option<Vec<rothcold_noise_protocol::Attachment>>> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| linked(tx, library, commit, path, None))
    }

    /// The Agent's read check (D10): the attachment must be linked from this path in the
    /// current formal commit of a library the Agent can read. An ID alone never suffices.
    pub fn knowledge_agent_attachment(
        &mut self,
        token: &str,
        library: Uuid,
        commit: &str,
        path: &str,
        id: Uuid,
        usage: AttachmentAccess,
    ) -> Result<AgentAttachment> {
        let token = crate::integration::verifier(b"integration-token", token)?;
        self.knowledge_enabled()?;
        self.grant_transaction(&token, |tx, account| {
            multi::require_legacy(tx)?;
            let (generation, _, _) = crate::integration::grant(tx, &token)?;
            let access: bool = tx.query_one("SELECT access FROM host_knowledge_agent WHERE singleton", &[])?.get(0);
            let readable = tx
                .query_opt("SELECT 1 FROM host_knowledge_libraries WHERE id=$1 AND (kind='global' OR (binding IS NOT NULL AND bound_generation=$2))", &[&library, &generation])?
                .is_some();
            if !access || !readable {
                return Ok(AgentAttachment::Forbidden);
            }
            agent_attachment(tx, account, library, commit, path, id, usage)
        })
    }

    /// Deletes knowledge attachments never linked within 24 hours or unlinked for 30 days.
    pub fn purge_knowledge_attachments(&mut self) -> Result<Vec<(AccountId, Uuid)>> {
        self.knowledge_enabled()?;
        let time = now();
        let mut purged = Vec::new();
        let mut after = None;
        loop {
            let page = self.workspace_page(after)?;
            let Some(last) = page.last().copied() else {
                return Ok(purged);
            };
            for account in page {
                let ids = self.transaction(account, |tx| {
                    Ok(tx
                        .query(
                            "DELETE FROM host_attachments a WHERE a.purpose='knowledge' AND NOT EXISTS (SELECT 1 FROM host_knowledge_links l WHERE l.attachment=a.id)
                               AND ((a.unlinked_at IS NULL AND a.created_at<=$1) OR a.unlinked_at<=$2) RETURNING id",
                            &[&(time - 24 * 3600), &(time - 30 * 24 * 3600)],
                        )?
                        .into_iter()
                        .map(|r| r.get::<_, Uuid>(0))
                        .collect::<Vec<_>>())
                })?;
                purged.extend(ids.into_iter().map(|id| (account, id)));
            }
            after = Some(last);
        }
    }

    /// Open conflict items of a library and their candidate commits.
    pub fn open_knowledge_conflicts(
        &mut self,
        account: AccountId,
        library: Uuid,
    ) -> Result<Vec<(Uuid, String)>> {
        self.knowledge_enabled()?;
        self.transaction(account, |tx| {
            Ok(tx
                .query("SELECT id,candidate FROM host_knowledge_pending WHERE library=$1 AND kind='conflict' AND state IN ('open','draft')", &[&library])?
                .into_iter()
                .map(|r| (r.get(0), r.get(1)))
                .collect())
        })
    }

    /// Advanced path (D11): the owner merged the candidate locally and pushed `main`.
    pub fn close_merged_conflicts(
        &mut self,
        account: AccountId,
        ids: &[Uuid],
        head: &str,
    ) -> Result<()> {
        self.knowledge_enabled()?;
        self.transaction(account, |tx| {
            tx.execute(
                "UPDATE host_knowledge_pending SET state='published',result=$2,updated_at=$3 WHERE id=ANY($1) AND state IN ('open','draft')",
                &[&ids, &head, &now()],
            )?;
            Ok(())
        })
    }

    pub fn knowledge_keys(&mut self, scope: &DeviceScope) -> Result<Vec<Key>> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            tx.query(
                "SELECT id,algorithm,fingerprint,comment,added_at FROM rothcold_host.knowledge_keys WHERE account=$1 AND owner='user' ORDER BY added_at,id",
                &[&scope.account().as_uuid()],
            )?
            .into_iter()
            .map(|row| key(&row))
            .collect()
        })
    }

    /// Registers a user Git key. The same key, under any comment, account or owner, is refused
    /// without revealing who holds it. A retry of a completed request returns its result.
    pub fn add_knowledge_key(
        &mut self,
        scope: &DeviceScope,
        request: Uuid,
        key: &PublicKey,
    ) -> Result<Key> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            let account = scope.account().as_uuid();
            if let Some(row) = tx.query_opt(
                "SELECT id,algorithm,fingerprint,comment,added_at,owner FROM rothcold_host.knowledge_keys WHERE account=$1 AND request=$2",
                &[&account, &request],
            )? {
                if row.get::<_, &str>(5) != "user" || row.get::<_, &[u8]>(2) != key.fingerprint {
                    return Err(Error::Conflict("This request ID was already used for a different key"));
                }
                return self::key(&row);
            }
            // Serialize registrations of one account so the per-account limit holds.
            tx.query_one("SELECT pg_advisory_xact_lock(41351329266232520)", &[])?;
            let count: i64 = tx
                .query_one("SELECT count(*) FROM rothcold_host.knowledge_keys WHERE account=$1 AND owner='user'", &[&account])?
                .get(0);
            if count >= MAX_USER_KEYS {
                return Err(Error::Limit);
            }
            let row = tx.query_opt(
                "INSERT INTO rothcold_host.knowledge_keys (id,fingerprint,account,owner,algorithm,blob,comment,added_at,request) VALUES ($1,$2,$3,'user',$4,$5,$6,$7,$8) ON CONFLICT DO NOTHING RETURNING id,algorithm,fingerprint,comment,added_at",
                &[&new_id()?, &&key.fingerprint[..], &account, &key.algorithm, &key.blob, &key.comment, &now(), &request],
            )?;
            row.map_or(Err(Error::Conflict("This key is already registered")), |row| self::key(&row))
        })
    }

    pub fn remove_knowledge_key(&mut self, scope: &DeviceScope, id: Uuid) -> Result<()> {
        self.knowledge_enabled()?;
        self.with_device(scope, |tx| {
            if tx.execute(
                "DELETE FROM rothcold_host.knowledge_keys WHERE id=$1 AND account=$2 AND owner='user'",
                &[&id, &scope.account().as_uuid()],
            )? == 0
            {
                return Err(Error::Missing);
            }
            Ok(())
        })
    }

    /// The key ID for an OpenSSH public key that currently may use Git, if any.
    pub fn git_key(&mut self, key: &PublicKey) -> Result<Option<Uuid>> {
        self.knowledge_enabled()?;
        self.control(|tx| {
            let Some(row) = tx.query_opt(
                "SELECT id,account,owner FROM rothcold_host.knowledge_keys WHERE fingerprint=$1 AND algorithm=$2 AND blob=$3 AND revoked_at IS NULL",
                &[&&key.fingerprint[..], &key.algorithm, &key.blob],
            )? else { return Ok(None); };
            let id = row.get(0);
            if row.get::<_, &str>(2) == "agent" {
                crate::workspaces::lock_workspace(tx, AccountId::from_database(row.get(1)))?;
                if multi::active(tx)? && !multi::may_use_git(tx, id)? { return Ok(None); }
            }
            Ok(Some(id))
        })
    }

    /// Resolves a Git key's current access to one library. A missing library, another
    /// account's library and a revoked or unbound key all give `None`.
    pub fn git_access(
        &mut self,
        key: Uuid,
        target: impl Into<GitTarget>,
    ) -> Result<Option<GitAccess>> {
        self.knowledge_enabled()?;
        let Some((account, owner, generation, binding)) = self.control(|tx| {
            Ok(tx
                .query_opt(
                    "SELECT account,owner,generation,binding FROM rothcold_host.knowledge_keys WHERE id=$1 AND revoked_at IS NULL",
                    &[&key],
                )?
                .map(|row| {
                    let owner = if row.get::<_, &str>(1) == "agent" { KeyOwner::Agent } else { KeyOwner::User };
                    (AccountId::from_database(row.get(0)), owner, row.get::<_, Option<i64>>(2), row.get::<_, Option<Uuid>>(3))
                }))
        })?
        else {
            return Ok(None);
        };
        match self.transaction(account, |tx| {
            // The public key selected this workspace. A username can only narrow the lookup.
            let library = match target.into() {
                GitTarget::Id(id) => id,
                GitTarget::Named { username, name } => {
                    let Some(row) = tx.query_opt(
                        "SELECT l.id FROM host_knowledge_libraries l, host_account a WHERE a.singleton AND a.username=$1 AND l.git_name=$2",
                        &[&username, &name],
                    )? else { return Ok(None); };
                    row.get(0)
                }
            };
            let Some(found) = libraries(tx, Some(library))?.into_iter().next() else {
                return Ok(None);
            };
            let prefix = match owner {
                KeyOwner::User => "user".to_owned(),
                KeyOwner::Agent => {
                    let Some(binding) = binding else {
                        return Ok(None);
                    };
                    if !agent_may_use_git(tx, key, generation, binding)? {
                        return Ok(None);
                    }
                    if found.kind == LibraryKind::Agent && found.binding != Some(binding) {
                        return Ok(None);
                    }
                    binding.to_string()
                }
            };
            Ok(Some(GitAccess {
                account,
                library,
                kind: found.kind,
                owner,
                prefix,
            }))
        }) {
            Err(Error::Unauthorized) => Ok(None),
            result => result,
        }
    }

    /// Records the identity that moved refs through the Git entry.
    pub fn record_git_push(&mut self, access: &GitAccess, updates: &[RefUpdate]) -> Result<()> {
        self.knowledge_enabled()?;
        self.transaction(access.account, |tx| {
            let binding = match access.owner {
                KeyOwner::Agent => {
                    Some(Uuid::parse_str(&access.prefix).map_err(|_| Error::Storage)?)
                }
                KeyOwner::User => None,
            };
            for update in updates {
                record_push(tx, access.library, update, access.owner, binding)?;
            }
            Ok(())
        })
    }
}

#[derive(Clone, Debug)]
pub struct Pending {
    pub id: Uuid,
    pub library: Uuid,
    pub proposal: bool,
    pub origin: KeyOwner,
    pub draft: bool,
    pub base: String,
    pub candidate: String,
    pub reference: Option<String>,
    pub created_at: i64,
}

fn pending(row: &postgres::Row) -> Result<Pending> {
    Ok(Pending {
        id: row.get("id"),
        library: row.get("library"),
        proposal: row.get::<_, &str>("kind") == "proposal",
        origin: if row.get::<_, &str>("origin") == "agent" {
            KeyOwner::Agent
        } else {
            KeyOwner::User
        },
        draft: row.get::<_, &str>("state") == "draft",
        base: row.get("base"),
        candidate: row.get("candidate"),
        reference: row.get("reference"),
        created_at: row.get("created_at"),
    })
}

fn agent_attachment(
    tx: &mut Transaction<'_>,
    account: AccountId,
    library: Uuid,
    commit: &str,
    path: &str,
    id: Uuid,
    usage: AttachmentAccess,
) -> Result<AgentAttachment> {
    let Some(mut files) = linked(tx, library, commit, path, Some(id))? else {
        return Ok(AgentAttachment::NotIndexed);
    };
    let Some(file) = files.pop() else {
        return Ok(AgentAttachment::Forbidden);
    };
    // Reserve once per authorized transfer, never for metadata shown in a document.
    if usage == AttachmentAccess::Download {
        if file.size > AGENT_FILE {
            return Err(Error::Limit);
        }
        let charged = tx.execute(
            "INSERT INTO rothcold_host.knowledge_downloads AS d (account,utc_day,bytes) VALUES ($1,$2,$3)
             ON CONFLICT (account) DO UPDATE SET utc_day=$2,bytes=CASE WHEN d.utc_day=$2 THEN d.bytes+$3 ELSE $3 END
             WHERE d.utc_day<$2 OR (d.utc_day=$2 AND d.bytes+$3 <= $4)",
            &[&account.as_uuid(), &(now() / 86400), &(file.size as i64), &AGENT_DAILY_BYTES],
        )?;
        if charged == 0 {
            return Err(Error::Limit);
        }
    }
    Ok(AgentAttachment::Linked(file))
}

fn linked(
    tx: &mut Transaction<'_>,
    library: Uuid,
    commit: &str,
    path: &str,
    only: Option<Uuid>,
) -> Result<Option<Vec<rothcold_noise_protocol::Attachment>>> {
    let ready = tx
        .query_opt(
            "SELECT 1 FROM host_knowledge_link_state WHERE library=$1 AND ready AND commit_id=$2",
            &[&library, &commit],
        )?
        .is_some();
    if !ready {
        return Ok(None);
    }
    Ok(Some(
        tx.query(
            "SELECT a.id,a.filename,a.mime,a.kind,a.size FROM host_knowledge_links l JOIN host_attachments a ON a.id=l.attachment WHERE l.library=$1 AND l.path=$2 AND l.commit_id=$3 AND ($4::uuid IS NULL OR a.id=$4)",
            &[&library, &path, &commit, &only],
        )?
        .iter()
        .map(crate::files::attachment)
        .collect(),
    ))
}

fn key(row: &postgres::Row) -> Result<Key> {
    Ok(Key {
        id: row.get("id"),
        algorithm: row.get("algorithm"),
        fingerprint: row
            .get::<_, &[u8]>("fingerprint")
            .try_into()
            .map_err(|_| Error::Storage)?,
        comment: row.get("comment"),
        added_at: row.get("added_at"),
    })
}

fn record_push(
    tx: &mut Transaction<'_>,
    library: Uuid,
    update: &RefUpdate,
    owner: KeyOwner,
    binding: Option<Uuid>,
) -> Result<()> {
    tx.execute(
        "INSERT INTO host_knowledge_pushes (library,reference,old_id,new_id,pusher,binding,recorded_at) VALUES ($1,$2,$3,$4,$5,$6,$7)",
        &[&library, &update.reference, &update.old, &update.new, &if owner == KeyOwner::Agent { "agent" } else { "user" }, &binding, &now()],
    )?;
    Ok(())
}

/// The Agent's knowledge access is enabled and its key belongs to the current grant.
fn agent_may_use_git(
    tx: &mut Transaction<'_>,
    key: Uuid,
    generation: Option<i64>,
    binding: Uuid,
) -> Result<bool> {
    if multi::active(tx)? {
        return multi::may_use_git(tx, key);
    }
    Ok(tx
        .query_opt(
            "SELECT 1 FROM host_integration i, host_knowledge_agent a WHERE i.singleton AND a.singleton AND i.verifier IS NOT NULL AND i.generation=$1 AND a.access AND EXISTS (SELECT 1 FROM host_knowledge_libraries l WHERE l.binding=$2 AND l.bound_generation=i.generation)",
            &[&generation, &binding],
        )?
        .is_some())
}

pub(crate) fn ensure_global(tx: &mut Transaction<'_>) -> Result<Uuid> {
    if let Some(row) = tx.query_opt(
        "SELECT id FROM host_knowledge_libraries WHERE kind='global'",
        &[],
    )? {
        return Ok(row.get(0));
    }
    let id = new_id()?;
    tx.execute(
        "INSERT INTO host_knowledge_libraries (id,kind,name,created_at,git_name) VALUES ($1,'global',$2,$3,$4)",
        &[&id, &GLOBAL_NAME, &now(), &git_names::GLOBAL],
    )?;
    Ok(id)
}

fn libraries(tx: &mut Transaction<'_>, only: Option<Uuid>) -> Result<Vec<Library>> {
    Ok(tx
        .query(
            "SELECT l.id,l.kind,l.name,l.created_at,CASE WHEN (SELECT enabled=1 FROM ma_state WHERE singleton=1) THEN k.binding
                         WHEN i.verifier IS NOT NULL AND l.bound_generation=i.generation THEN l.binding END AS binding,
                    a.username,l.git_name
               FROM host_knowledge_libraries l LEFT JOIN ma_knowledge k ON k.library=l.id, host_integration i, host_account a
              WHERE i.singleton AND a.singleton AND ($1::uuid IS NULL OR l.id=$1)
              ORDER BY l.kind='agent', l.created_at, l.id",
            &[&only],
        )?
        .into_iter()
        .map(|row| Library {
            id: row.get(0),
            kind: if row.get::<_, &str>(1) == "global" { LibraryKind::Global } else { LibraryKind::Agent },
            name: row.get(2),
            created_at: row.get(3),
            binding: row.get(4),
            git_target: GitTarget::named(row.get(5), row.get(6)).unwrap_or_else(|| GitTarget::Id(row.get(0))),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ED25519: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFFfA0OACR+mi0OznVXPok57YjiINlBKfyEjvGkSP2cX synthetic@example";
    const RSA_2048: &str = "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABAQDF3X0RxTj7vtFrj9X6gJxHTU8DPJyehbIELMp8RB0zbEKOo7jmmvI41PdzxEwO5iebFJR62V7DwKnsZoY3Z9fma5i6IrQoCU8e+mWxgVXzoAbGvEGN6+wW+bmTjb6XJUlBBC5CIwdKPLA1SkXHjDNY+iPNi///8VUAp0Sz5/ZPS9NUyyNc02exPhNCb48mmzi4k++QBz1N4H+wIRmf1bmLc8sU+FNBgE70q3ZhmPpJilKbVUAw+ZbA/VTnAMw/YNYB82Q86oGh7i3O7xmhM6tKTxEvkLxuWPNGvxPJk/4LUWXG5HDuAXKhr4kEQZ//1+2kCHforvK4bRme53H6yLZZ s";
    const RSA_3072: &str = "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABgQDZKTQbicFb5Fn6ke7naqKhYb2v3MmlFUiRKRRF8Q5zdMqtYNQruIq+Zb2t/uDqVwZwSsGtL2FmpRNCKZrzkjg3Zv8l2xCE+MXyRDcfE+7v+4bLeGcnk/JwHbwVWV7cG4e3KVP7DUc1vTHxTtxFKd6TeCthPQZtXV39WaYSGJdYDK8OpC37dKTsoCuEXR/jr4MNuMZkkAZPiKeTCpRDJr5t34vVD8/2zA3MDDWifMSo8DmTXKUdkUxrsYnqSgEvJ8GfEhkYGBPPUpABJHsd8YVwqixtxWV0XihSDqd6Va3IDQxpRw7JnsFsJPlWgJt0dJ4eIwAKGeusN3D/JGkrBbbYJb5UjolDnwn4bJg2vjEiqE9UpsvCXWakKrZTFRvJWix5ILkAz1CweA0MY3gTAIOMdSIqRmB5PmFvU45sPOfQr7kJEE7F4YsjS7NUA/0nROeKYzyMbAaS3jr1rPI8vC8JV62ZfOfStXo/xvSDDxPEC+LMGiN4T6RY5nN/ieQMG+s= s";

    #[test]
    fn public_keys_parse_and_fingerprint_like_ssh_keygen() -> Result<()> {
        let key = parse_public_key(ED25519, KeyOwner::Agent)?;
        assert_eq!(key.algorithm, "ssh-ed25519");
        assert_eq!(key.comment, "synthetic@example");
        assert_eq!(
            key.display_fingerprint(),
            "SHA256:mskTYBA3qUJMLx2Et5Oa0JbOrkfALm/wd/HJNlxALqk"
        );
        let renamed = parse_public_key(
            &ED25519.replace("synthetic@example", "other"),
            KeyOwner::User,
        )?;
        assert_eq!(renamed.fingerprint, key.fingerprint);
        Ok(())
    }

    #[test]
    fn private_keys_and_unsupported_algorithms_are_refused() {
        for input in [
            "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----",
            "b3BlbnNzaC1rZXktdjE openssh-key-v1",
            "ssh-dss AAAAB3NzaC1kc3MAAACBAP==",
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMq",
            "ssh-rsa AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl",
            "",
        ] {
            assert!(parse_public_key(input, KeyOwner::User).is_err(), "{input}");
        }
        let ecdsa = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBH3tSZQhXvRgzlIXNMP7ObAVIKb2tonJwtrtyoAGOIMF9ohoi/Bax10an8RgSB7aTXYRPiGh2SLA5pMgn9LVBGQ= s";
        assert!(parse_public_key(ecdsa, KeyOwner::User).is_ok());
        assert!(parse_public_key(ecdsa, KeyOwner::Agent).is_err());
        assert!(parse_public_key(RSA_3072, KeyOwner::User).is_ok());
        assert!(parse_public_key(RSA_2048, KeyOwner::User).is_err());
    }
}
