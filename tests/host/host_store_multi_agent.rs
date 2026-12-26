//! Disposable PostgreSQL 17 fixtures only. No legacy runtime is active during cutover.
use super::{
    NoTls, PASSWORD, PIN, TestResult, USER, Uuid, database, host_pg_schema::seed_password_account,
};
use rothcold_host_store::{
    DirectoryCommand, Error, Store, Upload,
    multi::{db::Db, postgres::Workspace},
    postgres::{Client, Transaction},
};
use rothcold_noise_protocol::v1::multi_agent::{Activity, Agent, Conversation, Entry, Origin};

fn schema(account: Uuid) -> String {
    format!("rothcold_ws_{}", account.simple())
}

// Restore the synthetic database to 011 before exercising an older upgrade path.
pub(super) fn revert_012(tx: &mut Transaction<'_>) -> TestResult {
    for row in tx.query("SELECT id FROM rothcold_host.accounts", &[])? {
        tx.batch_execute(&format!(
            "SET LOCAL search_path TO {}, pg_temp;
             DROP TABLE ma_knowledge,ma_avatars,ma_attachments,ma_title_jobs,ma_bindings,ma_handoffs,
                 ma_notices,ma_updates,ma_entries,ma_deliveries,ma_rounds,ma_participants,
                 ma_conversations,ma_agents,ma_state",
            schema(row.get(0))
        ))?;
    }
    tx.batch_execute(
        "DROP TABLE rothcold_host.ma_enabled,rothcold_host.ma_pairs,rothcold_host.ma_routes;
                      DELETE FROM rothcold_host.schema_version WHERE version=12",
    )?;
    Ok(())
}

fn accounts(db: &mut Client, store: &mut Store) -> TestResult<[Uuid; 2]> {
    store.create_account(USER, PASSWORD)?;
    let a = db
        .query_one("SELECT id FROM rothcold_host.accounts", &[])?
        .get(0);
    let b = seed_password_account(db, "second", a)?;
    let mut ids = [a, b];
    ids.sort();
    Ok(ids)
}

#[test]
fn migration_012_upgrades_a_007_site_and_preserves_its_original_device() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?;
    let ws = schema(owner.scope.account().as_uuid());
    let mut db = config.connect(NoTls)?;
    let mut tx = db.transaction()?;
    revert_012(&mut tx)?;
    tx.batch_execute(&format!("SET LOCAL search_path TO {ws}, pg_temp"))?;
    tx.batch_execute(super::knowledge::REVERT_TO_008)?;
    tx.batch_execute(
        "ALTER TABLE rothcold_host.device_routes DROP COLUMN last_active_at;
                      DELETE FROM rothcold_host.schema_version WHERE version>7",
    )?;
    tx.commit()?;
    store.migrate()?;
    store.prepare_multi_agent(true)?;
    let (device, _) = store.resume_native(&PIN, &owner.credential)?;
    assert_eq!(device.id, owner.device.id);
    assert!(
        db.query_one(
            &format!(
                "SELECT enabled=1 AND NOT EXISTS (SELECT FROM {ws}.ma_agents) FROM {ws}.ma_state"
            ),
            &[]
        )?
        .get::<_, bool>(0)
    );
    Ok(())
}

#[test]
fn migration_012_rolls_back_control_and_every_workspace_then_upgrades_once() -> TestResult {
    let (config, mut store) = database()?;
    let mut db = config.connect(NoTls)?;
    let [first, last] = accounts(&mut db, &mut store)?.map(schema);
    let mut tx = db.transaction()?;
    revert_012(&mut tx)?;
    tx.batch_execute(&format!(
        "CREATE TABLE {last}.ma_avatars (interrupted boolean)"
    ))?;
    tx.commit()?;
    assert_eq!(store.migrate(), Err(Error::Storage));
    let clean: bool = db.query_one(&format!(
        "SELECT (SELECT max(version) FROM rothcold_host.schema_version)=11
            AND to_regclass('rothcold_host.ma_routes') IS NULL AND to_regclass('rothcold_host.ma_enabled') IS NULL
            AND to_regclass('{first}.ma_state') IS NULL AND to_regclass('{last}.ma_state') IS NULL"
    ), &[])?.get(0);
    assert!(clean);
    db.batch_execute(&format!("DROP TABLE {last}.ma_avatars"))?;
    store.migrate()?;
    store.migrate()?;
    store.prepare_multi_agent(false)?;
    for ws in [first, last] {
        let ready: bool = db.query_one(&format!(
            "SELECT enabled=0 AND NOT EXISTS(SELECT FROM {ws}.ma_agents)
                AND NOT EXISTS(SELECT FROM {ws}.ma_bindings) AND NOT EXISTS(SELECT FROM {ws}.ma_attachments)
                AND to_regclass('{ws}.ma_routes') IS NULL AND to_regclass('{ws}.ma_pairs') IS NULL
                AND to_regclass('rothcold_host.ma_state') IS NULL FROM {ws}.ma_state"
        ), &[])?.get(0);
        assert!(ready);
    }
    Ok(())
}

#[test]
fn activation_is_atomic_idempotent_and_preserves_each_workspaces_history() -> TestResult {
    let (config, mut store) = database()?;
    let mut db = config.connect(NoTls)?;
    let ids = accounts(&mut db, &mut store)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?.scope;
    store.issue_integration(&owner)?;
    store.install_knowledge_schema()?;
    let libraries = store.ensure_agent_libraries()?;
    assert_eq!(libraries.len(), 1);
    let library = libraries[0].1.to_string();
    let chat = Uuid::new_v4();
    let file = Uuid::new_v4();
    let turns = [
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    ];
    for account in ids {
        let mut tx = db.transaction()?;
        tx.batch_execute(&format!(
            "SET LOCAL search_path TO {}, pg_temp",
            schema(account)
        ))?;
        tx.execute(
            "UPDATE host_identities SET name='Shared name' WHERE role='agent'",
            &[],
        )?;
        tx.execute(
            "INSERT INTO host_categories(id,name) VALUES ('test','Custom')",
            &[],
        )?;
        tx.execute("INSERT INTO host_threads(id,title,channel,original_channel,activity_seq) VALUES ($1,'Legacy','test','general',88)", &[&chat])?;
        tx.execute(
            "INSERT INTO host_turns(id,chat,text,state,answer,origin,sent_at,answered_at) VALUES
                    ($1,$6,$7,'answered','reply','start',NULL,NULL),
                    ($2,$6,'late','released','late answer','send',21,23),
                    ($3,$6,'','answered','push','push',NULL,24),
                    ($4,$6,'in flight','accepted',NULL,'send',25,NULL),
                    ($5,$6,'next','queued',NULL,'send',26,NULL)",
            &[
                &turns[0],
                &turns[1],
                &turns[2],
                &turns[3],
                &turns[4],
                &chat,
                &account.to_string(),
            ],
        )?;
        tx.execute("INSERT INTO host_updates(turn,id,kind,text,recorded_at) VALUES ($1,'step','progress','activity',NULL)", &[&turns[0]])?;
        tx.execute("INSERT INTO host_inbox(request,preview,unread) VALUES ($1,'reply',false),($2,'push',true),($3,'late',true)", &[&turns[0],&turns[2],&turns[1]])?;
        tx.execute(
            "INSERT INTO host_attachments(id,device,purpose,filename,mime,kind,size,turn,position)
                    VALUES ($1,$2,'turn','notes.txt','application/octet-stream','file',8,$3,0)",
            &[&file, &Uuid::new_v4(), &turns[0]],
        )?;
        tx.commit()?;
    }
    store.prepare_multi_agent(false)?;
    let last = schema(ids[1]);
    db.batch_execute(&format!(
        "ALTER TABLE {last}.ma_state ADD CONSTRAINT interrupted CHECK(enabled=0)"
    ))?;
    assert_eq!(store.prepare_multi_agent(true), Err(Error::Storage));
    for ws in ids.map(schema) {
        assert!(
            db.query_one(
                &format!(
                    "SELECT enabled=0 AND seq=0 AND NOT EXISTS (SELECT FROM {ws}.ma_agents)
                     AND NOT EXISTS(SELECT FROM rothcold_host.ma_enabled) FROM {ws}.ma_state"
                ),
                &[]
            )?
            .get::<_, bool>(0)
        );
    }
    db.batch_execute(&format!(
        "ALTER TABLE {last}.ma_state DROP CONSTRAINT interrupted"
    ))?;
    store.prepare_multi_agent(true)?;
    let restart = &mut Store::new(config.connect(NoTls)?);
    restart.migrate()?;
    assert!(matches!(
        restart.prepare_multi_agent(false),
        Err(Error::Conflict(_))
    ));
    restart.prepare_multi_agent(true)?;
    let mut agents = Vec::new();
    for account in ids {
        let mut tx = db.transaction()?;
        tx.batch_execute(&format!(
            "SET LOCAL search_path TO {}, pg_temp",
            schema(account)
        ))?;
        let agent: Agent = serde_json::from_str(tx.query_one("SELECT a.payload FROM ma_agents a JOIN ma_state s ON a.id=s.default_agent WHERE s.enabled=1", &[])?.get(0))?;
        assert_eq!(agent.display_name, "Shared name");
        assert_eq!(agent.about, "");
        assert_eq!(
            agent.backend.is_some(),
            account == owner.account().as_uuid()
        );
        assert!(!agent.online);
        let owned = (account == owner.account().as_uuid()).then_some(library.as_str());
        assert_eq!(agent.library.as_deref(), owned);
        assert_eq!(agent.knowledge_access, owned.map(|_| false));
        let linked: Option<String> = tx
            .query_opt(
                "SELECT library::text FROM ma_knowledge WHERE agent=$1 AND NOT access",
                &[&agent.id],
            )?
            .map(|r| r.get(0));
        assert_eq!(linked.as_deref(), owned);
        let thread: Conversation = serde_json::from_str(
            tx.query_one("SELECT payload FROM ma_conversations", &[])?
                .get(0),
        )?;
        assert_eq!(thread.id, chat.to_string());
        assert_eq!(thread.channel.as_deref(), Some("test"));
        assert_eq!(thread.activity_seq, "88");
        assert_eq!(thread.members, std::slice::from_ref(&agent.id));
        agents.push(agent.id);
        let mut workspace = Workspace::new(&mut tx, None);
        assert_eq!(
            workspace.query(
                "SELECT id FROM ma_rounds WHERE chat=? ORDER BY seq",
                &[&thread.id]
            )?,
            turns.map(|id| id.to_string())
        );
        assert_eq!(
            workspace.query(
                "SELECT id FROM ma_deliveries WHERE state IN ('queued','unknown') ORDER BY seq",
                &[]
            )?,
            [turns[3].to_string(), turns[4].to_string()]
        );
        assert_eq!(
            workspace.query("SELECT delivery FROM ma_notices ORDER BY seq", &[])?,
            [
                turns[0].to_string(),
                turns[2].to_string(),
                turns[1].to_string()
            ]
        );
        assert_eq!(
            workspace.query(
                "SELECT CAST(unread AS TEXT) FROM ma_notices ORDER BY seq",
                &[]
            )?,
            ["0", "1", "1"]
        );
        assert_eq!(
            workspace.query(
                "SELECT id::text FROM ma_attachments WHERE round_id=?",
                &[&turns[0].to_string()]
            )?,
            [file.to_string()]
        );
        let activity: Activity =
            serde_json::from_str(tx.query_one("SELECT payload FROM ma_updates", &[])?.get(0))?;
        assert_eq!(activity.at, None);
        let entries = tx
            .query("SELECT payload FROM ma_entries ORDER BY seq", &[])?
            .iter()
            .map(|row| serde_json::from_str::<Entry>(row.get(0)))
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(entries[0].text, account.to_string());
        assert_eq!(entries[0].at, None);
        assert_eq!(entries[0].attachments[0].id, file.to_string());
        assert!(
            entries
                .iter()
                .any(|item| item.text == "late answer" && item.at == Some(23))
        );
        assert_eq!(
            entries
                .iter()
                .filter(|item| item.round == turns[2].to_string())
                .count(),
            1
        );
        assert!(
            entries
                .iter()
                .any(|item| item.origin == Origin::Push && item.text == "push")
        );
        tx.rollback()?;
    }
    assert_ne!(agents[0], agents[1]);
    Ok(())
}

#[test]
fn fresh_workspace_uses_site_mode_and_fences_attachments_and_titles() -> TestResult {
    let (config, mut store) = database()?;
    store.prepare_multi_agent(true)?;
    assert!(matches!(
        store.prepare_multi_agent(false),
        Err(Error::Conflict(_))
    ));
    store.create_account(USER, PASSWORD)?;
    let first = store.login_native(&PIN, USER, PASSWORD, "owner")?;
    let second = store.login_native(&PIN, USER, PASSWORD, "other device")?;
    let mut db = config.connect(NoTls)?;
    let ws = schema(first.scope.account().as_uuid());
    db.batch_execute(&format!("SET search_path TO {ws}, pg_temp"))?;
    assert!(
        db.query_one(
            "SELECT enabled=1 AND NOT EXISTS(SELECT FROM ma_agents) FROM ma_state",
            &[]
        )?
        .get::<_, bool>(0)
    );
    let file = Uuid::new_v4();
    let avatar = Uuid::new_v4();
    for id in [file, avatar] {
        store.stage_attachment(
            &first.scope,
            id == avatar,
            Upload {
                id,
                filename: "fixture.png",
                mime: "image/png",
                kind: "image",
                size: 8,
            },
            || Ok(()),
        )?;
        assert_eq!(
            store.with_device_attachment(&second.scope, id, |_| Ok(())),
            Err(Error::Missing)
        );
    }
    let chat = Uuid::new_v4();
    let round = Uuid::new_v4().to_string();
    let files = [file.to_string()];
    let mut tx = db.transaction()?;
    let mut workspace = Workspace::new(&mut tx, Some(second.device.id.parse()?));
    assert!(matches!(
        workspace.attach(&chat.to_string(), &round, &files),
        Err(Error::Conflict(_))
    ));
    assert_eq!(
        workspace.check_avatar(&avatar.to_string()),
        Err(Error::Missing)
    );
    tx.rollback()?;
    let mut tx = db.transaction()?;
    let mut workspace = Workspace::new(&mut tx, Some(first.device.id.parse()?));
    let category = workspace.category("Test")?;
    assert!(matches!(
        workspace.category("test"),
        Err(Error::Conflict(_))
    ));
    let id = chat.to_string();
    workspace.create_thread(&id, &category, "Opening")?;
    assert_eq!(workspace.thread(&id)?, ("Opening".into(), category, false));
    workspace.execute(
        "INSERT INTO ma_conversations(id,seq,payload) VALUES (?,CAST(? AS BIGINT),'{}')",
        &[&id, "1"],
    )?;
    workspace.execute(
        "INSERT INTO ma_rounds(id,chat,seq,root,depth,payload) VALUES (?,?,2,?,0,'{}')",
        &[&round, &id, &round],
    )?;
    workspace.execute(
        "INSERT INTO ma_agents(id,seq,generation,payload) VALUES ('a',3,'1','{}')",
        &[],
    )?;
    workspace.execute("INSERT INTO ma_title_jobs(chat,agent,generation,job,opener,original_title) VALUES (?,'a','1','j','opening','Opening')", &[&id])?;
    workspace.check_avatar(&avatar.to_string())?;
    assert_eq!(workspace.attach(&id, &round, &files)?[0].id, files[0]);
    assert!(matches!(
        workspace.attach(&id, &round, &files),
        Err(Error::Conflict(_))
    ));
    tx.commit()?;
    for id in [file, avatar] {
        store.with_device_attachment(&second.scope, id, |_| Ok(()))?;
    }
    store.directory(
        &first.scope,
        DirectoryCommand::RenameThread {
            id: chat,
            title: "Opening",
        },
    )?;
    assert!(db.query_opt("SELECT FROM ma_title_jobs", &[])?.is_none());
    Ok(())
}
