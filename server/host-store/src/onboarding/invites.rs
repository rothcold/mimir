//! Single-use invites for new Hosted accounts. Only a SHA-256 hash of each code is stored.

use super::*;
use crate::workspaces::account_for_username;

/// Invites an account may hold (unexpired or redeemed) unless the operator sets another allowance.
pub const DEFAULT_INVITE_ALLOWANCE: i32 = 3;
pub const MAX_INVITE_ALLOWANCE: i32 = 1000;
pub const MAX_INVITE_DAYS: i64 = 90;
const ACCOUNT_INVITE_TTL: i64 = 14 * 24 * 60 * 60;
const LIST_LIMIT: i64 = 100;
const OPERATOR_LIST_LIMIT: i64 = 500;
// Crockford base32: no I, L, O or U. 12 characters are 60 random bits.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE_LEN: usize = 12;
pub(super) const INVALID_INVITE: Error = Error::Invalid("Invalid or expired invite");
pub(super) const INVITE_REQUIRED: Error = Error::Invalid("An invite is required");

pub struct Invite {
    pub id: Uuid,
    pub hint: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub redeemed_at: Option<i64>,
}

pub struct InviteList {
    pub allowance: i32,
    pub available: i32,
    pub invites: Vec<Invite>,
}

pub struct CreatedInvite {
    /// Shown once, as `XXXX-XXXX-XXXX`.
    pub code: String,
    pub invite: Invite,
}

pub struct OperatorInvite {
    pub invite: Invite,
    /// `None` for operator invites, or when the issuing account was deleted.
    pub issuer: Option<String>,
}

/// Normalize a typed or linked code and return its stored hash.
pub(super) fn invite_hash(code: &str) -> Result<Key> {
    let mut normalized = Vec::with_capacity(CODE_LEN);
    for byte in code.bytes() {
        let byte = match byte.to_ascii_uppercase() {
            b'-' | b' ' => continue,
            b'O' => b'0',
            b'I' | b'L' => b'1',
            byte if ALPHABET.contains(&byte) => byte,
            _ => return Err(INVALID_INVITE),
        };
        if normalized.len() == CODE_LEN {
            return Err(INVALID_INVITE);
        }
        normalized.push(byte);
    }
    if normalized.len() != CODE_LEN {
        return Err(INVALID_INVITE);
    }
    let mut hash = [0; 32];
    hash.copy_from_slice(digest::digest(&digest::SHA256, &normalized).as_ref());
    Ok(hash)
}

/// Limit guesses across all sign-up paths. Commit the attempt even when the code is rejected.
pub(super) fn invite_rate(tx: &mut Transaction<'_>, key: &OnboardingKey, now: i64) -> Result<()> {
    rate(tx, key.mac(b"invite-check", &[]), now, 60, 120)
}

pub(super) fn invite_usable(tx: &mut Transaction<'_>, hash: &Key, now: i64) -> Result<bool> {
    Ok(tx
        .query_opt(
            "SELECT FROM rothcold_onboarding.invites \
            WHERE code=$1 AND redeemed_at IS NULL AND expires_at>$2",
            &[&&hash[..], &now],
        )?
        .is_some())
}

/// Call in the transaction that creates `account`.
pub(super) fn redeem_invite(
    tx: &mut Transaction<'_>,
    hash: &[u8],
    account: Uuid,
    now: i64,
) -> Result<()> {
    if tx.execute(
        "UPDATE rothcold_onboarding.invites SET redeemed_at=$3,redeemed_by=$2 \
        WHERE code=$1 AND redeemed_at IS NULL AND expires_at>$3",
        &[&hash, &account, &now],
    )? != 1
    {
        return Err(Error::Conflict("Invite is no longer valid; start again"));
    }
    Ok(())
}

impl Store {
    pub fn invites(&mut self, scope: &DeviceScope) -> Result<InviteList> {
        let mut tx = self.client.transaction()?;
        lock(&mut tx)?;
        let account = auth::account_for_live_device_tx(&mut tx, scope)?;
        let list = account_invites(&mut tx, account, auth::now())?;
        tx.commit()?;
        Ok(list)
    }

    pub fn create_invite(&mut self, scope: &DeviceScope) -> Result<CreatedInvite> {
        let mut tx = self.client.transaction()?;
        lock(&mut tx)?;
        let account = auth::account_for_live_device_tx(&mut tx, scope)?;
        let now = auth::now();
        if allowance(&mut tx, account)? <= used(&mut tx, account, now)? {
            return Err(Error::Conflict("No invites left"));
        }
        let created = insert_invite(&mut tx, Some(account), now, now + ACCOUNT_INVITE_TTL)?;
        tx.commit()?;
        Ok(created)
    }

    /// Revoke an unused invite of this account. Its slot becomes available again.
    pub fn revoke_invite(&mut self, scope: &DeviceScope, id: Uuid) -> Result<InviteList> {
        let mut tx = self.client.transaction()?;
        lock(&mut tx)?;
        let account = auth::account_for_live_device_tx(&mut tx, scope)?;
        if tx.execute(
            "DELETE FROM rothcold_onboarding.invites WHERE id=$1 AND issuer=$2 AND redeemed_at IS NULL",
            &[&id, &account],
        )? != 1
        {
            return Err(Error::Missing);
        }
        let list = account_invites(&mut tx, account, auth::now())?;
        tx.commit()?;
        Ok(list)
    }

    pub fn operator_create_invite(&mut self, days: i64) -> Result<CreatedInvite> {
        if !(1..=MAX_INVITE_DAYS).contains(&days) {
            return Err(Error::Invalid("Invite lifetime must be 1 to 90 days"));
        }
        let mut tx = self.client.transaction()?;
        invite_schema(&mut tx)?;
        let now = auth::now();
        let created = insert_invite(&mut tx, None, now, now + days * 24 * 60 * 60)?;
        tx.commit()?;
        Ok(created)
    }

    /// Unexpired and redeemed invites of every issuer, newest first.
    pub fn operator_invites(&mut self) -> Result<Vec<OperatorInvite>> {
        let mut tx = self.client.transaction()?;
        invite_schema(&mut tx)?;
        let rows = tx.query(
            "SELECT i.id,i.hint,i.created_at,i.expires_at,i.redeemed_at,a.username \
            FROM rothcold_onboarding.invites i LEFT JOIN rothcold_host.accounts a ON a.id=i.issuer \
            WHERE i.redeemed_at IS NOT NULL OR i.expires_at>$1 \
            ORDER BY i.created_at DESC, i.id LIMIT $2",
            &[&auth::now(), &OPERATOR_LIST_LIMIT],
        )?;
        tx.commit()?;
        Ok(rows
            .iter()
            .map(|row| OperatorInvite {
                invite: invite(row),
                issuer: row.get(5),
            })
            .collect())
    }

    pub fn operator_revoke_invite(&mut self, id: Uuid) -> Result<()> {
        let mut tx = self.client.transaction()?;
        invite_schema(&mut tx)?;
        if tx.execute(
            "DELETE FROM rothcold_onboarding.invites WHERE id=$1 AND redeemed_at IS NULL",
            &[&id],
        )? != 1
        {
            return Err(Error::Missing);
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_invite_allowance(&mut self, username: &str, allowance: i32) -> Result<()> {
        if !(0..=MAX_INVITE_ALLOWANCE).contains(&allowance) {
            return Err(Error::Invalid("Invite allowance must be 0 to 1000"));
        }
        let mut tx = self.client.transaction()?;
        invite_schema(&mut tx)?;
        let account = account_for_username(&mut tx, username)?
            .ok_or(Error::Missing)?
            .as_uuid();
        tx.execute(
            "INSERT INTO rothcold_onboarding.invite_allowances (account,allowance) VALUES ($1,$2) \
            ON CONFLICT (account) DO UPDATE SET allowance=EXCLUDED.allowance",
            &[&account, &allowance],
        )?;
        tx.commit()?;
        Ok(())
    }
}

// Operator commands never install or migrate the schema; the running Host does that.
fn invite_schema(tx: &mut Transaction<'_>) -> Result<()> {
    lock(tx)?;
    if schema_owned(tx, "rothcold_onboarding")? != Some(true)
        || !table_owned(tx, "rothcold_onboarding", "schema_version")?
        || versions(
            tx,
            "SELECT version FROM rothcold_onboarding.schema_version ORDER BY version",
        )? != [1, 2, 3]
        || !table_owned(tx, "rothcold_onboarding", "invites")?
    {
        return Err(Error::Conflict(
            "Invites need the onboarding schema: start this Host version once with registration enabled",
        ));
    }
    Ok(())
}

fn allowance(tx: &mut Transaction<'_>, account: Uuid) -> Result<i32> {
    Ok(tx
        .query_opt(
            "SELECT allowance FROM rothcold_onboarding.invite_allowances WHERE account=$1",
            &[&account],
        )?
        .map_or(DEFAULT_INVITE_ALLOWANCE, |row| row.get(0)))
}

fn used(tx: &mut Transaction<'_>, account: Uuid, now: i64) -> Result<i32> {
    let count: i64 = tx
        .query_one(
            "SELECT count(*) FROM rothcold_onboarding.invites \
            WHERE issuer=$1 AND (redeemed_at IS NOT NULL OR expires_at>$2)",
            &[&account, &now],
        )?
        .get(0);
    i32::try_from(count).map_err(|_| Error::Storage)
}

fn account_invites(tx: &mut Transaction<'_>, account: Uuid, now: i64) -> Result<InviteList> {
    let allowance = allowance(tx, account)?;
    let used = used(tx, account, now)?;
    let invites = tx
        .query(
            "SELECT id,hint,created_at,expires_at,redeemed_at FROM rothcold_onboarding.invites \
            WHERE issuer=$1 AND (redeemed_at IS NOT NULL OR expires_at>$2) \
            ORDER BY created_at DESC, id LIMIT $3",
            &[&account, &now, &LIST_LIMIT],
        )?
        .iter()
        .map(invite)
        .collect();
    Ok(InviteList {
        allowance,
        available: (allowance - used).max(0),
        invites,
    })
}

fn insert_invite(
    tx: &mut Transaction<'_>,
    issuer: Option<Uuid>,
    now: i64,
    expires_at: i64,
) -> Result<CreatedInvite> {
    purge_invites(tx, now)?;
    let bytes = random::<CODE_LEN>()?;
    let raw: String = bytes
        .iter()
        .map(|byte| char::from(ALPHABET[usize::from(byte & 31)]))
        .collect();
    let hash = invite_hash(&raw)?;
    let invite = Invite {
        id: crate::new_id()?,
        hint: raw[CODE_LEN - 4..].to_owned(),
        created_at: now,
        expires_at,
        redeemed_at: None,
    };
    tx.execute(
        "INSERT INTO rothcold_onboarding.invites (id,code,hint,issuer,created_at,expires_at) \
        VALUES ($1,$2,$3,$4,$5,$6)",
        &[
            &invite.id,
            &&hash[..],
            &invite.hint,
            &issuer,
            &now,
            &expires_at,
        ],
    )?;
    Ok(CreatedInvite {
        code: format!("{}-{}-{}", &raw[..4], &raw[4..8], &raw[8..]),
        invite,
    })
}

pub(super) fn purge_invites(tx: &mut Transaction<'_>, now: i64) -> Result<()> {
    tx.execute(
        "DELETE FROM rothcold_onboarding.invites WHERE redeemed_at IS NULL AND expires_at<=$1",
        &[&now],
    )?;
    Ok(())
}

fn invite(row: &Row) -> Invite {
    Invite {
        id: row.get(0),
        hint: row.get(1),
        created_at: row.get(2),
        expires_at: row.get(3),
        redeemed_at: row.get(4),
    }
}
