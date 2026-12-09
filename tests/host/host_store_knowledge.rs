//! Knowledge base records on PostgreSQL: migration 009, upgrade step 1, the site-wide Git key
//! registry and Git access resolution. Synthetic accounts and keys only.
use super::{PASSWORD, PIN, TestResult, database, new_database};
use rothcold_host_store::{
    Error, Store,
    knowledge::{KeyOwner, LibraryKind, parse_public_key},
    postgres::NoTls,
};
use uuid::Uuid;

const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFFfA0OACR+mi0OznVXPok57YjiINlBKfyEjvGkSP2cX synthetic@example";

#[test]
fn migration_009_adds_knowledge_tables_to_every_workspace_once() -> TestResult {
    let config = new_database()?;
    let mut store = Store::new(config.connect(NoTls)?);
    store.migrate()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.create_account("fixture-b", PASSWORD)?;
    // Rerunning does not reapply the version 9 step.
    let mut again = Store::new(config.connect(NoTls)?);
    again.migrate()?;
    let mut db = config.connect(NoTls)?;
    let versions: Vec<i32> = db
        .query(
            "SELECT version FROM rothcold_host.schema_version ORDER BY version",
            &[],
        )?
        .into_iter()
        .map(|r| r.get(0))
        .collect();
    assert_eq!(versions, [7, 8, 9]);
    let schemas: i64 = db
        .query_one(
            "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE c.relname='host_knowledge_libraries' AND n.nspname LIKE 'rothcold_ws_%'",
            &[],
        )?
        .get(0);
    assert_eq!(schemas, 2);
    // An unknown later version is refused instead of guessed at.
    db.execute("INSERT INTO rothcold_host.schema_version VALUES (10)", &[])?;
    assert!(matches!(
        Store::new(config.connect(NoTls)?).migrate(),
        Err(Error::Conflict(_))
    ));
    Ok(())
}

#[test]
fn upgrade_step_one_creates_exactly_one_global_library_per_workspace_and_reruns() -> TestResult {
    let (_config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.create_account("fixture-b", PASSWORD)?;
    store.install_knowledge_schema()?;
    let mut first = store.ensure_global_libraries()?;
    let mut second = store.ensure_global_libraries()?;
    first.sort_by_key(|(a, _)| a.as_uuid());
    second.sort_by_key(|(a, _)| a.as_uuid());
    assert_eq!(first.len(), 2);
    assert_eq!(first, second);
    let scope = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    let libraries = store.knowledge_libraries(&scope)?;
    assert_eq!(libraries.len(), 1);
    assert_eq!(libraries[0].kind, LibraryKind::Global);
    assert!(
        first
            .iter()
            .any(|(account, id)| *account == scope.account() && *id == libraries[0].id)
    );
    // Another account's library is not visible, and an unknown ID is missing.
    let other = first
        .iter()
        .find(|(account, _)| *account != scope.account())
        .ok_or("no other")?
        .1;
    assert_eq!(
        store.knowledge_library(&scope, other).err(),
        Some(Error::Missing)
    );
    Ok(())
}

#[test]
fn knowledge_operations_are_refused_until_the_schema_is_installed() -> TestResult {
    let (_config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    let scope = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    assert_eq!(
        store.knowledge_libraries(&scope).err(),
        Some(Error::Unauthorized)
    );
    assert_eq!(
        store.ensure_global_libraries().err(),
        Some(Error::Unauthorized)
    );
    Ok(())
}

#[test]
fn user_keys_are_unique_site_wide_idempotent_and_never_disclose_their_owner() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.create_account("fixture-b", PASSWORD)?;
    store.install_knowledge_schema()?;
    let a = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    let b = store
        .login_native(&[14; 32], "fixture-b", PASSWORD, "owner")?
        .scope;
    let key = parse_public_key(KEY, KeyOwner::User)?;
    let request = Uuid::new_v4();
    let added = store.add_knowledge_key(&a, request, &key)?;
    // A lost receipt: the same request returns the original registration.
    assert_eq!(store.add_knowledge_key(&a, request, &key)?.id, added.id);
    // A new request for the same key, with any comment, from any account, is refused alike.
    let renamed = parse_public_key(&KEY.replace("synthetic@example", "renamed"), KeyOwner::User)?;
    let duplicate = Err(Error::Conflict("This key is already registered"));
    assert_eq!(
        store
            .add_knowledge_key(&a, Uuid::new_v4(), &renamed)
            .map(|k| k.id),
        duplicate
    );
    assert_eq!(
        store
            .add_knowledge_key(&b, Uuid::new_v4(), &renamed)
            .map(|k| k.id),
        duplicate
    );
    assert_eq!(store.knowledge_keys(&a)?.len(), 1);
    assert!(store.knowledge_keys(&b)?.is_empty());

    // Concurrent first registrations of one key from two accounts: at most one succeeds.
    store.remove_knowledge_key(&a, added.id)?;
    let threads: Vec<_> = [("fixture-a", 21u8), ("fixture-b", 22u8)]
        .into_iter()
        .map(|(user, pin)| {
            let config = config.clone();
            let key = key.clone();
            std::thread::spawn(move || -> Result<bool, Error> {
                let mut store = Store::new(config.connect(NoTls).map_err(|_| Error::Storage)?);
                store.install_knowledge_schema()?;
                let scope = store
                    .login_native(&[pin; 32], user, PASSWORD, "racer")?
                    .scope;
                Ok(store
                    .add_knowledge_key(&scope, Uuid::new_v4(), &key)
                    .is_ok())
            })
        })
        .collect();
    let mut successes = 0;
    for thread in threads {
        if thread.join().map_err(|_| "thread panicked")?? {
            successes += 1;
        }
    }
    assert_eq!(successes, 1);
    Ok(())
}

#[test]
fn git_access_resolves_only_the_keys_own_account_and_follows_removal() -> TestResult {
    let (_config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.create_account("fixture-b", PASSWORD)?;
    store.install_knowledge_schema()?;
    let libraries = store.ensure_global_libraries()?;
    let a = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    let own = libraries
        .iter()
        .find(|(account, _)| *account == a.account())
        .ok_or("no library")?
        .1;
    let other = libraries
        .iter()
        .find(|(account, _)| *account != a.account())
        .ok_or("no library")?
        .1;
    let key = parse_public_key(KEY, KeyOwner::User)?;
    assert_eq!(store.git_key(&key)?, None);
    let added = store.add_knowledge_key(&a, Uuid::new_v4(), &key)?;
    let id = store.git_key(&key)?.ok_or("key not found")?;
    assert_eq!(id, added.id);
    let access = store.git_access(id, own)?.ok_or("no access")?;
    assert_eq!(
        (access.kind, access.owner, access.prefix.as_str()),
        (LibraryKind::Global, KeyOwner::User, "user")
    );
    assert!(store.git_access(id, other)?.is_none());
    assert!(store.git_access(id, Uuid::new_v4())?.is_none());
    store.remove_knowledge_key(&a, added.id)?;
    assert_eq!(store.git_key(&key)?, None);
    assert!(store.git_access(id, own)?.is_none());
    Ok(())
}
