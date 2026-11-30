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
