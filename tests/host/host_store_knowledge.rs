//! Knowledge base records on PostgreSQL: migration 009, upgrade step 1, the site-wide Git key
//! registry and Git access resolution. Synthetic accounts and keys only.
use super::{
    PASSWORD, PIN, TestResult, database, host_pg_schema::seed_password_account, new_database,
};
use rothcold_host_store::{
    Error, IntegrationPoll, Store,
    knowledge::{KeyOwner, LibraryKind, RefUpdate, agent::Registered, parse_public_key},
    pairing::PairPoll,
    postgres::{Config, NoTls},
};
use rothcold_noise_protocol::v1::{
    AgentPairDecision as Decision, KnowledgeKeyState, KnowledgePairChoice,
};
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
    assert!(store.git_access(id, other)?.is_none());
    assert!(store.git_access(id, Uuid::new_v4())?.is_none());
    store.remove_knowledge_key(&a, added.id)?;
    assert_eq!(store.git_key(&key)?, None);
    assert!(store.git_access(id, own)?.is_none());
    Ok(())
}

fn pair(
    store: &mut Store,
    scope: &rothcold_host_store::DeviceScope,
    config: &rothcold_host_store::postgres::Config,
    choice: Option<KnowledgePairChoice>,
    name: &str,
) -> TestResult<String> {
    let start = store.start_pair(name)?;
    let preview = store.pair_preview(scope, &start.user_code)?;
    store.pair_decide_with_library(
        scope,
        &start.user_code,
        &preview.generation,
        Decision::Allow,
        choice.as_ref(),
    )?;
    config
        .connect(NoTls)?
        .batch_execute("UPDATE rothcold_host.agent_pairs SET next_poll=0")?;
    match store.poll_pair(&start.device_code)? {
        PairPoll::Approved(token) => Ok(token),
        _ => Err("expected a candidate".into()),
    }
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
fn attachments_are_readable_only_through_links_in_the_current_formal_commit() -> TestResult {
    use rothcold_host_store::knowledge::AgentAttachment;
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
        store.knowledge_agent_attachment(&token, global, "c1", "a.md", id)?,
        AgentAttachment::Forbidden
    ));
    // Referenced from a.md in the formal commit: readable from that path only.
    store.rebuild_knowledge_links(scope.account(), global, Some("c2"), &[("a.md".into(), id)])?;
    assert!(matches!(
        store.knowledge_agent_attachment(&token, global, "c2", "a.md", id)?,
        AgentAttachment::Linked(_)
    ));
    assert!(matches!(
        store.knowledge_agent_attachment(&token, global, "c2", "b.md", id)?,
        AgentAttachment::Forbidden
    ));
    assert!(matches!(
        store.knowledge_agent_attachment(&token, global, "c1", "a.md", id)?,
        AgentAttachment::NotIndexed
    ));
    // A chat attachment or another library's ID never links.
    store.rebuild_knowledge_links(
        scope.account(),
        global,
        Some("c3"),
        &[("a.md".into(), Uuid::new_v4())],
    )?;
    assert!(matches!(
        store.knowledge_agent_attachment(&token, global, "c3", "a.md", id)?,
        AgentAttachment::Forbidden
    ));
    // Removed: kept 30 days for a Git restore, then purged; never-linked uploads go after 24 h.
    let mut db = config.connect(NoTls)?;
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
        store.knowledge_agent_attachment(&token, global, "c4", "a.md", other)?,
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
