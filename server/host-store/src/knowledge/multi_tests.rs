//! A synthetic PG 17 workspace; no live profile, credentials or Git daemon.
use super::*;
use crate::knowledge::{KeyOwner, parse_public_key};
use base64::{Engine, engine::general_purpose::STANDARD};
use postgres::{Config, NoTls};
use rothcold_noise_protocol::v1::multi_agent::Backend;

type TestResult = std::result::Result<(), Box<dyn std::error::Error + Send + Sync>>;

fn key(seed: u8) -> Result<PublicKey> {
    let mut blob = b"\0\0\0\x0bssh-ed25519\0\0\0\x20".to_vec();
    blob.extend([seed; 32]);
    parse_public_key(
        &format!("ssh-ed25519 {}", STANDARD.encode(blob)),
        KeyOwner::Agent,
    )
}

fn bind(tx: &mut Transaction<'_>, a: &mut Agent, token: &str) -> Result<()> {
    a.generation = new_id()?.to_string();
    a.backend = Some(Backend::Hermes);
    a.features = vec![Feature::Chat, Feature::Knowledge];
    let payload = serde_json::to_string(&a).map_err(|_| Error::Storage)?;
    tx.execute(
        "INSERT INTO ma_agents(id,seq,generation,payload,username_key) SELECT $1,seq+1,$2,$3,$1 FROM ma_state
                ON CONFLICT(id) DO UPDATE SET generation=$2,payload=$3",
        &[&a.id, &a.generation, &payload],
    )?;
    tx.execute("UPDATE ma_state SET seq=seq+1", &[])?;
    tx.execute("INSERT INTO ma_bindings(agent,generation,verifier,features) VALUES($1,$2,$3,'[\"chat\",\"knowledge\"]')
                ON CONFLICT(agent) DO UPDATE SET generation=$2,verifier=$3", &[&a.id, &a.generation, &digest(token)])?;
    tx.execute("INSERT INTO rothcold_host.ma_routes(account,agent,generation,verifier) SELECT account_id,$1,$2,$3 FROM host_workspace
                ON CONFLICT(account,agent) DO UPDATE SET generation=$2,verifier=$3", &[&a.id, &a.generation, &digest(token)])?;
    tx.execute(
        "UPDATE ma_bindings SET connection=$2 WHERE agent=$1",
        &[&a.id, &digest(&connection(token))],
    )?;
    sync(tx, &a.id, true)
}

fn connection(token: &str) -> String {
    digest(token)
}

#[test]
#[ignore = "requires disposable PG17 and ROTHCOLD_MULTI_AGENT_BACKENDS=hermes"]
fn multi_knowledge_rechecks_routes_capabilities_grants_and_keys() -> TestResult {
    let socket = std::env::var_os("ROTHCOLD_HOST_TEST_PG_SOCKET").ok_or("missing test socket")?;
    let mut pg = Config::new();
    pg.host_path(socket).user("postgres").dbname("postgres");
    let mut root = pg.connect(NoTls)?;
    assert!(
        root.query_one("SHOW server_version_num", &[])?
            .get::<_, &str>(0)
            .starts_with("17")
    );
    let name = format!("fixture_{}", Uuid::new_v4().simple());
    root.batch_execute(&format!("CREATE DATABASE {name}"))?;
    let result = exercise(Store::new(pg.dbname(&name).connect(NoTls)?));
    root.batch_execute(&format!("DROP DATABASE {name}"))?;
    result
}

fn exercise(mut store: Store) -> TestResult {
    store.migrate()?;
    store.create_account("fixture-owner", "fixture passphrase only")?;
    let device = store
        .login_native(
            &[24; 32],
            "fixture-owner",
            "fixture passphrase only",
            "test",
        )?
        .scope;
    let account = device.account();
    store.install_knowledge_schema()?;
    let legacy = store.issue_integration(&device)?;
    let request = store.transaction(account, |tx| {
        Ok(tx
            .query_one("SELECT key_request FROM host_knowledge_agent", &[])?
            .get(0))
    })?;
    let v1 = key(1)?;
    store.register_agent_key(&legacy, request, &v1)?;
    let old_key = store.git_key(&v1)?.ok_or("legacy key")?;
    let (library, _) = store
        .knowledge_agent_context(&legacy)?
        .library
        .ok_or("legacy library")?;
    // Runtime opens a Store and prepares MA before the optional feature is installed.
    store.knowledge = false;
    store.prepare_multi_agent(true)?;
    store.transaction(account, |tx| {
        let row = tx.query_one("SELECT id FROM ma_agents", &[])?;
        assert!(agent(tx, row.get(0))?.library.is_none());
        Ok(())
    })?;
    store.install_knowledge_schema()?;
    assert_eq!(store.ensure_agent_libraries()?, vec![(account, library)]);
    assert!(store.knowledge_agent_context(&legacy).is_err());
    assert_eq!(store.git_key(&v1)?, None);
    assert!(store.git_access(old_key, library)?.is_none());
    let mut a = store.transaction(account, |tx| {
        let row = tx.query_one("SELECT id FROM ma_agents", &[])?;
        agent(tx, row.get(0))
    })?;
    let mut b = a.clone();
    b.id = new_id()?.to_string();
    b.library = None;
    let ta = "a".repeat(43);
    let tb = "b".repeat(43);
    store.transaction(account, |tx| {
        bind(tx, &mut a, &ta)?;
        bind(tx, &mut b, &tb)?;
        assert_eq!(agent(tx, &a.id)?.knowledge_access, Some(false));
        assert_eq!(
            set_access(tx, &a.id, &a.generation, true, false),
            Err(Error::Unauthorized)
        );
        set_access(tx, &a.id, &a.generation, true, true)?;
        set_access(tx, &b.id, &b.generation, true, true)
    })?;
    let ca = store.multi_knowledge_context(&ta)?;
    let cb = store.multi_knowledge_context(&tb)?;
    let (other, _) = cb.library.ok_or("B library")?;
    let (_, binding) = ca.library.ok_or("A library")?;
    let alias = store.knowledge_library(&device, library)?.git_target;
    assert!(matches!(alias, crate::knowledge::GitTarget::Named { .. }));
    assert_eq!(store.knowledge_libraries(&device)?.len(), 3);
    assert_eq!(ca.library.map(|x| x.0), Some(library));
    assert_ne!(library, other);
    assert_eq!(ca.global, cb.global);
    assert_ne!(ca.generation, cb.generation);
    assert!(matches!(
        store.multi_knowledge_attachment(
            &ta,
            other,
            "main",
            "a.md",
            new_id()?,
            AttachmentAccess::Metadata
        )?,
        AgentAttachment::Forbidden
    ));
    let ka = key(2)?;
    let kb = key(3)?;
    let ra = store
        .multi_knowledge_key_request(&ta, &connection(&ta))?
        .ok_or("A request")?;
    let rb = store
        .multi_knowledge_key_request(&tb, &connection(&tb))?
        .ok_or("B request")?;
    assert_eq!(
        store.multi_register_agent_key(&tb, &connection(&tb), ra, &ka)?,
        Registered::Stale
    );
    let registration = store.multi_register_agent_key(&ta, &connection(&ta), ra, &ka)?;
    assert_eq!(
        store.multi_register_agent_key(&ta, &connection(&ta), ra, &ka)?,
        registration
    );
    store.multi_register_agent_key(&tb, &connection(&tb), rb, &kb)?;
    store.knowledge = false;
    store.prepare_multi_agent(true)?;
    assert!(store.multi_knowledge_context(&ta).is_err());
    store.install_knowledge_schema()?;
    assert_eq!(store.ensure_agent_libraries()?.len(), 2);
    assert_eq!(
        store.multi_knowledge_context(&ta)?.access_epoch,
        ca.access_epoch
    );
    let ida = store.git_key(&ka)?.ok_or("A key")?;
    let idb = store.git_key(&kb)?.ok_or("B key")?;
    assert!(store.git_access(ida, library)?.is_some());
    assert!(store.git_access(ida, ca.global)?.is_some());
    assert!(store.git_access(ida, other)?.is_none());
    store.record_agent_proposals(
        account,
        ca.global,
        binding,
        None,
        &[crate::knowledge::RefUpdate {
            reference: format!("refs/heads/proposals/{binding}/draft"),
            old: None,
            new: Some("a".repeat(40)),
        }],
    )?;
    let proposal = store.knowledge_pending(&device, Some(ca.global), None, 1)?[0].id;

    // Rotation fences reused SSH sessions and late key responses without
    // changing A's library or B's authority.
    store.regenerate_agent_key(&device, &a.generation)?;
    let rotated = store.multi_knowledge_context(&ta)?;
    assert_eq!(rotated.library, ca.library);
    assert_ne!(rotated.access_epoch, ca.access_epoch);
    assert_eq!(store.git_key(&ka)?, None);
    assert!(store.git_access(ida, library)?.is_none());
    assert!(store.git_access(ida, ca.global)?.is_none());
    assert_eq!(
        store.multi_knowledge_context(&tb)?.access_epoch,
        cb.access_epoch
    );
    assert!(store.git_access(idb, other)?.is_some());
    let fresh = store
        .multi_knowledge_key_request(&ta, &connection(&ta))?
        .ok_or("new key request")?;
    assert_ne!(ra, fresh);
    let replacement = key(4)?;
    assert_eq!(
        store.multi_register_agent_key(&ta, &connection(&ta), ra, &replacement)?,
        Registered::Stale
    );
    store.multi_register_agent_key(&ta, &connection(&ta), fresh, &replacement)?;
    let ida = store.git_key(&replacement)?.ok_or("rotated key")?;
    assert!(store.git_access(ida, alias.clone())?.is_some());
    store.transaction(account, |tx| {
        tx.execute(
            "UPDATE ma_bindings SET features='[]' WHERE agent=$1",
            &[&a.id],
        )?;
        assert_eq!(
            set_access(tx, &a.id, &a.generation, true, true),
            Err(Error::Unauthorized)
        );
        Ok(())
    })?;
    assert!(store.multi_knowledge_context(&ta).is_err());
    assert_eq!(
        store.regenerate_agent_key(&device, &a.generation),
        Err(Error::Unauthorized)
    );
    assert!(store.git_access(ida, library)?.is_none());
    store.transaction(account, |tx| {
        tx.execute(
            "UPDATE ma_bindings SET features='[\"knowledge\"]' WHERE agent=$1",
            &[&a.id],
        )?;
        set_access(tx, &a.id, &a.generation, false, true)
    })?;
    assert_eq!(
        store.regenerate_agent_key(&device, &a.generation),
        Err(Error::Unauthorized)
    );
    store.transaction(account, |tx| {
        set_access(tx, &a.id, &a.generation, true, true)
    })?;
    assert!(store.git_access(ida, library)?.is_none());
    assert_ne!(
        store.multi_knowledge_context(&ta)?.access_epoch,
        rotated.access_epoch
    );
    assert_eq!(
        store.multi_register_agent_key(&ta, &connection(&ta), fresh, &replacement)?,
        Registered::Stale
    );
    let pending = store
        .multi_knowledge_key_request(&ta, &connection(&ta))?
        .ok_or("rotation")?;
    assert!(
        store
            .multi_register_agent_key(&ta, &connection(&ta), pending, &ka)
            .is_err()
    );
    let next = "c".repeat(43);
    let old = a.generation.clone();
    store.transaction(account, |tx| {
        bind(tx, &mut a, &next)?;
        assert!(set_access(tx, &a.id, &old, true, true).is_err());
        assert_eq!(agent(tx, &a.id)?.knowledge_access, Some(false));
        set_access(tx, &a.id, &a.generation, true, true)
    })?;
    assert!(store.multi_knowledge_context(&ta).is_err());
    let current = store.multi_knowledge_key_request(&next, &connection(&next))?;
    assert!(current.is_some());
    assert_eq!(store.regenerate_agent_key(&device, &old), Err(CHANGED));
    assert_eq!(
        store.multi_knowledge_key_request(&next, &connection(&next))?,
        current
    );
    let retained = store.knowledge_library(&device, library)?;
    assert_eq!(retained.git_target, alias);
    assert_ne!(retained.binding, Some(binding));
    store.transaction(account, |tx| {
        let author: Uuid = tx
            .query_one(
                "SELECT binding FROM host_knowledge_pending WHERE id=$1 AND state='open'",
                &[&proposal],
            )?
            .get(0);
        assert_eq!(author, binding);
        Ok(())
    })?;
    assert_eq!(
        store.multi_register_agent_key(&next, &connection(&next), pending, &ka)?,
        Registered::Stale
    );
    assert_eq!(
        store.multi_knowledge_context(&next)?.library.map(|x| x.0),
        Some(library)
    );
    store.transaction(account, |tx| {
        tx.execute("DELETE FROM ma_bindings WHERE agent=$1", &[&a.id])?;
        sync(tx, &a.id, true)?;
        let mut disconnected = agent(tx, &a.id)?;
        assert_eq!(disconnected.library, Some(library.to_string()));
        assert_eq!(disconnected.knowledge_access, Some(false));
        disconnected.status = Status::Deleted;
        let payload = serde_json::to_string(&disconnected).map_err(|_| Error::Storage)?;
        tx.execute(
            "UPDATE ma_agents SET payload=$2 WHERE id=$1",
            &[&a.id, &payload],
        )?;
        sync(tx, &a.id, true)
    })?;
    assert!(store.knowledge_library(&device, library)?.binding.is_none());
    assert!(store.git_access(idb, other)?.is_some());
    assert!(store.multi_knowledge_context(&tb).is_ok());
    // Negotiated capability loss must fail closed even though the original
    // pairing still includes Knowledge and the user never revoked consent.
    store.transaction(account, |tx| {
        let mut reduced = agent(tx, &b.id)?;
        reduced.features = vec![Feature::Chat];
        let payload = serde_json::to_string(&reduced).map_err(|_| Error::Storage)?;
        tx.execute(
            "UPDATE ma_agents SET payload=$2 WHERE id=$1",
            &[&b.id, &payload],
        )?;
        sync(tx, &b.id, true)
    })?;
    assert_eq!(store.git_key(&kb)?, None);
    assert!(store.multi_knowledge_context(&tb).is_err());
    assert!(store.knowledge_library(&device, other)?.binding.is_some());
    Ok(())
}
