use super::{PASSWORD, PIN, TestResult, USER, database, host_pg_schema::seed_password_account};
use rothcold_host_store::{Enqueue, Error, Store, postgres::NoTls};
use uuid::Uuid;

const OTHER: &str = "fixture-other";

#[test]
fn account_deletion_removes_only_the_owner_and_requires_the_password() -> TestResult {
    let (config, mut store) = database()?;
    store.install_onboarding_schema()?;
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?;
    let second = store.login_native(&[14; 32], USER, PASSWORD, "second device")?;
    let account = owner.scope.account().as_uuid();
    let mut db = config.connect(NoTls)?;
    let other_account = seed_password_account(&mut db, OTHER, account)?;
    let other = store.login_native(&PIN, OTHER, PASSWORD, "other owner")?;
    db.execute(
        "INSERT INTO rothcold_onboarding.account_identities (account,email) VALUES ($1,'owner@example.test')",
        &[&account],
    )?;
    store.enqueue(
        &owner.scope,
        Enqueue::Start { channel: "general" },
        Uuid::new_v4(),
        "fixture text",
        &[],
    )?;
    let token = store.issue_integration(&owner.scope)?;
    let connection = store.connect_integration(&token, false)?;
    let grant = store.authenticate_integration(&token, &connection)?;

    assert_eq!(
        store.delete_account(&owner.scope, "wrong fixture password", |_| Ok(())),
        Err(Error::Invalid("Password is incorrect"))
    );
    // A failed ledger write rolls the whole deletion back.
    assert_eq!(
        store.delete_account(&owner.scope, PASSWORD, |_| Err(Error::Storage)),
        Err(Error::Storage)
    );
    store.check_device(&second.scope)?;
    store.check_integration(&grant)?;

    let mut recorded = None;
    let deleted = store.delete_account(&owner.scope, PASSWORD, |id| {
        recorded = Some(id);
        Ok(())
    })?;
    assert_eq!(deleted.as_uuid(), account);
    assert_eq!(recorded, Some(deleted));
    for scope in [&owner.scope, &second.scope] {
        assert!(matches!(
            store.check_device(scope),
            Err(Error::Unauthorized)
        ));
    }
    assert_eq!(store.check_integration(&grant), Err(Error::Unauthorized));
    assert!(store.connect_integration(&token, false).is_err());
    assert!(matches!(
        store.login_native(&PIN, USER, PASSWORD, "after deletion"),
        Err(Error::Unauthorized)
    ));
    let schema = format!("rothcold_ws_{}", account.simple());
    assert!(
        !db.query_one("SELECT to_regnamespace($1) IS NOT NULL", &[&schema])?
            .get::<_, bool>(0)
    );
    for table in [
        "rothcold_host.accounts WHERE id=$1",
        "rothcold_host.device_routes WHERE account=$1",
        "rothcold_host.grant_routes WHERE account=$1",
        "rothcold_onboarding.account_identities WHERE account=$1",
    ] {
        let count: i64 = db
            .query_one(&format!("SELECT count(*) FROM {table}"), &[&account])?
            .get(0);
        assert_eq!(count, 0, "{table}");
    }
    store.check_device(&other.scope)?;
    assert_eq!(other.scope.account().as_uuid(), other_account);
    Ok(())
}

#[test]
fn passwordless_accounts_set_a_password_before_deletion() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?;
    let schema = format!("rothcold_ws_{}", owner.scope.account().as_uuid().simple());
    config.connect(NoTls)?.batch_execute(&format!(
        "UPDATE {schema}.host_account SET salt=NULL,verifier=NULL"
    ))?;
    assert_eq!(
        store.delete_account(&owner.scope, PASSWORD, |_| Ok(())),
        Err(Error::Conflict(
            "Set a password before deleting the account"
        ))
    );
    assert!(matches!(
        store.set_password(&owner.scope, "short"),
        Err(Error::Invalid(_))
    ));
    let chosen = "fixture first password";
    store.set_password(&owner.scope, chosen)?;
    // Setting a first password keeps existing devices signed in.
    store.check_device(&owner.scope)?;
    assert_eq!(
        store.set_password(&owner.scope, "fixture second password"),
        Err(Error::Conflict("Account already has a password"))
    );
    store.login_native(&PIN, USER, chosen, "with new password")?;
    store.delete_account(&owner.scope, chosen, |_| Ok(()))?;
    Ok(())
}

#[test]
fn ledger_purge_deletes_restored_accounts_and_ignores_missing_ones() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?;
    let account = owner.scope.account().as_uuid();
    let other = seed_password_account(&mut config.connect(NoTls)?, OTHER, account)?;
    let purged = store.purge_deleted_accounts(&[Uuid::new_v4(), account])?;
    assert_eq!(
        purged.iter().map(|id| id.as_uuid()).collect::<Vec<_>>(),
        [account]
    );
    assert!(matches!(
        store.check_device(&owner.scope),
        Err(Error::Unauthorized)
    ));
    assert!(store.purge_deleted_accounts(&[account])?.is_empty());
    let mut reopened = Store::new(config.connect(NoTls)?);
    reopened.migrate()?;
    reopened.login_native(&PIN, OTHER, PASSWORD, "other owner")?;
    assert_ne!(other, account);
    Ok(())
}
