use super::{PASSWORD, PIN, TestResult, USER, database, host_pg_schema::seed_password_account};
use rothcold_host_store::{
    Enqueue, Error, IntegrationPoll, Store, Upload,
    knowledge::{KeyOwner, PublicKey, RefUpdate, RequestResult, parse_public_key},
    postgres::NoTls,
};
use uuid::Uuid;

const OTHER: &str = "fixture-other";
// Synthetic public keys only; their private halves were discarded.
const USER_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEk3xaWFVITNIXa1PVvm9Te9iEWW+zX5URrb8Rs7TXxI synthetic-a";
const AGENT_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIILodUPtMlX6anVJH+DhFOQF0phWtEzWipcHdnIareai synthetic-b";
const REVOKED_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILONG9vVPqz8q1xJFL5JE980oV582VxYMkIeyUt/dww4 synthetic-c";
const OTHER_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJBpZ7Q23Uw2Ts4VoeRYg9G1cF4rZpjOVksMaiBlR27r synthetic-d";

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

/// Registers the key that the grant's current request asks for, as the adapter does.
fn register_agent_key(store: &mut Store, token: &str, line: &str) -> TestResult<PublicKey> {
    let connection = store.connect_integration(token, false)?;
    let lease = store.authenticate_integration(token, &connection)?;
    store.knowledge_hello(token, Some(&connection))?;
    let IntegrationPoll::KnowledgeKey(request) = store.poll_integration(&lease)? else {
        return Err("expected a key request".into());
    };
    let key = parse_public_key(line, KeyOwner::Agent)?;
    store.register_agent_key(token, request.request, &key)?;
    Ok(key)
}

/// Knowledge rows of one workspace, and its site-wide key registrations (live and revoked).
fn knowledge_counts(
    db: &mut rothcold_host_store::postgres::Client,
    account: Uuid,
) -> TestResult<Vec<i64>> {
    let schema = format!("rothcold_ws_{}", account.simple());
    let mut counts = Vec::new();
    for table in [
        "host_knowledge_libraries",
        "host_knowledge_pending",
        "host_knowledge_links",
        "host_knowledge_link_state",
        "host_knowledge_pushes",
        "host_knowledge_requests",
        "host_attachments WHERE purpose='knowledge'",
    ] {
        counts.push(
            db.query_one(&format!("SELECT count(*) FROM {schema}.{table}"), &[])?
                .get(0),
        );
    }
    counts.push(
        db.query_one(
            "SELECT count(*) FROM rothcold_host.knowledge_keys WHERE account=$1",
            &[&account],
        )?
        .get(0),
    );
    Ok(counts)
}

#[test]
fn account_deletion_removes_knowledge_records_and_every_key_in_the_same_transaction() -> TestResult
{
    let (config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    store.install_knowledge_schema()?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?.scope;
    let account = owner.account().as_uuid();
    let mut db = config.connect(NoTls)?;
    let other_account = seed_password_account(&mut db, OTHER, account)?;
    let other = store
        .login_native(&PIN, OTHER, PASSWORD, "other owner")?
        .scope;
    let global = store.knowledge_libraries(&owner)?[0].id;
    let other_global = store.knowledge_libraries(&other)?[0].id;
    let user_key = parse_public_key(USER_KEY, KeyOwner::User)?;
    store.add_knowledge_key(&owner, Uuid::new_v4(), &user_key)?;
    let other_key = parse_public_key(OTHER_KEY, KeyOwner::User)?;
    store.add_knowledge_key(&other, Uuid::new_v4(), &other_key)?;

    // A manual grant binds an Agent library. `regenerate` revokes its first key, so the account
    // holds a user key, a revoked Agent key and a live Agent key.
    let token = store.issue_integration(&owner)?;
    let revoked = register_agent_key(&mut store, &token, REVOKED_KEY)?;
    let agent = store.knowledge_agent(&owner)?;
    store.regenerate_agent_key(&owner, &agent.generation)?;
    let agent_key = register_agent_key(&mut store, &token, AGENT_KEY)?;
    let ctx = store.knowledge_agent_context(&token)?;
    let (agent_library, binding) = ctx.library.ok_or("no Agent library")?;

    // A proposal, a conflict, a linked attachment, a recorded push and a recorded request.
    store.record_agent_proposals(
        owner.account(),
        global,
        binding,
        None,
        &[RefUpdate {
            reference: format!("refs/heads/proposals/{binding}/notes"),
            old: None,
            new: Some("1".repeat(40)),
        }],
    )?;
    store.create_knowledge_conflict(
        &owner,
        Uuid::new_v4(),
        global,
        &"2".repeat(40),
        &"3".repeat(40),
    )?;
    let attachment = Uuid::new_v4();
    store.stage_knowledge_attachment(
        &owner,
        global,
        Upload {
            id: attachment,
            filename: "diagram.png",
            mime: "image/png",
            kind: "image",
            size: 10,
        },
        || Ok(()),
    )?;
    let formal = "4".repeat(40);
    store.rebuild_knowledge_links(
        owner.account(),
        global,
        Some(&formal),
        &[("a.md".into(), attachment)],
    )?;
    let agent_id = store.git_key(&agent_key)?.ok_or("no live Agent key")?;
    let access = store
        .git_access(agent_id, agent_library)?
        .ok_or("no Agent access")?;
    store.record_git_push(
        &access,
        &[RefUpdate {
            reference: "refs/heads/main".into(),
            old: None,
            new: Some(formal.clone()),
        }],
    )?;
    store.record_knowledge_request(
        &owner,
        Uuid::new_v4(),
        &[7; 32],
        &RequestResult {
            library: global,
            commit: Some(formal),
            pending: None,
        },
        None,
    )?;
    let seeded = knowledge_counts(&mut db, account)?;
    assert_eq!(seeded, [2, 2, 1, 1, 1, 1, 1, 3]);
    let user_id = store.git_key(&user_key)?.ok_or("no user key")?;

    // A failed ledger write rolls the knowledge deletes back with the account.
    assert_eq!(
        store.delete_account(&owner, PASSWORD, |_| Err(Error::Storage)),
        Err(Error::Storage)
    );
    assert_eq!(knowledge_counts(&mut db, account)?, seeded);
    assert!(store.git_access(user_id, global)?.is_some());
    assert!(store.git_access(agent_id, agent_library)?.is_some());

    // The ledger callback runs after every delete and before the commit: the rows are still
    // committed when it records the account.
    let mut before_commit = None;
    store.delete_account(&owner, PASSWORD, |_| {
        before_commit = Some(
            db.query_one(
                "SELECT count(*) FROM rothcold_host.knowledge_keys WHERE account=$1",
                &[&account],
            )
            .map(|row| row.get::<_, i64>(0)),
        );
        Ok(())
    })?;
    assert_eq!(before_commit.ok_or("ledger not called")??, 3);

    let schema = format!("rothcold_ws_{}", account.simple());
    assert!(
        !db.query_one("SELECT to_regnamespace($1) IS NOT NULL", &[&schema])?
            .get::<_, bool>(0)
    );
    let keys: i64 = db
        .query_one(
            "SELECT count(*) FROM rothcold_host.knowledge_keys WHERE account=$1",
            &[&account],
        )?
        .get(0);
    assert_eq!(keys, 0);
    // Git resolves neither key nor library any more, and the tombstone went with the account.
    for key in [&user_key, &agent_key, &revoked] {
        assert_eq!(store.git_key(key)?, None);
    }
    assert!(store.git_access(user_id, global)?.is_none());
    assert!(store.git_access(agent_id, agent_library)?.is_none());
    assert!(store.knowledge_agent_context(&token).is_err());

    // The other account keeps its library and key.
    let other_id = store.git_key(&other_key)?.ok_or("other key removed")?;
    assert!(store.git_access(other_id, other_global)?.is_some());
    assert_eq!(
        knowledge_counts(&mut db, other_account)?,
        [1, 0, 0, 0, 0, 0, 0, 1]
    );
    Ok(())
}
