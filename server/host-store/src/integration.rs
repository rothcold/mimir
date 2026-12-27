use crate::{
    AccountId, DeviceScope, Error, Result, Store,
    auth::{constant_eq, hash, now},
    random,
    workspaces::lock_workspace,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use postgres::Transaction;
use rothcold_noise_protocol::Key;

const PUSH_LIFETIME: i64 = 120;
const MAX_PUSH_HANDLES: i64 = 16;

pub struct Integration {
    account: AccountId,
    pub(crate) generation: i64,
    pub(crate) epoch: i64,
    token: Key,
    pub(crate) connection: Key,
    push_only: bool,
    pub(crate) source_ip: Option<std::net::IpAddr>,
}

impl Integration {
    pub fn with_observed_ip(mut self, peer: Option<std::net::IpAddr>) -> Self {
        self.source_ip = peer;
        self
    }

    pub fn account(&self) -> AccountId {
        self.account
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct IntegrationStatus {
    pub bound: bool,
    pub last_seen: Option<i64>,
}

impl Store {
    pub fn integration_status(&mut self, scope: &DeviceScope) -> Result<IntegrationStatus> {
        self.with_device(scope, |tx| {
            let row = tx.query_one(
                "SELECT verifier IS NOT NULL,last_seen FROM host_integration WHERE singleton",
                &[],
            )?;
            Ok(IntegrationStatus {
                bound: row.get(0),
                last_seen: row.get(1),
            })
        })
    }

    pub fn issue_integration(&mut self, scope: &DeviceScope) -> Result<String> {
        let raw = random::<32>()?;
        let verifier = hash(b"integration-token", &[&raw]);
        let knowledge = self.knowledge;
        self.with_device(scope, |tx| {
            change_grant(tx, scope.account(), Some(&verifier))?;
            if knowledge {
                crate::knowledge::agent::bind_manual_grant(tx)?;
            }
            Ok(())
        })?;
        Ok(URL_SAFE_NO_PAD.encode(raw))
    }

    pub fn revoke_integration(&mut self, scope: &DeviceScope) -> Result<()> {
        self.with_device(scope, |tx| change_grant(tx, scope.account(), None))
    }

    /// Replaces a consumer, or issues an independent short-lived push-only handle.
    pub fn connect_integration(&mut self, token: &str, push_only: bool) -> Result<String> {
        self.connect_integration_scoped(token, push_only)
            .map(|(_, connection)| connection)
    }

    pub fn connect_integration_scoped(
        &mut self,
        token: &str,
        push_only: bool,
    ) -> Result<(AccountId, String)> {
        let token = verifier(b"integration-token", token)?;
        let raw = random::<32>()?;
        let connection = hash(b"integration-connection", &[&raw]);
        let can_activate = self.pairing && !push_only;
        let knowledge = self.knowledge;
        let account = self.control(|tx| {
            let account = match routed_account(tx, &token)? {
                Some(account) => {
                    lock_workspace(tx, account)?;
                    grant(tx, &token)?;
                    account
                }
                None if can_activate => {
                    let account = crate::pairing::candidate_account(tx, &token)?
                        .or(routed_account(tx, &token)?)
                        .ok_or(Error::Unauthorized)?;
                    lock_workspace(tx, account)?;
                    // A concurrent first connect may already have activated this same token.
                    match grant(tx, &token) {
                        Ok(_) => (),
                        Err(Error::Unauthorized) => {
                            crate::pairing::activate_candidate(tx, account, &token, knowledge)?
                        }
                        Err(err) => return Err(err),
                    }
                    account
                }
                None => return Err(Error::Unauthorized),
            };
            let time = now();
            if push_only {
                tx.execute(
                    "DELETE FROM host_push_handles WHERE expires_at<=$1",
                    &[&time],
                )?;
                let count: i64 = tx
                    .query_one("SELECT count(*) FROM host_push_handles", &[])?
                    .get(0);
                if count >= MAX_PUSH_HANDLES {
                    return Err(Error::Limit);
                }
                tx.execute(
                    "INSERT INTO host_push_handles VALUES($1,$2)",
                    &[&&connection[..], &(time + PUSH_LIFETIME)],
                )?;
            } else {
                tx.execute(
                    "UPDATE host_integration SET epoch=epoch+1,connection=$1 WHERE singleton",
                    &[&&connection[..]],
                )?;
                crate::interrupt(tx)?;
            }
            touch(tx, !push_only)?;
            Ok(account)
        })?;
        Ok((account, URL_SAFE_NO_PAD.encode(raw)))
    }

    /// Authenticate both headers. Every operation also rechecks this lease at its commit boundary.
    pub fn authenticate_integration(
        &mut self,
        token: &str,
        connection: &str,
    ) -> Result<Integration> {
        let token = verifier(b"integration-token", token)?;
        let connection = verifier(b"integration-connection", connection)?;
        self.grant_transaction(&token, |tx, account| {
            let (generation, epoch, expected) = grant(tx, &token)?;
            let push_only = !expected.is_some_and(|k| constant_eq(&connection, &k));
            if push_only {
                check_push_handle(tx, &connection)?;
            }
            Ok(Integration {
                account,
                generation,
                epoch,
                token,
                connection,
                push_only,
                source_ip: None,
            })
        })
    }

    /// A preflight check is not a successful request and does not change last_seen.
    pub fn check_integration(&mut self, integration: &Integration) -> Result<()> {
        self.inspect_integration(integration, |_, _| Ok(()))
    }

    pub(crate) fn inspect_integration<T>(
        &mut self,
        integration: &Integration,
        f: impl FnOnce(&mut Transaction<'_>, &Integration) -> Result<T>,
    ) -> Result<T> {
        self.transaction(integration.account, |tx| {
            authorize(tx, integration, false)?;
            f(tx, integration)
        })
    }

    pub(crate) fn with_integration<T>(
        &mut self,
        integration: &Integration,
        allow_push: bool,
        f: impl FnOnce(&mut Transaction<'_>, &Integration) -> Result<T>,
    ) -> Result<T> {
        self.transaction(integration.account, |tx| {
            authorize(tx, integration, allow_push)?;
            let result = f(tx, integration)?;
            touch(tx, !integration.push_only)?;
            Ok(result)
        })
    }

    pub(crate) fn grant_transaction<T>(
        &mut self,
        token: &Key,
        f: impl FnOnce(&mut Transaction<'_>, AccountId) -> Result<T>,
    ) -> Result<T> {
        self.control(|tx| {
            let account = routed_account(tx, token)?.ok_or(Error::Unauthorized)?;
            lock_workspace(tx, account)?;
            f(tx, account)
        })
    }

    pub(crate) fn with_integration_poll<T>(
        &mut self,
        integration: &Integration,
        f: impl FnOnce(&mut Transaction<'_>, &Integration) -> Result<T>,
    ) -> Result<T> {
        let pairing = self.pairing;
        self.with_integration(integration, false, |tx, i| {
            let result = f(tx, i)?;
            if pairing {
                crate::pairing::ready(tx, i)?;
            }
            Ok(result)
        })
    }

    /// Call once on starting the hosted service, never when opening a request connection.
    pub fn recover_after_restart(&mut self) -> Result<()> {
        let mut after = None;
        loop {
            let page = self.workspace_page(after)?;
            if page.is_empty() {
                return Ok(());
            }
            for account in page {
                self.transaction(account, |tx| {
                    tx.execute("UPDATE host_integration SET connection=NULL,epoch=epoch+1,consumer_seen=NULL WHERE singleton", &[])?;
                    tx.execute("DELETE FROM host_push_handles", &[])?;
                    if crate::multi::postgres::enabled(tx)? {
                        crate::multi::recover(&mut crate::multi::postgres::Workspace::new(tx, None))?;
                    }
                    crate::interrupt(tx)
                })?;
                after = Some(account);
            }
        }
    }
}

fn routed_account(tx: &mut Transaction<'_>, token: &Key) -> Result<Option<AccountId>> {
    Ok(tx
        .query_opt(
            "SELECT account FROM rothcold_host.grant_routes WHERE verifier=$1",
            &[&&token[..]],
        )?
        .map(|row| AccountId::from_database(row.get(0))))
}

pub(crate) fn verifier(domain: &[u8], raw: &str) -> Result<Key> {
    if raw.len() != 43 {
        return Err(Error::Unauthorized);
    }
    let decoded = URL_SAFE_NO_PAD
        .decode(raw)
        .map_err(|_| Error::Unauthorized)?;
    if decoded.len() != 32 {
        return Err(Error::Unauthorized);
    }
    Ok(hash(domain, &[&decoded]))
}
pub(crate) fn grant(tx: &mut Transaction<'_>, token: &Key) -> Result<(i64, i64, Option<Vec<u8>>)> {
    let row = tx.query_one(
        "SELECT generation,epoch,verifier,connection FROM host_integration WHERE singleton",
        &[],
    )?;
    if !row
        .get::<_, Option<Vec<u8>>>(2)
        .is_some_and(|v| constant_eq(token, &v))
    {
        return Err(Error::Unauthorized);
    }
    Ok((row.get(0), row.get(1), row.get(3)))
}
fn authorize(tx: &mut Transaction<'_>, integration: &Integration, allow_push: bool) -> Result<()> {
    let (generation, epoch, expected) = grant(tx, &integration.token)?;
    if generation != integration.generation {
        return Err(Error::Unauthorized);
    }
    if integration.push_only {
        if !allow_push {
            return Err(Error::Unauthorized);
        }
        check_push_handle(tx, &integration.connection)?;
    } else if epoch != integration.epoch
        || !expected.is_some_and(|k| constant_eq(&integration.connection, &k))
    {
        return Err(Error::Unauthorized);
    }
    Ok(())
}
pub(crate) fn touch(tx: &mut Transaction<'_>, consumer: bool) -> Result<()> {
    tx.execute("UPDATE host_integration SET last_seen=$1,consumer_seen=CASE WHEN $2 THEN $1 ELSE consumer_seen END WHERE singleton", &[&now(),&consumer])?;
    Ok(())
}
fn check_push_handle(tx: &mut Transaction<'_>, connection: &Key) -> Result<()> {
    if tx
        .query_opt(
            "SELECT 1 FROM host_push_handles WHERE verifier=$1 AND expires_at>$2",
            &[&&connection[..], &now()],
        )?
        .is_none()
    {
        return Err(Error::Unauthorized);
    }
    Ok(())
}
pub(crate) fn change_grant(
    tx: &mut Transaction<'_>,
    account: AccountId,
    token: Option<&Key>,
) -> Result<()> {
    crate::pairing::invalidate_pairs(tx, account)?;
    let keys = tx
        .query_one(
            "SELECT to_regclass('rothcold_host.knowledge_keys') IS NOT NULL",
            &[],
        )?
        .get::<_, bool>(0);
    crate::knowledge::agent::grant_changed(tx, account, keys)?;
    if let Some(token) = token {
        tx.execute("INSERT INTO rothcold_host.grant_routes (account,verifier) VALUES ($1,$2) ON CONFLICT (account) DO UPDATE SET verifier=EXCLUDED.verifier", &[&account.as_uuid(), &&token[..]])?;
    } else {
        tx.execute(
            "DELETE FROM rothcold_host.grant_routes WHERE account=$1",
            &[&account.as_uuid()],
        )?;
    }
    tx.execute("UPDATE host_integration SET generation=generation+1,epoch=epoch+1,verifier=$1,connection=NULL,last_seen=NULL,consumer_seen=NULL WHERE singleton", &[&token.map(<[u8; 32]>::as_slice)])?;
    tx.execute("DELETE FROM host_push_handles", &[])?;
    crate::interrupt(tx)
}
