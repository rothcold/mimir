use super::{PASSWORD, PIN, TestResult, USER, database, host_pg_schema};
use rothcold_host_store::{
    Enqueue, Error, IntegrationPoll, Store,
    pairing::PairPoll,
    postgres::{Config, NoTls},
};
use rothcold_noise_protocol::v1::{
    AgentPairDecision as Decision, AgentPairProgress as Progress, AgentPresence,
};
use std::sync::{Arc, Barrier};
use uuid::Uuid;

const SECOND: &str = "fixture-other";

fn second_account(config: &Config, first: &rothcold_host_store::DeviceScope) -> TestResult {
    let mut db = config.connect(NoTls)?;
    host_pg_schema::seed_password_account(&mut db, SECOND, first.account().as_uuid())?;
    Ok(())
}

fn release_polls(config: &Config) -> TestResult {
    config
        .connect(NoTls)?
        .batch_execute("UPDATE rothcold_host.agent_pairs SET next_poll=0")?;
    Ok(())
}

fn approve(store: &mut Store, scope: &rothcold_host_store::DeviceScope, code: &str) -> TestResult {
    let preview = store.pair_preview(scope, code)?;
    store.pair_decide(scope, code, &preview.generation, Decision::Allow)?;
    Ok(())
}

fn candidate(store: &mut Store, config: &Config, device_code: &str) -> TestResult<String> {
    release_polls(config)?;
    match store.poll_pair(device_code)? {
        PairPoll::Approved(token) => Ok(token),
        _ => Err("expected a single candidate".into()),
    }
}

#[test]
fn agent_pairing_candidate_replaces_only_on_normal_connect_and_fences_current_claim_poll()
-> TestResult {
    let (config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "first owner")?;
    second_account(&config, &owner.scope)?;
    let other = store.login_native(&PIN, SECOND, PASSWORD, "second owner")?;
    assert!(matches!(
        store.agent_connection(&owner.scope),
        Err(Error::Unauthorized)
    ));
    store.install_pairing_schema()?;
    store.install_pairing_schema()?;
    let old = store.issue_integration(&owner.scope)?;
    let old_handle = store.connect_integration(&old, false)?;
    let old_lease = store.authenticate_integration(&old, &old_handle)?;
    let other_token = store.issue_integration(&other.scope)?;
    let other_handle = store.connect_integration(&other_token, false)?;
    let other_lease = store.authenticate_integration(&other_token, &other_handle)?;
    let turn_id = Uuid::new_v4();
    let receipt = store.enqueue(
        &owner.scope,
        Enqueue::Start { channel: "general" },
        turn_id,
        "do not replay",
        &[],
    )?;
    let turn = store
        .claim(&old_lease)?
        .ok_or("old consumer must reserve this turn")?;
    assert_eq!(turn.id, turn_id);
    store.admit(&old_lease, receipt.chat, turn_id, turn.claim_id, true)?;

    let pair = store.start_pair("New laptop")?;
    assert!(matches!(
        store.poll_pair(&pair.device_code),
        Err(Error::RateLimited)
    ));
    release_polls(&config)?;
    assert!(matches!(
        store.poll_pair(&pair.device_code)?,
        PairPoll::Pending
    ));
    let preview = store.pair_preview(&owner.scope, &pair.user_code)?;
    assert_eq!(preview.workspace, USER);
    assert!(preview.replacing);
    assert!(matches!(
        store.pair_decide(
            &other.scope,
            &pair.user_code,
            &preview.generation,
            Decision::Allow
        ),
        Err(Error::Conflict(_))
    ));
    let old_generation = store.agent_connection(&owner.scope)?.generation;
    assert!(matches!(
        store.agent_disconnect(&other.scope, &old_generation),
        Err(Error::Conflict(_))
    ));
    store.pair_decide(
        &owner.scope,
        &pair.user_code,
        &preview.generation,
        Decision::Allow,
    )?;
    assert!(matches!(
        store.pair_progress(&other.scope, &pair.user_code),
        Err(Error::Missing)
    ));
    assert!(matches!(
        store.pair_cancel(&other.scope, &pair.user_code),
        Err(Error::Conflict(_))
    ));
    assert_eq!(
        store.pair_progress(&owner.scope, &pair.user_code)?,
        Progress::Waiting
    );
    let token = candidate(&mut store, &config, &pair.device_code)?;
    release_polls(&config)?;
    assert!(matches!(
        store.poll_pair(&pair.device_code)?,
        PairPoll::Consumed
    ));
    assert!(matches!(
        store.connect_integration(&token, true),
        Err(Error::Unauthorized)
    ));
    let mut disabled = Store::new(config.connect(NoTls)?);
    disabled.migrate()?;
    assert!(matches!(
        disabled.connect_integration(&token, false),
        Err(Error::Unauthorized)
    ));
    store.check_integration(&old_lease)?;

    let first = store.connect_integration(&token, false)?;
    assert!(matches!(
        store.check_integration(&old_lease),
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        store.final_claim(&old, &old_handle, receipt.chat, turn_id, "old token final"),
        Err(Error::Unauthorized)
    ));
    store.check_integration(&other_lease)?;
    let activation = store.agent_connection(&owner.scope)?;
    assert_ne!(old_generation, activation.generation);
    assert_eq!(activation.instance_name.as_deref(), Some("New laptop"));
    assert!(activation.last_seen.is_some());
    assert_eq!(activation.presence, AgentPresence::Connecting);
    assert!(activation.source_ip.is_none());
    assert_eq!(
        store.pair_progress(&owner.scope, &pair.user_code)?,
        Progress::Connecting
    );
    assert!(matches!(
        store.pair_cancel(&owner.scope, &pair.user_code),
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        store.agent_disconnect(&owner.scope, &old_generation),
        Err(Error::Conflict(_))
    ));

    // First connect receipt loss: the same persisted token reconnects without rotating its grant.
    let first_lease = store.authenticate_integration(&token, &first)?;
    let current = store.connect_integration(&token, false)?;
    assert_ne!(current, first);
    assert_eq!(
        store.agent_connection(&owner.scope)?.generation,
        activation.generation
    );
    assert!(matches!(
        store.poll_integration(&first_lease),
        Err(Error::Unauthorized)
    ));
    let push = store.connect_integration(&token, true)?;
    let push_lease = store.authenticate_integration(&token, &push)?;
    assert!(matches!(
        store.poll_integration(&push_lease),
        Err(Error::Unauthorized)
    ));
    let ip = "2001:db8::17".parse()?;
    let current_lease = store
        .authenticate_integration(&token, &current)?
        .with_observed_ip(Some(ip));
    assert!(
        matches!(
            store.poll_integration(&current_lease)?,
            IntegrationPoll::Turn(None)
        ),
        "uncertain old task must not be replayed"
    );
    assert_eq!(
        store.pair_progress(&owner.scope, &pair.user_code)?,
        Progress::Connected
    );
    let live = store.agent_connection(&owner.scope)?;
    assert_eq!(
        (live.presence, live.source_ip),
        (AgentPresence::Connected, Some(ip))
    );
    assert!(store.agent_connection(&other.scope)?.source_ip.is_none());
    config.connect(NoTls)?.execute(
        "UPDATE rothcold_host.agent_pair_connections SET polled_at=polled_at-31 WHERE account=$1",
        &[&owner.scope.account().as_uuid()],
    )?;
    assert_eq!(
        store.agent_connection(&owner.scope)?.presence,
        AgentPresence::Offline
    );
    store.agent_disconnect(&owner.scope, &activation.generation)?;
    let removed = store.agent_connection(&owner.scope)?;
    assert_eq!(
        (removed.presence, removed.source_ip),
        (AgentPresence::Disconnected, None)
    );
    assert_eq!(
        store.pair_progress(&owner.scope, &pair.user_code)?,
        Progress::Superseded
    );
    assert!(matches!(
        store.connect_integration(&token, false),
        Err(Error::Unauthorized)
    ));
    store.check_integration(&other_lease)?;
    Ok(())
}

#[test]
fn connector_refresh_invalidates_wrong_account_request_and_requires_fresh_approval() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let wrong = store.login_native(&PIN, USER, PASSWORD, "first device")?;
    second_account(&config, &wrong.scope)?;
    let right = store.login_native(&PIN, SECOND, PASSWORD, "second device")?;
    store.install_pairing_schema()?;
    let original = store.start_pair("Same laptop")?;
    let independent = store.start_pair("Same laptop")?;
    let preview = store.pair_preview(&wrong.scope, &original.user_code)?;
    let second = store.start_or_replace_pair("Same laptop", Some(&original.device_code))?;
    assert_ne!(second.user_code, original.user_code);
    assert!(matches!(
        store.pair_decide(
            &wrong.scope,
            &original.user_code,
            &preview.generation,
            Decision::Allow
        ),
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        store.poll_pair(&original.device_code)?,
        PairPoll::Expired
    ));
    store.pair_preview(&wrong.scope, &independent.user_code)?;
    approve(&mut store, &wrong.scope, &second.user_code)?;
    let third = store.start_or_replace_pair("Same laptop", Some(&second.device_code))?;
    assert!(matches!(
        store.pair_progress(&wrong.scope, &second.user_code)?,
        Progress::Superseded
    ));
    assert!(matches!(
        store.poll_pair(&second.device_code)?,
        PairPoll::Expired
    ));
    approve(&mut store, &wrong.scope, &third.user_code)?;
    let stale = candidate(&mut store, &config, &third.device_code)?;
    let fresh = store.start_or_replace_pair("Same laptop", Some(&third.device_code))?;
    assert!(matches!(
        store.connect_integration(&stale, false),
        Err(Error::Unauthorized)
    ));
    assert!(!store.agent_connection(&wrong.scope)?.bound);
    assert!(matches!(
        store.pair_preview(&right.scope, &third.user_code),
        Err(Error::Missing)
    ));
    approve(&mut store, &right.scope, &fresh.user_code)?;
    let token = candidate(&mut store, &config, &fresh.device_code)?;
    let handle = store.connect_integration(&token, false)?;
    assert!(matches!(
        store.start_or_replace_pair("Same laptop", Some(&fresh.device_code)),
        Err(Error::Conflict(_))
    ));
    store.authenticate_integration(&token, &handle)?;
    assert!(
        store.agent_connection(&right.scope)?.bound && !store.agent_connection(&wrong.scope)?.bound
    );
    Ok(())
}

#[test]
fn agent_pairing_denial_cancel_expiry_and_unbound_rotation_never_activate_candidates() -> TestResult
{
    let (config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?;
    let confirming = store.login_native(&PIN, USER, PASSWORD, "temporary device")?;
    store.install_pairing_schema()?;
    let denied = store.start_pair("Denied")?;
    let preview = store.pair_preview(&owner.scope, &denied.user_code)?;
    store.pair_decide(
        &owner.scope,
        &denied.user_code,
        &preview.generation,
        Decision::Deny,
    )?;
    assert_eq!(
        store.pair_progress(&owner.scope, &denied.user_code)?,
        Progress::Denied
    );
    release_polls(&config)?;
    assert!(matches!(
        store.poll_pair(&denied.device_code)?,
        PairPoll::Denied
    ));

    let pending = store.start_pair("Pending cancel")?;
    store.pair_preview(&owner.scope, &pending.user_code)?;
    store.pair_cancel(&owner.scope, &pending.user_code)?;
    assert_eq!(
        store.pair_progress(&owner.scope, &pending.user_code)?,
        Progress::Denied
    );
    let cancelled = store.start_pair("Claimed cancel")?;
    approve(&mut store, &owner.scope, &cancelled.user_code)?;
    let token = candidate(&mut store, &config, &cancelled.device_code)?;
    store.pair_cancel(&owner.scope, &cancelled.user_code)?;
    assert!(matches!(
        store.connect_integration(&token, false),
        Err(Error::Unauthorized)
    ));

    let previewed = store.start_pair("Unbound stale preview")?;
    let preview = store.pair_preview(&owner.scope, &previewed.user_code)?;
    let approved = store.start_pair("Approved, not yet polled")?;
    approve(&mut store, &owner.scope, &approved.user_code)?;
    let claimed = store.start_pair("Approved and polled")?;
    approve(&mut store, &owner.scope, &claimed.user_code)?;
    let token = candidate(&mut store, &config, &claimed.device_code)?;
    assert!(!store.agent_connection(&owner.scope)?.bound);
    // Revocation is a generation change even when no grant was previously bound, including when off.
    let mut disabled = Store::new(config.connect(NoTls)?);
    disabled.revoke_integration(&owner.scope)?;
    for pair in [&previewed, &approved, &claimed] {
        assert_eq!(
            store.pair_progress(&owner.scope, &pair.user_code)?,
            Progress::Superseded
        );
    }
    assert!(matches!(
        store.pair_decide(
            &owner.scope,
            &previewed.user_code,
            &preview.generation,
            Decision::Allow
        ),
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        store.connect_integration(&token, false),
        Err(Error::Unauthorized)
    ));
    release_polls(&config)?;
    assert!(matches!(
        store.poll_pair(&approved.device_code)?,
        PairPoll::Denied
    ));

    let revoked = store.start_pair("Device authority lost")?;
    approve(&mut store, &confirming.scope, &revoked.user_code)?;
    let token = candidate(&mut store, &config, &revoked.device_code)?;
    store.logout(&confirming.scope)?;
    assert!(matches!(
        store.connect_integration(&token, false),
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        store.pair_progress(&confirming.scope, &revoked.user_code),
        Err(Error::Unauthorized)
    ));

    let expired = store.start_pair("Expired")?;
    approve(&mut store, &owner.scope, &expired.user_code)?;
    let token = candidate(&mut store, &config, &expired.device_code)?;
    config.connect(NoTls)?.batch_execute(
        "UPDATE rothcold_host.agent_pairs SET expires_at=0 WHERE instance_name='Expired'",
    )?;
    assert_eq!(
        store.pair_progress(&owner.scope, &expired.user_code)?,
        Progress::Expired
    );
    assert!(matches!(
        store.poll_pair(&expired.device_code)?,
        PairPoll::Expired
    ));
    assert!(matches!(
        store.connect_integration(&token, false),
        Err(Error::Unauthorized)
    ));
    assert!(!store.agent_connection(&owner.scope)?.bound);
    Ok(())
}

#[test]
fn connector_refresh_and_activation_cannot_both_win() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?;
    store.install_pairing_schema()?;
    let pair = store.start_pair("Racing laptop")?;
    approve(&mut store, &owner.scope, &pair.user_code)?;
    let token = candidate(&mut store, &config, &pair.device_code)?;
    let mut competing = Store::new(config.connect(NoTls)?);
    competing.install_pairing_schema()?;
    let barrier = Arc::new(Barrier::new(2));
    let peer = Arc::clone(&barrier);
    let worker = std::thread::spawn(move || {
        peer.wait();
        competing.start_or_replace_pair("Racing laptop", Some(&pair.device_code))
    });
    barrier.wait();
    let activation = store.connect_integration(&token, false);
    let replacement = worker.join().map_err(|_| "rotation worker panicked")?;
    match (activation, replacement) {
        (Ok(handle), Err(Error::Conflict(_))) => {
            store.authenticate_integration(&token, &handle)?;
            assert!(store.agent_connection(&owner.scope)?.bound);
        }
        (Err(Error::Unauthorized), Ok(new)) => {
            store.pair_preview(&owner.scope, &new.user_code)?;
            assert!(!store.agent_connection(&owner.scope)?.bound);
        }
        _ => return Err("Expected exactly one of rotation or activation to commit".into()),
    }
    Ok(())
}

#[test]
fn agent_pairing_concurrent_decisions_are_bound_to_one_account() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "first device")?;
    second_account(&config, &owner.scope)?;
    let other = store.login_native(&PIN, SECOND, PASSWORD, "second device")?;
    store.install_pairing_schema()?;
    let pair = store.start_pair("Two concurrent devices")?;
    let barrier = Arc::new(Barrier::new(2));
    let mut connections = Vec::new();
    for owner in [owner, other] {
        let mut connection = Store::new(config.connect(NoTls)?);
        connection.install_pairing_schema()?;
        let preview = connection.pair_preview(&owner.scope, &pair.user_code)?;
        connections.push((connection, owner, preview));
    }
    let workers: Vec<_> = connections
        .into_iter()
        .map(|(mut connection, user, preview)| {
            let barrier = barrier.clone();
            let code = pair.user_code.clone();
            std::thread::spawn(move || -> TestResult<bool> {
                barrier.wait();
                match connection.pair_decide(
                    &user.scope,
                    &code,
                    &preview.generation,
                    Decision::Allow,
                ) {
                    Ok(()) => Ok(true),
                    Err(Error::Conflict(_)) => Ok(false),
                    Err(err) => Err(err.into()),
                }
            })
        })
        .collect();
    let results: TestResult<Vec<_>> = workers
        .into_iter()
        .map(|worker| worker.join().expect("decision worker"))
        .collect();
    assert_eq!(results?.into_iter().filter(|won| *won).count(), 1);
    let token = candidate(&mut store, &config, &pair.device_code)?;
    let winner = store.connect_integration_scoped(&token, false)?.0;
    let owner = store.login_native(&PIN, USER, PASSWORD, "observer")?;
    let other = store.login_native(&PIN, SECOND, PASSWORD, "observer")?;
    let [first, second] = [&owner.scope, &other.scope];
    let (winning, losing) = if winner == first.account() {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(winner, winning.account());
    assert!(store.agent_connection(winning)?.bound);
    assert!(!store.agent_connection(losing)?.bound);
    assert!(matches!(
        store.pair_progress(losing, &pair.user_code),
        Err(Error::Missing)
    ));
    Ok(())
}
