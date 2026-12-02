use crate::{Error, Result, Store, new_id, random};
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
const LOGIN_LIMIT: i32 = 8;
const LOGIN_WINDOW: i64 = 60;
const MAX_PASSWORD_BYTES: usize = 512;

pub struct DeviceScope {
    pub(crate) id: Uuid,
    pin: Key,
    connector: &'static str,
    verifier: Key,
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
        if !valid_username(username) {
            return Err(Error::Invalid("Invalid username"));
        }
        let (salt, verifier) = new_password(password)?;
        self.transaction(|tx| {
            if tx.execute("INSERT INTO host_account(singleton,username,salt,verifier) VALUES(true,$1,$2,$3) ON CONFLICT DO NOTHING", &[&username, &&salt[..], &&verifier[..]])? == 0 {
                return Err(Error::Conflict("Hosted account already exists"));
            }
            Ok(())
        })
    }

    /// Atomically invalidates all devices, but does not change the authorized Hermes grant.
    pub fn reset_password(&mut self, password: &str) -> Result<()> {
        let (salt, verifier) = new_password(password)?;
        self.transaction(|tx| replace_password(tx, &salt, &verifier[..]))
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
            Ok((
                row.try_get::<_, Vec<u8>>("salt")?,
                Zeroizing::new(row.try_get::<_, Vec<u8>>("verifier")?),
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
            replace_password(tx, &salt, &verifier[..])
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
        let epoch = self.verify_password(username, password)?;
        let credential = random()?;
        let (device, scope) = self.create_device(
            pin,
            "native",
            hash(b"native-device", &[pin, &credential]),
            name,
            epoch,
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
        let epoch = self.verify_password(username, password)?;
        self.create_device(proof.pin, "browser", verifier, name, epoch)
    }

    pub fn resume_native(&mut self, pin: &Key, credential: &Key) -> Result<(Device, DeviceScope)> {
        let verifier = hash(b"native-device", &[pin, credential]);
        self.transaction(|tx| {
            let id = tx.query_opt("SELECT id FROM host_devices WHERE pin=$1 AND connector='native' AND verifier=$2", &[&&pin[..], &&verifier[..]])?.ok_or(Error::Unauthorized)?.get(0);
            let scope = DeviceScope { id, pin: *pin, connector: "native", verifier };
            Ok((check_device(tx, &scope)?, scope))
        })
    }

    pub fn resume_browser(
        &mut self,
        proof: BrowserProof<'_>,
        id: Uuid,
    ) -> Result<(Device, DeviceScope)> {
        let verifier = proof.verify(Some(id))?;
        let scope = DeviceScope {
            id,
            pin: *proof.pin,
            connector: "browser",
            verifier,
        };
        Ok((self.check_device(&scope)?, scope))
    }

    pub fn check_device(&mut self, scope: &DeviceScope) -> Result<Device> {
        self.transaction(|tx| check_device(tx, scope))
    }

    pub fn devices(
        &mut self,
        scope: &DeviceScope,
        after: i64,
        limit: u16,
    ) -> Result<Vec<(i64, Device)>> {
        let limit = i64::from(limit.clamp(1, 128));
        self.with_device(scope, |tx| Ok(tx.query("SELECT seq,id,name,created_at,expires_at FROM host_devices WHERE pin=$1 AND expires_at>$2 AND seq>$3 ORDER BY seq LIMIT $4", &[&&scope.pin[..], &now(), &after, &limit])?.into_iter().map(|r| (r.get("seq"), device(&r))).collect()))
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
        self.transaction(|tx| {
            check_device(tx, scope)?;
            f(tx)
        })
    }

    fn create_device(
        &mut self,
        pin: &Key,
        connector: &'static str,
        verifier: Key,
        name: &str,
        epoch: i64,
    ) -> Result<(Device, DeviceScope)> {
        self.transaction(|tx| {
            if tx.query_one("SELECT epoch FROM host_account WHERE singleton", &[])?.get::<_, i64>(0) != epoch { return Err(Error::Unauthorized); }
            let id = new_id()?;
            let time = now();
            let row = tx.query_opt("INSERT INTO host_devices(id,pin,connector,verifier,name,created_at,expires_at) VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING RETURNING id,name,created_at,expires_at", &[&id, &&pin[..], &connector, &&verifier[..], &name, &time, &(time + DEVICE_LIFETIME)])?.ok_or(Error::Conflict("Device key already registered"))?;
            Ok((device(&row), DeviceScope { id, pin: *pin, connector, verifier }))
        })
    }

    fn verify_password(&mut self, username: &str, password: &str) -> Result<i64> {
        if !valid_username(username) || password.is_empty() || password.len() > MAX_PASSWORD_BYTES {
            return Err(Error::Unauthorized);
        }
        // Persist rate limits outside the outcome of the login and do not hold the workspace lock during Argon2.
        let account = self.transaction(|tx| {
            reserve_password_attempt(tx)?;
            Ok(tx.query_opt(
                "SELECT username,salt,verifier,epoch FROM host_account WHERE singleton",
                &[],
            )?)
        })?;
        let (expected, salt, verifier, epoch) = account
            .map(|row| {
                (
                    row.get::<_, String>(0),
                    row.get::<_, Vec<u8>>(1),
                    row.get::<_, Vec<u8>>(2),
                    row.get::<_, i64>(3),
                )
            })
            .unwrap_or_else(|| (String::new(), vec![0; 16], vec![0; 32], 0));
        let computed = password_hash(password, &salt)?;
        let same_password = constant_eq(&computed[..], &verifier);
        // Compare fixed-length digests to avoid an early exit on a differing username byte or length.
        let same_user = constant_eq(
            &hash(b"username", &[username.as_bytes()]),
            &hash(b"username", &[expected.as_bytes()]),
        );
        if same_password & same_user & (epoch != 0) {
            Ok(epoch)
        } else {
            Err(Error::Unauthorized)
        }
    }
}

fn check_device(tx: &mut Transaction<'_>, scope: &DeviceScope) -> Result<Device> {
    let row = tx.query_opt("SELECT id,name,created_at,expires_at FROM host_devices WHERE id=$1 AND pin=$2 AND connector=$3 AND verifier=$4 AND expires_at>$5", &[&scope.id, &&scope.pin[..], &scope.connector, &&scope.verifier[..], &now()])?.ok_or(Error::Unauthorized)?;
    Ok(device(&row))
}
fn device(row: &Row) -> Device {
    Device {
        id: row.get::<_, Uuid>("id").to_string(),
        name: row.get("name"),
        created_at: row.get("created_at"),
        expires_at: row.get("expires_at"),
    }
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
fn replace_password(tx: &mut Transaction<'_>, salt: &[u8], verifier: &[u8]) -> Result<()> {
    if tx.execute(
        "UPDATE host_account SET salt=$1,verifier=$2,epoch=epoch+1 WHERE singleton",
        &[&salt, &verifier],
    )? == 0
    {
        return Err(Error::Missing);
    }
    tx.execute("DELETE FROM host_devices", &[])?;
    tx.execute(
        "UPDATE host_workspace SET login_window=0,login_attempts=0 WHERE id",
        &[],
    )?;
    Ok(())
}

fn reserve_password_attempt(tx: &mut Transaction<'_>) -> Result<()> {
    let time = now();
    let row = tx.query_one(
        "SELECT login_window,login_attempts FROM host_workspace WHERE id",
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
        "UPDATE host_workspace SET login_window=$1,login_attempts=$2 WHERE id",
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
fn password_hash(password: &str, salt: &[u8]) -> Result<Zeroizing<Key>> {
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
