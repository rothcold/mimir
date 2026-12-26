use ring::{
    rand::SystemRandom,
    signature::{self, KeyPair},
};
use rothcold_host_store::{
    BrowserProof, Error, Store,
    postgres::{Config, NoTls},
};
use rothcold_noise_protocol::v1;
use uuid::Uuid;

mod host_pg_schema;

#[path = "host_store_multi_agent.rs"]
mod multi_agent;

#[path = "host_store_multi_runtime.rs"]
mod multi_runtime;

#[path = "host_store_activity.rs"]
mod activity;

#[path = "host_store_isolation.rs"]
mod isolation;

#[path = "host_store_pairing.rs"]
mod pairing;

#[path = "host_store_deletion.rs"]
mod deletion;

#[path = "host_store_invites.rs"]
mod invites;

#[path = "host_store_knowledge.rs"]
mod knowledge;

#[path = "host_store_backup.rs"]
mod backup;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn new_database() -> TestResult<Config> {
    let socket = std::env::var_os("ROTHCOLD_HOST_TEST_PG_SOCKET")
        .ok_or("Run script/test-host-store against its disposable PostgreSQL 17 container")?;
    let mut config = Config::new();
    config.host_path(socket).user("postgres").dbname("postgres");
    let mut root = config.connect(NoTls)?;
    let version: String = root.query_one("SHOW server_version_num", &[])?.get(0);
    assert_eq!(&version[..2], "17");
    let name = format!("fixture_{}", Uuid::new_v4().simple());
    root.batch_execute(&format!("CREATE DATABASE {name}"))?;
    config.dbname(&name);
    Ok(config)
}

fn database() -> TestResult<(Config, Store)> {
    let config = new_database()?;
    let mut store = Store::new(config.connect(NoTls)?);
    store.migrate()?;
    Ok((config, store))
}

const USER: &str = "fixture-owner";
const PASSWORD: &str = "fixture passphrase one";
const PIN: [u8; 32] = [13; 32];

#[test]
fn password_change_rate_limit_and_policy_leave_live_scopes_untouched() -> TestResult {
    let (_config, mut store) = database()?;
    let replacement = "fixture passphrase replacement";
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?;
    let other = store.login_native(&[14; 32], USER, PASSWORD, "other responder")?;
    let token = store.issue_integration(&owner.scope)?;
    let connection = store.connect_integration(&token, false)?;
    let grant = store.authenticate_integration(&token, &connection)?;
    for invalid in ["short", &"é".repeat(257)] {
        assert!(matches!(
            store.change_password(&owner.scope, PASSWORD, invalid),
            Err(Error::Invalid(_))
        ));
    }
    // Two logins plus six current-password checks consume the account-wide budget.
    let oversized_current = "é".repeat(257);
    for attempt in 0..6 {
        let scope = if attempt % 2 == 0 {
            &owner.scope
        } else {
            &other.scope
        };
        let current = if attempt == 0 {
            &oversized_current
        } else {
            "wrong fixture password"
        };
        assert_eq!(
            store.change_password(scope, current, replacement),
            Err(Error::Invalid("Current password is incorrect"))
        );
    }
    assert_eq!(
        store.change_password(&owner.scope, PASSWORD, replacement),
        Err(Error::RateLimited)
    );
    assert!(matches!(
        store.login_native(&PIN, USER, PASSWORD, "limited"),
        Err(Error::RateLimited)
    ));
    store.check_device(&owner.scope)?;
    store.check_device(&other.scope)?;
    store.check_integration(&grant)?;
    Ok(())
}

#[test]
fn password_change_loses_to_reset_or_revocation_after_verifier_snapshot() -> TestResult {
    use std::{
        thread,
        time::{Duration, Instant},
    };

    for reset in [false, true] {
        let (config, mut store) = database()?;
        let admin_password = "fixture passphrase from recovery";
        let requested_password = "fixture passphrase from change";
        store.create_account(USER, PASSWORD)?;
        let owner = store.login_native(&PIN, USER, PASSWORD, "requester")?;
        let other = store.login_native(&PIN, USER, PASSWORD, "other device")?;
        let revoked_id = owner.device.id.parse()?;
        let mut guard_client = config.connect(NoTls)?;
        let mut observe = config.connect(NoTls)?;
        let mut change_client = config.connect(NoTls)?;
        let change_pid: i32 = change_client
            .query_one("SELECT pg_backend_pid()", &[])?
            .try_get(0)?;
        let mut admin_client = config.connect(NoTls)?;
        let admin_pid: i32 = admin_client
            .query_one("SELECT pg_backend_pid()", &[])?
            .try_get(0)?;
        let mut guard = guard_client.transaction()?;
        let id = owner.scope.account().as_uuid().simple();
        guard.query_one(
            &format!("SELECT id FROM rothcold_ws_{id}.host_workspace WHERE id FOR UPDATE"),
            &[],
        )?;
        let mut wait_for_lock = |pid: i32| -> TestResult {
            let until = Instant::now() + Duration::from_secs(15);
            loop {
                let blocked: bool = observe
                    .query_one("SELECT cardinality(pg_blocking_pids($1)) > 0", &[&pid])?
                    .try_get(0)?;
                if blocked {
                    return Ok(());
                }
                if Instant::now() >= until {
                    return Err("expected a queued workspace lock".into());
                }
                thread::sleep(Duration::from_millis(5));
            }
        };
        let change = thread::spawn(move || {
            Store::new(change_client).change_password(&owner.scope, PASSWORD, requested_password)
        });
        wait_for_lock(change_pid)?;
        let admin = thread::spawn(move || {
            let mut admin = Store::new(admin_client);
            if reset {
                admin.reset_password(admin_password)
            } else {
                admin.revoke_device(&other.scope, revoked_id)
            }
        });
        wait_for_lock(admin_pid)?;
        // The snapshot queues first, then recovery/revocation, then the change's commit check.
        guard.commit()?;
        admin.join().map_err(|_| "admin worker panicked")??;
        assert_eq!(
            change.join().map_err(|_| "change worker panicked")?,
            Err(Error::Unauthorized)
        );
        assert!(matches!(
            store.login_native(&PIN, USER, requested_password, "not committed"),
            Err(Error::Unauthorized)
        ));
        store.login_native(
            &PIN,
            USER,
            if reset { admin_password } else { PASSWORD },
            "still current",
        )?;
    }
    Ok(())
}

#[test]
fn hosted_account_device_proofs_and_connector_revocation_are_independent() -> TestResult {
    let (_config, mut store) = database()?;
    store.migrate()?;
    store.create_account(USER, PASSWORD)?;
    assert!(matches!(
        store.login_native(&PIN, "not-owner", PASSWORD, "phone"),
        Err(Error::Unauthorized)
    ));
    let native = store.login_native(&PIN, USER, PASSWORD, "phone")?;
    assert!(matches!(
        store.resume_native(&[14; 32], &native.credential),
        Err(Error::Unauthorized)
    ));
    let (_, restored) = store.resume_native(&PIN, &native.credential)?;
    let pkcs8 = signature::EcdsaKeyPair::generate_pkcs8(
        &signature::ECDSA_P256_SHA256_FIXED_SIGNING,
        &SystemRandom::new(),
    )
    .map_err(|_| "generating fixture browser key failed")?;
    let key = signature::EcdsaKeyPair::from_pkcs8(
        &signature::ECDSA_P256_SHA256_FIXED_SIGNING,
        pkcs8.as_ref(),
        &SystemRandom::new(),
    )
    .map_err(|_| "decoding fixture browser key failed")?;
    let (one, two) = ([4u8; 32], [5u8; 32]);
    let browser = |binding: &[u8; 32], id: Option<&str>| -> TestResult<signature::Signature> {
        key.sign(
            &SystemRandom::new(),
            &v1::browser_proof(
                &PIN,
                binding,
                id.is_none(),
                id.unwrap_or(""),
                key.public_key().as_ref(),
            ),
        )
        .map_err(|_| "signing fixture browser proof failed".into())
    };
    let first = browser(&one, None)?;
    let (device, _) = store.register_browser(
        BrowserProof {
            pin: &PIN,
            binding: &one,
            public_key: key.public_key().as_ref(),
            signature: first.as_ref(),
        },
        USER,
        PASSWORD,
        "browser",
    )?;
    let proof = browser(&one, Some(&device.id))?;
    assert!(matches!(
        store.resume_browser(
            BrowserProof {
                pin: &PIN,
                binding: &two,
                public_key: key.public_key().as_ref(),
                signature: proof.as_ref()
            },
            device.id.parse()?
        ),
        Err(Error::Unauthorized)
    ));
    let proof = browser(&two, Some(&device.id))?;
    let (_, browser_scope) = store.resume_browser(
        BrowserProof {
            pin: &PIN,
            binding: &two,
            public_key: key.public_key().as_ref(),
            signature: proof.as_ref(),
        },
        device.id.parse()?,
    )?;
    let token = store.issue_integration(&restored)?;
    assert!(
        store
            .integration_status(&browser_scope)?
            .last_seen
            .is_none()
    );
    let first = store.connect_integration(&token, false)?;
    let consumer = store.authenticate_integration(&token, &first)?;
    let push = store.connect_integration(&token, true)?;
    let push_scope = store.authenticate_integration(&token, &push)?;
    assert_eq!(
        store.check_integration(&push_scope),
        Err(Error::Unauthorized)
    );
    store.check_integration(&consumer)?;
    let second = store.connect_integration(&token, false)?;
    assert_eq!(store.check_integration(&consumer), Err(Error::Unauthorized));
    let consumer = store.authenticate_integration(&token, &second)?;
    store.revoke_device(&browser_scope, native.device.id.parse()?)?;
    assert!(matches!(
        store.check_device(&restored),
        Err(Error::Unauthorized)
    ));
    store.reset_password("fixture passphrase two")?;
    assert!(matches!(
        store.check_device(&browser_scope),
        Err(Error::Unauthorized)
    ));
    store.check_integration(&consumer)?;
    let owner = store.login_native(&PIN, USER, "fixture passphrase two", "phone")?;
    store.revoke_integration(&owner.scope)?;
    assert_eq!(store.check_integration(&consumer), Err(Error::Unauthorized));
    assert!(!store.integration_status(&owner.scope)?.bound);
    Ok(())
}

#[test]
fn workspace_attachment_quota_counts_unlinked_uploads_before_publication() -> TestResult {
    use rothcold_host_store::Upload;
    let (_config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?.scope;
    let upload = |size| Upload {
        id: Uuid::new_v4(),
        filename: "synthetic.bin",
        mime: "application/octet-stream",
        kind: "file",
        size,
    };
    let chunk = 25 << 20;
    for _ in 0..40 {
        store.stage_attachment(&owner, false, upload(chunk), || Ok(()))?;
    }
    store.stage_attachment(&owner, false, upload(24 << 20), || Ok(()))?;
    let mut published = false;
    assert!(matches!(
        store.stage_attachment(&owner, false, upload(1), || {
            published = true;
            Ok(())
        }),
        Err(Error::Limit)
    ));
    assert!(!published);
    Ok(())
}

#[test]
fn postgres_delivery_reservations_files_final_and_inbox_share_fences() -> TestResult {
    use rothcold_host_store::{DirectoryCommand as D, Enqueue, Upload};
    use rothcold_noise_protocol::v1::UpdateKind;
    let (config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?.scope;
    let other = store.login_native(&PIN, USER, PASSWORD, "other")?.scope;
    let file = Uuid::new_v4();
    let upload = || Upload {
        id: file,
        filename: "note.svg",
        size: 40,
        kind: "file",
        mime: "application/octet-stream",
    };
    assert!(matches!(
        store.stage_attachment(&owner, false, upload(), || Err(Error::Storage)),
        Err(Error::Storage)
    ));
    store.stage_attachment(&owner, false, upload(), || Ok(()))?;
    assert_eq!(
        store.with_device_attachment(&other, file, |_| Ok(())),
        Err(Error::Missing)
    );
    let first = Uuid::new_v4();
    let start = || Enqueue::Start { channel: "general" };
    assert!(matches!(
        store.enqueue(&other, start(), first, "Seed", &[file]),
        Err(Error::Conflict(_))
    ));
    assert!(store.threads(&owner, false, 0, 20)?.is_empty());
    let receipt = store.enqueue(&owner, start(), first, "Seed", &[file])?;
    let chat = receipt.chat;
    assert!(receipt.fresh);
    assert!(
        !store
            .enqueue(&owner, start(), first, "Seed", &[file])?
            .fresh
    );
    assert!(matches!(
        store.enqueue(&owner, start(), first, "Altered input", &[file]),
        Err(Error::Conflict(_))
    ));
    store.with_device_attachment(&other, file, |a| {
        assert_eq!(a.kind, "file");
        Ok(())
    })?;
    let second = Uuid::new_v4();
    store.enqueue(&other, Enqueue::Send { chat }, second, "queued after", &[])?;
    assert!(matches!(
        store.enqueue(
            &other,
            Enqueue::Send { chat },
            Uuid::new_v4(),
            "/approve session",
            &[]
        ),
        Err(Error::Conflict(_))
    ));
    let token = store.issue_integration(&owner)?;
    let connection = store.connect_integration(&token, false)?;
    let consumer = store.authenticate_integration(&token, &connection)?;
    let barrier = std::sync::Barrier::new(2);
    let mut workers = Vec::new();
    for _ in 0..2 {
        let mut worker = Store::new(config.connect(NoTls)?);
        let scope = worker.authenticate_integration(&token, &connection)?;
        workers.push((worker, scope));
    }
    let mut claims = std::thread::scope(|s| -> TestResult<_> {
        let children = workers
            .into_iter()
            .map(|(mut worker, scope)| {
                let barrier = &barrier;
                s.spawn(move || {
                    barrier.wait();
                    worker.claim(&scope)
                })
            })
            .collect::<Vec<_>>();
        let mut claims = Vec::new();
        for child in children {
            if let Some(claim) = child.join().map_err(|_| "claim worker panicked")?? {
                claims.push(claim);
            }
        }
        Ok(claims)
    })?;
    assert_eq!(claims.len(), 1);
    let claim = claims.pop().ok_or("claim worker produced no claim")?;
    assert_eq!(claim.id, first);
    assert_eq!(claim.attachments[0].id, file.to_string());
    assert_eq!(
        store.with_claim_attachment(&consumer, first, Uuid::new_v4(), file, |_| Ok(())),
        Err(Error::Unauthorized)
    );
    store.with_claim_attachment(&consumer, first, claim.claim_id, file, |_| Ok(()))?;
    assert!(matches!(
        store.issue_owner_capability(&consumer, chat, first, claim.claim_id),
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        store.owner_directory_wire(
            &consumer,
            chat,
            first,
            &claim.workspace_capability,
            D::List {
                include_archived: false,
                after: 0,
                limit: 20
            }
        ),
        Err(Error::Unauthorized)
    ));
    assert_eq!(
        store.with_device_live_claim(&owner, chat, first, || Ok(())),
        Err(Error::Unauthorized)
    );
    store.admit_wire(&consumer, first, true)?;
    store.with_integration_live_claim(&consumer, chat, first, || Ok(()))?;
    store.with_device_live_claim(&owner, chat, first, || Ok(()))?;
    let capability = store.issue_owner_capability(&consumer, chat, first, claim.claim_id)?;
    assert_eq!(capability, claim.workspace_capability);
    let management = || D::CreateThread {
        channel: "general",
        title: "Managed empty",
    };
    assert!(matches!(
        store.owner_directory(
            &consumer,
            chat,
            first,
            claim.claim_id,
            &capability,
            management()
        ),
        Ok(rothcold_host_store::DirectoryResult::Thread(_))
    ));
    store.record_update(
        &consumer,
        chat,
        first,
        claim.claim_id,
        "progress-1",
        UpdateKind::Progress,
        "working",
    )?;
    assert_eq!(store.turn_updates(&owner, chat, first, 0, 10)?.len(), 1);
    let (bound_turn, progress) = store
        .live_approval_update(&consumer, chat, "progress-1")?
        .ok_or("accepted progress update was not correlated")?;
    assert_eq!(bound_turn, first);
    assert_eq!(progress.text, "working");
    assert!(progress.choices.is_empty());
    assert!(
        store
            .live_approval_update(&consumer, Uuid::new_v4(), "progress-1")?
            .is_none()
    );
    assert!(
        store
            .live_approval_update(&consumer, chat, "unknown-id")?
            .is_none()
    );
    store.update_wire(
        &consumer,
        chat,
        first,
        "commentary-only",
        UpdateKind::Commentary,
        "working",
    )?;
    assert!(
        store
            .live_approval_update(&consumer, chat, "commentary-only")?
            .is_none()
    );

    let job = store
        .claim_title(&consumer)?
        .ok_or("expected a title job")?;
    assert_eq!(job.text, "Seed");
    store.directory(
        &owner,
        D::RenameThread {
            id: chat,
            title: "Seed",
        },
    )?;
    assert!(!store.finish_title(&consumer, job.id, Some("Late suggested title"))?);
    store.recover_after_restart()?;
    assert_eq!(store.check_integration(&consumer), Err(Error::Unauthorized));
    let reconnect = store.connect_integration(&token, false)?;
    let active = store.authenticate_integration(&token, &reconnect)?;
    assert!(matches!(
        store.live_approval_update(&consumer, chat, "progress-1"),
        Err(Error::Unauthorized)
    ));
    assert!(
        store
            .live_approval_update(&active, chat, "progress-1")?
            .is_none()
    );

    assert!(store.claim(&active)?.is_none());
    assert!(matches!(
        store.owner_directory(
            &active,
            chat,
            first,
            claim.claim_id,
            &capability,
            management()
        ),
        Err(Error::Unauthorized)
    ));
    store.release_turn(&owner, chat, first)?;
    let next = store
        .claim(&active)?
        .ok_or("expected the next queued turn")?;
    assert_eq!(next.id, second);
    let answer = "Read [this](https://fixture.invalid)";
    assert_eq!(
        store.admit_wire(&active, first, true),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        store.update_wire(
            &active,
            chat,
            first,
            "stale",
            UpdateKind::Progress,
            "ignored"
        ),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        store.with_wire_attachment(&consumer, first, file, |_| Ok(())),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        store.with_wire_attachment(&active, first, file, |_| Ok(())),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        store.with_device_live_claim(&owner, chat, first, || Ok(())),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        store.final_claim(&token, &reconnect, chat, first, answer),
        Err(Error::Unauthorized)
    );
    assert!(store.inbox(&owner, 0, 20)?.is_empty());
    let barrier = std::sync::Barrier::new(2);
    let first_worker = Store::new(config.connect(NoTls)?);
    let second_worker = Store::new(config.connect(NoTls)?);
    let (old_final, new_final) = std::thread::scope(|s| -> TestResult<_> {
        let race = |mut worker: Store, handle: &str| {
            barrier.wait();
            worker.final_claim(&token, handle, chat, first, answer)
        };
        let original = &connection;
        let replacement = &reconnect;
        let first_worker = s.spawn(move || race(first_worker, original));
        let second_worker = s.spawn(move || race(second_worker, replacement));
        Ok((
            first_worker
                .join()
                .map_err(|_| "old final worker panicked")?,
            second_worker
                .join()
                .map_err(|_| "new final worker panicked")?,
        ))
    })?;
    assert_eq!(old_final, Ok(true));
    assert!(
        store
            .live_approval_update(&active, chat, "progress-1")?
            .is_none()
    );
    assert_eq!(new_final, Err(Error::Unauthorized));
    assert!(store.claim(&active)?.is_none());
    assert!(!store.final_claim(&token, &connection, chat, first, answer)?);
    assert!(matches!(
        store.final_claim(&token, &connection, chat, first, "changed"),
        Err(Error::Conflict(_))
    ));
    let notes = store.inbox(&owner, 0, 20)?;
    assert_eq!(notes.len(), 1);
    assert!(notes[0].1.unread);
    assert_eq!(notes[0].1.preview, "Read this");
    store.read_reply(&other, chat, first)?;
    assert!(!store.inbox(&owner, 0, 20)?[0].1.unread);
    let handle = store.connect_integration(&token, true)?;
    let push = store.authenticate_integration(&token, &handle)?;
    assert_eq!(
        store.final_claim(&token, &handle, chat, first, answer),
        Err(Error::Unauthorized)
    );
    let push_id = Uuid::new_v4();
    assert!(store.push(&push, chat, push_id, "Unsolicited reply")?);
    assert!(!store.push(&push, chat, push_id, "Unsolicited reply")?);
    assert!(matches!(store.claim(&push), Err(Error::Unauthorized)));
    let replacement = store.issue_integration(&owner)?;
    assert!(matches!(
        store.push(&push, chat, Uuid::new_v4(), "stale"),
        Err(Error::Unauthorized)
    ));
    assert!(matches!(store.claim(&active), Err(Error::Unauthorized)));
    assert_eq!(
        store.final_claim(&token, &connection, chat, first, answer),
        Err(Error::Unauthorized)
    );
    assert_eq!(store.integration_status(&owner)?.last_seen, None);
    let fresh = store.connect_integration(&replacement, false)?;
    let fresh = store.authenticate_integration(&replacement, &fresh)?;
    assert!(store.integration_status(&owner)?.last_seen.is_some());
    assert!(store.claim(&fresh)?.is_none());
    assert!(matches!(
        store.final_reply(&fresh, chat, next.id, next.claim_id, "old grant"),
        Err(Error::Unauthorized)
    ));
    assert_eq!(store.inbox(&owner, 0, 20)?.len(), 2);
    Ok(())
}

#[test]
fn history_windows_are_scoped_byte_bounded_and_catch_up_on_old_finals() -> TestResult {
    use rothcold_host_store::{DirectoryCommand as D, DirectoryResult, Enqueue, HistoryChanges};
    use rothcold_noise_protocol::v1::{MAX_RESULT, TurnState, UpdateKind};
    use std::collections::HashSet;
    let (_config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let scope = store.login_native(&PIN, USER, PASSWORD, "observer")?.scope;
    let DirectoryResult::Thread(empty) = store.directory(
        &scope,
        D::CreateThread {
            channel: "general",
            title: "Empty fixture",
        },
    )?
    else {
        return Err("expected named empty thread".into());
    };
    let empty: Uuid = empty.id.parse()?;
    let blank = store.latest_history(&scope, empty, None)?;
    assert!(blank.items.is_empty());
    assert!(blank.older.is_none());
    let opener = Uuid::new_v4();
    let chat = store
        .enqueue(
            &scope,
            Enqueue::Start { channel: "general" },
            opener,
            "Opening",
            &[],
        )?
        .chat;
    assert_eq!(store.latest_history(&scope, chat, None)?.items.len(), 1);
    let token = store.issue_integration(&scope)?;
    let connection = store.connect_integration(&token, false)?;
    let connector = store.authenticate_integration(&token, &connection)?;
    let old = store.claim(&connector)?.ok_or("opening claim missing")?;
    store.admit(&connector, chat, opener, old.claim_id, true)?;
    store.record_update(
        &connector,
        chat,
        opener,
        old.claim_id,
        "progress",
        UpdateKind::Commentary,
        "Awaiting content",
    )?;
    let mut inserted = vec![opener.to_string()];
    for n in 1..48 {
        let id = Uuid::new_v4();
        store.enqueue(
            &scope,
            Enqueue::Send { chat },
            id,
            &format!("fixture {n}"),
            &[],
        )?;
        inserted.push(id.to_string());
    }
    let forty_eight = store.latest_history(&scope, chat, None)?;
    assert_eq!(
        forty_eight
            .items
            .iter()
            .map(|v| &v.turn.id)
            .collect::<Vec<_>>(),
        inserted[28..].iter().collect::<Vec<_>>()
    );
    for n in 48..128 {
        let id = Uuid::new_v4();
        store.enqueue(
            &scope,
            Enqueue::Send { chat },
            id,
            &format!("fixture {n}"),
            &[],
        )?;
        inserted.push(id.to_string());
    }
    let latest = store.latest_history(&scope, chat, None)?;
    assert_eq!(latest.items.len(), 20);
    assert_eq!(latest.items[0].turn.id, inserted[108]);
    let held = latest.older.clone().ok_or("expected an older cursor")?;
    assert!(matches!(
        store.latest_history(&scope, empty, Some(&held)),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        store.latest_history(&scope, chat, Some(&latest.since)),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        store.history_changes(&scope, empty, &latest.since)?,
        HistoryChanges::HistoryReset
    ));
    assert!(matches!(
        store.history_changes(&scope, chat, &held)?,
        HistoryChanges::HistoryReset
    ));
    store.recover_after_restart()?;
    let reconnected = store.connect_integration(&token, false)?;
    let connector = store.authenticate_integration(&token, &reconnected)?;
    store.release_turn(&scope, chat, opener)?;
    store.final_claim(&token, &connection, chat, opener, "Late final")?;
    let mut added = HashSet::new();
    for _ in 0..23 {
        let id = Uuid::new_v4();
        store.enqueue(
            &scope,
            Enqueue::Send { chat },
            id,
            "New after first snapshot",
            &[],
        )?;
        added.insert(id.to_string());
    }
    let mut slices = Vec::new();
    let mut cursor = Some(held);
    while let Some(boundary) = cursor {
        let page = store.latest_history(&scope, chat, Some(&boundary))?;
        assert_eq!(page.since, latest.since);
        slices.push(page.items);
        cursor = page.older;
    }
    let paged = slices
        .into_iter()
        .rev()
        .flatten()
        .chain(latest.items)
        .collect::<Vec<_>>();
    assert_eq!(
        paged.iter().map(|v| &v.turn.id).collect::<Vec<_>>(),
        inserted.iter().collect::<Vec<_>>()
    );
    assert!(paged[0].has_updates);
    assert!(matches!(paged[0].turn.state, TurnState::Released));
    assert_eq!(paged[0].turn.answer.as_deref(), Some("Late final"));
    for pair in paged.windows(2) {
        assert!(pair[0].order_seq.parse::<i64>()? < pair[1].order_seq.parse::<i64>()?);
    }
    let mut since = latest.since;
    let mut saw_final = false;
    loop {
        let HistoryChanges::HistoryChanges {
            items,
            since: next,
            more,
        } = store.history_changes(&scope, chat, &since)?
        else {
            return Err("valid delta reset".into());
        };
        assert!(items.len() <= 20);
        for item in items {
            if item.turn.id == opener.to_string() {
                assert!(matches!(item.turn.state, TurnState::Released));
                assert_eq!(item.turn.answer.as_deref(), Some("Late final"));
                saw_final = true;
            } else {
                assert!(added.remove(&item.turn.id));
            }
        }
        since = next;
        if !more {
            break;
        }
    }
    assert!(saw_final);
    assert!(added.is_empty());
    assert!(
        matches!(store.history_changes(&scope, chat, &since)?, HistoryChanges::HistoryChanges {items, more:false, ..} if items.is_empty())
    );
    assert!(!store.final_claim(&token, &connection, chat, opener, "Late final")?);
    assert!(matches!(
        store.final_claim(&token, &connection, chat, opener, "Conflicting late final"),
        Err(Error::Conflict(_))
    ));
    assert!(
        matches!(store.history_changes(&scope,chat,&since)?,HistoryChanges::HistoryChanges {items,more:false,..} if items.is_empty())
    );
    let notes = store.inbox(&scope, 0, 10)?;
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].1.request, opener.to_string());
    let rich_start = store.latest_history(&scope, chat, None)?.since;
    // JSON escaping, not UTF-8 source size, makes two of these answers exceed the result cap.
    let long = format!("M{}", "\u{1}".repeat(65_535));
    let a = Uuid::new_v4();
    let b = Uuid::new_v4();
    store.push(&connector, chat, a, &long)?;
    store.push(&connector, chat, b, &long)?;
    let byte_page = store.latest_history(&scope, chat, None)?;
    assert_eq!(byte_page.items.len(), 1);
    assert_eq!(byte_page.items[0].turn.id, b.to_string());
    assert_eq!(
        byte_page.items[0].turn.answer.as_deref(),
        Some(long.as_str())
    );
    assert!(
        serde_json::to_vec(&serde_json::json!({"type":"latest_history","page":byte_page}))?.len()
            <= MAX_RESULT
    );
    let older_boundary = byte_page
        .older
        .as_deref()
        .ok_or("byte page has no older cursor")?;
    let byte_older = store.latest_history(&scope, chat, Some(older_boundary))?;
    assert_eq!(
        byte_older
            .items
            .last()
            .ok_or("older byte page empty")?
            .turn
            .id,
        a.to_string()
    );
    let first_delta = store.history_changes(&scope, chat, &rich_start)?;
    assert!(serde_json::to_vec(&first_delta)?.len() <= MAX_RESULT);
    let HistoryChanges::HistoryChanges {
        items,
        since,
        more: true,
    } = first_delta
    else {
        return Err("expected a byte-bounded first delta".into());
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].turn.id, a.to_string());
    assert!(
        matches!(store.history_changes(&scope, chat, &since)?, HistoryChanges::HistoryChanges {items, more:false,..} if items.len() == 1 && items[0].turn.id == b.to_string())
    );
    assert!(
        store
            .inbox(&scope, 0, 10)?
            .iter()
            .all(|(_, notice)| notice.unread)
    );
    Ok(())
}

#[test]
fn profile_avatar_refs_and_correlated_refresh_preserve_manual_edits() -> TestResult {
    use rothcold_host_store::{ProfileSyncStart, Upload};
    use rothcold_noise_protocol::v1::{AvatarPatch, IdentityPatch, Refresh};
    let (config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?.scope;
    let other = store.login_native(&PIN, USER, PASSWORD, "other")?.scope;
    let token = store.issue_integration(&owner)?;
    let connection = store.connect_integration(&token, false)?;
    let connector = store.authenticate_integration(&token, &connection)?;
    let id = Uuid::new_v4();
    let avatar = || Upload {
        id,
        filename: "fixture.png",
        mime: "image/png",
        kind: "image",
        size: 128,
    };
    store.stage_backend_avatar(&connector, avatar(), || Ok(()))?;
    assert_eq!(
        store.with_device_attachment(&other, id, |_| Ok(())),
        Err(Error::Missing)
    );
    store.report_profile(
        &connector,
        "hermes",
        "hermes",
        "Initial agent",
        Some(id),
        None,
    )?;
    store.with_device_attachment(&other, id, |file| {
        assert_eq!(file.mime, "image/png");
        Ok(())
    })?;
    assert_eq!(
        store.profile(&owner)?.agent.avatar.as_deref(),
        Some(id.to_string().as_str())
    );
    assert_eq!(store.profile_backends(&other, 0, 10)?.len(), 1);
    let ProfileSyncStart::Waiting { id: refresh, .. } = store.request_profile_sync(&owner, None)?
    else {
        return Err("connected profile request did not start".into());
    };
    assert!(matches!(
        store.finish_profile_sync(&other, refresh),
        Err(Error::Missing)
    ));
    assert!(store.finish_profile_sync(&owner, refresh)?.is_none());
    let sync = store
        .claim_profile_sync(&connector)?
        .ok_or("expected correlated profile job")?;
    assert_eq!(sync.id, refresh);
    assert_eq!(sync.backend, "hermes");
    assert!(matches!(
        store.report_profile(
            &connector,
            "hermes",
            "hermes",
            "Wrong refresh",
            None,
            Some(Uuid::new_v4())
        ),
        Err(Error::Conflict(_))
    ));
    store.report_profile(
        &connector,
        "hermes",
        "hermes",
        "Fresh agent",
        Some(id),
        Some(refresh),
    )?;
    let fresh = store
        .finish_profile_sync(&owner, refresh)?
        .ok_or("missing profile result")?;
    assert_eq!(fresh.agent.name, "Fresh agent");
    assert!(matches!(fresh.sync, Some(sync) if matches!(sync.refresh, Refresh::Refreshed)));
    let ProfileSyncStart::Waiting { id: racing, .. } = store.request_profile_sync(&owner, None)?
    else {
        return Err("profile race did not start".into());
    };
    store
        .claim_profile_sync(&connector)?
        .ok_or("missing profile race request")?;
    store.update_profile(
        &other,
        None,
        Some(IdentityPatch {
            name: Some("Manual name".into()),
            avatar: Some(AvatarPatch::Clear),
        }),
    )?;
    store.report_profile(
        &connector,
        "hermes",
        "hermes",
        "Racing update",
        None,
        Some(racing),
    )?;
    assert!(matches!(
        store.finish_profile_sync(&owner, racing),
        Err(Error::Conflict(_))
    ));
    assert_eq!(store.profile(&other)?.agent.name, "Manual name");
    let mut observer = Store::new(config.connect(NoTls)?);
    let replacement = store.issue_integration(&owner)?;
    let rejected = std::cell::Cell::new(false);
    assert!(matches!(
        observer.stage_backend_avatar(&connector, avatar(), || {
            rejected.set(true);
            Ok(())
        }),
        Err(Error::Unauthorized)
    ));
    assert!(!rejected.get());
    assert_eq!(store.integration_status(&owner)?.last_seen, None);
    let connection = store.connect_integration(&replacement, false)?;
    let replacement = store.authenticate_integration(&replacement, &connection)?;
    assert!(matches!(
        observer.report_profile(
            &replacement,
            "hermes",
            "hermes",
            "Wrong generation",
            Some(id),
            None
        ),
        Err(Error::Missing)
    ));
    assert_eq!(observer.profile(&owner)?.agent.name, "Manual name");
    Ok(())
}

#[test]
fn grant_rotation_and_old_final_commit_in_one_serial_order() -> TestResult {
    use rothcold_host_store::{Enqueue, IntegrationStatus};
    let (config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?.scope;
    assert_eq!(
        store.integration_status(&owner)?,
        IntegrationStatus {
            bound: false,
            last_seen: None
        }
    );
    let id = Uuid::new_v4();
    let chat = store
        .enqueue(
            &owner,
            Enqueue::Start { channel: "general" },
            id,
            "Race opener",
            &[],
        )?
        .chat;
    let token = store.issue_integration(&owner)?;
    assert_eq!(
        store.integration_status(&owner)?,
        IntegrationStatus {
            bound: true,
            last_seen: None
        }
    );
    let handle = store.connect_integration(&token, false)?;
    let consumer = store.authenticate_integration(&token, &handle)?;
    assert!(store.integration_status(&owner)?.last_seen.is_some());
    assert_eq!(
        store.claim(&consumer)?.ok_or("expected raced claim")?.id,
        id
    );
    store.admit_wire(&consumer, id, true)?;
    let barrier = std::sync::Barrier::new(2);
    let mut other = Store::new(config.connect(NoTls)?);
    let (rotated, old_final) = std::thread::scope(|s| -> TestResult<_> {
        let notifies = s.spawn(|| {
            barrier.wait();
            other.final_claim(&token, &handle, chat, id, "Raced final")
        });
        barrier.wait();
        let next = store.issue_integration(&owner)?;
        Ok((
            next,
            notifies
                .join()
                .map_err(|_| "late-final race worker panicked")?,
        ))
    })?;
    let notes = store.inbox(&owner, 0, 10)?;
    match old_final {
        Ok(true) => assert_eq!(notes.len(), 1),
        Err(Error::Unauthorized) => assert!(notes.is_empty()),
        other => return Err(format!("unexpected outcome of grant race: {other:?}").into()),
    }
    assert_eq!(
        store.final_claim(&token, &handle, chat, id, "Raced final"),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        store.integration_status(&owner)?,
        IntegrationStatus {
            bound: true,
            last_seen: None
        }
    );
    let connected = store.connect_integration(&rotated, false)?;
    assert_ne!(handle, connected);
    assert!(store.integration_status(&owner)?.last_seen.is_some());
    store.revoke_integration(&owner)?;
    assert_eq!(
        store.integration_status(&owner)?,
        IntegrationStatus {
            bound: false,
            last_seen: None
        }
    );
    Ok(())
}

#[test]
fn directory_keeps_ids_and_archive_flags_independent_of_queue_and_history() -> TestResult {
    use rothcold_host_store::{DirectoryCommand as D, DirectoryResult as Out, Enqueue};
    let (_config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let scope = store.login_native(&PIN, USER, PASSWORD, "device")?.scope;
    let Out::Category(category) = store.directory(
        &scope,
        D::CreateCategory {
            name: "Fixture category",
        },
    )?
    else {
        return Err("expected new category".into());
    };
    let id = Uuid::new_v4();
    let target = || Enqueue::Start {
        channel: &category.id,
    };
    let chat = store
        .enqueue(&scope, target(), id, "Seed thread", &[])?
        .chat;
    assert_eq!(chat, id);
    assert!(matches!(
        store.directory(
            &scope,
            D::ArchiveCategory {
                id: "general",
                archived: true
            }
        ),
        Err(Error::Conflict(_))
    ));
    store.directory(
        &scope,
        D::RenameCategory {
            id: "general",
            name: "Fixture General",
        },
    )?;
    assert_eq!(store.categories(&scope, false, 0, 10)?[0].1.id, "general");
    store.directory(
        &scope,
        D::ArchiveCategory {
            id: &category.id,
            archived: true,
        },
    )?;
    assert!(store.threads(&scope, false, 0, 10)?.is_empty());
    assert!(!store.threads(&scope, true, 0, 10)?[0].1.archived);
    assert!(matches!(
        store.enqueue(
            &scope,
            Enqueue::Send { chat },
            Uuid::new_v4(),
            "New message blocked",
            &[]
        ),
        Err(Error::Conflict(_))
    ));
    assert!(
        !store
            .enqueue(&scope, target(), id, "Seed thread", &[])?
            .fresh
    );
    let token = store.issue_integration(&scope)?;
    let handle = store.connect_integration(&token, false)?;
    let connector = store.authenticate_integration(&token, &handle)?;
    assert_eq!(
        store
            .claim(&connector)?
            .ok_or("archive dropped the queue")?
            .id,
        id
    );
    store.directory(
        &scope,
        D::ArchiveThread {
            id: chat,
            archived: true,
        },
    )?;
    store.directory(
        &scope,
        D::MoveThread {
            id: chat,
            channel: "general",
        },
    )?;
    assert!(store.threads(&scope, false, 0, 10)?.is_empty());
    store.directory(
        &scope,
        D::ArchiveThread {
            id: chat,
            archived: false,
        },
    )?;
    let threads = store.threads(&scope, false, 0, 10)?;
    assert_eq!(threads[0].1.id, chat.to_string());
    assert_eq!(threads[0].1.channel, "general");
    assert!(
        !store
            .enqueue(&scope, target(), id, "Seed thread", &[])?
            .fresh
    );
    assert_eq!(store.history(&scope, chat, 0)?[0].1.id, id.to_string());
    assert!(store.inbox(&scope, 0, 10)?.is_empty());
    Ok(())
}

#[test]
fn admission_acks_exact_retries_and_early_final_without_reopening_claims() -> TestResult {
    use rothcold_host_store::Enqueue;
    use rothcold_noise_protocol::v1::TurnState;
    let (_config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?.scope;
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let third = Uuid::new_v4();
    let chat = store
        .enqueue(
            &owner,
            Enqueue::Start { channel: "general" },
            first,
            "Fast final",
            &[],
        )?
        .chat;
    store.enqueue(&owner, Enqueue::Send { chat }, second, "Denied claim", &[])?;
    store.enqueue(
        &owner,
        Enqueue::Send { chat },
        third,
        "Settled accepted claim",
        &[],
    )?;
    let token = store.issue_integration(&owner)?;
    let handle = store.connect_integration(&token, false)?;
    let integration = store.authenticate_integration(&token, &handle)?;
    assert_eq!(
        store.admit_wire(&integration, first, true),
        Err(Error::Unauthorized)
    );
    let reserved = store
        .claim(&integration)?
        .ok_or("expected first reserved claim")?;
    assert_eq!(reserved.id, first);
    store.update_wire(
        &integration,
        chat,
        first,
        "pre-admission",
        v1::UpdateKind::Progress,
        "Progress before admission",
    )?;
    assert!(
        store
            .live_approval_update(&integration, chat, "pre-admission")?
            .is_none()
    );
    assert!(store.final_claim(&token, &handle, chat, first, "Early final")?);
    assert!(
        store
            .live_approval_update(&integration, chat, "pre-admission")?
            .is_none()
    );

    store.admit_wire(&integration, first, true)?;
    store.admit_wire(&integration, first, true)?;
    assert_eq!(
        store.with_device_live_claim(&owner, chat, first, || Ok(())),
        Err(Error::Unauthorized)
    );
    assert!(matches!(
        store.latest_history(&owner, chat, None)?.items[0]
            .turn
            .state,
        TurnState::Answered
    ));
    assert_eq!(
        store
            .claim(&integration)?
            .ok_or("expected second claim after final")?
            .id,
        second
    );
    store.admit_wire(&integration, second, false)?;
    store.admit_wire(&integration, second, false)?;
    assert!(matches!(
        store.admit_wire(&integration, second, true),
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        store.latest_history(&owner, chat, None)?.items[1]
            .turn
            .state,
        TurnState::Unknown
    ));
    store.release_turn(&owner, chat, second)?;
    store.admit_wire(&integration, second, false)?;
    assert!(matches!(
        store.admit_wire(&integration, second, true),
        Err(Error::Conflict(_))
    ));
    assert_eq!(
        store
            .claim(&integration)?
            .ok_or("expected third claim after release")?
            .id,
        third
    );
    store.admit_wire(&integration, third, true)?;
    store.update_wire(
        &integration,
        chat,
        third,
        "active-progress",
        v1::UpdateKind::Progress,
        "Progress while accepted",
    )?;
    assert!(
        store
            .live_approval_update(&integration, chat, "active-progress")?
            .is_some()
    );
    assert!(store.final_claim(&token, &handle, chat, third, "Finished accepted claim")?);
    assert!(
        store
            .live_approval_update(&integration, chat, "active-progress")?
            .is_none()
    );
    assert_eq!(store.inbox(&owner, 0, 10)?.len(), 2);
    store.revoke_integration(&owner)?;
    assert_eq!(
        store.admit_wire(&integration, first, true),
        Err(Error::Unauthorized)
    );
    Ok(())
}

#[test]
fn message_times_migrate_v5_and_project_distinct_idempotent_commits() -> TestResult {
    use rothcold_host_store::{Enqueue, HistoryChanges};
    use v1::{TurnState, UpdateKind};

    let config = new_database()?;
    let mut db = config.connect(NoTls)?;
    let mut tx = db.transaction()?;
    host_pg_schema::install_legacy(&mut tx, 5)?;
    tx.execute(
        "INSERT INTO host_account(singleton,username,salt,verifier) VALUES(true,$1,$2,$3)",
        &[&USER, &&[0_u8; 16][..], &&[0_u8; 32][..]],
    )?;
    let chat = Uuid::new_v4();
    let recent = Uuid::new_v4();
    tx.execute("INSERT INTO host_threads(id,channel,original_channel,title) VALUES($1,'general','general','Legacy thread')", &[&chat])?;
    tx.execute("INSERT INTO host_turns(id,chat,text,state,answer,origin,origin_channel) VALUES($1,$1,'Earlier question','answered','Earlier answer','start','general')", &[&chat])?;
    tx.execute("INSERT INTO host_turns(id,chat,text,state,origin) VALUES($1,$2,'Earlier queued question','queued','send')", &[&recent,&chat])?;
    tx.execute("INSERT INTO host_updates(turn,id,kind,text) VALUES($1,'old-note','commentary','Earlier note')", &[&chat])?;
    tx.commit()?;

    let mut store = Store::new(config.connect(NoTls)?);
    store.migrate()?;
    store.migrate()?;
    assert_eq!(
        db.query_one("SELECT max(version) FROM rothcold_host.schema_version", &[])?
            .try_get::<_, i32>(0)?,
        12
    );
    store.reset_password(PASSWORD)?;
    let scope = store.login_native(&PIN, USER, PASSWORD, "observer")?.scope;
    let legacy = store.history(&scope, chat, 0)?;
    assert_eq!(legacy.len(), 2);
    for (_, row) in &legacy {
        assert_eq!((row.sent_at, row.answered_at), (None, None));
    }
    let retry = store.enqueue(
        &scope,
        Enqueue::Start { channel: "general" },
        chat,
        "Earlier question",
        &[],
    )?;
    assert!(!retry.fresh);
    assert_eq!(retry.sent_at, None);
    let updates = store.turn_updates(&scope, chat, chat, 0, 2)?;
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].1.recorded_at, None);

    let token = store.issue_integration(&scope)?;
    let connection = store.connect_integration(&token, false)?;
    let integration = store.authenticate_integration(&token, &connection)?;
    let previously_queued = store
        .claim(&integration)?
        .ok_or("missing pre-migration claim")?;
    assert_eq!(previously_queued.id, recent);
    assert!(store.final_claim(&token, &connection, chat, recent, "First recorded reply")?);
    let page = store.latest_history(&scope, chat, None)?;
    assert_eq!(page.items[1].turn.sent_at, None);
    assert!(page.items[1].turn.answered_at.is_some());

    let owner = Uuid::new_v4();
    let push = Uuid::new_v4();
    let clock_sql = "SELECT floor(extract(epoch FROM clock_timestamp()))::bigint";
    let before_enqueue: i64 = db.query_one(clock_sql, &[])?.try_get(0)?;
    let receipt = store.enqueue(&scope, Enqueue::Send { chat }, owner, "New question", &[])?;
    let sent_at = receipt.sent_at.ok_or("missing enqueue time")?;
    assert!(receipt.fresh);
    assert!((before_enqueue..=db.query_one(clock_sql, &[])?.try_get(0)?).contains(&sent_at));
    let claim = store.claim(&integration)?.ok_or("missing new claim")?;
    assert_eq!(claim.id, owner);
    store.admit(&integration, chat, owner, claim.claim_id, true)?;
    db.query_one("SELECT pg_sleep(1.1)", &[])?;
    store.record_update(
        &integration,
        chat,
        owner,
        claim.claim_id,
        "progress",
        UpdateKind::Progress,
        "New progress",
    )?;
    let updates = store.turn_updates(&scope, chat, owner, 0, 2)?;
    let recorded_at = updates[0].1.recorded_at.ok_or("missing progress time")?;
    assert!(recorded_at > sent_at);
    db.query_one("SELECT pg_sleep(1.1)", &[])?;
    store.record_update(
        &integration,
        chat,
        owner,
        claim.claim_id,
        "progress",
        UpdateKind::Progress,
        "New progress",
    )?;
    assert_eq!(
        store.turn_updates(&scope, chat, owner, 0, 2)?[0]
            .1
            .recorded_at,
        Some(recorded_at)
    );
    let new_connection = store.connect_integration(&token, false)?;
    store.release_turn(&scope, chat, owner)?;
    let released = store.latest_history(&scope, chat, None)?;
    assert_eq!(released.items[2].turn.sent_at, Some(sent_at));
    assert_eq!(released.items[2].turn.answered_at, None);
    assert!(store.final_claim(&token, &connection, chat, owner, "Late reply")?);
    let replacement = store.authenticate_integration(&token, &new_connection)?;
    db.query_one("SELECT pg_sleep(1.1)", &[])?;
    assert!(store.push(&replacement, chat, push, "New delivery")?);
    let first = store.latest_history(&scope, chat, None)?;
    let answered_at = first.items[2]
        .turn
        .answered_at
        .ok_or("missing final time")?;
    let delivered_at = first.items[3]
        .turn
        .answered_at
        .ok_or("missing delivery time")?;
    assert!(sent_at < recorded_at && recorded_at < answered_at && answered_at < delivered_at);
    db.query_one("SELECT pg_sleep(1.1)", &[])?;
    let retry = store.enqueue(&scope, Enqueue::Send { chat }, owner, "New question", &[])?;
    assert!(!retry.fresh);
    assert_eq!(retry.sent_at, Some(sent_at));
    assert!(!store.final_claim(&token, &connection, chat, owner, "Late reply")?);
    assert!(!store.push(&replacement, chat, push, "New delivery")?);
    let latest = store.latest_history(&scope, chat, None)?;
    assert_eq!(latest.since, first.since);
    let HistoryChanges::HistoryChanges { items, since, more } =
        store.history_changes(&scope, chat, &page.since)?
    else {
        return Err("expected history changes".into());
    };
    assert!(!more);
    assert_eq!(since, latest.since);
    let full = store.history(&scope, chat, legacy[1].0)?;
    assert_eq!(full.len(), 2);
    for rows in [
        [&latest.items[2].turn, &latest.items[3].turn],
        [&items[0].turn, &items[1].turn],
        [&full[0].1, &full[1].1],
    ] {
        assert_eq!(rows[0].id, owner.to_string());
        assert!(matches!(rows[0].state, TurnState::Released));
        assert_eq!(
            (rows[0].sent_at, rows[0].answered_at),
            (Some(sent_at), Some(answered_at))
        );
        assert_eq!(rows[1].id, push.to_string());
        assert_eq!(
            (rows[1].sent_at, rows[1].answered_at),
            (None, Some(delivered_at))
        );
    }
    let inbox: i64 = db
        .query_one(
            &format!(
                "SELECT count(*) FROM rothcold_ws_{}.host_inbox WHERE request IN ($1,$2)",
                scope.account().as_uuid().simple()
            ),
            &[&owner, &push],
        )?
        .try_get(0)?;
    assert_eq!(inbox, 2);
    Ok(())
}
