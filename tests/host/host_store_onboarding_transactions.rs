use super::*;
use postgres::{Config, NoTls};
use ring::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair},
};

use crate::{Enqueue, HistoryChanges};

type TestResult = std::result::Result<(), Box<dyn std::error::Error + Send + Sync>>;
const PIN: Key = [39; 32];
const PASSWORD: &str = "synthetic verified signup passphrase";

fn database() -> std::result::Result<Config, Box<dyn std::error::Error + Send + Sync>> {
    let socket = std::env::var_os("ROTHCOLD_HOST_TEST_PG_SOCKET")
        .ok_or("Run script/test-host-store against its disposable PostgreSQL 17 container")?;
    let mut config = Config::new();
    config.host_path(socket).user("postgres").dbname("postgres");
    let mut root = config.connect(NoTls)?;
    let name = format!("assertion_{}", Uuid::new_v4().simple());
    root.batch_execute(&format!("CREATE DATABASE {name}"))?;
    config
        .dbname(&name)
        .options("-c search_path=misleading,public");
    Ok(config)
}

#[test]
fn recovery_is_single_use_and_preserves_the_agent_grant() -> TestResult {
    use crate::onboarding::OnboardingKey;
    let config = database()?;
    let mut db = config.connect(NoTls)?;
    let mut store = Store::new(config.connect(NoTls)?);
    store.migrate()?;
    store.install_onboarding_schema()?;
    store.create_account("owner", PASSWORD)?;
    let a = store.login_native(&PIN, "owner", PASSWORD, "first")?;
    let b = store.login_native(&PIN, "owner", PASSWORD, "second")?;
    let grant = store.issue_integration(&a.scope)?;
    let handle = store.connect_integration(&grant, false)?;
    let address = "Owner@Example.test";
    db.execute(
        "INSERT INTO rothcold_onboarding.account_identities(account,email) VALUES($1,$2)",
        &[&a.scope.account().as_uuid(), &address],
    )?;
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let key =
        OnboardingKey::parse(&URL_SAFE_NO_PAD.encode([23; 32])).ok_or("invalid fixture key")?;
    let mut onboarding = store.onboarding(&key, &PIN);
    let unknown = onboarding.recovery_begin("unknown@example.test")?;
    assert!(unknown.delivery.is_none());
    let first = onboarding.recovery_begin(&address.to_ascii_lowercase())?;
    let (recipient, old_code) = first.delivery.ok_or("missing reset mail")?;
    assert_eq!(recipient, address);
    assert!(matches!(
        onboarding.recovery_resend(&first.challenge),
        Err(Error::RateLimited)
    ));
    db.batch_execute("UPDATE rothcold_onboarding.password_recoveries SET resend_at=0; UPDATE rothcold_onboarding.rate_limits SET expires_at=0")?;
    let resent = onboarding.recovery_resend(&first.challenge)?;
    assert_eq!(resent.expires_at, first.expires_at);
    let (_, code) = resent.delivery.ok_or("missing resend")?;
    assert!(
        old_code.as_str() != code.as_str(),
        "resend must rotate the code"
    );
    let new = "replacement fixture password";
    assert!(
        onboarding
            .recovery_finish(&first.challenge, &old_code, new)
            .is_err()
    );
    assert!(
        store
            .onboarding(&key, &[55; 32])
            .recovery_finish(&first.challenge, &code, new)
            .is_err()
    );
    store.check_device(&a.scope)?;
    store
        .onboarding(&key, &PIN)
        .recovery_finish(&first.challenge, &code, new)?;
    assert!(
        store
            .onboarding(&key, &PIN)
            .recovery_finish(&first.challenge, &code, new)
            .is_err()
    );
    assert!(matches!(
        store.check_device(&a.scope),
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        store.resume_native(&PIN, &b.credential),
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        store.login_native(&PIN, "owner", PASSWORD, "old"),
        Err(Error::Unauthorized)
    ));
    let recovered = store.login_native(&PIN, address, new, "recovered")?;
    assert!(store.integration_status(&recovered.scope)?.bound);
    store.authenticate_integration(&grant, &handle)?;
    db.batch_execute("UPDATE rothcold_onboarding.rate_limits SET expires_at=0")?;
    let stale = store.onboarding(&key, &PIN).recovery_begin(address)?;
    store.reset_account_password(Some("owner"), PASSWORD)?;
    assert!(
        store
            .onboarding(&key, &PIN)
            .recovery_finish(
                &stale.challenge,
                &stale.delivery.ok_or("missing stale code")?.1,
                new
            )
            .is_err()
    );
    for _ in 0..5 {
        assert!(matches!(
            store
                .onboarding(&key, &PIN)
                .recovery_finish(&unknown.challenge, "invalid", new),
            Err(Error::Invalid(_))
        ));
    }
    assert!(matches!(
        store
            .onboarding(&key, &PIN)
            .recovery_finish(&unknown.challenge, "invalid", new),
        Err(Error::RateLimited)
    ));
    Ok(())
}

#[test]
fn recovery_requires_the_original_password_account_and_current_binding() -> TestResult {
    use crate::onboarding::OnboardingKey;
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let config = database()?;
    let mut db = config.connect(NoTls)?;
    let mut store = Store::new(config.connect(NoTls)?);
    store.migrate()?;
    store.install_onboarding_schema()?;
    store.create_account("first", PASSWORD)?;
    let scope = store
        .login_native(&PIN, "first", PASSWORD, "observer")?
        .scope;
    let key =
        OnboardingKey::parse(&URL_SAFE_NO_PAD.encode([36; 32])).ok_or("invalid fixture key")?;
    let address = "current@example.test";
    let mut tx = db.transaction()?;
    let github_only = provision_onboarding_tx(&mut tx, "github-only", None)?;
    tx.execute("INSERT INTO rothcold_onboarding.account_identities(account,email) VALUES($1,$2),($3,'github@example.test')", &[&scope.account().as_uuid(), &address, &github_only])?;
    tx.commit()?;
    let mut onboarding = store.onboarding(&key, &PIN);
    assert!(
        onboarding
            .recovery_begin("github@example.test")?
            .delivery
            .is_none()
    );
    let earlier = onboarding.recovery_begin(address)?;
    let (_, code) = earlier.delivery.ok_or("missing recovery mail")?;
    // Verify two real binding changes. Returning to the old address must not revive its proof.
    for next in ["next@example.test", address] {
        db.batch_execute("DELETE FROM rothcold_onboarding.rate_limits")?;
        let mail = onboarding.bind_begin(&scope, next)?;
        onboarding.bind_verify(&scope, &mail.challenge, &mail.code)?;
    }
    assert!(matches!(
        onboarding.recovery_finish(&earlier.challenge, &code, PASSWORD),
        Err(Error::Invalid(_))
    ));
    db.batch_execute("DELETE FROM rothcold_onboarding.rate_limits")?;
    let expired = onboarding.recovery_begin(address)?;
    db.batch_execute("UPDATE rothcold_onboarding.password_recoveries SET expires_at=0")?;
    assert!(matches!(
        onboarding.recovery_finish(
            &expired.challenge,
            &expired.delivery.ok_or("missing expiry code")?.1,
            PASSWORD
        ),
        Err(Error::Invalid(_))
    ));
    store.check_device(&scope)?;
    Ok(())
}

#[test]
fn new_accounts_reject_address_shaped_usernames() -> TestResult {
    use crate::onboarding::OnboardingKey;
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let config = database()?;
    let mut db = config.connect(NoTls)?;
    let mut store = Store::new(config.connect(NoTls)?);
    store.migrate()?;
    store.install_onboarding_schema()?;
    assert!(matches!(
        store.create_account("owner@example.test", PASSWORD),
        Err(Error::Invalid("Usernames cannot contain @"))
    ));
    store.create_account("plain", PASSWORD)?;
    let key =
        OnboardingKey::parse(&URL_SAFE_NO_PAD.encode([29; 32])).ok_or("invalid fixture key")?;
    assert!(matches!(
        store.onboarding(&key, &PIN).signup_begin(
            "new@example.test",
            "owner@example.test",
            PASSWORD,
            None
        ),
        Err(Error::Invalid("Usernames cannot contain @"))
    ));
    assert!(matches!(
        store
            .onboarding(&key, &PIN)
            .signup_begin("new@example.test", "bad name ", PASSWORD, None),
        Err(Error::Invalid("Invalid username"))
    ));
    let mut tx = db.transaction()?;
    assert!(matches!(
        provision_onboarding_tx(&mut tx, "owner@example.test", None),
        Err(Error::Invalid("Usernames cannot contain @"))
    ));
    tx.rollback()?;
    Ok(())
}

#[test]
fn password_login_prefers_exact_username_and_requires_current_verified_email() -> TestResult {
    let config = database()?;
    let mut store = Store::new(config.connect(NoTls)?);
    store.migrate()?;
    store.install_onboarding_schema()?;
    store.create_account("mail-owner", PASSWORD)?;
    let address = "Test@Example.test";
    let other_password = "synthetic second passphrase";
    let user = store.login_native(&PIN, "mail-owner", PASSWORD, "mail owner")?;
    let account = user.scope.account().as_uuid();
    let mut db = config.connect(NoTls)?;
    assert!(matches!(
        store.login_native(&PIN, address, PASSWORD, "unverified"),
        Err(Error::Unauthorized)
    ));
    db.execute(
        "INSERT INTO rothcold_onboarding.account_identities(account,email) VALUES ($1,$2)",
        &[&account, &address],
    )?;
    let route = store.verify_password(address, PASSWORD)?;
    let (salt, verifier) = new_password(other_password)?;
    let mut tx = db.transaction()?;
    // Seed a pre-policy username as legacy data, not through a new enrollment.
    let other =
        crate::workspaces::create_workspace(&mut tx, address, Some((&salt, &verifier[..])))?
            .as_uuid();
    tx.commit()?;
    assert!(matches!(
        store.create_device(route, address, &PIN, "native", [0; 32], "stale route"),
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        store.login_native(&PIN, address, PASSWORD, "no fallback"),
        Err(Error::Unauthorized)
    ));
    assert_eq!(
        store
            .login_native(&PIN, address, other_password, "exact")?
            .scope
            .account()
            .as_uuid(),
        other
    );
    let alias = address.to_ascii_lowercase();
    assert_eq!(
        store
            .login_native(&PIN, &alias, PASSWORD, "alias")?
            .scope
            .account()
            .as_uuid(),
        account
    );
    let route = store.verify_password(&alias, PASSWORD)?;
    db.execute("UPDATE rothcold_onboarding.account_identities SET email='new@example.test' WHERE account=$1", &[&account])?;
    assert!(matches!(
        store.create_device(route, &alias, &PIN, "native", [0; 32], "changed binding"),
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        store.login_native(&PIN, &alias, PASSWORD, "old binding"),
        Err(Error::Unauthorized)
    ));
    assert_eq!(
        store
            .login_native(&PIN, "NEW@example.test", PASSWORD, "new binding")?
            .scope
            .account()
            .as_uuid(),
        account
    );
    Ok(())
}

#[test]
fn isolation_enrollment_rollback_and_independent_scopes() -> TestResult {
    let config = database()?;
    let mut db = config.connect(NoTls)?;
    let mut store = Store::new(config.connect(NoTls)?);
    store.migrate()?;
    db.batch_execute("CREATE SCHEMA misleading; CREATE TABLE misleading.assertions (id integer PRIMARY KEY); INSERT INTO misleading.assertions VALUES (1),(2),(3)")?;
    let browser_random = SystemRandom::new();
    let browser_pkcs8 =
        EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &browser_random)
            .map_err(|_| "fixture browser key generation failed")?;
    let browser = EcdsaKeyPair::from_pkcs8(
        &ECDSA_P256_SHA256_FIXED_SIGNING,
        browser_pkcs8.as_ref(),
        &browser_random,
    )
    .map_err(|_| "fixture browser key rejected")?;
    let binding = [46; 32];
    let public_key = browser.public_key().as_ref();
    let sign = |id: Option<&str>| {
        browser.sign(
            &browser_random,
            &v1::browser_proof(
                &PIN,
                &binding,
                id.is_none(),
                id.map_or("", |value| value),
                public_key,
            ),
        )
    };
    let register_sig = sign(None).map_err(|_| "fixture register signature failed")?;
    let proof = || BrowserProof {
        pin: &PIN,
        binding: &binding,
        public_key,
        signature: register_sig.as_ref(),
    };
    let consume = |tx: &mut Transaction<'_>, id: i32| -> Result<()> {
        if tx.execute("DELETE FROM misleading.assertions WHERE id=$1", &[&id])? != 1 {
            return Err(Error::Unauthorized);
        }
        Ok(())
    };
    let (salt, verifier) = new_password(PASSWORD)?;
    let hash = Some((&salt[..], &verifier[..]));
    {
        let mut tx = db.transaction()?;
        assert_eq!(
            provision_onboarding_tx(&mut tx, "bad-verifier", Some((&salt[..15], &verifier[..]))),
            Err(Error::Invalid("Invalid hosted password verifier"))
        );
        assert!(matches!(
            enroll_onboarding_native_tx(&mut tx, Uuid::new_v4(), &PIN, "unknown"),
            Err(Error::Unauthorized)
        ));
        tx.rollback()?;
    }
    let (rolled_scope, rolled_id) = {
        let mut tx = db.transaction()?;
        consume(&mut tx, 1)?;
        let id = provision_onboarding_tx(&mut tx, "aborted", None)?;
        let enrolled = enroll_onboarding_native_tx(&mut tx, id, &PIN, "aborted device")?;
        assert_eq!(account_for_live_device_tx(&mut tx, &enrolled.scope)?, id);
        assert!(matches!(
            enroll_onboarding_browser_tx(
                &mut tx,
                id,
                BrowserProof {
                    binding: &[0; 32],
                    ..proof()
                },
                "bad proof"
            ),
            Err(Error::Unauthorized)
        ));
        tx.rollback()?;
        (enrolled, id)
    };
    assert!(matches!(
        store.resume_native(&PIN, &rolled_scope.credential),
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        store.check_device(&rolled_scope.scope),
        Err(Error::Unauthorized)
    ));
    let rolled_schema = format!("rothcold_ws_{}", rolled_id.simple());
    assert!(
        !db.query_one("SELECT to_regnamespace($1) IS NOT NULL", &[&rolled_schema])?
            .get::<_, bool>(0)
    );
    assert_eq!(
        db.query_one("SELECT count(*) FROM misleading.assertions", &[])?
            .get::<_, i64>(0),
        3
    );

    let (verified_account, github_account, github_phone, github_web) = {
        let mut tx = db.transaction()?;
        consume(&mut tx, 1)?;
        let verified = provision_onboarding_tx(&mut tx, "verified", hash)?;
        consume(&mut tx, 2)?;
        let github = provision_onboarding_tx(&mut tx, "github-only", None)?;
        let phone = enroll_onboarding_native_tx(&mut tx, github, &PIN, "github phone")?;
        let web = enroll_onboarding_browser_tx(&mut tx, github, proof(), "github browser")?;
        assert_eq!(account_for_live_device_tx(&mut tx, &web.1)?, github);
        assert!(!account_has_password_tx(&mut tx, &phone.scope)?);
        assert_eq!(
            tx.query_one("SHOW search_path", &[])?.get::<_, String>(0),
            "pg_catalog, pg_temp"
        );
        tx.commit()?;
        (verified, github, phone, web)
    };
    {
        let mut tx = db.transaction()?;
        consume(&mut tx, 3)?;
        assert_eq!(
            provision_onboarding_tx(&mut tx, "verified", hash),
            Err(Error::Conflict("Hosted username already exists"))
        );
        tx.rollback()?;
    }
    assert_eq!(
        db.query_one("SELECT id FROM misleading.assertions", &[])?
            .get::<_, i32>(0),
        3
    );
    let phone = store.login_native(&PIN, "verified", PASSWORD, "verified phone")?;
    let tablet = store.login_native(&PIN, "verified", PASSWORD, "verified tablet")?;
    assert!(matches!(
        store.login_native(&PIN, "github-only", PASSWORD, "wrong method"),
        Err(Error::Unauthorized)
    ));
    let id = github_web.0.id.parse()?;
    let resume_sig = sign(Some(&github_web.0.id)).map_err(|_| "fixture resume signature failed")?;
    let (_, resumed_web) = store.resume_browser(
        BrowserProof {
            signature: resume_sig.as_ref(),
            ..proof()
        },
        id,
    )?;
    let (_, resumed_phone) = store.resume_native(&PIN, &github_phone.credential)?;
    assert_eq!(resumed_web.account().as_uuid(), github_account);
    assert_eq!(resumed_phone.account(), resumed_web.account());
    let mut tx = db.transaction()?;
    assert_eq!(
        account_for_live_device_tx(&mut tx, &phone.scope)?,
        verified_account
    );
    assert!(account_has_password_tx(&mut tx, &phone.scope)?);
    tx.commit()?;
    assert!(!store.integration_status(&phone.scope)?.bound);
    assert!(!store.integration_status(&resumed_phone)?.bound);
    assert_eq!(store.devices(&phone.scope, 0, 10)?.len(), 2);
    // A migrated device has unknown activity until that device itself is used.
    db.execute(
        "UPDATE rothcold_host.device_routes SET last_active_at=NULL WHERE id=$1",
        &[&github_phone.scope.id],
    )?;
    let devices = store.devices(&resumed_web, 0, 10)?;
    assert_eq!(devices.len(), 2);
    assert!(
        devices
            .iter()
            .any(|(_, d)| d.kind == Some(v1::DeviceKind::Browser) && d.last_active_at.is_some())
    );
    assert!(
        devices
            .iter()
            .any(|(_, d)| d.kind == Some(v1::DeviceKind::Native) && d.last_active_at.is_none())
    );
    store.resume_native(&PIN, &github_phone.credential)?;
    assert!(
        store
            .devices(&resumed_web, 0, 10)?
            .iter()
            .all(|(_, d)| d.last_active_at.is_some())
    );
    // Activity is written at most once a minute, not on every authenticated request.
    let activity = |db: &mut postgres::Client| -> std::result::Result<i64, Box<dyn std::error::Error + Send + Sync>> {
        let row = db.query_one(
            "SELECT last_active_at FROM rothcold_host.device_routes WHERE id=$1",
            &[&resumed_web.id],
        )?;
        row.get::<_, Option<i64>>(0)
            .ok_or_else(|| "missing device activity".into())
    };
    let now = activity(&mut db)?;
    db.execute(
        "UPDATE rothcold_host.device_routes SET last_active_at=$1 WHERE id=$2",
        &[&(now - 30), &resumed_web.id],
    )?;
    store.check_device(&resumed_web)?;
    assert_eq!(activity(&mut db)?, now - 30);
    db.execute(
        "UPDATE rothcold_host.device_routes SET last_active_at=$1 WHERE id=$2",
        &[&(now - 61), &resumed_web.id],
    )?;
    store.check_device(&resumed_web)?;
    assert!(activity(&mut db)? >= now);
    assert_eq!(store.revoke_device(&phone.scope, id), Err(Error::Missing));
    store.check_device(&resumed_web)?;
    assert!(matches!(
        store.reset_password(PASSWORD),
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        store.create_account("extra bootstrap", PASSWORD),
        Err(Error::Conflict(_))
    ));

    let shared_id = Uuid::new_v4();
    let token_a = store.issue_integration(&phone.scope)?;
    let token_b = store.issue_integration(&resumed_phone)?;
    let handle_a = store.connect_integration(&token_a, false)?;
    let handle_b = store.connect_integration(&token_b, false)?;
    let integration_a = store.authenticate_integration(&token_a, &handle_a)?;
    let integration_b = store.authenticate_integration(&token_b, &handle_b)?;
    assert!(matches!(
        store.authenticate_integration(&token_a, &handle_b),
        Err(Error::Unauthorized)
    ));
    let a = store.enqueue(
        &phone.scope,
        Enqueue::Start { channel: "general" },
        shared_id,
        "only account A",
        &[],
    )?;
    assert!(matches!(
        store.latest_history(&resumed_phone, a.chat, None),
        Err(Error::Missing)
    ));
    assert!(store.claim(&integration_b)?.is_none());
    let b = store.enqueue(
        &resumed_web,
        Enqueue::Start { channel: "general" },
        shared_id,
        "only account B",
        &[],
    )?;
    assert_eq!(
        a.chat, b.chat,
        "fixture deliberately collides chat and turn IDs"
    );
    let cursor_a = store.latest_history(&tablet.scope, a.chat, None)?.since;
    assert!(matches!(
        store.history_changes(&resumed_phone, b.chat, &cursor_a)?,
        HistoryChanges::HistoryReset
    ));
    let claim_a = store.claim(&integration_a)?.ok_or("missing A claim")?;
    let claim_b = store.claim(&integration_b)?.ok_or("missing B claim")?;
    assert_eq!(claim_a.text, "only account A");
    assert_eq!(claim_b.text, "only account B");
    assert!(matches!(
        store.final_claim(&token_b, &handle_a, b.chat, shared_id, "crossed final"),
        Err(Error::Unauthorized | Error::Conflict(_))
    ));
    assert!(store.inbox(&resumed_phone, 0, 10)?.is_empty());
    store.recover_after_restart()?;
    assert_eq!(
        store.check_integration(&integration_a),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        store.check_integration(&integration_b),
        Err(Error::Unauthorized)
    );
    assert!(store.final_claim(&token_a, &handle_a, a.chat, shared_id, "A late final")?);
    assert!(store.inbox(&resumed_phone, 0, 10)?.is_empty());
    assert!(store.final_claim(&token_b, &handle_b, b.chat, shared_id, "B late final")?);
    assert_eq!(store.inbox(&tablet.scope, 0, 10)?.len(), 1);
    assert_eq!(store.inbox(&resumed_web, 0, 10)?.len(), 1);
    assert_eq!(
        store.history(&tablet.scope, a.chat, 0)?[0]
            .1
            .answer
            .as_deref(),
        Some("A late final")
    );
    assert_eq!(
        store.history(&resumed_web, b.chat, 0)?[0]
            .1
            .answer
            .as_deref(),
        Some("B late final")
    );
    store.reset_account_password(Some("verified"), PASSWORD)?;
    assert!(matches!(
        store.resume_native(&PIN, &phone.credential),
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        store.check_device(&tablet.scope),
        Err(Error::Unauthorized)
    ));
    let mut tx = db.transaction()?;
    assert_eq!(
        account_for_live_device_tx(&mut tx, &phone.scope),
        Err(Error::Unauthorized)
    );
    assert!(!account_has_password_tx(&mut tx, &resumed_phone)?);
    tx.commit()?;
    store.check_device(&resumed_web)?;
    assert!(store.integration_status(&resumed_phone)?.bound);
    // Direct schema customization cannot silently make credentials fall back to ambient tables.
    let github_schema = format!("rothcold_ws_{}", github_account.simple());
    db.batch_execute(&format!("GRANT CREATE ON SCHEMA {github_schema} TO PUBLIC"))?;
    assert!(matches!(
        store.check_device(&resumed_web),
        Err(Error::Unauthorized)
    ));
    db.batch_execute(&format!(
        "REVOKE CREATE ON SCHEMA {github_schema} FROM PUBLIC"
    ))?;
    store.reset_account_password(Some("github-only"), PASSWORD)?;
    assert!(matches!(
        store.check_device(&resumed_web),
        Err(Error::Unauthorized)
    ));
    let recovered = store.login_native(&PIN, "github-only", PASSWORD, "administrator-recovered")?;
    let mut tx = db.transaction()?;
    assert!(account_has_password_tx(&mut tx, &recovered.scope)?);
    tx.commit()?;
    assert!(store.integration_status(&recovered.scope)?.bound);
    Ok(())
}
