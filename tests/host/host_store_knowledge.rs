//! Knowledge base records on PostgreSQL: migration 009, upgrade step 1, the site-wide Git key
//! registry and Git access resolution. Synthetic accounts and keys only.
use super::{
    PASSWORD, PIN, TestResult, database,
    host_pg_schema::{install_legacy, seed_password_account},
    new_database,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rothcold_host_store::{
    Enqueue, Error, IntegrationPoll, Store, Upload,
    knowledge::{
        GitAccess, GitTarget, KeyOwner, LibraryKind, RefUpdate,
        agent::{KEY_RESEND, Registered},
        parse_public_key,
    },
    pairing::{PairPoll, PairStart},
    postgres::{Client, Config, NoTls},
};
use rothcold_noise_protocol::v1::{
    AgentPairDecision as Decision, KnowledgeKeyState, KnowledgePairChoice,
};
use std::sync::{Arc, Barrier};
use uuid::Uuid;

/// More accounts with the first account's password: `create_account` makes only the first.
fn seed_accounts(config: &Config, usernames: &[&str]) -> TestResult {
    let mut db = config.connect(NoTls)?;
    let source: Uuid = db
        .query_one("SELECT id FROM rothcold_host.accounts LIMIT 1", &[])?
        .get(0);
    for username in usernames {
        seed_password_account(&mut db, username, source)?;
    }
    Ok(())
}

const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFFfA0OACR+mi0OznVXPok57YjiINlBKfyEjvGkSP2cX synthetic@example";
const KEY2: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOUy9nEeNQ6xmnNY5dXLCkZuPvFABo23AjPGbSyMRZIA synthetic2@example";
const KEY3: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHXjVFSz2Ow9ser4SBLoH4tdEKGTHoHvDUW67InY1izh synthetic3@example";
const DUPLICATE: Error = Error::Conflict("This key is already registered");

fn workspace(account: Uuid) -> String {
    format!("rothcold_ws_{}", account.simple())
}

fn versions(db: &mut Client) -> TestResult<Vec<i32>> {
    Ok(db
        .query(
            "SELECT version FROM rothcold_host.schema_version ORDER BY version",
            &[],
        )?
        .into_iter()
        .map(|r| r.get(0))
        .collect())
}

/// One workspace's knowledge rows as text, or only those of one library: what a rerun must
/// leave as it was.
fn knowledge_rows(
    db: &mut Client,
    account: Uuid,
    library: Option<Uuid>,
) -> TestResult<Vec<Option<String>>> {
    let schema = workspace(account);
    let tables = [
        ("host_knowledge_libraries", "id"),
        ("host_knowledge_pushes", "library"),
        ("host_knowledge_pending", "library"),
        ("host_knowledge_requests", "library"),
        ("host_knowledge_links", "library"),
        ("host_knowledge_link_state", "library"),
        ("host_attachments", "library"),
    ]
    .map(|(table, column)| {
        format!("(SELECT string_agg(r::text, ';' ORDER BY r::text) FROM {schema}.{table} r WHERE $1::uuid IS NULL OR r.{column}=$1)")
    })
    .join(",");
    let row = db.query_one(&format!("SELECT {tables}"), &[&library])?;
    Ok((0..row.len()).map(|i| row.get(i)).collect())
}

/// Stops the next upgrade step when it reaches this workspace, as a crash there would.
fn interrupt_at(db: &mut Client, account: Uuid) -> TestResult {
    db.batch_execute(&format!(
        "ALTER TABLE {}.host_knowledge_libraries RENAME TO interrupted",
        workspace(account)
    ))?;
    Ok(())
}

fn resume_at(db: &mut Client, account: Uuid) -> TestResult {
    db.batch_execute(&format!(
        "ALTER TABLE {}.interrupted RENAME TO host_knowledge_libraries",
        workspace(account)
    ))?;
    Ok(())
}

#[test]
fn migration_009_adds_knowledge_tables_to_every_workspace_once() -> TestResult {
    let config = new_database()?;
    let mut store = Store::new(config.connect(NoTls)?);
    store.migrate()?;
    store.create_account("fixture-a", PASSWORD)?;
    seed_accounts(&config, &["fixture-b"])?;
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
    assert_eq!(versions, [7, 8, 9, 10, 11, 12]);
    let schemas: i64 = db
        .query_one(
            "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE c.relname='host_knowledge_libraries' AND n.nspname LIKE 'rothcold_ws_%'",
            &[],
        )?
        .get(0);
    assert_eq!(schemas, 2);
    // An unknown later version is refused instead of guessed at.
    db.execute("INSERT INTO rothcold_host.schema_version VALUES (13)", &[])?;
    assert!(matches!(
        Store::new(config.connect(NoTls)?).migrate(),
        Err(Error::Conflict(_))
    ));
    Ok(())
}

/// Restore a workspace to its layout under version 8.
pub(super) const REVERT_TO_008: &str = "
    ALTER TABLE host_threads DROP COLUMN activity_seq;
    DROP TABLE host_knowledge_link_state, host_knowledge_links, host_knowledge_pending,
        host_knowledge_pushes, host_knowledge_requests, host_knowledge_pair_choices,
        host_knowledge_agent;
    ALTER TABLE host_attachments
        DROP COLUMN library, DROP COLUMN created_at, DROP COLUMN unlinked_at,
        DROP CONSTRAINT host_attachments_purpose_check,
        ADD CONSTRAINT host_attachments_purpose_check CHECK (purpose IN ('turn','avatar','backend_avatar'));
    DROP TABLE host_knowledge_libraries;";

/// Table columns and attachment checks that differ between schema $1 and `v8_reference`.
const LAYOUT_DIFFERENCES: &str = "
    WITH layout AS (
        SELECT n.nspname::text AS schema, c.relname || '.' || a.attname || ' ' || format_type(a.atttypid, a.atttypmod) AS item
          FROM pg_attribute a JOIN pg_class c ON c.oid=a.attrelid JOIN pg_namespace n ON n.oid=c.relnamespace
         WHERE c.relkind='r' AND a.attnum>0 AND NOT a.attisdropped
        UNION ALL
        SELECT n.nspname::text, c.relname || ' ' || pg_get_constraintdef(k.oid)
          FROM pg_constraint k JOIN pg_class c ON c.oid=k.conrelid JOIN pg_namespace n ON n.oid=c.relnamespace
         WHERE k.contype='c' AND c.relname='host_attachments')
    SELECT count(*) FROM (
        (SELECT item FROM layout WHERE schema=$1 EXCEPT SELECT item FROM layout WHERE schema='v8_reference')
        UNION ALL
        (SELECT item FROM layout WHERE schema='v8_reference' EXCEPT SELECT item FROM layout WHERE schema=$1)) d";

#[test]
fn migration_009_upgrades_a_v8_database_with_populated_workspaces_once() -> TestResult {
    // Data written by the current code, then later migrations taken out again (as the M2 isolation
    // test does for 006): a v8 database whose two workspaces already hold devices, chats, a
    // chat file and a grant.
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    seed_accounts(&config, &["fixture-b"])?;
    let a = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    let b = store
        .login_native(&[14; 32], "fixture-b", PASSWORD, "owner")?
        .scope;
    let file = Uuid::new_v4();
    store.stage_attachment(
        &a,
        false,
        Upload {
            id: file,
            filename: "notes.txt",
            mime: "application/octet-stream",
            kind: "file",
            size: 8,
        },
        || Ok(()),
    )?;
    let start = Enqueue::Start { channel: "general" };
    let chat = store
        .enqueue(&a, start, Uuid::new_v4(), "v8 fixture text", &[file])?
        .chat;
    let start = Enqueue::Start { channel: "general" };
    store.enqueue(&b, start, Uuid::new_v4(), "second workspace", &[])?;
    let token = store.issue_integration(&a)?;
    let connection = store.connect_integration(&token, false)?;
    let accounts = [a.account().as_uuid(), b.account().as_uuid()];
    let mut db = config.connect(NoTls)?;
    let mut tx = db.transaction()?;
    super::multi_agent::revert_012(&mut tx)?;
    for account in accounts {
        tx.batch_execute(&format!(
            "SET LOCAL search_path TO {}, pg_temp; {REVERT_TO_008}",
            workspace(account)
        ))?;
    }
    tx.batch_execute("DELETE FROM rothcold_host.schema_version WHERE version IN (9,10,11)")?;
    // The fixture has the layout that migrations 001 to 006 and the account column give.
    tx.batch_execute("CREATE SCHEMA v8_reference; SET LOCAL search_path TO v8_reference, pg_temp")?;
    install_legacy(&mut tx, 6)?;
    tx.batch_execute(
        "DROP TABLE host_schema; ALTER TABLE host_workspace ADD COLUMN account_id uuid",
    )?;
    tx.commit()?;
    for account in accounts {
        let differences: i64 = db
            .query_one(LAYOUT_DIFFERENCES, &[&workspace(account)])?
            .get(0);
        assert_eq!(differences, 0);
    }
    db.batch_execute("DROP SCHEMA v8_reference CASCADE")?;
    assert_eq!(versions(&mut db)?, [7, 8]);

    // The new binary starts: version 9 reaches both populated workspaces.
    let mut store = Store::new(config.connect(NoTls)?);
    store.migrate()?;
    assert_eq!(versions(&mut db)?, [7, 8, 9, 10, 11, 12]);
    let schemas: i64 = db
        .query_one(
            "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE c.relname='host_knowledge_libraries' AND n.nspname LIKE 'rothcold_ws_%'",
            &[],
        )?
        .get(0);
    assert_eq!(schemas, 2);
    // Devices, the chat with its file and the grant still work.
    store.check_device(&a)?;
    store.check_device(&b)?;
    let history = store.history(&a, chat, 0)?;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].1.text, "v8 fixture text");
    assert_eq!(history[0].1.attachments.len(), 1);
    store.authenticate_integration(&token, &connection)?;
    // The upgraded workspaces take the first-upgrade steps and knowledge uploads.
    store.install_knowledge_schema()?;
    assert_eq!(store.ensure_global_libraries()?.len(), 2);
    let agents = store.ensure_agent_libraries()?;
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].0, a.account());
    let global = store.knowledge_libraries(&a)?[0].id;
    store.stage_knowledge_attachment(
        &a,
        global,
        Upload {
            id: Uuid::new_v4(),
            filename: "diagram.png",
            mime: "image/png",
            kind: "image",
            size: 10,
        },
        || Ok(()),
    )?;
    let mut snapshot = || -> TestResult<Vec<Vec<Option<String>>>> {
        accounts
            .iter()
            .map(|account| knowledge_rows(&mut db, *account, None))
            .collect()
    };
    let rows = snapshot()?;

    // Starting again does not apply version 9 a second time and changes nothing.
    Store::new(config.connect(NoTls)?).migrate()?;
    assert_eq!(snapshot()?, rows);
    // A version combination this binary does not know refuses to start and changes nothing.
    for (change, undo) in [
        (
            "DELETE FROM rothcold_host.schema_version WHERE version=8",
            "INSERT INTO rothcold_host.schema_version VALUES (8)",
        ),
        (
            "INSERT INTO rothcold_host.schema_version VALUES (13)",
            "DELETE FROM rothcold_host.schema_version WHERE version=13",
        ),
    ] {
        config.connect(NoTls)?.batch_execute(change)?;
        assert_eq!(
            Store::new(config.connect(NoTls)?).migrate(),
            Err(Error::Conflict("Unsupported hosted database schema"))
        );
        config.connect(NoTls)?.batch_execute(undo)?;
        assert_eq!(snapshot()?, rows);
    }
    assert_eq!(
        versions(&mut config.connect(NoTls)?)?,
        [7, 8, 9, 10, 11, 12]
    );
    assert_eq!(store.history(&a, chat, 0)?.len(), 1);
    Ok(())
}

#[test]
fn upgrade_step_one_creates_exactly_one_global_library_per_workspace_and_reruns() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    seed_accounts(&config, &["fixture-b"])?;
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
fn upgrade_step_one_reruns_after_an_interruption_and_keeps_existing_libraries() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    seed_accounts(&config, &["fixture-b", "fixture-c"])?;
    store.install_knowledge_schema()?;
    let mut db = config.connect(NoTls)?;
    let accounts: Vec<Uuid> = db
        .query("SELECT id FROM rothcold_host.accounts ORDER BY id", &[])?
        .into_iter()
        .map(|r| r.get(0))
        .collect();
    let globals = |db: &mut Client| -> TestResult<Vec<Vec<Uuid>>> {
        accounts
            .iter()
            .map(|account| {
                Ok(db
                    .query(
                        &format!(
                            "SELECT id FROM {}.host_knowledge_libraries WHERE kind='global'",
                            workspace(*account)
                        ),
                        &[],
                    )?
                    .into_iter()
                    .map(|r| r.get(0))
                    .collect())
            })
            .collect()
    };

    // Step 1 stops at the second workspace in its order; the first keeps what it created.
    interrupt_at(&mut db, accounts[1])?;
    assert_eq!(store.ensure_global_libraries().err(), Some(Error::Storage));
    resume_at(&mut db, accounts[1])?;
    let partial = globals(&mut db)?;
    assert_eq!(partial.iter().map(Vec::len).collect::<Vec<_>>(), [1, 0, 0]);
    // The rerun reuses that library and completes the others, one each.
    let rerun = store.ensure_global_libraries()?;
    let complete = globals(&mut db)?;
    assert_eq!(complete.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1, 1]);
    assert_eq!(complete[0], partial[0]);
    assert_eq!(
        rerun
            .iter()
            .map(|(account, id)| (account.as_uuid(), *id))
            .collect::<Vec<_>>(),
        accounts
            .iter()
            .zip(&complete)
            .map(|(account, ids)| (*account, ids[0]))
            .collect::<Vec<_>>()
    );

    // Later the global library has content: an Agent library beside it, a push, an open
    // item and a linked attachment.
    let scope = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    store.issue_integration(&scope)?;
    let global = store.knowledge_libraries(&scope)?[0].id;
    let commit = "1".repeat(40);
    store.record_git_push(
        &GitAccess {
            account: scope.account(),
            library: global,
            kind: LibraryKind::Global,
            owner: KeyOwner::User,
            prefix: "user".into(),
        },
        &[RefUpdate {
            reference: "refs/heads/main".into(),
            old: None,
            new: Some(commit.clone()),
        }],
    )?;
    store.create_knowledge_conflict(&scope, Uuid::new_v4(), global, &commit, &"2".repeat(40))?;
    let attachment = Uuid::new_v4();
    store.stage_knowledge_attachment(
        &scope,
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
    store.rebuild_knowledge_links(
        scope.account(),
        global,
        Some(&commit),
        &[("a.md".into(), attachment)],
    )?;
    let account = scope.account().as_uuid();
    let before = knowledge_rows(&mut db, account, None)?;
    assert_eq!(bound(&mut store, &scope)?.len(), 1);
    // The next start reruns step 1: the same libraries, nothing cleared.
    assert_eq!(store.ensure_global_libraries()?, rerun);
    assert_eq!(knowledge_rows(&mut db, account, None)?, before);
    assert_eq!(globals(&mut db)?, complete);
    assert_eq!(
        store
            .knowledge_references(&scope, global, &commit, "a.md")?
            .map(|files| files.len()),
        Some(1)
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
fn download_accounting_upgrades_the_optional_schema_once_without_replacing_keys() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    let mut db = config.connect(NoTls)?;
    db.batch_execute(include_str!("../../server/host-store/knowledge/001.sql"))?;
    let key = parse_public_key(KEY, KeyOwner::User)?;
    let id = Uuid::new_v4();
    db.execute(
        "INSERT INTO rothcold_host.knowledge_keys (id,fingerprint,account,owner,algorithm,blob,added_at,request)
         SELECT $1,$2,id,'user',$3,$4,0,$5 FROM rothcold_host.accounts",
        &[&id, &&key.fingerprint[..], &key.algorithm, &key.blob, &Uuid::new_v4()],
    )?;
    store.install_knowledge_schema()?;
    db.execute(
        "INSERT INTO rothcold_host.knowledge_downloads SELECT id,1,42 FROM rothcold_host.accounts",
        &[],
    )?;
    store.install_knowledge_schema()?;
    assert_eq!(store.git_key(&key)?, Some(id));
    let version: i32 = db
        .query_one("SELECT version FROM rothcold_host.knowledge_version", &[])?
        .get(0);
    assert_eq!(version, 2);
    let bytes: i64 = db
        .query_one("SELECT bytes FROM rothcold_host.knowledge_downloads", &[])?
        .get(0);
    assert_eq!(bytes, 42);
    Ok(())
}

#[test]
fn user_keys_are_unique_site_wide_idempotent_and_never_disclose_their_owner() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    seed_accounts(&config, &["fixture-b"])?;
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
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    seed_accounts(&config, &["fixture-b"])?;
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
    let alias = GitTarget::parse("fixture-a/knowledge-base").ok_or("invalid clone path")?;
    assert_eq!(store.knowledge_library(&a, own)?.git_target, alias);
    assert_eq!(
        store.git_access(id, alias.clone())?.map(|a| a.library),
        Some(own)
    );
    for path in [
        "fixture-b/knowledge-base",
        "fixture-a/unknown",
        "Fixture-a/knowledge-base",
    ] {
        assert!(
            store
                .git_access(id, GitTarget::parse(path).ok_or("invalid path")?)?
                .is_none()
        );
    }
    assert!(store.git_access(id, other)?.is_none());
    assert!(store.git_access(id, Uuid::new_v4())?.is_none());
    store.remove_knowledge_key(&a, added.id)?;
    assert_eq!(store.git_key(&key)?, None);
    assert!(store.git_access(id, own)?.is_none());
    assert!(store.git_access(id, alias)?.is_none());
    Ok(())
}

#[test]
fn migration_010_and_new_pairings_keep_clone_names_stable() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("rothcold", PASSWORD)?;
    store.install_pairing_schema()?;
    store.install_knowledge_schema()?;
    let scope = store
        .login_native(&PIN, "rothcold", PASSWORD, "owner")?
        .scope;
    let mut db = config.connect(NoTls)?;
    let schema = workspace(scope.account().as_uuid());
    // An existing v9 workspace can have identically named libraries created in the same second.
    let global = store.knowledge_libraries(&scope)?[0].id;
    let mut tx = db.transaction()?;
    super::multi_agent::revert_012(&mut tx)?;
    tx.batch_execute(&format!(
        "ALTER TABLE {schema}.host_knowledge_libraries DROP COLUMN git_name;
        ALTER TABLE {schema}.host_threads DROP COLUMN activity_seq;
        DELETE FROM rothcold_host.schema_version WHERE version IN (10,11)"
    ))?;
    tx.commit()?;
    for (n, name) in [(3, "Hermes"), (2, "Hermes"), (1, "Knowledge Base")] {
        db.execute(&format!("INSERT INTO {schema}.host_knowledge_libraries (id,kind,name,created_at) VALUES ($1,'agent',$2,1)"), &[&Uuid::from_u128(n), &name])?;
    }
    store.migrate()?;
    let target = |name: &str| GitTarget::Named {
        username: "rothcold".into(),
        name: name.into(),
    };
    assert_eq!(
        store.knowledge_library(&scope, global)?.git_target,
        target("knowledge-base")
    );
    for (n, name) in [(1, "knowledge-base-2"), (2, "hermes"), (3, "hermes-2")] {
        assert_eq!(
            store
                .knowledge_library(&scope, Uuid::from_u128(n))?
                .git_target,
            target(name)
        );
    }
    let token = pair(
        &mut store,
        &scope,
        &config,
        Some(KnowledgePairChoice::New),
        "Hermes",
    )?;
    store.connect_integration(&token, false)?;
    let (new, _) = store
        .knowledge_agent_context(&token)?
        .library
        .ok_or("not bound")?;
    assert_eq!(
        store.knowledge_library(&scope, new)?.git_target,
        target("hermes-3")
    );
    let old = Uuid::from_u128(2);
    let token = pair(
        &mut store,
        &scope,
        &config,
        Some(KnowledgePairChoice::Existing {
            id: old.to_string(),
            replace: true,
        }),
        "Different name",
    )?;
    store.connect_integration(&token, false)?;
    store.migrate()?;
    assert_eq!(
        store.knowledge_library(&scope, old)?.git_target,
        target("hermes")
    );
    assert_eq!(
        store.knowledge_library(&scope, new)?.git_target,
        target("hermes-3")
    );
    let connection = store.connect_integration(&token, false)?;
    let lease = store.authenticate_integration(&token, &connection)?;
    store.knowledge_hello(&token, Some(&connection))?;
    let IntegrationPoll::KnowledgeKey(request) = store.poll_integration(&lease)? else {
        return Err("expected a key request".into());
    };
    let key = parse_public_key(KEY, KeyOwner::Agent)?;
    store.register_agent_key(&token, request.request, &key)?;
    let id = store.git_key(&key)?.ok_or("no key")?;
    assert_eq!(
        store.git_access(id, target("hermes"))?.map(|a| a.library),
        Some(old)
    );
    assert!(store.git_access(id, target("hermes-3"))?.is_none());
    Ok(())
}

#[test]
fn usernames_with_path_separators_keep_uuid_remotes() -> TestResult {
    let (_config, mut store) = database()?;
    store.create_account("account/other", PASSWORD)?;
    store.install_knowledge_schema()?;
    let scope = store
        .login_native(&PIN, "account/other", PASSWORD, "owner")?
        .scope;
    let library = &store.knowledge_libraries(&scope)?[0];
    assert_eq!(library.git_target, GitTarget::Id(library.id));
    Ok(())
}

/// A pairing the owner approved, not yet polled by the Agent.
fn approve(
    store: &mut Store,
    scope: &rothcold_host_store::DeviceScope,
    choice: Option<KnowledgePairChoice>,
    name: &str,
) -> TestResult<PairStart> {
    let start = store.start_pair(name)?;
    let preview = store.pair_preview(scope, &start.user_code)?;
    store.pair_decide_with_library(
        scope,
        &start.user_code,
        &preview.generation,
        Decision::Allow,
        choice.as_ref(),
    )?;
    Ok(start)
}

/// The Agent's poll that claims the approved pairing's candidate token.
fn claim(store: &mut Store, config: &Config, start: &PairStart) -> TestResult<String> {
    config
        .connect(NoTls)?
        .batch_execute("UPDATE rothcold_host.agent_pairs SET next_poll=0")?;
    match store.poll_pair(&start.device_code)? {
        PairPoll::Approved(token) => Ok(token),
        _ => Err("expected a candidate".into()),
    }
}

fn pair(
    store: &mut Store,
    scope: &rothcold_host_store::DeviceScope,
    config: &Config,
    choice: Option<KnowledgePairChoice>,
    name: &str,
) -> TestResult<String> {
    let start = approve(store, scope, choice, name)?;
    claim(store, config, &start)
}

fn bound(
    store: &mut Store,
    scope: &rothcold_host_store::DeviceScope,
) -> TestResult<Vec<(Uuid, bool)>> {
    Ok(store
        .knowledge_libraries(scope)?
        .into_iter()
        .filter(|l| l.kind == LibraryKind::Agent)
        .map(|l| (l.id, l.binding.is_some()))
        .collect())
}

#[test]
fn d12_user_public_key_limit_preserves_existing_keys() -> TestResult {
    let (_config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.install_knowledge_schema()?;
    let scope = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;

    for index in 0..10 {
        let key = parse_public_key(&d12_ed25519_key(index), KeyOwner::User)?;
        store.add_knowledge_key(&scope, Uuid::new_v4(), &key)?;
    }
    let before = store.knowledge_keys(&scope)?;
    assert_eq!(before.len(), 10);

    let over_limit = parse_public_key(&d12_ed25519_key(10), KeyOwner::User)?;
    assert!(matches!(
        store.add_knowledge_key(&scope, Uuid::new_v4(), &over_limit),
        Err(Error::Limit)
    ));
    assert_eq!(store.knowledge_keys(&scope)?.len(), 10);
    assert_eq!(
        store
            .knowledge_keys(&scope)?
            .iter()
            .map(|key| key.id)
            .collect::<Vec<_>>(),
        before.iter().map(|key| key.id).collect::<Vec<_>>()
    );
    Ok(())
}

#[test]
fn d12_conflict_limit_rejects_new_item_without_changing_existing_items() -> TestResult {
    let (_config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.install_knowledge_schema()?;
    let scope = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    let global = store.knowledge_libraries(&scope)?[0].id;

    for index in 0..20 {
        store.create_knowledge_conflict(
            &scope,
            Uuid::new_v4(),
            global,
            &format!("{index:040x}"),
            &format!("{:040x}", index + 100),
        )?;
    }
    let before = store.knowledge_pending(&scope, Some(global), None, 100)?;
    assert_eq!(before.len(), 20);
    let rejected = store.create_knowledge_conflict(
        &scope,
        Uuid::new_v4(),
        global,
        &"a".repeat(40),
        &"b".repeat(40),
    );
    assert_eq!(rejected, Err(Error::Limit));
    let after = store.knowledge_pending(&scope, Some(global), None, 100)?;
    assert_eq!(after.len(), 20);
    assert_eq!(
        after.iter().map(|item| item.id).collect::<Vec<_>>(),
        before.iter().map(|item| item.id).collect::<Vec<_>>()
    );
    Ok(())
}

#[test]
fn d12_agent_binding_has_one_valid_public_key() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.install_pairing_schema()?;
    store.install_knowledge_schema()?;
    let scope = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    let token = pair(
        &mut store,
        &scope,
        &config,
        Some(KnowledgePairChoice::New),
        "Gateway D12 keys",
    )?;
    let connection = store.connect_integration(&token, false)?;
    store.knowledge_hello(&token, Some(&connection))?;
    let lease = store.authenticate_integration(&token, &connection)?;
    let IntegrationPoll::KnowledgeKey(request) = store.poll_integration(&lease)? else {
        return Err("expected a key request".into());
    };
    let registered_key = parse_public_key(&d12_ed25519_key(11), KeyOwner::Agent)?;
    let other_key = parse_public_key(&d12_ed25519_key(12), KeyOwner::Agent)?;
    store.register_agent_key(&token, request.request, &registered_key)?;
    assert!(matches!(
        store.register_agent_key(&token, request.request, &other_key),
        Err(Error::Conflict(_))
    ));

    let mut db = config.connect(NoTls)?;
    let active: i64 = db
        .query_one(
            "SELECT count(*) FROM rothcold_host.knowledge_keys WHERE account=$1 AND owner='agent' AND revoked_at IS NULL",
            &[&scope.account().as_uuid()],
        )?
        .get(0);
    assert_eq!(active, 1);
    assert!(store.git_key(&registered_key)?.is_some());
    assert!(store.git_key(&other_key)?.is_none());
    Ok(())
}

#[test]
fn d12_proposal_limit_rejects_new_item_without_changing_existing_items() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.install_pairing_schema()?;
    store.install_knowledge_schema()?;
    let scope = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    let token = pair(
        &mut store,
        &scope,
        &config,
        Some(KnowledgePairChoice::New),
        "Gateway D12",
    )?;
    let connection = store.connect_integration(&token, false)?;
    store.knowledge_hello(&token, Some(&connection))?;
    let agent = store
        .knowledge_libraries(&scope)?
        .into_iter()
        .find(|library| library.kind == LibraryKind::Agent)
        .ok_or("agent library not found")?;
    let global = store.knowledge_libraries(&scope)?[0].id;
    let binding = agent.binding.ok_or("agent library is not bound")?;

    for index in 0..50 {
        store.record_agent_proposals(
            scope.account(),
            global,
            binding,
            None,
            &[RefUpdate {
                reference: format!("refs/heads/proposals/{binding}/d12-{index}"),
                old: None,
                new: Some(format!("{index:040x}")),
            }],
        )?;
    }
    let before = store.knowledge_pending(&scope, Some(global), None, 100)?;
    assert_eq!(before.len(), 50);
    let existing = before.first().ok_or("expected an open proposal")?;
    let existing_ref = existing.reference.clone().ok_or("proposal has no ref")?;
    let replacement = RefUpdate {
        reference: existing_ref.clone(),
        old: Some(existing.candidate.clone()),
        new: Some("e".repeat(40)),
    };
    store.check_agent_proposal_limit(
        scope.account(),
        global,
        binding,
        std::slice::from_ref(&replacement),
    )?;
    store.record_agent_proposals(
        scope.account(),
        global,
        binding,
        None,
        std::slice::from_ref(&replacement),
    )?;
    let after_update = store.knowledge_pending(&scope, Some(global), None, 100)?;
    assert_eq!(after_update.len(), 50);

    let delete = RefUpdate {
        reference: existing_ref.clone(),
        old: Some("e".repeat(40)),
        new: None,
    };
    let new_ref = RefUpdate {
        reference: format!("refs/heads/proposals/{binding}/d12-over-limit"),
        old: None,
        new: Some("f".repeat(40)),
    };
    store.check_agent_proposal_limit(
        scope.account(),
        global,
        binding,
        std::slice::from_ref(&delete),
    )?;
    assert!(matches!(
        store.check_agent_proposal_limit(
            scope.account(),
            global,
            binding,
            &[delete.clone(), new_ref.clone()],
        ),
        Err(Error::Limit)
    ));
    let rejected = store.record_agent_proposals(
        scope.account(),
        global,
        binding,
        None,
        &[delete.clone(), new_ref.clone()],
    );
    let after_rejection = store.knowledge_pending(&scope, Some(global), None, 100)?;
    assert_eq!(after_rejection.len(), 50);
    assert_eq!(
        after_rejection
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        after_update.iter().map(|item| item.id).collect::<Vec<_>>()
    );
    assert_eq!(rejected, Err(Error::Limit));

    let two_new = [
        RefUpdate {
            reference: format!("refs/heads/proposals/{binding}/d12-batch-a"),
            old: None,
            new: Some("a".repeat(40)),
        },
        RefUpdate {
            reference: format!("refs/heads/proposals/{binding}/d12-batch-b"),
            old: None,
            new: Some("b".repeat(40)),
        },
    ];
    assert!(matches!(
        store.check_agent_proposal_limit(scope.account(), global, binding, &two_new),
        Err(Error::Limit)
    ));

    let existing_now = after_update
        .iter()
        .find(|item| item.reference.as_deref() == Some(existing_ref.as_str()))
        .ok_or("updated proposal is missing")?;
    store.close_knowledge_pending(&scope, existing_now.id, "stale", None, None)?;
    let expired_ref_update = RefUpdate {
        reference: existing_ref,
        old: Some("e".repeat(40)),
        new: Some("c".repeat(40)),
    };
    store.check_agent_proposal_limit(
        scope.account(),
        global,
        binding,
        std::slice::from_ref(&expired_ref_update),
    )?;
    store.record_agent_proposals(
        scope.account(),
        global,
        binding,
        None,
        std::slice::from_ref(&expired_ref_update),
    )?;
    assert_eq!(
        store
            .knowledge_pending(&scope, Some(global), None, 100)?
            .len(),
        50
    );

    let latest = store.knowledge_pending(&scope, Some(global), None, 100)?;
    let delete_only = RefUpdate {
        reference: latest
            .first()
            .and_then(|item| item.reference.clone())
            .ok_or("proposal has no ref")?,
        old: None,
        new: None,
    };
    store.record_agent_proposals(
        scope.account(),
        global,
        binding,
        None,
        std::slice::from_ref(&delete_only),
    )?;
    assert_eq!(
        store
            .knowledge_pending(&scope, Some(global), None, 100)?
            .len(),
        49
    );
    assert!(matches!(
        store.check_agent_proposal_limit(scope.account(), global, binding, &two_new),
        Err(Error::Limit)
    ));
    store.record_agent_proposals(
        scope.account(),
        global,
        binding,
        None,
        std::slice::from_ref(&new_ref),
    )?;
    let fresh_ref = RefUpdate {
        reference: format!("refs/heads/proposals/{binding}/d12-non-atomic"),
        old: None,
        new: Some("d".repeat(40)),
    };
    let delete_and_new = [delete_only, fresh_ref];
    assert!(matches!(
        store.check_agent_proposal_limit(scope.account(), global, binding, &delete_and_new),
        Err(Error::Limit)
    ));
    Ok(())
}

/// Constructs a synthetic, distinct OpenSSH Ed25519 public key without private material.
fn d12_ed25519_key(seed: u8) -> String {
    let algorithm = b"ssh-ed25519";
    let mut blob = Vec::with_capacity(4 + algorithm.len() + 4 + 32);
    blob.extend_from_slice(&(algorithm.len() as u32).to_be_bytes());
    blob.extend_from_slice(algorithm);
    blob.extend_from_slice(&32u32.to_be_bytes());
    blob.extend(std::iter::repeat_n(seed, 32));
    format!("ssh-ed25519 {} d12-{seed}", STANDARD.encode(blob))
}

#[test]
fn pairing_binds_a_library_only_on_activation_and_rotation_revokes_agent_keys() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.install_pairing_schema()?;
    store.install_knowledge_schema()?;
    let scope = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;

    // With the knowledge base on, an approval must name a library.
    let start = store.start_pair("Gateway A")?;
    let preview = store.pair_preview(&scope, &start.user_code)?;
    assert!(matches!(
        store.pair_decide_with_library(
            &scope,
            &start.user_code,
            &preview.generation,
            Decision::Allow,
            None
        ),
        Err(Error::Invalid(_))
    ));

    // A new empty library binds when the grant activates, not at approval.
    let token = pair(
        &mut store,
        &scope,
        &config,
        Some(KnowledgePairChoice::New),
        "Gateway A",
    )?;
    assert!(bound(&mut store, &scope)?.is_empty());
    let connection = store.connect_integration(&token, false)?;
    let first = bound(&mut store, &scope)?;
    assert_eq!(first.len(), 1);
    assert!(first[0].1);
    let ctx = store.knowledge_agent_context(&token)?;
    assert_eq!(ctx.library.map(|(id, _)| id), Some(first[0].0));
    assert_eq!(ctx.key, KnowledgeKeyState::Waiting);

    // The key request reaches only a consumer that declared knowledge_v1.
    let lease = store.authenticate_integration(&token, &connection)?;
    assert!(!matches!(
        store.poll_integration(&lease)?,
        IntegrationPoll::KnowledgeKey(_)
    ));
    store.knowledge_hello(&token, Some(&connection))?;
    let IntegrationPoll::KnowledgeKey(request) = store.poll_integration(&lease)? else {
        return Err("expected a key request".into());
    };
    assert!(!request.regenerate);
    let key = parse_public_key(KEY, KeyOwner::Agent)?;
    assert!(matches!(
        store.register_agent_key(&token, Uuid::new_v4(), &key)?,
        Registered::Stale
    ));
    let registered = store.register_agent_key(&token, request.request, &key)?;
    assert_eq!(
        store.register_agent_key(&token, request.request, &key)?,
        registered
    );
    let id = store.git_key(&key)?.ok_or("agent key not found")?;
    assert!(store.git_access(id, first[0].0)?.is_some());
    let alias = GitTarget::parse("fixture-a/gateway-a").ok_or("invalid clone path")?;
    assert_eq!(
        store.git_access(id, alias.clone())?.map(|a| a.library),
        Some(first[0].0)
    );
    // The same key cannot also be registered as a user key, and the reply reveals nothing.
    assert_eq!(
        store
            .add_knowledge_key(
                &scope,
                Uuid::new_v4(),
                &parse_public_key(KEY, KeyOwner::User)?
            )
            .map(|k| k.id),
        Err(Error::Conflict("This key is already registered"))
    );

    // Revoking knowledge access keeps the chat grant and closes Git.
    let agent = store.knowledge_agent(&scope)?;
    let epoch = store.knowledge_agent_context(&token)?.access_epoch;
    store.set_knowledge_access(&scope, &agent.generation, false)?;
    assert!(store.git_access(id, first[0].0)?.is_none());
    assert!(store.git_access(id, alias.clone())?.is_none());
    assert!(!store.knowledge_agent_context(&token)?.access);
    store.set_knowledge_access(&scope, &agent.generation, true)?;
    assert!(store.git_access(id, first[0].0)?.is_some());
    // Cursors issued before the revocation bind to the old epoch and no longer resume (D6).
    assert_ne!(store.knowledge_agent_context(&token)?.access_epoch, epoch);

    // A cancelled replacement pairing changes nothing.
    let start = store.start_pair("Gateway B")?;
    let preview = store.pair_preview(&scope, &start.user_code)?;
    store.pair_decide_with_library(
        &scope,
        &start.user_code,
        &preview.generation,
        Decision::Allow,
        Some(&KnowledgePairChoice::New),
    )?;
    store.pair_cancel(&scope, &start.user_code)?;
    assert_eq!(bound(&mut store, &scope)?, first);
    assert!(store.git_access(id, first[0].0)?.is_some());

    // Linking the bound library needs explicit replacement; activation moves the binding and
    // revokes the old Agent key in the same transaction.
    let start = store.start_pair("Gateway B")?;
    let preview = store.pair_preview(&scope, &start.user_code)?;
    let existing = |replace| KnowledgePairChoice::Existing {
        id: first[0].0.to_string(),
        replace,
    };
    assert!(matches!(
        store.pair_decide_with_library(
            &scope,
            &start.user_code,
            &preview.generation,
            Decision::Allow,
            Some(&existing(false))
        ),
        Err(Error::Conflict(_))
    ));
    let replacement = pair(
        &mut store,
        &scope,
        &config,
        Some(existing(true)),
        "Gateway B",
    )?;
    store.connect_integration(&replacement, false)?;
    assert!(store.git_access(id, first[0].0)?.is_none());
    assert!(store.git_access(id, alias)?.is_none());
    assert_eq!(store.git_key(&key)?, None);
    assert!(matches!(
        store.knowledge_agent_context(&token),
        Err(Error::Unauthorized)
    ));
    let after = store.knowledge_agent_context(&replacement)?;
    assert_eq!(after.library.map(|(lib, _)| lib), Some(first[0].0));
    // A revoked Agent key can never be registered again, by anyone.
    assert_eq!(
        store
            .add_knowledge_key(
                &scope,
                Uuid::new_v4(),
                &parse_public_key(KEY, KeyOwner::User)?
            )
            .map(|k| k.id),
        Err(Error::Conflict("This key is already registered"))
    );
    Ok(())
}

#[test]
fn expired_or_failed_activations_leave_the_old_binding_unchanged() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.install_pairing_schema()?;
    store.install_knowledge_schema()?;
    let scope = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    // The current Agent: a bound library, a registered key and a live connection.
    let old = pair(
        &mut store,
        &scope,
        &config,
        Some(KnowledgePairChoice::New),
        "Gateway A",
    )?;
    let connection = store.connect_integration(&old, false)?;
    let lease = store.authenticate_integration(&old, &connection)?;
    store.knowledge_hello(&old, Some(&connection))?;
    let IntegrationPoll::KnowledgeKey(request) = store.poll_integration(&lease)? else {
        return Err("expected a key request".into());
    };
    let key = parse_public_key(KEY, KeyOwner::Agent)?;
    store.register_agent_key(&old, request.request, &key)?;
    let id = store.git_key(&key)?.ok_or("agent key not found")?;
    let libraries = bound(&mut store, &scope)?;
    let (library, old_binding) = store
        .knowledge_agent_context(&old)?
        .library
        .ok_or("no bound library")?;
    let unchanged = |store: &mut Store| -> TestResult {
        assert_eq!(bound(store, &scope)?, libraries);
        let ctx = store.knowledge_agent_context(&old)?;
        assert_eq!(ctx.library, Some((library, old_binding)));
        assert_eq!(ctx.key, KnowledgeKeyState::Registered);
        store.check_integration(&lease)?;
        assert_eq!(store.git_key(&key)?, Some(id));
        assert!(store.git_access(id, library)?.is_some());
        Ok(())
    };
    let replace = || {
        Some(KnowledgePairChoice::Existing {
            id: library.to_string(),
            replace: true,
        })
    };
    let expire = || -> TestResult {
        config.connect(NoTls)?.batch_execute(
            "UPDATE rothcold_host.agent_pairs SET expires_at=1 WHERE status<>'activated'",
        )?;
        Ok(())
    };

    // A replacement for the bound library times out before the Agent polls it.
    let start = approve(&mut store, &scope, replace(), "Gateway B")?;
    expire()?;
    assert!(matches!(
        store.poll_pair(&start.device_code)?,
        PairPoll::Expired
    ));
    unchanged(&mut store)?;
    // It times out after the Agent claimed it, before the first connection activates it.
    let start = approve(&mut store, &scope, replace(), "Gateway B")?;
    let candidate = claim(&mut store, &config, &start)?;
    expire()?;
    assert_eq!(
        store.connect_integration(&candidate, false).err(),
        Some(Error::Unauthorized)
    );
    unchanged(&mut store)?;
    // Activation fails because the approving device signed out.
    let approver = store
        .login_native(&PIN, "fixture-a", PASSWORD, "approver")?
        .scope;
    let start = approve(&mut store, &approver, replace(), "Gateway B")?;
    let candidate = claim(&mut store, &config, &start)?;
    store.logout(&approver)?;
    assert_eq!(
        store.connect_integration(&candidate, false).err(),
        Some(Error::Unauthorized)
    );
    unchanged(&mut store)?;
    // Activation fails after the grant changed inside its transaction (forced here by
    // pointing every recorded choice at the global library): all of it rolls back.
    let start = approve(&mut store, &scope, replace(), "Gateway B")?;
    let candidate = claim(&mut store, &config, &start)?;
    let global = store.knowledge_agent_context(&old)?.global;
    let choices = format!(
        "UPDATE {}.host_knowledge_pair_choices SET library=$1",
        workspace(scope.account().as_uuid())
    );
    let mut db = config.connect(NoTls)?;
    db.execute(&choices, &[&global])?;
    assert_eq!(
        store.connect_integration(&candidate, false).err(),
        Some(Error::Conflict("The chosen library no longer exists"))
    );
    unchanged(&mut store)?;
    // With the choice restored the same candidate activates: the binding moves and the old
    // Agent's grant and key end in that one transaction.
    db.execute(&choices, &[&library])?;
    store.connect_integration(&candidate, false)?;
    let (moved, binding) = store
        .knowledge_agent_context(&candidate)?
        .library
        .ok_or("no bound library")?;
    assert_eq!(moved, library);
    assert_ne!(binding, old_binding);
    assert_eq!(
        store.knowledge_agent_context(&old).err(),
        Some(Error::Unauthorized)
    );
    assert_eq!(store.git_key(&key)?, None);
    Ok(())
}

/// Each token's first connection, on its own database connection, at the same moment.
fn connect_at_once(config: &Config, tokens: &[&str]) -> TestResult<Vec<Result<String, Error>>> {
    let barrier = Arc::new(Barrier::new(tokens.len()));
    let mut threads = Vec::new();
    for token in tokens {
        let mut store = Store::new(config.connect(NoTls)?);
        store.install_pairing_schema()?;
        store.install_knowledge_schema()?;
        let (barrier, token) = (barrier.clone(), token.to_string());
        threads.push(std::thread::spawn(move || {
            barrier.wait();
            store.connect_integration(&token, false)
        }));
    }
    threads
        .into_iter()
        .map(|thread| thread.join().map_err(|_| "thread panicked".into()))
        .collect()
}

#[test]
fn concurrent_activations_leave_at_most_one_valid_binding() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.install_pairing_schema()?;
    store.install_knowledge_schema()?;
    let scope = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    let old = pair(
        &mut store,
        &scope,
        &config,
        Some(KnowledgePairChoice::New),
        "Gateway A",
    )?;
    store.connect_integration(&old, false)?;
    let library = bound(&mut store, &scope)?[0].0;
    let current = |store: &mut Store| -> TestResult<Vec<Uuid>> {
        Ok(bound(store, &scope)?
            .into_iter()
            .filter(|(_, b)| *b)
            .map(|(l, _)| l)
            .collect())
    };

    // Two replacements approved at the same grant generation, one linking the bound library
    // and one with a new library, connect for the first time at the same moment.
    let linking = pair(
        &mut store,
        &scope,
        &config,
        Some(KnowledgePairChoice::Existing {
            id: library.to_string(),
            replace: true,
        }),
        "Gateway B",
    )?;
    let fresh = pair(
        &mut store,
        &scope,
        &config,
        Some(KnowledgePairChoice::New),
        "Gateway C",
    )?;
    let results = connect_at_once(&config, &[&linking, &fresh])?;
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(
        results
            .iter()
            .any(|r| r.as_ref().err() == Some(&Error::Unauthorized))
    );
    let (winner, loser) = if results[0].is_ok() {
        (&linking, &fresh)
    } else {
        (&fresh, &linking)
    };
    let one = current(&mut store)?;
    assert_eq!(one.len(), 1);
    assert_eq!(
        store
            .knowledge_agent_context(winner)?
            .library
            .map(|(l, _)| l),
        Some(one[0])
    );
    for token in [loser, &old] {
        assert_eq!(
            store.knowledge_agent_context(token).err(),
            Some(Error::Unauthorized)
        );
    }
    // The losing candidate cannot activate later either.
    assert_eq!(
        store.connect_integration(loser, false).err(),
        Some(Error::Unauthorized)
    );

    // The same token's first connection twice at once: one activation and one new library.
    let again = pair(
        &mut store,
        &scope,
        &config,
        Some(KnowledgePairChoice::New),
        "Gateway D",
    )?;
    let before = bound(&mut store, &scope)?.len();
    for result in connect_at_once(&config, &[&again, &again])? {
        result?;
    }
    assert_eq!(bound(&mut store, &scope)?.len(), before + 1);
    let one = current(&mut store)?;
    assert_eq!(one.len(), 1);
    assert_eq!(
        store
            .knowledge_agent_context(&again)?
            .library
            .map(|(l, _)| l),
        Some(one[0])
    );
    Ok(())
}

#[test]
fn agent_keys_are_refused_until_activation_and_binding_are_complete() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.install_pairing_schema()?;
    store.install_knowledge_schema()?;
    let scope = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    let key = parse_public_key(KEY, KeyOwner::Agent)?;

    // Approved and claimed, not yet activated: the candidate token cannot report a key.
    let start = approve(
        &mut store,
        &scope,
        Some(KnowledgePairChoice::New),
        "Gateway",
    )?;
    let candidate = claim(&mut store, &config, &start)?;
    assert_eq!(
        store.register_agent_key(&candidate, Uuid::new_v4(), &key),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        store.knowledge_hello(&candidate, None).err(),
        Some(Error::Unauthorized)
    );
    // Cancelled before activation: it never activates and still cannot report a key.
    store.pair_cancel(&scope, &start.user_code)?;
    assert_eq!(
        store.connect_integration(&candidate, false).err(),
        Some(Error::Unauthorized)
    );
    assert_eq!(
        store.register_agent_key(&candidate, Uuid::new_v4(), &key),
        Err(Error::Unauthorized)
    );
    assert!(bound(&mut store, &scope)?.is_empty());
    assert_eq!(store.git_key(&key)?, None);

    // An active grant made while the knowledge base was off has no library yet: a report is
    // stale, before step 2 and after it, until step 3 asks for the key.
    let token = Store::new(config.connect(NoTls)?).issue_integration(&scope)?;
    let connection = store.connect_integration(&token, false)?;
    let lease = store.authenticate_integration(&token, &connection)?;
    store.knowledge_hello(&token, Some(&connection))?;
    assert_eq!(store.knowledge_agent_context(&token)?.library, None);
    assert_eq!(
        store.register_agent_key(&token, Uuid::new_v4(), &key)?,
        Registered::Stale
    );
    store.ensure_agent_libraries()?;
    let (library, _) = store
        .knowledge_agent_context(&token)?
        .library
        .ok_or("step 2 bound no library")?;
    assert_eq!(
        store.register_agent_key(&token, Uuid::new_v4(), &key)?,
        Registered::Stale
    );
    assert_eq!(store.git_key(&key)?, None);
    assert_eq!(store.request_initial_agent_keys()?, 1);
    let IntegrationPoll::KnowledgeKey(request) = store.poll_integration(&lease)? else {
        return Err("expected a key request".into());
    };
    assert_eq!(
        store.register_agent_key(&token, Uuid::new_v4(), &key)?,
        Registered::Stale
    );
    assert_eq!(store.git_key(&key)?, None);
    assert!(matches!(
        store.register_agent_key(&token, request.request, &key)?,
        Registered::Fingerprint(_)
    ));
    let id = store.git_key(&key)?.ok_or("agent key not found")?;
    assert!(store.git_access(id, library)?.is_some());
    Ok(())
}

#[test]
fn upgrade_steps_two_and_three_follow_valid_grants_and_rerun() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-none", PASSWORD)?;
    seed_accounts(&config, &["fixture-online", "fixture-gone"])?;
    let none = store
        .login_native(&PIN, "fixture-none", PASSWORD, "owner")?
        .scope;
    let online = store
        .login_native(&[31; 32], "fixture-online", PASSWORD, "owner")?
        .scope;
    let gone = store
        .login_native(&[32; 32], "fixture-gone", PASSWORD, "owner")?
        .scope;
    store.issue_integration(&online)?;
    store.issue_integration(&gone)?;
    store.revoke_integration(&gone)?;
    store.install_knowledge_schema()?;
    assert_eq!(store.ensure_global_libraries()?.len(), 3);
    let created = store.ensure_agent_libraries()?;
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].0, online.account());
    assert_eq!(store.ensure_agent_libraries()?, created);
    assert_eq!(store.request_initial_agent_keys()?, 1);
    assert_eq!(store.request_initial_agent_keys()?, 0);
    for (scope, agents) in [(&none, 0), (&online, 1), (&gone, 0)] {
        assert_eq!(bound(&mut store, scope)?.len(), agents);
    }
    Ok(())
}

#[test]
fn grants_made_while_the_service_runs_get_an_agent_library_at_once() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.install_pairing_schema()?;
    let scope = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    // Approved while the knowledge base was off, activated after it was turned on.
    let token = pair(&mut store, &scope, &config, None, "Gateway")?;
    store.install_knowledge_schema()?;
    store.connect_integration(&token, false)?;
    let paired = bound(&mut store, &scope)?;
    assert_eq!(paired.len(), 1);
    assert!(paired[0].1);
    assert_eq!(
        store.knowledge_agent_context(&token)?.key,
        KnowledgeKeyState::Waiting
    );

    // A grant issued by hand: a new empty library is bound and the first key is requested
    // in the same transaction. The library bound before stays, unbound.
    let token = store.issue_integration(&scope)?;
    let ctx = store.knowledge_agent_context(&token)?;
    let manual = ctx.library.ok_or("the manual grant has no library")?.0;
    assert_ne!(manual, paired[0].0);
    assert_eq!(ctx.key, KnowledgeKeyState::Waiting);
    let libraries = bound(&mut store, &scope)?;
    assert_eq!(libraries.len(), 2);
    assert!(libraries.contains(&(paired[0].0, false)));
    assert!(libraries.contains(&(manual, true)));
    // The start-up steps find nothing left to do.
    assert_eq!(
        store.ensure_agent_libraries()?,
        vec![(scope.account(), manual)]
    );
    assert_eq!(store.request_initial_agent_keys()?, 0);

    // A disconnect binds nothing.
    store.revoke_integration(&scope)?;
    assert!(bound(&mut store, &scope)?.iter().all(|(_, b)| !b));
    Ok(())
}

#[test]
fn upgrade_step_two_leaves_an_unbound_old_agent_library_untouched() -> TestResult {
    // A grant from before the knowledge base; the first upgrade bound a library to it.
    let (config, mut off) = database()?;
    off.create_account("fixture-a", PASSWORD)?;
    let scope = off
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    off.issue_integration(&scope)?;
    let mut store = Store::new(config.connect(NoTls)?);
    store.install_knowledge_schema()?;
    store.ensure_global_libraries()?;
    let first = store.ensure_agent_libraries()?;
    assert_eq!(first.len(), 1);
    let old = first[0].1;
    // It has content: a push and an open conflict.
    let commit = "1".repeat(40);
    store.record_git_push(
        &GitAccess {
            account: scope.account(),
            library: old,
            kind: LibraryKind::Agent,
            owner: KeyOwner::User,
            prefix: "user".into(),
        },
        &[RefUpdate {
            reference: "refs/heads/main".into(),
            old: None,
            new: Some(commit.clone()),
        }],
    )?;
    store.create_knowledge_conflict(&scope, Uuid::new_v4(), old, &commit, &"2".repeat(40))?;
    // With the knowledge base off again, the owner issues a new grant by hand: the old
    // library is unbound and nothing else is bound.
    off.issue_integration(&scope)?;
    assert_eq!(bound(&mut store, &scope)?, [(old, false)]);
    let mut db = config.connect(NoTls)?;
    let account = scope.account().as_uuid();
    let untouched = knowledge_rows(&mut db, account, Some(old))?;

    // The next start runs step 2 for the new grant: a new library, the old one as it was.
    let created = store.ensure_agent_libraries()?;
    assert_eq!(created.len(), 1);
    assert_ne!(created[0].1, old);
    assert_eq!(store.ensure_agent_libraries()?, created);
    assert_eq!(store.request_initial_agent_keys()?, 1);
    assert_eq!(knowledge_rows(&mut db, account, Some(old))?, untouched);
    let libraries = bound(&mut store, &scope)?;
    assert_eq!(libraries.len(), 2);
    assert!(libraries.contains(&(old, false)));
    assert!(libraries.contains(&(created[0].1, true)));
    Ok(())
}

/// KB-15: four kinds of workspace through the first upgrade, with interruptions, a lost
/// delivery and a lost registration reply.
#[test]
fn first_upgrade_reaches_each_workspace_kind_once_and_survives_interruptions() -> TestResult {
    // Before the upgrade, with the knowledge base off: one workspace never had an Agent,
    // two have a valid grant and were connected, one disconnected its Agent.
    let (config, mut off) = database()?;
    off.create_account("fixture-none", PASSWORD)?;
    seed_accounts(
        &config,
        &["fixture-online", "fixture-offline", "fixture-gone"],
    )?;
    let none = off
        .login_native(&PIN, "fixture-none", PASSWORD, "owner")?
        .scope;
    let online = off
        .login_native(&[31; 32], "fixture-online", PASSWORD, "owner")?
        .scope;
    let offline = off
        .login_native(&[32; 32], "fixture-offline", PASSWORD, "owner")?
        .scope;
    let gone = off
        .login_native(&[33; 32], "fixture-gone", PASSWORD, "owner")?
        .scope;
    let online_token = off.issue_integration(&online)?;
    let offline_token = off.issue_integration(&offline)?;
    let gone_token = off.issue_integration(&gone)?;
    for token in [&online_token, &offline_token, &gone_token] {
        off.connect_integration(token, false)?;
    }
    off.revoke_integration(&gone)?;
    let mut db = config.connect(NoTls)?;
    let agent_libraries = |db: &mut Client| -> TestResult<Vec<i64>> {
        [&none, &online, &offline, &gone]
            .iter()
            .map(|scope| {
                Ok(db
                    .query_one(
                        &format!(
                            "SELECT count(*) FROM {}.host_knowledge_libraries WHERE kind='agent'",
                            workspace(scope.account().as_uuid())
                        ),
                        &[],
                    )?
                    .get(0))
            })
            .collect()
    };

    // The first start with the knowledge base on; connections from before are gone.
    let mut store = Store::new(config.connect(NoTls)?);
    store.recover_after_restart()?;
    store.install_knowledge_schema()?;
    // Step 1: one global library each, and nothing else yet.
    assert_eq!(store.ensure_global_libraries()?.len(), 4);
    for scope in [&none, &online, &offline, &gone] {
        let libraries = store.knowledge_libraries(scope)?;
        assert_eq!(libraries.len(), 1);
        assert_eq!(libraries[0].kind, LibraryKind::Global);
        assert_eq!(store.knowledge_agent(scope)?.key, KnowledgeKeyState::None);
    }
    // Step 2 stops partway: of the two valid grants, the one it reaches first keeps its new
    // library, the other has none yet.
    let mut valid = [online.account().as_uuid(), offline.account().as_uuid()];
    valid.sort();
    interrupt_at(&mut db, valid[1])?;
    assert_eq!(store.ensure_agent_libraries().err(), Some(Error::Storage));
    resume_at(&mut db, valid[1])?;
    let reached: Vec<i64> = [&none, &online, &offline, &gone]
        .iter()
        .map(|scope| i64::from(scope.account().as_uuid() == valid[0]))
        .collect();
    assert_eq!(agent_libraries(&mut db)?, reached);
    let kept: Uuid = db
        .query_one(
            &format!(
                "SELECT id FROM {}.host_knowledge_libraries WHERE kind='agent'",
                workspace(valid[0])
            ),
            &[],
        )?
        .get(0);
    // The rerun completes step 2 and reuses the first library; so does the next start
    // after an interruption between steps 2 and 3, which reruns steps 1 and 2.
    let created = store.ensure_agent_libraries()?;
    assert_eq!(created.len(), 2);
    assert!(
        created
            .iter()
            .any(|(account, id)| account.as_uuid() == valid[0] && *id == kept)
    );
    assert_eq!(agent_libraries(&mut db)?, [0, 1, 1, 0]);
    assert_eq!(store.ensure_global_libraries()?.len(), 4);
    assert_eq!(store.ensure_agent_libraries()?, created);
    assert_eq!(agent_libraries(&mut db)?, [0, 1, 1, 0]);
    let library = |scope: &rothcold_host_store::DeviceScope| -> TestResult<Uuid> {
        Ok(created
            .iter()
            .find(|(account, _)| *account == scope.account())
            .ok_or("no Agent library")?
            .1)
    };

    // The online Agent is back before step 3: it said hello, but there is no request yet.
    let connection = store.connect_integration(&online_token, false)?;
    let lease = store.authenticate_integration(&online_token, &connection)?;
    store.knowledge_hello(&online_token, Some(&connection))?;
    assert!(matches!(
        store.poll_integration(&lease)?,
        IntegrationPoll::Turn(None)
    ));
    // Step 3 asks both valid grants once, never the other two.
    assert_eq!(store.request_initial_agent_keys()?, 2);
    assert_eq!(store.request_initial_agent_keys()?, 0);
    // When the online Agent sees its request, its library exists and is bound to it.
    let IntegrationPoll::KnowledgeKey(request) = store.poll_integration(&lease)? else {
        return Err("expected a key request".into());
    };
    assert!(!request.regenerate);
    let (seen, binding) = store
        .knowledge_agent_context(&online_token)?
        .library
        .ok_or("no bound library at the request")?;
    assert_eq!(seen, library(&online)?);
    assert!(
        store
            .knowledge_libraries(&online)?
            .iter()
            .any(|l| l.id == seen && l.binding == Some(binding))
    );
    // Within the resend interval nothing is delivered twice; after it, the same request
    // again, not a new one.
    assert!(matches!(
        store.poll_integration(&lease)?,
        IntegrationPoll::Turn(None)
    ));
    let resend = format!(
        "UPDATE {}.host_knowledge_agent SET key_sent_at=key_sent_at-$1",
        workspace(online.account().as_uuid())
    );
    db.execute(&resend, &[&KEY_RESEND])?;
    let IntegrationPoll::KnowledgeKey(again) = store.poll_integration(&lease)? else {
        return Err("expected the request again".into());
    };
    assert_eq!(again.request, request.request);

    // The offline Agent's request waits; it arrives on its next connection.
    assert_eq!(
        store.knowledge_agent(&offline)?.key,
        KnowledgeKeyState::Waiting
    );
    let connection = store.connect_integration(&offline_token, false)?;
    let offline_lease = store.authenticate_integration(&offline_token, &connection)?;
    store.knowledge_hello(&offline_token, Some(&connection))?;
    let IntegrationPoll::KnowledgeKey(_) = store.poll_integration(&offline_lease)? else {
        return Err("expected the waiting key request".into());
    };
    assert_eq!(
        store
            .knowledge_agent_context(&offline_token)?
            .library
            .map(|(l, _)| l),
        Some(library(&offline)?)
    );
    // No Agent, and a disconnected Agent: no library, no request, no access.
    for scope in [&none, &gone] {
        assert_eq!(store.knowledge_agent(scope)?.key, KnowledgeKeyState::None);
        assert!(bound(&mut store, scope)?.is_empty());
    }
    assert_eq!(
        store.knowledge_agent_context(&gone_token).err(),
        Some(Error::Unauthorized)
    );

    // The online Agent registers, the reply is lost, and it retries the same request: the
    // same result, one key, no new library or request, even after later starts.
    let key = parse_public_key(KEY, KeyOwner::Agent)?;
    let registered = store.register_agent_key(&online_token, request.request, &key)?;
    assert_eq!(
        store.register_agent_key(&online_token, request.request, &key)?,
        registered
    );
    let keys: i64 = db
        .query_one(
            "SELECT count(*) FROM rothcold_host.knowledge_keys WHERE account=$1",
            &[&online.account().as_uuid()],
        )?
        .get(0);
    assert_eq!(keys, 1);
    assert_eq!(
        store.knowledge_agent(&online)?.key,
        KnowledgeKeyState::Registered
    );
    db.execute(&resend, &[&KEY_RESEND])?;
    assert!(matches!(
        store.poll_integration(&lease)?,
        IntegrationPoll::Turn(None)
    ));
    assert_eq!(store.ensure_global_libraries()?.len(), 4);
    assert_eq!(store.ensure_agent_libraries()?, created);
    assert_eq!(store.request_initial_agent_keys()?, 0);
    assert_eq!(agent_libraries(&mut db)?, [0, 1, 1, 0]);
    let id = store.git_key(&key)?.ok_or("agent key not found")?;
    assert!(store.git_access(id, seen)?.is_some());
    Ok(())
}

#[test]
fn attachments_are_readable_only_through_links_in_the_current_formal_commit() -> TestResult {
    use rothcold_host_store::knowledge::{
        AgentAttachment,
        AttachmentAccess::{Download, Metadata},
    };
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.install_pairing_schema()?;
    store.install_knowledge_schema()?;
    let scope = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    let global = store.knowledge_libraries(&scope)?[0].id;
    let token = pair(
        &mut store,
        &scope,
        &config,
        Some(KnowledgePairChoice::New),
        "Gateway",
    )?;
    store.connect_integration(&token, false)?;
    let id = Uuid::new_v4();
    let staged = store.stage_knowledge_attachment(
        &scope,
        global,
        rothcold_host_store::Upload {
            id,
            filename: "diagram.png",
            mime: "image/png",
            kind: "image",
            size: 10,
        },
        || Ok(()),
    )?;
    assert_eq!(staged.id, id.to_string());
    // Staged but not referenced: no read, even with the exact ID.
    store.rebuild_knowledge_links(scope.account(), global, Some("c1"), &[])?;
    assert!(matches!(
        store.knowledge_agent_attachment(&token, global, "c1", "a.md", id, Download)?,
        AgentAttachment::Forbidden
    ));
    // Referenced from a.md in the formal commit: readable from that path only.
    store.rebuild_knowledge_links(scope.account(), global, Some("c2"), &[("a.md".into(), id)])?;
    assert!(matches!(
        store.knowledge_agent_attachment(&token, global, "c2", "a.md", id, Metadata)?,
        AgentAttachment::Linked(_)
    ));
    assert!(matches!(
        store.knowledge_agent_attachment(&token, global, "c2", "b.md", id, Download)?,
        AgentAttachment::Forbidden
    ));
    assert!(matches!(
        store.knowledge_agent_attachment(&token, global, "c1", "a.md", id, Download)?,
        AgentAttachment::NotIndexed
    ));
    let mut db = config.connect(NoTls)?;
    assert!(
        db.query("SELECT account FROM rothcold_host.knowledge_downloads", &[])?
            .is_empty()
    );
    assert!(matches!(
        store.knowledge_agent_attachment(&token, global, "c2", "a.md", id, Download)?,
        AgentAttachment::Linked(_)
    ));
    let bytes: i64 = db
        .query_one(
            "SELECT bytes FROM rothcold_host.knowledge_downloads WHERE account=$1",
            &[&scope.account().as_uuid()],
        )?
        .get(0);
    assert_eq!(bytes, 10);
    // A chat attachment or another library's ID never links.
    store.rebuild_knowledge_links(
        scope.account(),
        global,
        Some("c3"),
        &[("a.md".into(), Uuid::new_v4())],
    )?;
    assert!(matches!(
        store.knowledge_agent_attachment(&token, global, "c3", "a.md", id, Download)?,
        AgentAttachment::Forbidden
    ));
    // Removed: kept 30 days for a Git restore, then purged; never-linked uploads go after 24 h.
    let schema = format!("rothcold_ws_{}", scope.account().as_uuid().simple());
    let unlinked: Option<i64> = db
        .query_one(
            &format!("SELECT unlinked_at FROM {schema}.host_attachments WHERE id=$1"),
            &[&id],
        )?
        .get(0);
    assert!(unlinked.is_some());
    assert!(store.purge_knowledge_attachments()?.is_empty());
    db.execute(
        &format!(
            "UPDATE {schema}.host_attachments SET unlinked_at=unlinked_at-31*86400 WHERE id=$1"
        ),
        &[&id],
    )?;
    assert_eq!(store.purge_knowledge_attachments()?.len(), 1);
    // Revoked knowledge access closes attachment reads too.
    let other = Uuid::new_v4();
    store.stage_knowledge_attachment(
        &scope,
        global,
        rothcold_host_store::Upload {
            id: other,
            filename: "n.txt",
            mime: "text/plain",
            kind: "file",
            size: 3,
        },
        || Ok(()),
    )?;
    store.rebuild_knowledge_links(
        scope.account(),
        global,
        Some("c4"),
        &[("a.md".into(), other)],
    )?;
    let agent = store.knowledge_agent(&scope)?;
    store.set_knowledge_access(&scope, &agent.generation, false)?;
    assert!(matches!(
        store.knowledge_agent_attachment(&token, global, "c4", "a.md", other, Download)?,
        AgentAttachment::Forbidden
    ));
    Ok(())
}

/// Review findings: an Agent proposal to an empty global library must reach the owner, and a
/// staged conflict for a proposals ref is a separate item that replaces the proposal and is
/// returned again for a retried call.
#[test]
fn global_proposals_and_staged_conflicts_coexist_and_reach_the_owner() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.install_pairing_schema()?;
    store.install_knowledge_schema()?;
    let scope = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    let token = pair(
        &mut store,
        &scope,
        &config,
        Some(KnowledgePairChoice::New),
        "Gateway A",
    )?;
    store.connect_integration(&token, false)?;
    let ctx = store.knowledge_agent_context(&token)?;
    let (_, binding) = ctx.library.ok_or("no bound library")?;
    let reference = format!("refs/heads/proposals/{binding}/notes");
    let candidate = "1".repeat(40);

    // The global library has no formal commit yet.
    store.record_agent_proposals(
        scope.account(),
        ctx.global,
        binding,
        None,
        &[RefUpdate {
            reference: reference.clone(),
            old: None,
            new: Some(candidate.clone()),
        }],
    )?;
    let open = store.knowledge_pending(&scope, Some(ctx.global), None, 10)?;
    assert_eq!(open.len(), 1);
    assert!(open[0].proposal);
    assert_eq!(open[0].base, "");

    // Staging the same proposals ref and candidate creates a conflict item and closes the
    // proposal; a retry with a new request ID returns the same item.
    let base = "2".repeat(40);
    let stage = |store: &mut Store| {
        store.stage_agent_conflict(
            &token,
            Uuid::new_v4(),
            Uuid::new_v4(),
            ctx.global,
            &reference,
            &base,
            &candidate,
        )
    };
    let first = stage(&mut store)?;
    assert_eq!(stage(&mut store)?, first);
    let open = store.knowledge_pending(&scope, Some(ctx.global), None, 10)?;
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].id, first);
    assert!(!open[0].proposal);

    // Once dismissed, the same candidate can be staged again as a new item.
    store.close_knowledge_pending(&scope, first, "dismissed", None, None)?;
    assert_ne!(stage(&mut store)?, first);
    Ok(())
}

#[test]
fn a_global_proposal_waits_for_an_offline_owner() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.install_pairing_schema()?;
    store.install_knowledge_schema()?;
    let owner = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    let token = pair(
        &mut store,
        &owner,
        &config,
        Some(KnowledgePairChoice::New),
        "Gateway",
    )?;
    store.connect_integration(&token, false)?;
    let ctx = store.knowledge_agent_context(&token)?;
    let (_, binding) = ctx.library.ok_or("no bound library")?;
    // The owner signs out of the only device and the service restarts: no device session
    // and no Agent connection is left.
    store.logout(&owner)?;
    store.recover_after_restart()?;

    // The Agent pushes a proposal from a background task; the Git entry records it.
    let (head, candidate) = ("1".repeat(40), "2".repeat(40));
    store.record_agent_proposals(
        ctx.account,
        ctx.global,
        binding,
        Some(&head),
        &[RefUpdate {
            reference: format!("refs/heads/proposals/{binding}/release"),
            old: None,
            new: Some(candidate.clone()),
        }],
    )?;
    assert_eq!(
        store.knowledge_pending(&owner, None, None, 10).err(),
        Some(Error::Unauthorized)
    );
    store.recover_after_restart()?;

    // The owner comes back on a new device: the proposal is open, as it was pushed.
    let back = store
        .login_native(&[14; 32], "fixture-a", PASSWORD, "back")?
        .scope;
    let open = store.knowledge_pending(&back, Some(ctx.global), None, 10)?;
    assert_eq!(open.len(), 1);
    assert!(open[0].proposal);
    assert_eq!(open[0].origin, KeyOwner::Agent);
    assert_eq!(
        (open[0].base.as_str(), open[0].candidate.as_str()),
        (head.as_str(), candidate.as_str())
    );
    let (_, state, _) = store.knowledge_pending_item(&back, open[0].id)?;
    assert_eq!(state, "open");
    Ok(())
}

/// KB-18: the user registered a key first, then the Agent reports the same key.
#[test]
fn simultaneous_user_and_first_agent_registration_assign_one_identity() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    store.install_pairing_schema()?;
    store.install_knowledge_schema()?;
    let owner = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    let token = pair(
        &mut store,
        &owner,
        &config,
        Some(KnowledgePairChoice::New),
        "Gateway",
    )?;
    let connection = store.connect_integration(&token, false)?;
    let lease = store.authenticate_integration(&token, &connection)?;
    store.knowledge_hello(&token, Some(&connection))?;
    let IntegrationPoll::KnowledgeKey(request) = store.poll_integration(&lease)? else {
        return Err("expected the initial key request".into());
    };
    assert!(!request.regenerate);
    let ctx = store.knowledge_agent_context(&token)?;
    let (_, binding) = ctx.library.ok_or("no bound library")?;
    let user_key = parse_public_key(KEY, KeyOwner::User)?;
    let agent_key = parse_public_key(KEY, KeyOwner::Agent)?;
    let mut gateway = Store::new(config.connect(NoTls)?);
    gateway.install_knowledge_schema()?;
    let start = Barrier::new(2);
    let (user, registration) = std::thread::scope(|scope| {
        let registration = scope.spawn(|| {
            start.wait();
            gateway.register_agent_key(&token, request.request, &agent_key)
        });
        start.wait();
        let user = store.add_knowledge_key(&owner, Uuid::new_v4(), &user_key);
        (user, registration.join())
    });
    let registration = registration.map_err(|_| "key registration panicked")?;
    let id = store
        .git_key(&user_key)?
        .ok_or("neither identity registered")?;
    let access = store
        .git_access(id, ctx.global)?
        .ok_or("missing global access")?;
    let status = store.knowledge_agent(&owner)?.key;
    let keys = store.knowledge_keys(&owner)?;
    match (user, registration) {
        (Ok(user), Err(error)) => {
            assert_eq!(error, DUPLICATE);
            assert_eq!(user.id, id);
            assert_eq!(keys.len(), 1);
            assert_eq!(status, KnowledgeKeyState::Failed);
            assert_eq!(
                (access.owner, access.prefix.as_str()),
                (KeyOwner::User, "user")
            );
        }
        (Err(error), Ok(Registered::Fingerprint(_))) => {
            assert_eq!(error, DUPLICATE);
            assert!(keys.is_empty());
            assert_eq!(status, KnowledgeKeyState::Registered);
            assert_eq!(
                (access.owner, access.prefix),
                (KeyOwner::Agent, binding.to_string())
            );
        }
        _ => return Err("expected one registration and one duplicate refusal".into()),
    }
    let rows: i64 = config
        .connect(NoTls)?
        .query_one("SELECT count(*) FROM rothcold_host.knowledge_keys", &[])?
        .get(0);
    assert_eq!(rows, 1);
    Ok(())
}

#[test]
fn an_agent_reporting_a_user_key_is_refused_without_disclosure_or_global_write() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account("fixture-a", PASSWORD)?;
    seed_accounts(&config, &["fixture-b"])?;
    store.install_pairing_schema()?;
    store.install_knowledge_schema()?;
    let a = store
        .login_native(&PIN, "fixture-a", PASSWORD, "owner")?
        .scope;
    let b = store
        .login_native(&[14; 32], "fixture-b", PASSWORD, "owner")?
        .scope;
    // The owner of A registered KEY for personal Git; another account registered KEY2.
    let own =
        store.add_knowledge_key(&a, Uuid::new_v4(), &parse_public_key(KEY, KeyOwner::User)?)?;
    let theirs =
        store.add_knowledge_key(&b, Uuid::new_v4(), &parse_public_key(KEY2, KeyOwner::User)?)?;
    let token = pair(
        &mut store,
        &a,
        &config,
        Some(KnowledgePairChoice::New),
        "Gateway",
    )?;
    let connection = store.connect_integration(&token, false)?;
    let lease = store.authenticate_integration(&token, &connection)?;
    store.knowledge_hello(&token, Some(&connection))?;
    let ctx = store.knowledge_agent_context(&token)?;
    let (_, binding) = ctx.library.ok_or("no bound library")?;

    // A's Agent reports either key: the same refusal as any duplicate, which names no
    // holder, also for a retry. The owner sees the failure and asks for a new key.
    for line in [KEY, KEY2] {
        let IntegrationPoll::KnowledgeKey(request) = store.poll_integration(&lease)? else {
            return Err("expected a key request".into());
        };
        let key = parse_public_key(line, KeyOwner::Agent)?;
        for _ in 0..2 {
            assert_eq!(
                store.register_agent_key(&token, request.request, &key),
                Err(DUPLICATE)
            );
        }
        let agent = store.knowledge_agent(&a)?;
        assert_eq!(agent.key, KnowledgeKeyState::Failed);
        store.regenerate_agent_key(&a, &agent.generation)?;
    }
    // Both user keys are unchanged and still their users' own; the Agent has no key at all.
    assert_eq!(
        store
            .knowledge_keys(&a)?
            .iter()
            .map(|k| (k.id, k.comment.as_str()))
            .collect::<Vec<_>>(),
        [(own.id, "synthetic@example")]
    );
    assert_eq!(
        store
            .knowledge_keys(&b)?
            .iter()
            .map(|k| k.id)
            .collect::<Vec<_>>(),
        [theirs.id]
    );
    assert_eq!(
        store.git_key(&parse_public_key(KEY, KeyOwner::User)?)?,
        Some(own.id)
    );
    let access = store.git_access(own.id, ctx.global)?.ok_or("no access")?;
    assert_eq!(
        (access.owner, access.prefix.as_str()),
        (KeyOwner::User, "user")
    );
    let agent_keys: i64 = config
        .connect(NoTls)?
        .query_one(
            "SELECT count(*) FROM rothcold_host.knowledge_keys WHERE owner='agent'",
            &[],
        )?
        .get(0);
    assert_eq!(agent_keys, 0);

    // The Agent's own key registers as an Agent key: in the global library it may push only
    // its proposals refs. The owner cannot add that key as a user key, which would give
    // whoever holds it direct writes to the formal branch.
    let IntegrationPoll::KnowledgeKey(request) = store.poll_integration(&lease)? else {
        return Err("expected a key request".into());
    };
    let agent_key = parse_public_key(KEY3, KeyOwner::Agent)?;
    store.register_agent_key(&token, request.request, &agent_key)?;
    let id = store.git_key(&agent_key)?.ok_or("agent key not found")?;
    assert_eq!(
        store
            .add_knowledge_key(&a, Uuid::new_v4(), &parse_public_key(KEY3, KeyOwner::User)?)
            .map(|k| k.id),
        Err(DUPLICATE)
    );
    let access = store.git_access(id, ctx.global)?.ok_or("no access")?;
    assert_eq!(
        (access.kind, access.owner, access.prefix),
        (LibraryKind::Global, KeyOwner::Agent, binding.to_string())
    );
    assert_eq!(store.git_key(&agent_key)?, Some(id));
    assert_eq!(store.knowledge_keys(&a)?.len(), 1);
    Ok(())
}
