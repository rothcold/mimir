//! Knowledge key invalidation during explicit restore (ADR 0003 D2, KB-12).
//! Synthetic accounts and keys only.
use super::{PASSWORD, PIN, TestResult, USER, database, host_pg_schema::seed_password_account};
use rothcold_host_store::{
    Error, IntegrationPoll,
    knowledge::{KeyOwner, RefUpdate, agent::Registered, parse_public_key},
    postgres::NoTls,
};
use rothcold_noise_protocol::v1::KnowledgeKeyState;
use uuid::Uuid;

// Synthetic public keys only; their private halves were discarded.
const USER_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEk3xaWFVITNIXa1PVvm9Te9iEWW+zX5URrb8Rs7TXxI synthetic-a";
const AGENT_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIILodUPtMlX6anVJH+DhFOQF0phWtEzWipcHdnIareai synthetic-b";
const NEW_AGENT_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILONG9vVPqz8q1xJFL5JE980oV582VxYMkIeyUt/dww4 synthetic-c";
const OTHER_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJBpZ7Q23Uw2Ts4VoeRYg9G1cF4rZpjOVksMaiBlR27r synthetic-d";

#[test]
fn restore_requires_the_knowledge_schema() -> TestResult {
    let (_, mut store) = database()?;
    assert_eq!(
        store.invalidate_knowledge_keys().err(),
        Some(Error::Unauthorized)
    );
    assert_eq!(
        store.every_knowledge_library().err(),
        Some(Error::Unauthorized)
    );
    Ok(())
}

#[test]
fn restored_databases_lose_every_key_and_open_key_request() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    store.install_knowledge_schema()?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?.scope;
    let other_account = seed_password_account(
        &mut config.connect(NoTls)?,
        "fixture-other",
        owner.account().as_uuid(),
    )?;
    let other = store
        .login_native(&PIN, "fixture-other", PASSWORD, "other owner")?
        .scope;
    let global = store.knowledge_libraries(&owner)?[0].id;
    let other_global = store.knowledge_libraries(&other)?[0].id;
    let user_key = parse_public_key(USER_KEY, KeyOwner::User)?;
    store.add_knowledge_key(&owner, Uuid::new_v4(), &user_key)?;
    let other_key = parse_public_key(OTHER_KEY, KeyOwner::User)?;
    store.add_knowledge_key(&other, Uuid::new_v4(), &other_key)?;

    // The first account has a live key. The other has a request the adapter could still answer.
    let token = store.issue_integration(&owner)?;
    let connection = store.connect_integration(&token, false)?;
    let lease = store.authenticate_integration(&token, &connection)?;
    store.knowledge_hello(&token, Some(&connection))?;
    let IntegrationPoll::KnowledgeKey(first) = store.poll_integration(&lease)? else {
        return Err("expected a key request".into());
    };
    let agent_key = parse_public_key(AGENT_KEY, KeyOwner::Agent)?;
    store.register_agent_key(&token, first.request, &agent_key)?;
    let agent_id = store.git_key(&agent_key)?.ok_or("no Agent key")?;
    let (agent_library, binding) = store
        .knowledge_agent_context(&token)?
        .library
        .ok_or("no Agent library")?;

    // Pending items, one of which the restored repository no longer holds.
    store.record_agent_proposals(
        owner.account(),
        global,
        binding,
        None,
        &[RefUpdate {
            reference: format!("refs/heads/proposals/{binding}/kept"),
            old: None,
            new: Some("1".repeat(40)),
        }],
    )?;
    let lost = Uuid::new_v4();
    store.create_knowledge_conflict(&owner, lost, global, &"2".repeat(40), &"3".repeat(40))?;
    let items = store.open_knowledge_items(owner.account(), global)?;
    assert_eq!(items.len(), 2);
    let conflict = items.iter().find(|i| i.id == lost).ok_or("no conflict")?;
    assert!(!conflict.proposal);
    assert_eq!(conflict.reference, None);
    assert_eq!(conflict.candidate, "3".repeat(40));
    let proposal = items.iter().find(|i| i.proposal).ok_or("no proposal")?;
    assert_eq!(
        proposal.reference.as_deref(),
        Some(format!("refs/heads/proposals/{binding}/kept").as_str())
    );
    store.stale_knowledge_items(owner.account(), &[lost])?;
    let open = store.knowledge_pending(&owner, Some(global), None, 10)?;
    assert_eq!(open.len(), 1);
    assert!(open[0].proposal);

    let mut all: Vec<(Uuid, Uuid)> = store
        .every_knowledge_library()?
        .into_iter()
        .map(|(account, id)| (account.as_uuid(), id))
        .collect();
    all.sort();
    let mut expected = vec![
        (owner.account().as_uuid(), global),
        (owner.account().as_uuid(), agent_library),
        (other_account, other_global),
    ];
    expected.sort();
    assert_eq!(all, expected);

    let other_token = store.issue_integration(&other)?;
    let other_connection = store.connect_integration(&other_token, false)?;
    let other_lease = store.authenticate_integration(&other_token, &other_connection)?;
    store.knowledge_hello(&other_token, Some(&other_connection))?;
    let IntegrationPoll::KnowledgeKey(open_request) = store.poll_integration(&other_lease)? else {
        return Err("expected the second account's key request".into());
    };
    assert!(store.git_access(agent_id, agent_library)?.is_some());
    store.invalidate_knowledge_keys()?;
    store.invalidate_knowledge_keys()?; // Retry after an interrupted offline restore.
    // No key authenticates, and the revoked Agent key stays a tombstone.
    assert_eq!(store.git_key(&user_key)?, None);
    assert_eq!(store.git_key(&other_key)?, None);
    assert_eq!(store.git_key(&agent_key)?, None);
    assert!(store.git_access(agent_id, agent_library)?.is_none());
    assert_eq!(
        store
            .add_knowledge_key(
                &owner,
                Uuid::new_v4(),
                &parse_public_key(AGENT_KEY, KeyOwner::User)?
            )
            .err(),
        Some(Error::Conflict("This key is already registered"))
    );
    assert!(store.knowledge_keys(&owner)?.is_empty());
    assert_eq!(key_count(&config, other_account)?, 0);
    // The open request is gone: a report for it is stale, and no poll resends it.
    assert_eq!(
        store.register_agent_key(
            &other_token,
            open_request.request,
            &parse_public_key(NEW_AGENT_KEY, KeyOwner::Agent)?
        )?,
        Registered::Stale
    );
    assert!(!matches!(
        store.poll_integration(&other_lease)?,
        IntegrationPoll::KnowledgeKey(_)
    ));
    assert_eq!(
        store.knowledge_agent(&owner)?.key,
        KnowledgeKeyState::Failed
    );
    assert_eq!(
        store.knowledge_agent(&other)?.key,
        KnowledgeKeyState::Failed
    );
    // The start-up step does not ask for a key on its own; the owner regenerates.
    assert_eq!(store.request_initial_agent_keys()?, 0);
    let agent = store.knowledge_agent(&owner)?;
    store.regenerate_agent_key(&owner, &agent.generation)?;
    let IntegrationPoll::KnowledgeKey(fresh) = store.poll_integration(&lease)? else {
        return Err("expected a new request".into());
    };
    let new_key = parse_public_key(NEW_AGENT_KEY, KeyOwner::Agent)?;
    store.register_agent_key(&token, fresh.request, &new_key)?;
    let new_id = store.git_key(&new_key)?.ok_or("new key not registered")?;
    assert!(store.git_access(new_id, agent_library)?.is_some());
    // Users add their keys again.
    store.add_knowledge_key(&owner, Uuid::new_v4(), &user_key)?;
    Ok(())
}

/// Key registrations of one account, live or revoked.
fn key_count(config: &rothcold_host_store::postgres::Config, account: Uuid) -> TestResult<i64> {
    Ok(config
        .connect(NoTls)?
        .query_one(
            "SELECT count(*) FROM rothcold_host.knowledge_keys WHERE account=$1",
            &[&account],
        )?
        .get(0))
}
