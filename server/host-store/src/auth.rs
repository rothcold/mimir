use crate::{
    AccountId, Error, Result, Store, new_id, random,
    workspaces::{
        account_for_username, control_path, create_workspace, directory_lock, lock_workspace,
    },
};
use argon2::{Algorithm, Argon2, Params, Version};
use postgres::{Row, Transaction};
use ring::{digest, signature};
use rothcold_noise_protocol::{
    Key,
    v1::{self, Device},
};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;
use zeroize::Zeroizing;

const DEVICE_LIFETIME: i64 = 30 * 24 * 60 * 60;
/// Device lists show activity to the minute; finer writes would add a row update to every request.
const ACTIVITY_INTERVAL: i64 = 60;
const LOGIN_LIMIT: i32 = 8;
const LOGIN_WINDOW: i64 = 60;
pub(crate) const MAX_PASSWORD_BYTES: usize = 512;

pub struct DeviceScope {
    account: AccountId,
    pub(crate) id: Uuid,
    pin: Key,
    connector: &'static str,
    verifier: Key,
}

impl DeviceScope {
    pub fn account(&self) -> AccountId {
        self.account
    }
}

pub struct NativeLogin {
    pub device: Device,
    pub credential: Key,
    pub scope: DeviceScope,
}

/// Connector code must supply the pin and handshake binding of this verified browser transport.
pub struct BrowserProof<'a> {
    pub pin: &'a Key,
    pub binding: &'a Key,
    pub public_key: &'a [u8],
    pub signature: &'a [u8],
}
impl BrowserProof<'_> {
    fn verify(&self, id: Option<Uuid>) -> Result<Key> {
        if self.public_key.len() != 65 || self.signature.len() != 64 {
            return Err(Error::Unauthorized);
        }
        let id = id.map(|id| id.to_string());
        let message = v1::browser_proof(
            self.pin,
            self.binding,
            id.is_none(),
            id.as_deref().unwrap_or(""),
            self.public_key,
        );
        signature::UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_FIXED, self.public_key)
            .verify(&message, self.signature)
            .map_err(|_| Error::Unauthorized)?;
        Ok(hash(b"browser-device", &[self.pin, self.public_key]))
    }
}

impl Store {
    /// Local administration only. Never expose through Noise or a connector.
    pub fn create_account(&mut self, username: &str, password: &str) -> Result<()> {
        validate_new_username(username)?;
        let (salt, verifier) = new_password(password)?;
        self.control(|tx| {
            directory_lock(tx)?;
            if tx
                .query_opt("SELECT id FROM rothcold_host.accounts LIMIT 1", &[])?
                .is_some()
            {
                return Err(Error::Conflict("Hosted account already exists"));
            }
            create_workspace(tx, username, Some((&salt, &verifier[..])))?;
            Ok(())
        })
    }

    /// Atomically invalidates all devices in the only account. Never choose among accounts.
    pub fn reset_password(&mut self, password: &str) -> Result<()> {
        self.reset_account_password(None, password)
    }

    /// Local administration only. Does not change the account's authorized Hermes grant.
    pub fn reset_account_password(&mut self, username: Option<&str>, password: &str) -> Result<()> {
        let (salt, verifier) = new_password(password)?;
        self.control(|tx| {
            directory_lock(tx)?;
            let account = if let Some(username) = username {
                account_for_username(tx, username)?.ok_or(Error::Missing)?
            } else {
                let accounts = tx.query("SELECT id FROM rothcold_host.accounts LIMIT 2", &[])?;
                match accounts.as_slice() {
                    [row] => AccountId::from_database(row.get(0)),
                    [] => return Err(Error::Missing),
                    _ => return Err(Error::Conflict("Specify the hosted account username")),
                }
            };
            lock_workspace(tx, account)?;
            replace_password(tx, account, &salt, &verifier[..])
        })
    }

    pub fn change_password(
        &mut self,
        scope: &DeviceScope,
        current_password: &str,
        new_password: &str,
    ) -> Result<()> {
        let (salt, verifier, epoch) = self.with_device(scope, |tx| {
            validate_new_password(new_password)?;
            reserve_password_attempt(tx)?;
            let row = tx.query_one(
                "SELECT salt,verifier,epoch FROM host_account WHERE singleton",
                &[],
            )?;
            let salt = row.try_get::<_, Option<Vec<u8>>>("salt")?;
            let verifier = row.try_get::<_, Option<Vec<u8>>>("verifier")?;
            Ok((
                salt.ok_or(Error::Invalid("Account does not have a password"))?,
                Zeroizing::new(verifier.ok_or(Error::Invalid("Account does not have a password"))?),
                row.try_get::<_, i64>("epoch")?,
            ))
        })?;
        if current_password.is_empty()
            || current_password.len() > MAX_PASSWORD_BYTES
            || !constant_eq(&password_hash(current_password, &salt)?[..], &verifier[..])
        {
            // Invalid credentials are not an invalid device session.
            return Err(Error::Invalid("Current password is incorrect"));
        }
        let salt = random::<16>()?;
        let verifier = password_hash(new_password, &salt)?;
        // Reset, revocation and competing changes all use the same workspace lock.
        self.with_device(scope, |tx| {
            let current_epoch: i64 = tx
                .query_one("SELECT epoch FROM host_account WHERE singleton", &[])?
                .try_get(0)?;
            if current_epoch != epoch {
                return Err(Error::Unauthorized);
            }
            replace_password(tx, scope.account, &salt, &verifier[..])
        })
    }

    pub fn login_native(
        &mut self,
        pin: &Key,
        username: &str,
        password: &str,
        name: &str,
    ) -> Result<NativeLogin> {
        let name = device_name(name)?;
        let route = self.verify_password(username, password)?;
        let credential = random()?;
        let (device, scope) = self.create_device(
            route,
            username,
            pin,
            "native",
            hash(b"native-device", &[pin, &credential]),
            name,
        )?;
        Ok(NativeLogin {
            device,
            credential,
            scope,
        })
    }

    pub fn register_browser(
        &mut self,
        proof: BrowserProof<'_>,
        username: &str,
        password: &str,
        name: &str,
    ) -> Result<(Device, DeviceScope)> {
        let name = device_name(name)?;
        let verifier = proof.verify(None)?;
        let route = self.verify_password(username, password)?;
        self.create_device(route, username, proof.pin, "browser", verifier, name)
    }

    pub fn resume_native(&mut self, pin: &Key, credential: &Key) -> Result<(Device, DeviceScope)> {
        let verifier = hash(b"native-device", &[pin, credential]);
        self.control(|tx| {
            let route = tx.query_opt("SELECT id,account FROM rothcold_host.device_routes WHERE pin=$1 AND native_verifier=$2", &[&&pin[..], &&verifier[..]])?.ok_or(Error::Unauthorized)?;
            let account = AccountId::from_database(route.get(1));
            lock_workspace(tx, account)?;
            let scope = DeviceScope { account, id: route.get(0), pin: *pin, connector: "native", verifier };
            Ok((check_device(tx, &scope)?, scope))
        })
    }

    pub fn resume_browser(
        &mut self,
        proof: BrowserProof<'_>,
        id: Uuid,
    ) -> Result<(Device, DeviceScope)> {
        let verifier = proof.verify(Some(id))?;
        self.control(|tx| {
            let account = tx.query_opt("SELECT account FROM rothcold_host.device_routes WHERE id=$1 AND pin=$2 AND native_verifier IS NULL", &[&id, &&proof.pin[..]])?.ok_or(Error::Unauthorized)?;
            let account = AccountId::from_database(account.get(0));
            lock_workspace(tx, account)?;
            let scope = DeviceScope { account, id, pin: *proof.pin, connector: "browser", verifier };
            Ok((check_device(tx, &scope)?, scope))
        })
    }

    pub fn check_device(&mut self, scope: &DeviceScope) -> Result<Device> {
        self.transaction(scope.account, |tx| check_device(tx, scope))
    }

    pub fn devices(
        &mut self,
        scope: &DeviceScope,
        after: i64,
        limit: u16,
    ) -> Result<Vec<(i64, Device)>> {
        let limit = i64::from(limit.clamp(1, 128));
        self.with_device(scope, |tx| tx.query("SELECT d.seq,d.id,d.name,d.created_at,d.expires_at,d.connector,r.last_active_at FROM host_devices d JOIN rothcold_host.device_routes r ON r.id=d.id AND r.account=$5 AND r.pin=d.pin WHERE d.pin=$1 AND d.expires_at>$2 AND d.seq>$3 ORDER BY d.seq LIMIT $4", &[&&scope.pin[..], &now(), &after, &limit, &scope.account.as_uuid()])?.into_iter().map(|r| Ok((r.get("seq"), device(&r, r.get("last_active_at"))?))).collect())
    }

    pub fn revoke_device(&mut self, scope: &DeviceScope, id: Uuid) -> Result<()> {
        self.with_device(scope, |tx| {
            if tx.execute(
                "DELETE FROM host_devices WHERE id=$1 AND pin=$2",
                &[&id, &&scope.pin[..]],
            )? == 0
            {
                return Err(Error::Missing);
            }
            tx.execute(
                "DELETE FROM rothcold_host.device_routes WHERE id=$1 AND account=$2",
                &[&id, &scope.account.as_uuid()],
            )?;
            Ok(())
        })
    }

    pub fn logout(&mut self, scope: &DeviceScope) -> Result<()> {
        self.revoke_device(scope, scope.id)
    }

    pub(crate) fn with_device<T>(
        &mut self,
        scope: &DeviceScope,
        f: impl FnOnce(&mut Transaction<'_>) -> Result<T>,
    ) -> Result<T> {
        self.transaction(scope.account, |tx| {
            check_device(tx, scope)?;
            f(tx)
        })
    }

    fn create_device(
        &mut self,
        (account, epoch): (AccountId, i64),
        login: &str,
        pin: &Key,
        connector: &'static str,
        verifier: Key,
        name: &str,
    ) -> Result<(Device, DeviceScope)> {
        let email = self.onboarding && email_login_candidate(login);
        self.control(|tx| {
            if email {
                // Order new exact usernames before the workspace lock used by email binding.
                directory_lock(tx)?;
            }
            lock_workspace(tx, account)?;
            if email && account_for_login(tx, login, true)? != Some(account) {
                return Err(Error::Unauthorized);
            }
            if tx
                .query_one("SELECT epoch FROM host_account WHERE singleton", &[])?
                .get::<_, i64>(0)
                != epoch
            {
                return Err(Error::Unauthorized);
            }
            insert_device(tx, account, pin, connector, verifier, name)
        })
    }

    fn verify_password(&mut self, username: &str, password: &str) -> Result<(AccountId, i64)> {
        let email = self.onboarding && email_login_candidate(username);
        if (!valid_username(username) && !email)
            || password.is_empty()
            || password.len() > MAX_PASSWORD_BYTES
        {
            return Err(Error::Unauthorized);
        }
        // Persist the rate limit outside the password outcome; do not hold the workspace lock during Argon2.
        let snapshot = self.control(|tx| {
            let Some(account) = account_for_login(tx, username, email)? else {
                reserve_attempt(tx, "rothcold_host.unknown_login")?;
                return Ok(None);
            };
            lock_workspace(tx, account)?;
            reserve_password_attempt(tx)?;
            let row = tx.query_one(
                "SELECT salt,verifier,epoch FROM host_account WHERE singleton",
                &[],
            )?;
            let salt: Option<Vec<u8>> = row.try_get(0)?;
            let verifier: Option<Vec<u8>> = row.try_get(1)?;
            let epoch = row.try_get(2)?;
            Ok(salt
                .zip(verifier)
                .map(|(salt, verifier)| ((account, epoch), salt, Zeroizing::new(verifier))))
        })?;
        let (route, salt, verifier) = snapshot.map_or_else(
            || (None, vec![0; 16], Zeroizing::new(vec![0; 32])),
            |(route, salt, verifier)| (Some(route), salt, verifier),
        );
        let computed = password_hash(password, &salt)?;
        if constant_eq(&computed[..], &verifier) {
            return route.ok_or(Error::Unauthorized);
        }
        Err(Error::Unauthorized)
    }
}

fn email_login_candidate(login: &str) -> bool {
    login.len() <= 254
        && login.contains('@')
        && login.is_ascii()
        && !login
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
}

fn account_for_login(
    tx: &mut Transaction<'_>,
    login: &str,
    email: bool,
) -> Result<Option<AccountId>> {
    if !email {
        return account_for_username(tx, login);
    }
    // Prefer an exact legacy username. Never test one password against two accounts.
    Ok(tx.query_opt("SELECT id FROM (SELECT id,0 AS priority FROM rothcold_host.accounts WHERE username=$1 UNION ALL SELECT account,1 FROM rothcold_onboarding.account_identities WHERE email_key=$2) candidates ORDER BY priority LIMIT 1", &[&login, &login.to_ascii_lowercase()])?.map(|row| AccountId::from_database(row.get(0))))
}

/// Internal enrollment seams. The caller owns the verified identity transaction, never a wire ID.
pub(crate) fn provision_onboarding_tx(
    tx: &mut Transaction<'_>,
    username: &str,
    password: Option<(&[u8], &[u8])>,
) -> Result<Uuid> {
    validate_new_username(username)?;
    if password.is_some_and(|(salt, verifier)| salt.len() != 16 || verifier.len() != 32) {
        return Err(Error::Invalid("Invalid hosted password verifier"));
    }
    control_path(tx)?;
    directory_lock(tx)?;
    create_workspace(tx, username, password).map(AccountId::as_uuid)
}

pub(crate) fn account_for_live_device_tx(
    tx: &mut Transaction<'_>,
    scope: &DeviceScope,
) -> Result<Uuid> {
    with_onboarding_workspace(tx, scope.account, |tx| {
        check_device(tx, scope)?;
        Ok(scope.account.as_uuid())
    })
}

pub(crate) fn account_has_password_tx(
    tx: &mut Transaction<'_>,
    scope: &DeviceScope,
) -> Result<bool> {
    with_onboarding_workspace(tx, scope.account, |tx| {
        check_device(tx, scope)?;
        Ok(tx
            .query_one(
                "SELECT salt IS NOT NULL FROM host_account WHERE singleton",
                &[],
            )?
            .try_get(0)?)
    })
}

pub(crate) fn enroll_onboarding_native_tx(
    tx: &mut Transaction<'_>,
    account: Uuid,
    pin: &Key,
    name: &str,
) -> Result<NativeLogin> {
    let name = device_name(name)?;
    let credential = random()?;
    let account = AccountId::from_database(account);
    with_onboarding_workspace(tx, account, |tx| {
        let (device, scope) = insert_device(
            tx,
            account,
            pin,
            "native",
            hash(b"native-device", &[pin, &credential]),
            name,
        )?;
        Ok(NativeLogin {
            device,
            credential,
            scope,
        })
    })
}

pub(crate) fn enroll_onboarding_browser_tx(
    tx: &mut Transaction<'_>,
    account: Uuid,
    proof: BrowserProof<'_>,
    name: &str,
) -> Result<(Device, DeviceScope)> {
    let name = device_name(name)?;
    let verifier = proof.verify(None)?;
    let account = AccountId::from_database(account);
    with_onboarding_workspace(tx, account, |tx| {
        insert_device(tx, account, proof.pin, "browser", verifier, name)
    })
}

fn with_onboarding_workspace<T>(
    tx: &mut Transaction<'_>,
    account: AccountId,
    operation: impl FnOnce(&mut Transaction<'_>) -> Result<T>,
) -> Result<T> {
    control_path(tx)?;
    let result = lock_workspace(tx, account).and_then(|()| operation(tx));
    let restore = control_path(tx);
    result.and_then(|value| restore.map(|()| value))
}

fn insert_device(
    tx: &mut Transaction<'_>,
    account: AccountId,
    pin: &Key,
    connector: &'static str,
    verifier: Key,
    name: &str,
) -> Result<(Device, DeviceScope)> {
    let id = new_id()?;
    let time = now();
    let row = tx.query_opt("INSERT INTO host_devices(id,pin,connector,verifier,name,created_at,expires_at) VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING RETURNING id,name,created_at,expires_at,connector", &[&id, &&pin[..], &connector, &&verifier[..], &name, &time, &(time + DEVICE_LIFETIME)])?.ok_or(Error::Conflict("Device key already registered"))?;
    let native_verifier = (connector == "native").then_some(&verifier[..]);
    tx.execute("INSERT INTO rothcold_host.device_routes (id,account,pin,native_verifier,last_active_at) VALUES ($1,$2,$3,$4,$5)", &[&id,&account.as_uuid(),&&pin[..],&native_verifier,&time])?;
    Ok((
        device(&row, Some(time))?,
        DeviceScope {
            account,
            id,
            pin: *pin,
            connector,
            verifier,
        },
    ))
}

pub(crate) fn check_device(tx: &mut Transaction<'_>, scope: &DeviceScope) -> Result<Device> {
    let time = now();
    let row = tx.query_opt("SELECT id,name,created_at,expires_at,connector FROM host_devices WHERE id=$1 AND pin=$2 AND connector=$3 AND verifier=$4 AND expires_at>$5", &[&scope.id, &&scope.pin[..], &scope.connector, &&scope.verifier[..], &time])?.ok_or(Error::Unauthorized)?;
    // Record activity at most once per ACTIVITY_INTERVAL so ordinary requests stay read-only.
    tx.execute("UPDATE rothcold_host.device_routes SET last_active_at=$1 WHERE id=$2 AND account=$3 AND (last_active_at IS NULL OR last_active_at<=$4)", &[&time, &scope.id, &scope.account.as_uuid(), &(time - ACTIVITY_INTERVAL)])?;
    device(&row, Some(time))
}
fn device(row: &Row, last_active_at: Option<i64>) -> Result<Device> {
    Ok(Device {
        id: row.get::<_, Uuid>("id").to_string(),
        name: row.get("name"),
        created_at: row.get("created_at"),
        expires_at: row.get("expires_at"),
        kind: Some(match row.get::<_, &str>("connector") {
            "browser" => v1::DeviceKind::Browser,
            "native" => v1::DeviceKind::Native,
            _ => return Err(Error::Storage),
        }),
        last_active_at,
    })
}
fn device_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(Error::Invalid("Invalid device name"));
    }
    Ok(name)
}
pub(crate) fn valid_username(username: &str) -> bool {
    !username.is_empty()
        && username.len() <= 128
        && username == username.trim()
        && !username.chars().any(char::is_control)
}
pub(crate) fn validate_new_username(username: &str) -> Result<()> {
    if username.contains('@') {
        return Err(Error::Invalid("Usernames cannot contain @"));
    }
    if !valid_username(username) {
        return Err(Error::Invalid("Invalid username"));
    }
    Ok(())
}
pub(crate) fn replace_password(
    tx: &mut Transaction<'_>,
    account: AccountId,
    salt: &[u8],
    verifier: &[u8],
) -> Result<()> {
    if tx.execute(
        "UPDATE host_account SET salt=$1,verifier=$2,epoch=epoch+1 WHERE singleton",
        &[&salt, &verifier],
    )? == 0
    {
        return Err(Error::Missing);
    }
    tx.execute("DELETE FROM host_devices", &[])?;
    tx.execute(
        "DELETE FROM rothcold_host.device_routes WHERE account=$1",
        &[&account.as_uuid()],
    )?;
    tx.execute(
        "UPDATE host_workspace SET login_window=0,login_attempts=0 WHERE id",
        &[],
    )?;
    Ok(())
}

pub(crate) fn reserve_password_attempt(tx: &mut Transaction<'_>) -> Result<()> {
    reserve_attempt(tx, "host_workspace")
}

fn reserve_attempt(tx: &mut Transaction<'_>, table: &'static str) -> Result<()> {
    let time = now();
    let row = tx.query_one(
        &format!("SELECT login_window,login_attempts FROM {table} WHERE id FOR UPDATE"),
        &[],
    )?;
    let (window, attempts): (i64, i32) = (row.try_get(0)?, row.try_get(1)?);
    let (window, attempts) = if time - window >= LOGIN_WINDOW {
        (time, 0)
    } else {
        (window, attempts)
    };
    if attempts >= LOGIN_LIMIT {
        return Err(Error::RateLimited);
    }
    tx.execute(
        &format!("UPDATE {table} SET login_window=$1,login_attempts=$2 WHERE id"),
        &[&window, &(attempts + 1)],
    )?;
    Ok(())
}

pub(crate) fn validate_new_password(password: &str) -> Result<()> {
    if password.len() > MAX_PASSWORD_BYTES || password.chars().count() < 12 {
        return Err(Error::Invalid(
            "Password must contain at least 12 characters and at most 512 bytes",
        ));
    }
    Ok(())
}

pub(crate) fn new_password(password: &str) -> Result<([u8; 16], Zeroizing<Key>)> {
    validate_new_password(password)?;
    let salt = random()?;
    Ok((salt, password_hash(password, &salt)?))
}
pub(crate) fn password_hash(password: &str, salt: &[u8]) -> Result<Zeroizing<Key>> {
    // Argon2id: 64 MiB, three passes, one lane (no unbounded enrollment parallelism).
    let params = Params::new(64 * 1024, 3, 1, Some(32)).map_err(|_| Error::Storage)?;
    let mut output = Zeroizing::new([0; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, &mut output[..])
        .map_err(|_| Error::Storage)?;
    Ok(output)
}
pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
pub(crate) fn hash(domain: &[u8], inputs: &[&[u8]]) -> Key {
    let mut ctx = digest::Context::new(&digest::SHA256);
    ctx.update(b"rothcold-agent/host-store/v1\0");
    ctx.update(domain);
    ctx.update(b"\0");
    for input in inputs {
        ctx.update(input);
    }
    ctx.finish().as_ref().try_into().expect("SHA256 length")
}
pub(crate) fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    use subtle::ConstantTimeEq;
    bool::from(a.ct_eq(b))
}

#[cfg(test)]
#[path = "../../../tests/host/host_store_onboarding_transactions.rs"]
mod onboarding_transactions_tests;
