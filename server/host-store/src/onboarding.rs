//! Durable, single-use Hosted onboarding state. Never installs schema in the singleton migration path.

use crate::{BrowserProof, DeviceScope, Error, NativeLogin, Result, Store, auth, random};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use postgres::{Row, Transaction};
use ring::{digest, hmac};
use rothcold_noise_protocol::{Key, v1::Device};
use subtle::ConstantTimeEq;
use uuid::Uuid;
use zeroize::Zeroizing;

mod invites;
mod recovery;
pub use invites::{
    CreatedInvite, DEFAULT_INVITE_ALLOWANCE, Invite, InviteList, MAX_INVITE_ALLOWANCE,
    MAX_INVITE_DAYS, OperatorInvite,
};
use invites::{
    INVALID_INVITE, INVITE_REQUIRED, invite_hash, invite_rate, invite_usable, redeem_invite,
};
pub use recovery::RecoveryChallenge;

const EMAIL_TTL: i64 = 15 * 60;
const RESEND_WAIT: i64 = 60;
const OAUTH_TTL: i64 = 10 * 60;
const PROOF_TTL: i64 = 5 * 60;
const SLOT_LIMIT: i64 = 1024;
const ONBOARDING_LOCK: i64 = 0x526f_7468_4f6e_6233;
const MAX_CODE_ATTEMPTS: i32 = 5;
const MAX_PROOF_ATTEMPTS: i32 = 8;
const MAX_SENDS: i32 = 3;
const INVALID_EMAIL_CODE: Error = Error::Invalid("Invalid or expired verification");

pub struct OnboardingKey(hmac::Key);

impl OnboardingKey {
    pub fn parse(value: &str) -> Option<Self> {
        let key = Zeroizing::new(URL_SAFE_NO_PAD.decode(value).ok()?);
        if key.len() != 32 || key.iter().all(|byte| *byte == 0) {
            return None;
        }
        Some(Self(hmac::Key::new(hmac::HMAC_SHA256, &key)))
    }

    fn mac(&self, domain: &[u8], parts: &[&[u8]]) -> Key {
        let mut context = hmac::Context::with_key(&self.0);
        context.update(b"rothcold-host/onboarding-v1\0");
        context.update(domain);
        for part in parts {
            context.update(&(part.len() as u64).to_be_bytes());
            context.update(part);
        }
        context.sign().as_ref().try_into().expect("SHA-256 length")
    }
}

pub struct MailChallenge {
    pub challenge: String,
    pub expires_at: i64,
    pub resend_at: i64,
    pub recipient: String,
    pub code: Zeroizing<String>,
}

#[derive(Clone, Copy)]
pub enum GithubCallbackPath {
    LegacyRoot,
    AuthCallback,
}

impl GithubCallbackPath {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LegacyRoot => "/",
            Self::AuthCallback => "/auth/callback",
        }
    }

    fn state_domain(self) -> &'static [u8] {
        match self {
            // Keep pre-upgrade intent IDs and their derived PKCE verifiers valid.
            Self::LegacyRoot => b"github-state",
            Self::AuthCallback => b"github-state-auth-callback",
        }
    }
}

pub struct OAuthIntent {
    pub state: String,
    pub s256_challenge: String,
    pub expires_at: i64,
}

pub struct GithubProof {
    pub proof: String,
    pub needs_username: bool,
    pub expires_at: i64,
}

pub struct GithubExchangeContext {
    nonce: Key,
    pub code_verifier: Zeroizing<String>,
    pub callback_path: GithubCallbackPath,
}

pub enum GithubEnrollment<'a> {
    Native {
        name: &'a str,
    },
    Browser {
        proof: BrowserProof<'a>,
        name: &'a str,
    },
}

pub enum GithubDevice {
    Native(NativeLogin),
    Browser(Device, DeviceScope),
}

pub struct AccountEmail {
    pub email: Option<String>,
    pub has_password: bool,
}

pub struct Onboarding<'a> {
    store: &'a mut Store,
    key: &'a OnboardingKey,
    pin: &'a Key,
    invites: bool,
}

impl Store {
    /// Call only after the isolated Hosted schema/runtime has been independently verified.
    pub fn install_onboarding_schema(&mut self) -> Result<()> {
        let mut tx = self.client.transaction()?;
        lock(&mut tx)?;
        if schema_owned(&mut tx, "rothcold_host")? != Some(true)
            || !table_owned(&mut tx, "rothcold_host", "schema_version")?
            || !table_owned(&mut tx, "rothcold_host", "accounts")?
            || versions(
                &mut tx,
                "SELECT version FROM rothcold_host.schema_version ORDER BY version",
            )? != [7, 8, 9, 10, 11, 12]
        {
            return Err(Error::Conflict(
                "Registration requires isolated Hosted schema v12",
            ));
        }
        match schema_owned(&mut tx, "rothcold_onboarding")? {
            None => {
                tx.batch_execute("CREATE SCHEMA rothcold_onboarding")?;
                tx.batch_execute(include_str!("../onboarding/001.sql"))?;
            }
            Some(true) => {}
            Some(false) => return Err(Error::Conflict("Onboarding schema is not privately owned")),
        }
        for table in [
            "schema_version",
            "email_challenges",
            "oauth_intents",
            "github_proofs",
            "account_identities",
            "rate_limits",
        ] {
            if !table_owned(&mut tx, "rothcold_onboarding", table)? {
                return Err(Error::Conflict("Unsupported onboarding schema"));
            }
        }
        match versions(
            &mut tx,
            "SELECT version FROM rothcold_onboarding.schema_version ORDER BY version",
        )?
        .as_slice()
        {
            [1] => {
                tx.batch_execute(include_str!("../onboarding/002.sql"))?;
                tx.batch_execute(include_str!("../onboarding/003.sql"))?;
            }
            [1, 2] => tx.batch_execute(include_str!("../onboarding/003.sql"))?,
            [1, 2, 3] => (),
            _ => return Err(Error::Conflict("Unsupported onboarding schema")),
        }
        for table in ["password_recoveries", "invites", "invite_allowances"] {
            if !table_owned(&mut tx, "rothcold_onboarding", table)? {
                return Err(Error::Conflict("Unsupported onboarding schema"));
            }
        }
        tx.query("SELECT account, email, email_key, github_id FROM rothcold_onboarding.account_identities LIMIT 0", &[])?;
        tx.commit()?;
        self.onboarding = true;
        Ok(())
    }

    pub fn account_email(&mut self, scope: &DeviceScope) -> Result<AccountEmail> {
        let mut tx = self.client.transaction()?;
        control_path(&mut tx)?;
        let account = auth::account_for_live_device_tx(&mut tx, scope)?;
        let has_password = auth::account_has_password_tx(&mut tx, scope)?;
        let email = tx
            .query_opt(
                "SELECT email FROM rothcold_onboarding.account_identities WHERE account=$1",
                &[&account],
            )?
            .and_then(|row| row.get(0));
        tx.commit()?;
        Ok(AccountEmail {
            email,
            has_password,
        })
    }

    pub fn onboarding<'a>(&'a mut self, key: &'a OnboardingKey, pin: &'a Key) -> Onboarding<'a> {
        Onboarding {
            store: self,
            key,
            pin,
            invites: false,
        }
    }
}

impl Onboarding<'_> {
    /// Require a valid invite for every new account. Existing accounts are unaffected.
    pub fn require_invites(mut self, required: bool) -> Self {
        self.invites = required;
        self
    }

    /// The submitted invite is ignored unless invites are required.
    pub fn signup_begin(
        &mut self,
        email: &str,
        username: &str,
        password: &str,
        invite: Option<&str>,
    ) -> Result<MailChallenge> {
        auth::validate_new_username(username)?;
        auth::validate_new_password(password)?;
        let invite = match (self.invites, invite) {
            (false, _) => None,
            (true, None) => return Err(INVITE_REQUIRED),
            (true, Some(code)) => Some(invite_hash(code)?),
        };
        self.mail_begin(email, Some((username, password)), invite, |_| Ok(None))
    }

    pub fn bind_begin(&mut self, scope: &DeviceScope, email: &str) -> Result<MailChallenge> {
        self.mail_begin(email, None, None, |tx| {
            auth::account_for_live_device_tx(tx, scope).map(Some)
        })
    }

    fn mail_begin(
        &mut self,
        email: &str,
        signup: Option<(&str, &str)>,
        invite: Option<Key>,
        account: impl FnOnce(&mut Transaction<'_>) -> Result<Option<Uuid>>,
    ) -> Result<MailChallenge> {
        let mut tx = self.store.client.transaction()?;
        lock(&mut tx)?;
        let account = account(&mut tx)?;
        let now = auth::now();
        purge(&mut tx, now)?;
        if let Some(invite) = &invite {
            invite_rate(&mut tx, self.key, now)?;
            if !invite_usable(&mut tx, invite, now)? {
                // Keep the counted attempt.
                tx.commit()?;
                return Err(INVALID_INVITE);
            }
        }
        if tx
            .query_one(
                "SELECT count(*) FROM rothcold_onboarding.email_challenges",
                &[],
            )?
            .get::<_, i64>(0)
            >= SLOT_LIMIT
        {
            return Err(Error::RateLimited);
        }
        mail_quota(&mut tx, self.key, now, email, account)?;
        let (username, salt, verifier) = match signup {
            Some((username, password)) => {
                let (salt, verifier) = auth::new_password(password)?;
                (Some(username), Some(salt), Some(verifier))
            }
            None => (None, None, None),
        };
        let salt = salt.as_ref().map(|value| &value[..]);
        let verifier = verifier.as_ref().map(|value| &value[..]);
        let invite = invite.as_ref().map(|value| &value[..]);
        let token = random::<32>()?;
        let id = self.key.mac(b"mail-id", &[self.pin, &token]);
        let code = mail_code()?;
        let code_hash = self.key.mac(b"mail-code", &[&id, code.as_bytes()]);
        let expires_at = now + EMAIL_TTL;
        let resend_at = now + RESEND_WAIT;
        tx.execute("INSERT INTO rothcold_onboarding.email_challenges \
            (id,email,account,username,salt,verifier,code,expires_at,resend_at,invite) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
            &[&&id[..], &email, &account, &username, &salt, &verifier, &&code_hash[..], &expires_at, &resend_at, &invite])?;
        tx.commit()?;
        Ok(MailChallenge {
            challenge: URL_SAFE_NO_PAD.encode(token),
            expires_at,
            resend_at,
            recipient: email.to_owned(),
            code,
        })
    }

    pub fn signup_resend(&mut self, challenge: &str) -> Result<MailChallenge> {
        self.mail_resend(challenge, |_| Ok(None))
    }

    pub fn bind_resend(&mut self, scope: &DeviceScope, challenge: &str) -> Result<MailChallenge> {
        self.mail_resend(challenge, |tx| {
            auth::account_for_live_device_tx(tx, scope).map(Some)
        })
    }

    fn mail_resend(
        &mut self,
        challenge: &str,
        account: impl FnOnce(&mut Transaction<'_>) -> Result<Option<Uuid>>,
    ) -> Result<MailChallenge> {
        let token = token(challenge).map_err(|_| INVALID_EMAIL_CODE)?;
        let id = self.key.mac(b"mail-id", &[self.pin, &token]);
        let mut tx = self.store.client.transaction()?;
        lock(&mut tx)?;
        let account = account(&mut tx)?;
        let now = auth::now();
        let row = active_mail(&mut tx, &id, account, now)?;
        let expires_at = row.get("expires_at");
        let recipient: String = row.get("email");
        if now < row.get("resend_at") || row.get::<_, i32>("sends") >= MAX_SENDS {
            return Err(Error::RateLimited);
        }
        purge(&mut tx, now)?;
        mail_quota(&mut tx, self.key, now, &recipient, account)?;
        let previous: &[u8] = row.get("code");
        let (code, code_hash) = loop {
            let code = mail_code()?;
            let hash = self.key.mac(b"mail-code", &[&id, code.as_bytes()]);
            if !bool::from(previous.ct_eq(&hash)) {
                break (code, hash);
            }
        };
        let resend_at = now + RESEND_WAIT;
        tx.execute("UPDATE rothcold_onboarding.email_challenges SET code=$2,resend_at=$3,sends=sends+1 WHERE id=$1", &[&&id[..], &&code_hash[..], &resend_at])?;
        tx.commit()?;
        Ok(MailChallenge {
            challenge: challenge.to_owned(),
            expires_at,
            resend_at,
            recipient,
            code,
        })
    }

    pub fn signup_verify(&mut self, challenge: &str, code: &str) -> Result<()> {
        let invites = self.invites;
        self.mail_verify(
            challenge,
            code,
            |_| Ok(None),
            |tx, row, email, _| {
                if email_taken(tx, email, None)? {
                    return Err(Error::Conflict("Email is already bound"));
                }
                let invite: Option<&[u8]> = row.get("invite");
                if invites && invite.is_none() {
                    // Started before the operator required invites.
                    return Err(Error::Conflict("An invite is required; start again"));
                }
                let username: &str = row.get("username");
                let salt: &[u8] = row.get("salt");
                let verifier: &[u8] = row.get("verifier");
                let account = auth::provision_onboarding_tx(tx, username, Some((salt, verifier)))?;
                if let Some(invite) = invite {
                    redeem_invite(tx, invite, account, auth::now())?;
                }
                write_email(tx, account, email)
            },
        )
    }

    pub fn bind_verify(
        &mut self,
        scope: &DeviceScope,
        challenge: &str,
        code: &str,
    ) -> Result<AccountEmail> {
        self.mail_verify(
            challenge,
            code,
            |tx| auth::account_for_live_device_tx(tx, scope).map(Some),
            |tx, _, email, account| {
                let account = account.ok_or(Error::Storage)?;
                if email_taken(tx, email, Some(account))? {
                    return Err(Error::Conflict("Email is already bound"));
                }
                let has_password = auth::account_has_password_tx(tx, scope)?;
                write_email(tx, account, email)?;
                Ok(AccountEmail {
                    email: Some(email.to_owned()),
                    has_password,
                })
            },
        )
    }

    fn mail_verify<T>(
        &mut self,
        challenge: &str,
        code: &str,
        account: impl FnOnce(&mut Transaction<'_>) -> Result<Option<Uuid>>,
        complete: impl FnOnce(&mut Transaction<'_>, &Row, &str, Option<Uuid>) -> Result<T>,
    ) -> Result<T> {
        let token = token(challenge).map_err(|_| INVALID_EMAIL_CODE)?;
        let id = self.key.mac(b"mail-id", &[self.pin, &token]);
        let mut tx = self.store.client.transaction()?;
        lock(&mut tx)?;
        let account = account(&mut tx)?;
        let now = auth::now();
        let row = active_mail(&mut tx, &id, account, now)?;
        let expected: &[u8] = row.get("code");
        let valid = code.len() == 8
            && code.bytes().all(|b| b.is_ascii_digit())
            && bool::from(expected.ct_eq(&self.key.mac(b"mail-code", &[&id, code.as_bytes()])));
        if !valid {
            tx.execute(
                "UPDATE rothcold_onboarding.email_challenges SET attempts=attempts+1 WHERE id=$1",
                &[&&id[..]],
            )?;
            tx.commit()?;
            return Err(INVALID_EMAIL_CODE);
        }
        let email: &str = row.get("email");
        let mut nested = tx.transaction()?;
        let result = complete(&mut nested, &row, email, account);
        match &result {
            Ok(_) => nested.commit()?,
            Err(Error::Conflict(_)) => nested.rollback()?,
            Err(_) => return result,
        }
        tx.execute(
            "DELETE FROM rothcold_onboarding.email_challenges WHERE id=$1",
            &[&&id[..]],
        )?;
        if result.is_ok()
            && let Some(account) = account
        {
            // A newer successful email change cannot be silently overwritten by an older pending one.
            tx.execute(
                "DELETE FROM rothcold_onboarding.email_challenges WHERE account=$1",
                &[&account],
            )?;
        }
        tx.commit()?;
        result
    }

    pub fn github_begin(
        &mut self,
        client_nonce: &Key,
        callback_path: GithubCallbackPath,
    ) -> Result<OAuthIntent> {
        if client_nonce.iter().all(|byte| *byte == 0) {
            return Err(Error::Invalid("Invalid login intent"));
        }
        let now = auth::now();
        let mut tx = self.store.client.transaction()?;
        lock(&mut tx)?;
        purge(&mut tx, now)?;
        if tx
            .query_one(
                "SELECT count(*) FROM rothcold_onboarding.oauth_intents",
                &[],
            )?
            .get::<_, i64>(0)
            >= SLOT_LIMIT
        {
            return Err(Error::RateLimited);
        }
        let nonce = self.key.mac(b"github-nonce", &[self.pin, client_nonce]);
        rate(
            &mut tx,
            self.key.mac(b"github-begin-global", &[]),
            now,
            60,
            120,
        )?;
        rate(
            &mut tx,
            self.key.mac(b"github-begin-per-nonce", &[&nonce]),
            now,
            60,
            3,
        )?;
        let state = random::<32>()?;
        let id = self
            .key
            .mac(callback_path.state_domain(), &[self.pin, &state]);
        let verifier = verifier(self.key, &id, &nonce);
        let s256_challenge =
            URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, verifier.as_bytes()));
        let expires_at = now + OAUTH_TTL;
        tx.execute(
            "INSERT INTO rothcold_onboarding.oauth_intents (id,nonce,expires_at) VALUES ($1,$2,$3)",
            &[&&id[..], &&nonce[..], &expires_at],
        )?;
        tx.commit()?;
        Ok(OAuthIntent {
            state: URL_SAFE_NO_PAD.encode(state),
            s256_challenge,
            expires_at,
        })
    }

    /// Consume matching state before the outbound exchange. A failed or lost exchange must restart.
    pub fn github_claim(
        &mut self,
        client_nonce: &Key,
        state: &str,
    ) -> Result<GithubExchangeContext> {
        let state = token(state)?;
        let nonce = self.key.mac(b"github-nonce", &[self.pin, client_nonce]);
        let mut tx = self.store.client.transaction()?;
        lock(&mut tx)?;
        let now = auth::now();
        for callback_path in [
            GithubCallbackPath::AuthCallback,
            GithubCallbackPath::LegacyRoot,
        ] {
            let id = self
                .key
                .mac(callback_path.state_domain(), &[self.pin, &state]);
            if tx.execute("DELETE FROM rothcold_onboarding.oauth_intents WHERE id=$1 AND nonce=$2 AND expires_at>$3", &[&&id[..], &&nonce[..], &now])? == 1 {
                tx.commit()?;
                return Ok(GithubExchangeContext {
                    nonce,
                    code_verifier: verifier(self.key, &id, &nonce),
                    callback_path,
                });
            }
        }
        Err(Error::Unauthorized)
    }

    pub fn github_verified(
        &mut self,
        context: GithubExchangeContext,
        github_id: i64,
    ) -> Result<GithubProof> {
        if github_id <= 0 {
            return Err(Error::Invalid("Invalid GitHub identity"));
        }
        let proof = random::<32>()?;
        let id = self.key.mac(b"github-proof", &[self.pin, &proof]);
        let now = auth::now();
        let expires_at = now + PROOF_TTL;
        let mut tx = self.store.client.transaction()?;
        lock(&mut tx)?;
        purge(&mut tx, now)?;
        if tx
            .query_one(
                "SELECT count(*) FROM rothcold_onboarding.github_proofs",
                &[],
            )?
            .get::<_, i64>(0)
            >= SLOT_LIMIT
        {
            return Err(Error::RateLimited);
        }
        let needs_username = linked_account(&mut tx, github_id)?.is_none();
        tx.execute("INSERT INTO rothcold_onboarding.github_proofs (id,nonce,github_id,expires_at) VALUES ($1,$2,$3,$4)", &[&&id[..], &&context.nonce[..], &github_id, &expires_at])?;
        tx.commit()?;
        Ok(GithubProof {
            proof: URL_SAFE_NO_PAD.encode(proof),
            needs_username,
            expires_at,
        })
    }

    pub fn github_enroll(
        &mut self,
        client_nonce: &Key,
        proof: &str,
        username: Option<&str>,
        invite: Option<&str>,
        enrollment: GithubEnrollment<'_>,
    ) -> Result<GithubDevice> {
        let token = token(proof)?;
        let id = self.key.mac(b"github-proof", &[self.pin, &token]);
        let nonce = self.key.mac(b"github-nonce", &[self.pin, client_nonce]);
        let mut tx = self.store.client.transaction()?;
        lock(&mut tx)?;
        let now = auth::now();
        let row = tx
            .query_opt(
                "SELECT github_id FROM rothcold_onboarding.github_proofs \
            WHERE id=$1 AND nonce=$2 AND expires_at>$3 AND attempts<$4",
                &[&&id[..], &&nonce[..], &now, &MAX_PROOF_ATTEMPTS],
            )?
            .ok_or(Error::Unauthorized)?;
        let github_id = row.get("github_id");
        let mut nested = tx.transaction()?;
        let result = (|| {
            let account = match (linked_account(&mut nested, github_id)?, username) {
                (Some(account), None) => account,
                (None, Some(username)) if auth::valid_username(username) => {
                    // Each proof allows a bounded number of attempts, so invite guesses stay limited.
                    let invite = match (self.invites, invite) {
                        (false, _) => None,
                        (true, None) => return Err(INVITE_REQUIRED),
                        (true, Some(code)) => Some(invite_hash(code)?),
                    };
                    if let Some(invite) = &invite
                        && !invite_usable(&mut nested, invite, now)?
                    {
                        return Err(INVALID_INVITE);
                    }
                    let account = auth::provision_onboarding_tx(&mut nested, username, None)?;
                    nested.execute("INSERT INTO rothcold_onboarding.account_identities (account,github_id) VALUES ($1,$2)", &[&account, &github_id])?;
                    if let Some(invite) = invite {
                        redeem_invite(&mut nested, &invite, account, now)?;
                    }
                    account
                }
                (Some(_), Some(_)) => {
                    return Err(Error::Conflict(
                        "GitHub identity already registered; start sign-in again",
                    ));
                }
                _ => return Err(Error::Invalid("A valid username is required")),
            };
            match enrollment {
                GithubEnrollment::Native { name } => {
                    auth::enroll_onboarding_native_tx(&mut nested, account, self.pin, name)
                        .map(GithubDevice::Native)
                }
                GithubEnrollment::Browser { proof, name } if proof.pin == self.pin => {
                    auth::enroll_onboarding_browser_tx(&mut nested, account, proof, name)
                        .map(|(device, scope)| GithubDevice::Browser(device, scope))
                }
                GithubEnrollment::Browser { .. } => Err(Error::Unauthorized),
            }
        })();
        match &result {
            Ok(_) => {
                nested.commit()?;
                tx.execute(
                    "DELETE FROM rothcold_onboarding.github_proofs WHERE id=$1",
                    &[&&id[..]],
                )?;
            }
            Err(Error::Conflict(_) | Error::Invalid(_)) => {
                nested.rollback()?;
                tx.execute(
                    "UPDATE rothcold_onboarding.github_proofs SET attempts=attempts+1 WHERE id=$1",
                    &[&&id[..]],
                )?;
            }
            Err(_) => return result,
        }
        tx.commit()?;
        result
    }
}

fn linked_account(tx: &mut Transaction<'_>, github_id: i64) -> Result<Option<Uuid>> {
    Ok(tx
        .query_opt(
            "SELECT account FROM rothcold_onboarding.account_identities WHERE github_id=$1",
            &[&github_id],
        )?
        .map(|row| row.get(0)))
}

fn verifier(key: &OnboardingKey, id: &Key, nonce: &Key) -> Zeroizing<String> {
    Zeroizing::new(URL_SAFE_NO_PAD.encode(key.mac(b"github-s256-verifier", &[id, nonce])))
}

fn control_path(tx: &mut Transaction<'_>) -> Result<()> {
    tx.batch_execute("SET LOCAL search_path TO pg_catalog, pg_temp")?;
    Ok(())
}

fn lock(tx: &mut Transaction<'_>) -> Result<()> {
    control_path(tx)?;
    tx.query_one(
        "SELECT pg_catalog.pg_advisory_xact_lock($1)",
        &[&ONBOARDING_LOCK],
    )?;
    Ok(())
}

fn schema_owned(tx: &mut Transaction<'_>, name: &str) -> Result<Option<bool>> {
    Ok(tx.query_opt("SELECT pg_get_userbyid(nspowner)=current_user \
        AND has_schema_privilege(oid,'USAGE') AND has_schema_privilege(oid,'CREATE') \
        AND NOT EXISTS (SELECT FROM aclexplode(coalesce(nspacl,acldefault('n',nspowner))) \
            WHERE grantee<>nspowner AND privilege_type='CREATE') FROM pg_namespace WHERE nspname=$1", &[&name])?.map(|row| row.get(0)))
}

fn table_owned(tx: &mut Transaction<'_>, schema: &str, table: &str) -> Result<bool> {
    Ok(tx.query_one("SELECT EXISTS (SELECT FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace \
        WHERE n.nspname=$1 AND c.relname=$2 AND c.relkind='r' AND pg_get_userbyid(c.relowner)=current_user \
        AND has_table_privilege(c.oid,'SELECT') AND has_table_privilege(c.oid,'INSERT') \
        AND has_table_privilege(c.oid,'UPDATE') AND has_table_privilege(c.oid,'DELETE') \
        AND has_table_privilege(c.oid,'REFERENCES') \
        AND NOT EXISTS (SELECT FROM aclexplode(coalesce(c.relacl,acldefault('r',c.relowner))) \
            WHERE grantee<>c.relowner AND ($1='rothcold_onboarding' OR privilege_type IN ('INSERT','UPDATE','DELETE','TRUNCATE','TRIGGER','REFERENCES'))))", &[&schema, &table])?.get(0))
}

fn versions(tx: &mut Transaction<'_>, query: &str) -> Result<Vec<i32>> {
    tx.query(query, &[])?
        .iter()
        .map(|row| row.try_get(0).map_err(Error::from))
        .collect()
}

fn purge(tx: &mut Transaction<'_>, now: i64) -> Result<()> {
    for sql in [
        "DELETE FROM rothcold_onboarding.email_challenges WHERE expires_at<=$1",
        "DELETE FROM rothcold_onboarding.password_recoveries WHERE expires_at<=$1",
        "DELETE FROM rothcold_onboarding.oauth_intents WHERE expires_at<=$1",
        "DELETE FROM rothcold_onboarding.github_proofs WHERE expires_at<=$1",
        "DELETE FROM rothcold_onboarding.rate_limits WHERE expires_at<=$1",
    ] {
        tx.execute(sql, &[&now])?;
    }
    invites::purge_invites(tx, now)
}

fn rate(tx: &mut Transaction<'_>, bucket: Key, now: i64, window: i64, limit: i32) -> Result<()> {
    let expiry = now + window;
    let count = tx.query_one("INSERT INTO rothcold_onboarding.rate_limits AS r (bucket,expires_at,attempts) VALUES ($1,$2,1) \
        ON CONFLICT (bucket) DO UPDATE SET attempts=r.attempts+1 RETURNING attempts", &[&&bucket[..], &expiry])?.get::<_, i32>(0);
    if count > limit {
        return Err(Error::RateLimited);
    }
    Ok(())
}

fn mail_quota(
    tx: &mut Transaction<'_>,
    key: &OnboardingKey,
    now: i64,
    email: &str,
    account: Option<Uuid>,
) -> Result<()> {
    rate(tx, key.mac(b"mail-per-minute", &[]), now, 60, 12)?;
    rate(tx, key.mac(b"mail-per-hour", &[]), now, 3600, 120)?;
    let email = email.to_ascii_lowercase();
    rate(
        tx,
        key.mac(b"mail-address-cooldown", &[email.as_bytes()]),
        now,
        RESEND_WAIT,
        1,
    )?;
    rate(
        tx,
        key.mac(b"mail-per-address", &[email.as_bytes()]),
        now,
        3600,
        5,
    )?;
    if let Some(account) = account {
        rate(
            tx,
            key.mac(b"mail-per-account", &[account.as_bytes()]),
            now,
            3600,
            6,
        )?;
    }
    Ok(())
}

fn active_mail(tx: &mut Transaction<'_>, id: &Key, account: Option<Uuid>, now: i64) -> Result<Row> {
    let row = tx
        .query_opt(
            "SELECT * FROM rothcold_onboarding.email_challenges \
        WHERE id=$1 AND account IS NOT DISTINCT FROM $2 AND expires_at>$3",
            &[&&id[..], &account, &now],
        )?
        .ok_or(INVALID_EMAIL_CODE)?;
    if row.get::<_, i32>("attempts") >= MAX_CODE_ATTEMPTS {
        return Err(Error::RateLimited);
    }
    Ok(row)
}

fn email_taken(tx: &mut Transaction<'_>, email: &str, except: Option<Uuid>) -> Result<bool> {
    Ok(tx
        .query_opt(
            "SELECT account FROM rothcold_onboarding.account_identities \
        WHERE email_key=$1 AND account IS DISTINCT FROM $2",
            &[&email.to_ascii_lowercase(), &except],
        )?
        .is_some())
}

fn write_email(tx: &mut Transaction<'_>, account: Uuid, email: &str) -> Result<()> {
    // Disarm earlier proofs even if the account later returns to the same address.
    tx.execute("UPDATE rothcold_onboarding.password_recoveries SET account=NULL,epoch=NULL WHERE account=$1", &[&account])?;
    tx.execute(
        "INSERT INTO rothcold_onboarding.account_identities (account,email) VALUES ($1,$2) \
        ON CONFLICT (account) DO UPDATE SET email=EXCLUDED.email",
        &[&account, &email],
    )?;
    Ok(())
}

fn token(value: &str) -> Result<Key> {
    if value.len() != 43 {
        return Err(Error::Unauthorized);
    }
    let mut bytes = [0; 32];
    if URL_SAFE_NO_PAD.decode_slice(value, &mut bytes).ok() != Some(bytes.len()) {
        return Err(Error::Unauthorized);
    }
    Ok(bytes)
}

fn mail_code() -> Result<Zeroizing<String>> {
    let mut value;
    loop {
        value = u32::from_ne_bytes(random()?);
        if value < 4_200_000_000 {
            break;
        }
    }
    Ok(Zeroizing::new(format!("{:08}", value % 100_000_000)))
}
