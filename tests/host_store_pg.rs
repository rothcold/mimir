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

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn database() -> TestResult<(Config, Store)> {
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
    let mut store = Store::new(config.connect(NoTls)?);
    store.migrate()?;
    Ok((config, store))
}

const USER: &str = "fixture-owner";
const PASSWORD: &str = "fixture passphrase one";
const PIN: [u8; 32] = [13; 32];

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
    store.admit(&consumer, chat, first, claim.claim_id, true)?;
    let capability = store.issue_owner_capability(&consumer, chat, first, claim.claim_id)?;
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
    assert!(store.final_reply(&active, chat, first, claim.claim_id, answer)?);
    assert!(!store.final_reply(&active, chat, first, claim.claim_id, answer)?);
    assert!(matches!(
        store.final_reply(&active, chat, first, claim.claim_id, "changed"),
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
    let connection = store.connect_integration(&token, false)?;
    let connector = store.authenticate_integration(&token, &connection)?;
    store.release_turn(&scope, chat, opener)?;
    store.final_reply(&connector, chat, opener, old.claim_id, "Late final")?;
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
                assert!(matches!(item.turn.state, TurnState::Answered));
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
