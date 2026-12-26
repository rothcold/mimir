use super::*;
use crate::multi::{self, db, postgres::Workspace};
use postgres::{Config, NoTls};
use rothcold_noise_protocol::v1::{
    Message,
    multi_agent::{Intent, Lifecycle, State},
};

#[test]
fn token_and_user_code_formats() -> Result<()> {
    let token = secret()?;
    assert_eq!(verifier(&token)?, digest(&token));
    assert_eq!(verifier(&(token + "=")), Err(Error::Unauthorized));
    let code = user_code()?;
    assert_eq!(code.len(), 9);
    for (i, b) in code.bytes().enumerate() {
        assert!(if i == 4 {
            b == b'-'
        } else {
            ALPHABET.contains(&b)
        });
    }
    Ok(())
}

#[test]
fn negotiated_features_cannot_exceed_preview() {
    use Feature::*;
    let ceiling = [Chat, Commands];
    assert!(check_features(&[Chat], &ceiling).is_ok());
    for invalid in [
        vec![],
        vec![Commands],
        vec![Chat, Chat],
        vec![Chat, Knowledge],
        vec![Chat, Unknown],
    ] {
        assert!(check_features(&invalid, &ceiling).is_err());
    }
    assert!(check_features(&[Chat, Unknown], &[Chat, Unknown]).is_err());
}

fn candidate(
    db: &mut impl Db,
    account: &str,
    device_id: &str,
    now: i64,
    replace: Option<(&str, &str)>,
) -> Result<(String, String)> {
    let request = runtime::PairStart {
        backend: Backend::Hermes,
        host: "Test host".into(),
        features: vec![Feature::Chat, Feature::Bio],
    };
    let pair = start(db, true, request, now)?;
    let Response::PairPreview { preview } = device(
        db,
        account,
        device_id,
        Command::PairPreview {
            code: pair.user_code.clone(),
        },
        now,
    )?
    else {
        return Err(Error::Missing);
    };
    let decision = || Command::PairDecide {
        code: pair.user_code.clone(),
        revision: preview.revision.clone(),
        allow: true,
        target: replace.map(|(a, _)| a.to_owned()),
        generation: replace.map(|(_, g)| g.to_owned()),
        profile: replace.is_none().then(|| Profile {
            username: "tester".into(),
            display_name: "Test Agent".into(),
            avatar: None,
            about: "My bio".into(),
        }),
    };
    let progress = || Command::PairProgress {
        code: pair.user_code.clone(),
    };
    assert!(device(db, &id()?, device_id, progress(), now).is_err());
    assert!(device(db, account, &id()?, decision(), now).is_err());
    device(db, account, device_id, decision(), now)?;
    assert!(device(db, account, device_id, decision(), now).is_err());
    assert!(matches!(
        poll(db, true, &pair.device_code, now),
        Err(Error::RateLimited)
    ));
    let runtime::Poll::Approved { integration_token } = poll(db, true, &pair.device_code, now + 5)?
    else {
        return Err(Error::Missing);
    };
    assert!(matches!(
        poll(db, true, &pair.device_code, now + 10)?,
        runtime::Poll::Consumed
    ));
    assert_eq!(lookup(db, true, &integration_token)?, account);
    assert!(matches!(
        device(db, account, device_id, progress(), now + 10)?,
        Response::PairProgress {
            status: Progress::Connecting
        }
    ));
    assert!(authenticate(db, account, &integration_token, &secret()?, true).is_err());
    Ok((integration_token, pair.user_code))
}

#[test]
#[ignore = "requires disposable PostgreSQL 17 socket and ROTHCOLD_MULTI_AGENT_BACKENDS=hermes"]
fn only_one_candidate_can_replace_a_generation()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let socket =
        std::env::var_os("ROTHCOLD_HOST_TEST_PG_SOCKET").ok_or("missing disposable test socket")?;
    let mut config = Config::new();
    config.host_path(socket).user("postgres").dbname("postgres");
    let mut root = config.connect(NoTls)?;
    let name = format!("pairing_{}", crate::new_id()?.simple());
    root.batch_execute(&format!("CREATE DATABASE {name}"))?;
    let result = exercise(config.dbname(&name));
    root.batch_execute(&format!("DROP DATABASE {name}"))?;
    Ok(result?)
}

fn exercise(config: &Config) -> Result<()> {
    let mut client = config.connect(NoTls)?;
    let mut tx = client.transaction()?;
    tx.batch_execute(
        "CREATE SCHEMA rothcold_host; CREATE TABLE rothcold_host.accounts(id UUID PRIMARY KEY);
        CREATE TABLE host_devices(id UUID PRIMARY KEY, expires_at BIGINT NOT NULL, pin bytea, connector text, verifier bytea);
        CREATE TABLE rothcold_host.device_routes(id UUID PRIMARY KEY, account UUID, pin bytea, native_verifier bytea);",
    )?;
    for sql in [db::CONTROL, db::SCHEMA, db::BINDINGS] {
        tx.batch_execute(sql)?;
    }
    let db = &mut Workspace::new(&mut tx, None);
    let now = crate::auth::now();
    let account = id()?;
    let device_id = id()?;
    db.execute(
        "INSERT INTO rothcold_host.accounts VALUES(CAST(? AS UUID))",
        &[&account],
    )?;
    db.execute(
        "INSERT INTO host_devices VALUES(CAST(? AS UUID),CAST(? AS BIGINT),'pin','native','proof')",
        &[&device_id, &(now + 1000).to_string()],
    )?;
    db.execute("INSERT INTO rothcold_host.device_routes SELECT id,CAST(? AS UUID),pin,verifier FROM host_devices", &[&account])?;
    multi::import::enable(db)?;
    let (key, code) = candidate(db, &account, &device_id, now, None)?;
    let progress = || Command::PairProgress { code: code.clone() };
    let connect_as = |db: &mut Workspace<'_, '_>, key: &str| {
        connect(db, &account, key, vec![Feature::Chat], now + 10)
    };
    let runtime::Answer::Connected {
        agent,
        generation,
        connection,
    } = connect_as(db, &key)?
    else {
        return Err(Error::Missing);
    };
    assert!(
        connect(
            db,
            &account,
            &key,
            vec![Feature::Chat, Feature::Knowledge],
            now + 10
        )
        .is_err()
    );
    authenticate(db, &account, &key, &connection, false)?;
    assert!(matches!(
        device(db, &account, &device_id, progress(), now + 10)?,
        Response::PairProgress {
            status: Progress::Connecting
        }
    ));
    db.execute(
        "UPDATE ma_agents SET seen=CAST(? AS BIGINT) WHERE id=?",
        &[&(now + 10).to_string(), &agent],
    )?;
    assert!(matches!(
        device(db, &account, &device_id, progress(), now + 10)?,
        Response::PairProgress {
            status: Progress::Connected
        }
    ));
    let runtime::Answer::Connected {
        connection: fresh, ..
    } = connect_as(db, &key)?
    else {
        return Err(Error::Missing);
    };
    assert!(authenticate(db, &account, &key, &connection, false).is_err());
    authenticate(db, &account, &key, &connection, true)?;
    let replacement = Some((agent.as_str(), generation.as_str()));
    let (stale, _) = candidate(db, &account, &device_id, now, replacement)?;
    for action in [Lifecycle::Archive, Lifecycle::Restore] {
        let a = multi::agent(db, &agent)?;
        multi::device(
            db,
            &account,
            &device_id,
            Command::Manage {
                agent: a.id,
                revision: a.revision,
                generation: a.generation,
                action,
            },
        )?;
    }
    assert!(lookup(db, true, &stale).is_err());
    assert!(connect_as(db, &stale).is_err());
    assert!(authenticate(db, &account, &key, &fresh, false).is_err());
    let runtime::Answer::Connected {
        connection: fresh,
        generation: restored,
        ..
    } = connect_as(db, &key)?
    else {
        return Err(Error::Missing);
    };
    assert_eq!(generation, restored);
    let (winner, _) = candidate(db, &account, &device_id, now, replacement)?;
    let (other, _) = candidate(db, &account, &device_id, now, replacement)?;
    db.execute("UPDATE host_devices SET expires_at=0", &[])?;
    assert!(matches!(connect_as(db, &winner), Err(Error::Unauthorized)));
    db.execute(
        "UPDATE host_devices SET expires_at=CAST(? AS BIGINT)",
        &[&(now + 1000).to_string()],
    )?;
    db.execute(
        "UPDATE rothcold_host.device_routes SET native_verifier=NULL",
        &[],
    )?;
    assert!(matches!(connect_as(db, &winner), Err(Error::Unauthorized)));
    db.execute(
        "UPDATE rothcold_host.device_routes SET native_verifier='proof'",
        &[],
    )?;
    assert!(connect(db, &account, &winner, vec![Feature::Chat], now + 600).is_err());
    authenticate(db, &account, &key, &fresh, false)?;
    let runtime::Answer::Connected {
        connection: current,
        ..
    } = connect_as(db, &winner)?
    else {
        return Err(Error::Missing);
    };
    let updated = authenticate(db, &account, &winner, &current, false)?;
    assert_eq!(updated.id, agent);
    assert_ne!(updated.generation, generation);
    assert_eq!(updated.about, "My bio");
    assert!(updated.manual);
    assert!(matches!(
        device(db, &account, &device_id, progress(), now + 10)?,
        Response::PairProgress {
            status: Progress::Superseded
        }
    ));
    assert!(connect_as(db, &other).is_err());
    assert!(lookup(db, true, &other).is_err());
    assert!(authenticate(db, &account, &key, &fresh, true).is_err());
    assert_emergency_revocation(db, &account, &device_id, &updated, &winner, &current, now)?;
    assert!(lookup(db, true, &winner).is_err());
    assert!(authenticate(db, &account, &winner, &current, true).is_err());
    Ok(())
}

fn assert_emergency_revocation(
    db: &mut impl Db,
    account: &str,
    device_id: &str,
    a: &Agent,
    key: &str,
    connection: &str,
    now: i64,
) -> Result<()> {
    let (pending, _) = candidate(db, account, device_id, now, Some((&a.id, &a.generation)))?;
    let Response::Dm { chat } = multi::device(
        db,
        account,
        device_id,
        Command::Dm {
            agent: a.id.clone(),
        },
    )?
    else {
        return Err(Error::Missing);
    };
    for text in ["in progress", "queued"] {
        let revision = multi::conversation(db, &chat)?.revision;
        multi::device(
            db,
            account,
            device_id,
            Command::Send {
                chat: chat.clone(),
                revision,
                intent: Intent::Auto,
                message: Message {
                    id: id()?,
                    text: text.into(),
                    attachments: vec![],
                },
            },
        )?;
    }
    let activate = |db: &mut _| connect(db, account, &pending, vec![Feature::Chat], now + 10);
    assert!(matches!(activate(db), Err(Error::Conflict(_))));
    let runtime::Answer::Task { task } =
        multi::runtime(db, account, key, Some(connection), runtime::Call::Claim)?
    else {
        return Err(Error::Missing);
    };
    let manage = |action| Command::Manage {
        agent: a.id.clone(),
        generation: a.generation.clone(),
        revision: a.revision.clone(),
        action,
    };
    for action in [Lifecycle::Disconnect, Lifecycle::Archive, Lifecycle::Delete] {
        assert!(matches!(
            multi::device(db, account, device_id, manage(action)),
            Err(Error::Conflict(_))
        ));
    }
    multi::device(db, account, device_id, manage(Lifecycle::Revoke))?;
    assert_eq!(
        db.query(
            "SELECT state FROM ma_deliveries WHERE agent=? ORDER BY seq",
            &[&a.id]
        )?,
        ["unknown", "queued"]
    );
    assert!(lookup(db, true, &pending).is_err());
    assert!(matches!(activate(db), Err(Error::Unauthorized)));
    let resolve = |expected| Command::Resolve {
        delivery: task.delivery.clone(),
        generation: a.generation.clone(),
        expected,
    };
    assert!(multi::device(db, account, device_id, resolve(State::Queued)).is_err());
    multi::device(db, account, device_id, resolve(State::Unknown))?;
    Ok(())
}
