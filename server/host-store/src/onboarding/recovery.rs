use super::*;
use crate::{AccountId, workspaces::lock_workspace};

pub struct RecoveryChallenge {
    pub challenge: String,
    pub expires_at: i64,
    pub resend_at: i64,
    // Never serialize eligibility or SMTP results in the guest response.
    pub delivery: Option<(String, Zeroizing<String>)>,
}

// Called under the onboarding lock. Keep the workspace lock through password replacement.
fn binding(tx: &mut Transaction<'_>, email: &str) -> Result<Option<(Uuid, i64, String)>> {
    let Some(identity) = tx.query_opt(
        "SELECT account,email FROM rothcold_onboarding.account_identities WHERE email_key=$1",
        &[&email.to_ascii_lowercase()],
    )?
    else {
        return Ok(None);
    };
    let account: Uuid = identity.get(0);
    lock_workspace(tx, AccountId::from_database(account))?;
    Ok(tx
        .query_opt(
            "SELECT epoch FROM host_account WHERE singleton AND verifier IS NOT NULL",
            &[],
        )?
        .map(|row| (account, row.get(0), identity.get(1))))
}

impl Onboarding<'_> {
    pub fn recovery_begin(&mut self, email: &str) -> Result<RecoveryChallenge> {
        let mut tx = self.store.client.transaction()?;
        lock(&mut tx)?;
        let now = auth::now();
        purge(&mut tx, now)?;
        mail_quota(&mut tx, self.key, now, email, None)?;
        if tx
            .query_one(
                "SELECT count(*) FROM rothcold_onboarding.password_recoveries",
                &[],
            )?
            .get::<_, i64>(0)
            >= SLOT_LIMIT
        {
            return Err(Error::RateLimited);
        }
        let subject = binding(&mut tx, email)?;
        let token = random::<32>()?;
        let id = self.key.mac(b"recovery-id", &[self.pin, &token]);
        let code = mail_code()?;
        let hash = self.key.mac(b"recovery-code", &[&id, code.as_bytes()]);
        let expires_at = now + EMAIL_TTL;
        let resend_at = now + RESEND_WAIT;
        tx.execute("INSERT INTO rothcold_onboarding.password_recoveries (id,email,account,epoch,code,expires_at,resend_at) VALUES ($1,$2,$3,$4,$5,$6,$7)", &[&&id[..], &email.to_ascii_lowercase(), &subject.as_ref().map(|s| s.0), &subject.as_ref().map(|s| s.1), &&hash[..], &expires_at, &resend_at])?;
        tx.commit()?;
        Ok(RecoveryChallenge {
            challenge: URL_SAFE_NO_PAD.encode(token),
            expires_at,
            resend_at,
            delivery: subject.map(|(_, _, address)| (address, code)),
        })
    }

    pub fn recovery_resend(&mut self, challenge: &str) -> Result<RecoveryChallenge> {
        let token = token(challenge).map_err(|_| INVALID_EMAIL_CODE)?;
        let id = self.key.mac(b"recovery-id", &[self.pin, &token]);
        let mut tx = self.store.client.transaction()?;
        lock(&mut tx)?;
        let now = auth::now();
        let row = recovery_row(&mut tx, &id, now)?;
        if now < row.get("resend_at") || row.get::<_, i32>("sends") >= MAX_SENDS {
            return Err(Error::RateLimited);
        }
        let email: &str = row.get("email");
        purge(&mut tx, now)?;
        mail_quota(&mut tx, self.key, now, email, None)?;
        let subject = current_binding(&mut tx, &row)?;
        let previous: &[u8] = row.get("code");
        let (code, hash) = loop {
            let code = mail_code()?;
            let hash = self.key.mac(b"recovery-code", &[&id, code.as_bytes()]);
            if !bool::from(previous.ct_eq(&hash)) {
                break (code, hash);
            }
        };
        let resend_at = now + RESEND_WAIT;
        tx.execute("UPDATE rothcold_onboarding.password_recoveries SET code=$2,resend_at=$3,sends=sends+1 WHERE id=$1", &[&&id[..], &&hash[..], &resend_at])?;
        tx.commit()?;
        Ok(RecoveryChallenge {
            challenge: challenge.to_owned(),
            expires_at: row.get("expires_at"),
            resend_at,
            delivery: subject.map(|(_, _, address)| (address, code)),
        })
    }

    pub fn recovery_finish(&mut self, challenge: &str, code: &str, password: &str) -> Result<()> {
        auth::validate_new_password(password)?;
        let token = token(challenge).map_err(|_| INVALID_EMAIL_CODE)?;
        let id = self.key.mac(b"recovery-id", &[self.pin, &token]);
        let mut tx = self.store.client.transaction()?;
        lock(&mut tx)?;
        let row = recovery_row(&mut tx, &id, auth::now())?;
        let hash = self.key.mac(b"recovery-code", &[&id, code.as_bytes()]);
        let expected: &[u8] = row.get("code");
        if code.len() != 8
            || !code.bytes().all(|b| b.is_ascii_digit())
            || !bool::from(expected.ct_eq(&hash))
        {
            tx.execute("UPDATE rothcold_onboarding.password_recoveries SET attempts=attempts+1 WHERE id=$1", &[&&id[..]])?;
            tx.commit()?;
            return Err(INVALID_EMAIL_CODE);
        }
        let (account, _, _) = current_binding(&mut tx, &row)?.ok_or(INVALID_EMAIL_CODE)?;
        let (salt, verifier) = auth::new_password(password)?;
        if auth::now() >= row.get::<_, i64>("expires_at") {
            return Err(INVALID_EMAIL_CODE);
        }
        auth::replace_password(
            &mut tx,
            AccountId::from_database(account),
            &salt,
            &verifier[..],
        )?;
        tx.execute(
            "DELETE FROM rothcold_onboarding.password_recoveries WHERE id=$1",
            &[&&id[..]],
        )?;
        tx.commit()?;
        Ok(())
    }
}

fn recovery_row(tx: &mut Transaction<'_>, id: &Key, now: i64) -> Result<Row> {
    let row = tx
        .query_opt(
            "SELECT * FROM rothcold_onboarding.password_recoveries WHERE id=$1 AND expires_at>$2",
            &[&&id[..], &now],
        )?
        .ok_or(INVALID_EMAIL_CODE)?;
    if row.get::<_, i32>("attempts") >= MAX_CODE_ATTEMPTS {
        return Err(Error::RateLimited);
    }
    Ok(row)
}

fn current_binding(tx: &mut Transaction<'_>, row: &Row) -> Result<Option<(Uuid, i64, String)>> {
    let account: Option<Uuid> = row.get("account");
    let epoch: Option<i64> = row.get("epoch");
    Ok(binding(tx, row.get("email"))?.filter(|s| Some(s.0) == account && Some(s.1) == epoch))
}
