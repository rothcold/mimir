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

fn database() -> (Config, Store) {
    let socket = std::env::var_os("ROTHCOLD_HOST_TEST_PG_SOCKET")
        .expect("Run script/test-host-store against its disposable PostgreSQL 17 container");
    let mut config = Config::new();
    config.host_path(socket).user("postgres").dbname("postgres");
    let mut root = config.connect(NoTls).unwrap();
    let version: String = root
        .query_one("SHOW server_version_num", &[])
        .unwrap()
        .get(0);
    assert_eq!(&version[..2], "17");
    let name = format!("fixture_{}", Uuid::new_v4().simple());
    root.batch_execute(&format!("CREATE DATABASE {name}"))
        .unwrap();
    config.dbname(&name);
    let mut store = Store::new(config.connect(NoTls).unwrap());
    store.migrate().unwrap();
    (config, store)
}

const USER: &str = "fixture-owner";
const PASSWORD: &str = "fixture passphrase one";
const PIN: [u8; 32] = [13; 32];

#[test]
fn hosted_account_device_proofs_and_connector_revocation_are_independent() {
    let (_config, mut store) = database();
    store.migrate().unwrap();
    store.create_account(USER, PASSWORD).unwrap();
    assert!(matches!(
        store.login_native(&PIN, "not-owner", PASSWORD, "phone"),
        Err(Error::Unauthorized)
    ));
    let native = store.login_native(&PIN, USER, PASSWORD, "phone").unwrap();
    assert!(matches!(
        store.resume_native(&[14; 32], &native.credential),
        Err(Error::Unauthorized)
    ));
    let (_, restored) = store.resume_native(&PIN, &native.credential).unwrap();
    let pkcs8 = signature::EcdsaKeyPair::generate_pkcs8(
        &signature::ECDSA_P256_SHA256_FIXED_SIGNING,
        &SystemRandom::new(),
    )
    .unwrap();
    let key = signature::EcdsaKeyPair::from_pkcs8(
        &signature::ECDSA_P256_SHA256_FIXED_SIGNING,
        pkcs8.as_ref(),
        &SystemRandom::new(),
    )
    .unwrap();
    let (one, two) = ([4u8; 32], [5u8; 32]);
    let browser = |binding: &[u8; 32], id: Option<&str>| {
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
        .unwrap()
    };
    let first = browser(&one, None);
    let (device, _) = store
        .register_browser(
            BrowserProof {
                pin: &PIN,
                binding: &one,
                public_key: key.public_key().as_ref(),
                signature: first.as_ref(),
            },
            USER,
            PASSWORD,
            "browser",
        )
        .unwrap();
    let proof = browser(&one, Some(&device.id));
    assert!(matches!(
        store.resume_browser(
            BrowserProof {
                pin: &PIN,
                binding: &two,
                public_key: key.public_key().as_ref(),
                signature: proof.as_ref()
            },
            device.id.parse().unwrap()
        ),
        Err(Error::Unauthorized)
    ));
    let proof = browser(&two, Some(&device.id));
    let (_, browser_scope) = store
        .resume_browser(
            BrowserProof {
                pin: &PIN,
                binding: &two,
                public_key: key.public_key().as_ref(),
                signature: proof.as_ref(),
            },
            device.id.parse().unwrap(),
        )
        .unwrap();
    let token = store.issue_integration(&restored).unwrap();
    assert!(
        store
            .integration_status(&browser_scope)
            .unwrap()
            .last_seen
            .is_none()
    );
    let first = store.connect_integration(&token, false).unwrap();
    let consumer = store.authenticate_integration(&token, &first).unwrap();
    let push = store.connect_integration(&token, true).unwrap();
    let push_scope = store.authenticate_integration(&token, &push).unwrap();
    assert_eq!(
        store.check_integration(&push_scope),
        Err(Error::Unauthorized)
    );
    store.check_integration(&consumer).unwrap();
    let second = store.connect_integration(&token, false).unwrap();
    assert_eq!(store.check_integration(&consumer), Err(Error::Unauthorized));
    let consumer = store.authenticate_integration(&token, &second).unwrap();
    store
        .revoke_device(&browser_scope, native.device.id.parse().unwrap())
        .unwrap();
    assert!(matches!(
        store.check_device(&restored),
        Err(Error::Unauthorized)
    ));
    store.reset_password("fixture passphrase two").unwrap();
    assert!(matches!(
        store.check_device(&browser_scope),
        Err(Error::Unauthorized)
    ));
    store.check_integration(&consumer).unwrap();
    let owner = store
        .login_native(&PIN, USER, "fixture passphrase two", "phone")
        .unwrap();
    store.revoke_integration(&owner.scope).unwrap();
    assert_eq!(store.check_integration(&consumer), Err(Error::Unauthorized));
    assert!(!store.integration_status(&owner.scope).unwrap().bound);
}

#[test]
fn postgres_delivery_reservations_files_final_and_inbox_share_fences() {
    use rothcold_host_store::{DirectoryCommand as D, Enqueue, Upload};
    use rothcold_noise_protocol::v1::UpdateKind;
    let (config, mut store) = database();
    store.create_account(USER, PASSWORD).unwrap();
    let owner = store
        .login_native(&PIN, USER, PASSWORD, "owner")
        .unwrap()
        .scope;
    let other = store
        .login_native(&PIN, USER, PASSWORD, "other")
        .unwrap()
        .scope;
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
    store
        .stage_attachment(&owner, false, upload(), || Ok(()))
        .unwrap();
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
    assert!(store.threads(&owner, false, 0, 20).unwrap().is_empty());
    let receipt = store
        .enqueue(&owner, start(), first, "Seed", &[file])
        .unwrap();
    let chat = receipt.chat;
    assert!(receipt.fresh);
    assert!(
        !store
            .enqueue(&owner, start(), first, "Seed", &[file])
            .unwrap()
            .fresh
    );
    assert!(matches!(
        store.enqueue(&owner, start(), first, "Altered input", &[file]),
        Err(Error::Conflict(_))
    ));
    store
        .with_device_attachment(&other, file, |a| {
            assert_eq!(a.kind, "file");
            Ok(())
        })
        .unwrap();
    let second = Uuid::new_v4();
    store
        .enqueue(&other, Enqueue::Send { chat }, second, "queued after", &[])
        .unwrap();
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
    let token = store.issue_integration(&owner).unwrap();
    let connection = store.connect_integration(&token, false).unwrap();
    let consumer = store.authenticate_integration(&token, &connection).unwrap();
    let barrier = std::sync::Barrier::new(2);
    let mut claims = std::thread::scope(|s| {
        let children = (0..2)
            .map(|_| {
                s.spawn(|| {
                    let mut worker = Store::new(config.connect(NoTls).unwrap());
                    let scope = worker
                        .authenticate_integration(&token, &connection)
                        .unwrap();
                    barrier.wait();
                    worker.claim(&scope).unwrap()
                })
            })
            .collect::<Vec<_>>();
        children
            .into_iter()
            .filter_map(|child| child.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(claims.len(), 1);
    let claim = claims.pop().unwrap();
    assert_eq!(claim.id, first);
    assert_eq!(claim.attachments[0].id, file.to_string());
    assert_eq!(
        store.with_claim_attachment(&consumer, first, Uuid::new_v4(), file, |_| Ok(())),
        Err(Error::Unauthorized)
    );
    store
        .with_claim_attachment(&consumer, first, claim.claim_id, file, |_| Ok(()))
        .unwrap();
    assert!(matches!(
        store.issue_owner_capability(&consumer, chat, first, claim.claim_id),
        Err(Error::Unauthorized)
    ));
    store
        .admit(&consumer, chat, first, claim.claim_id, true)
        .unwrap();
    let capability = store
        .issue_owner_capability(&consumer, chat, first, claim.claim_id)
        .unwrap();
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
    store
        .record_update(
            &consumer,
            chat,
            first,
            claim.claim_id,
            "progress-1",
            UpdateKind::Progress,
            "working",
        )
        .unwrap();
    assert_eq!(
        store
            .turn_updates(&owner, chat, first, 0, 10)
            .unwrap()
            .len(),
        1
    );
    let job = store.claim_title(&consumer).unwrap().unwrap();
    assert_eq!(job.text, "Seed");
    store
        .directory(
            &owner,
            D::RenameThread {
                id: chat,
                title: "Seed",
            },
        )
        .unwrap();
    assert!(
        !store
            .finish_title(&consumer, job.id, Some("Late suggested title"))
            .unwrap()
    );
    store.recover_after_restart().unwrap();
    assert_eq!(store.check_integration(&consumer), Err(Error::Unauthorized));
    let reconnect = store.connect_integration(&token, false).unwrap();
    let active = store.authenticate_integration(&token, &reconnect).unwrap();
    assert!(store.claim(&active).unwrap().is_none());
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
    store.release_turn(&owner, chat, first).unwrap();
    let next = store.claim(&active).unwrap().unwrap();
    assert_eq!(next.id, second);
    let answer = "Read [this](https://fixture.invalid)";
    assert!(
        store
            .final_reply(&active, chat, first, claim.claim_id, answer)
            .unwrap()
    );
    assert!(
        !store
            .final_reply(&active, chat, first, claim.claim_id, answer)
            .unwrap()
    );
    assert!(matches!(
        store.final_reply(&active, chat, first, claim.claim_id, "changed"),
        Err(Error::Conflict(_))
    ));
    let notes = store.inbox(&owner, 0, 20).unwrap();
    assert_eq!(notes.len(), 1);
    assert!(notes[0].1.unread);
    assert_eq!(notes[0].1.preview, "Read this");
    store.read_reply(&other, chat, first).unwrap();
    assert!(!store.inbox(&owner, 0, 20).unwrap()[0].1.unread);
    let handle = store.connect_integration(&token, true).unwrap();
    let push = store.authenticate_integration(&token, &handle).unwrap();
    let push_id = Uuid::new_v4();
    assert!(
        store
            .push(&push, chat, push_id, "Unsolicited reply")
            .unwrap()
    );
    assert!(
        !store
            .push(&push, chat, push_id, "Unsolicited reply")
            .unwrap()
    );
    assert!(matches!(store.claim(&push), Err(Error::Unauthorized)));
    let replacement = store.issue_integration(&owner).unwrap();
    assert!(matches!(
        store.push(&push, chat, Uuid::new_v4(), "stale"),
        Err(Error::Unauthorized)
    ));
    assert!(matches!(store.claim(&active), Err(Error::Unauthorized)));
    assert_eq!(store.integration_status(&owner).unwrap().last_seen, None);
    let fresh = store.connect_integration(&replacement, false).unwrap();
    let fresh = store
        .authenticate_integration(&replacement, &fresh)
        .unwrap();
    assert!(
        store
            .integration_status(&owner)
            .unwrap()
            .last_seen
            .is_some()
    );
    assert!(store.claim(&fresh).unwrap().is_none());
    assert!(matches!(
        store.final_reply(&fresh, chat, next.id, next.claim_id, "old grant"),
        Err(Error::Unauthorized)
    ));
    assert_eq!(store.inbox(&owner, 0, 20).unwrap().len(), 2);
}
