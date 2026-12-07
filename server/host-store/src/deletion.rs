//! Owner-initiated account deletion and the first password for accounts without one.
use crate::{
    AccountId, DeviceScope, Error, Result, Store,
    auth::{
        MAX_PASSWORD_BYTES, check_device, constant_eq, new_password, password_hash,
        reserve_password_attempt,
    },
    workspaces::{control_path, directory_lock, lock_workspace},
};
use postgres::Transaction;
use uuid::Uuid;
use zeroize::Zeroizing;

impl Store {
    /// Installs a first password. Accounts that already have one use `change_password`.
    /// Existing devices stay signed in: no earlier password could have been exposed.
    pub fn set_password(&mut self, scope: &DeviceScope, new: &str) -> Result<()> {
        let (salt, verifier) = new_password(new)?;
        self.with_device(scope, |tx| {
            if tx.execute(
                "UPDATE host_account SET salt=$1,verifier=$2 WHERE singleton AND salt IS NULL",
                &[&&salt[..], &&verifier[..]],
            )? == 0
            {
                return Err(Error::Conflict("Account already has a password"));
            }
            Ok(())
        })
    }

    /// Verifies the account password, then deletes the account and its workspace in one
    /// transaction. `before_commit` runs inside that transaction after every delete statement;
    /// an error from it rolls the deletion back. Returns the deleted account so the caller can
    /// remove its private files.
    pub fn delete_account(
        &mut self,
        scope: &DeviceScope,
        password: &str,
        before_commit: impl FnOnce(AccountId) -> Result<()>,
    ) -> Result<AccountId> {
        let (salt, verifier, epoch) = self.with_device(scope, |tx| {
            reserve_password_attempt(tx)?;
            let row = tx.query_one(
                "SELECT salt,verifier,epoch FROM host_account WHERE singleton",
                &[],
            )?;
            let salt = row.try_get::<_, Option<Vec<u8>>>("salt")?;
            let verifier = row.try_get::<_, Option<Vec<u8>>>("verifier")?;
            match (salt, verifier) {
                (Some(salt), Some(verifier)) => Ok((
                    salt,
                    Zeroizing::new(verifier),
                    row.try_get::<_, i64>("epoch")?,
                )),
                _ => Err(Error::Conflict(
                    "Set a password before deleting the account",
                )),
            }
        })?;
        if password.is_empty()
            || password.len() > MAX_PASSWORD_BYTES
            || !constant_eq(&password_hash(password, &salt)?[..], &verifier[..])
        {
            return Err(Error::Invalid("Password is incorrect"));
        }
        let account = scope.account();
        self.control(|tx| {
            // Same order as enrollment: the account directory, then the workspace.
            directory_lock(tx)?;
            lock_workspace(tx, account)?;
            check_device(tx, scope)?;
            let current: i64 = tx
                .query_one("SELECT epoch FROM host_account WHERE singleton", &[])?
                .try_get(0)?;
            if current != epoch {
                return Err(Error::Unauthorized);
            }
            purge(tx, account)?;
            before_commit(account)?;
            Ok(account)
        })
    }

    /// Deletes every listed account that still exists, such as one restored from a backup
    /// taken before its deletion. Returns the accounts deleted now.
    pub fn purge_deleted_accounts(&mut self, accounts: &[Uuid]) -> Result<Vec<AccountId>> {
        let mut purged = Vec::new();
        for id in accounts {
            let account = AccountId::from_database(*id);
            let deleted = self.control(|tx| {
                directory_lock(tx)?;
                if tx
                    .query_opt("SELECT 1 FROM rothcold_host.accounts WHERE id=$1", &[id])?
                    .is_none()
                {
                    return Ok(false);
                }
                purge(tx, account)?;
                Ok(true)
            })?;
            if deleted {
                purged.push(account);
            }
        }
        Ok(purged)
    }
}

/// Routes, onboarding identities, pairing state and the workspace schema. Onboarding and pairing
/// rows reference the account with ON DELETE CASCADE.
fn purge(tx: &mut Transaction<'_>, account: AccountId) -> Result<()> {
    control_path(tx)?;
    let id = account.as_uuid();
    tx.execute(
        "DELETE FROM rothcold_host.device_routes WHERE account=$1",
        &[&id],
    )?;
    tx.execute(
        "DELETE FROM rothcold_host.grant_routes WHERE account=$1",
        &[&id],
    )?;
    tx.batch_execute(&format!(
        "DROP SCHEMA IF EXISTS {} CASCADE",
        account.schema()
    ))?;
    if tx.execute("DELETE FROM rothcold_host.accounts WHERE id=$1", &[&id])? != 1 {
        return Err(Error::Missing);
    }
    Ok(())
}
