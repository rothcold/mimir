//! Explicit knowledge restore (ADR 0003 D2). A database dump cannot prove that its key
//! revocations are current. Only the offline restore command invalidates the keys.
use super::super::{AccountId, Result, Store, auth::now, workspaces::directory_lock};
use uuid::Uuid;

/// An open proposal or conflict and the commit its ref must still hold.
#[derive(Clone, Debug)]
pub struct OpenItem {
    pub id: Uuid,
    pub proposal: bool,
    /// The proposals or work branch the item came from, if any.
    pub reference: Option<String>,
    pub candidate: String,
}

impl Store {
    /// Every library of every workspace.
    pub fn every_knowledge_library(&mut self) -> Result<Vec<(AccountId, Uuid)>> {
        self.knowledge_enabled()?;
        let mut all = Vec::new();
        let mut after = None;
        loop {
            let page = self.workspace_page(after)?;
            let Some(last) = page.last().copied() else {
                return Ok(all);
            };
            for account in page {
                let ids: Vec<Uuid> = self.transaction(account, |tx| {
                    Ok(tx
                        .query("SELECT id FROM host_knowledge_libraries ORDER BY id", &[])?
                        .into_iter()
                        .map(|row| row.get(0))
                        .collect())
                })?;
                all.extend(ids.into_iter().map(|id| (account, id)));
            }
            after = Some(last);
        }
    }

    /// A bundle may be newer than the dump, but cannot lose a recorded main commit.
    pub fn recorded_knowledge_main(
        &mut self,
        account: AccountId,
        library: Uuid,
    ) -> Result<Option<String>> {
        self.knowledge_enabled()?;
        self.transaction(account, |tx| {
            Ok(tx.query_one(
                "SELECT COALESCE(
                    (SELECT new_id FROM host_knowledge_pushes WHERE library=$1 AND reference='refs/heads/main' ORDER BY seq DESC LIMIT 1),
                    (SELECT commit_id FROM host_knowledge_link_state WHERE library=$1))",
                &[&library],
            )?.get(0))
        })
    }

    /// After a restore: every Agent key becomes a tombstone and every user key is deleted
    /// (contract D8). No key request stays open, so an Agent cannot report a key it made for a
    /// request from before the backup. A bound Agent shows `failed` until the owner
    /// regenerates its key; nothing asks for a key on its own.
    pub fn invalidate_knowledge_keys(&mut self) -> Result<()> {
        self.knowledge_enabled()?;
        self.control(|tx| {
            directory_lock(tx)?;
            tx.execute(
                "UPDATE rothcold_host.knowledge_keys SET revoked_at=$1 WHERE owner='agent' AND revoked_at IS NULL",
                &[&now()],
            )?;
            tx.execute(
                "DELETE FROM rothcold_host.knowledge_keys WHERE owner='user'",
                &[],
            )?;
            Ok(())
        })?;
        let mut after = None;
        loop {
            let page = self.workspace_page(after)?;
            let Some(last) = page.last().copied() else {
                return Ok(());
            };
            for account in page {
                self.transaction(account, |tx| {
                    tx.execute("UPDATE ma_knowledge SET key_request=NULL,access_epoch=access_epoch+1 WHERE access", &[])?;
                    tx.execute(
                        "UPDATE host_knowledge_agent SET key_request=NULL,key_reason=NULL,key_generation=NULL,key_sent_at=NULL,key_updated_at=$1,
                           key_state=CASE WHEN EXISTS (SELECT 1 FROM host_integration i, host_knowledge_libraries l
                                                        WHERE i.singleton AND i.verifier IS NOT NULL AND l.binding IS NOT NULL AND l.bound_generation=i.generation)
                                          THEN 'failed' ELSE 'none' END
                         WHERE singleton",
                        &[&now()],
                    )?;
                    Ok(())
                })?;
            }
            after = Some(last);
        }
    }

    /// Open proposals and conflicts of one library.
    pub fn open_knowledge_items(
        &mut self,
        account: AccountId,
        library: Uuid,
    ) -> Result<Vec<OpenItem>> {
        self.knowledge_enabled()?;
        self.transaction(account, |tx| {
            Ok(tx
                .query(
                    "SELECT id,kind,reference,candidate FROM host_knowledge_pending WHERE library=$1 AND state IN ('open','draft') ORDER BY id",
                    &[&library],
                )?
                .into_iter()
                .map(|row| OpenItem {
                    id: row.get(0),
                    proposal: row.get::<_, &str>(1) == "proposal",
                    reference: row.get(2),
                    candidate: row.get(3),
                })
                .collect())
        })
    }

    /// Marks open items whose ref no longer holds their candidate as stale.
    pub fn stale_knowledge_items(&mut self, account: AccountId, ids: &[Uuid]) -> Result<()> {
        self.knowledge_enabled()?;
        self.transaction(account, |tx| {
            tx.execute(
                "UPDATE host_knowledge_pending SET state='stale',updated_at=$2 WHERE id=ANY($1) AND state IN ('open','draft')",
                &[&ids, &now()],
            )?;
            Ok(())
        })
    }
}
