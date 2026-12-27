use super::{
    TestResult,
    host_pg_schema::{install_legacy, seed_password_account},
};

#[test]
fn ownerless_legacy_workspaces_fail_closed_and_migration_rolls_back() -> TestResult {
    let config = super::new_database()?;
    let mut db = config.connect(rothcold_host_store::postgres::NoTls)?;
    let mut tx = db.transaction()?;
    install_legacy(&mut tx, 6)?;
    tx.execute("INSERT INTO host_threads(id,channel,original_channel,title) VALUES($1,'general','general','unowned fixture')", &[&uuid::Uuid::new_v4()])?;
    tx.commit()?;
    let mut store =
        rothcold_host_store::Store::new(config.connect(rothcold_host_store::postgres::NoTls)?);
    assert_eq!(
        store.migrate(),
        Err(rothcold_host_store::Error::Conflict(
            "Legacy hosted database requires exactly one owner"
        ))
    );
    assert!(
        !db.query_one("SELECT to_regnamespace('rothcold_host') IS NOT NULL", &[])?
            .get::<_, bool>(0)
    );
    assert_eq!(
        db.query_one("SELECT count(*) FROM public.host_threads", &[])?
            .get::<_, i64>(0),
        1
    );
    assert!(store.create_account(super::USER, super::PASSWORD).is_err());
    Ok(())
}

#[test]
fn m2_migration_preserves_password_pinned_sessions_grant_files_and_late_final() -> TestResult {
    use super::{PASSWORD, PIN, USER, database};
    use rothcold_host_store::{Enqueue, Error, HistoryChanges, Store, Upload, postgres::NoTls};
    use uuid::Uuid;

    // Produce real, synthetic old verifiers and a correlated claim, then install exactly schema 006.
    let (mut config, mut source) = database()?;
    source.create_account(USER, PASSWORD)?;
    let owner = source.login_native(&PIN, USER, PASSWORD, "migrated device")?;
    let revoked = source.login_native(&PIN, USER, PASSWORD, "revoked before upgrade")?;
    source.revoke_device(&owner.scope, revoked.device.id.parse()?)?;
    let turn = Uuid::new_v4();
    let attachment = Uuid::new_v4();
    source.stage_attachment(
        &owner.scope,
        false,
        Upload {
            id: attachment,
            filename: "fixture.txt",
            mime: "application/octet-stream",
            kind: "file",
            size: 8,
        },
        || Ok(()),
    )?;
    let receipt = source.enqueue(
        &owner.scope,
        Enqueue::Start { channel: "general" },
        turn,
        "M2 fixture text",
        &[attachment],
    )?;
    let cursor = source
        .latest_history(&owner.scope, receipt.chat, None)?
        .since;
    let token = source.issue_integration(&owner.scope)?;
    let handle = source.connect_integration(&token, false)?;
    let claim = source.authenticate_integration(&token, &handle)?;
    let reserved = source.claim(&claim)?.ok_or("missing source claim")?;
    source.admit(&claim, receipt.chat, turn, reserved.claim_id, true)?;
    let schema = format!("rothcold_ws_{}", owner.scope.account().as_uuid().simple());
    drop(source);
    let mut to = config.connect(NoTls)?;
    let mut tx = to.transaction()?;
    tx.batch_execute("DROP TABLE public.host_schema")?;
    install_legacy(&mut tx, 6)?;
    tx.batch_execute(&format!("
        INSERT INTO public.host_account(singleton,username,salt,verifier,epoch)
            SELECT singleton,username,salt,verifier,epoch FROM {schema}.host_account;
        UPDATE public.host_workspace w SET cursor_key=source.cursor_key FROM {schema}.host_workspace source WHERE w.id;
        INSERT INTO public.host_devices (id,pin,connector,verifier,name,created_at,expires_at)
            SELECT id,pin,connector,verifier,name,created_at,expires_at FROM {schema}.host_devices;
        UPDATE public.host_integration i SET generation=s.generation,epoch=s.epoch,verifier=s.verifier,
            connection=s.connection,last_seen=s.last_seen,consumer_seen=s.consumer_seen FROM {schema}.host_integration s WHERE i.singleton;
        INSERT INTO public.host_threads (id,channel,original_channel,title)
            SELECT id,channel,original_channel,title FROM {schema}.host_threads;
        INSERT INTO public.host_turns (id,chat,text,state,origin,origin_channel,claim_id,claim_generation,claim_epoch,claim_handle,sent_at,revision)
            SELECT id,chat,text,state,origin,origin_channel,claim_id,claim_generation,claim_epoch,claim_handle,sent_at,revision FROM {schema}.host_turns;
        INSERT INTO public.host_attachments (id,device,purpose,filename,mime,kind,size,turn,position)
            SELECT id,device,purpose,filename,mime,kind,size,turn,position FROM {schema}.host_attachments;
        SELECT setval('public.host_revision', (SELECT last_value FROM {schema}.host_revision));
        DROP SCHEMA {schema} CASCADE;
        DROP SCHEMA rothcold_host CASCADE;
    "))?;
    tx.commit()?;
    to.batch_execute("CREATE SCHEMA misleading; CREATE TABLE misleading.host_account (name text)")?;
    config.options("-c search_path=misleading,public");
    let mut store = Store::new(config.connect(NoTls)?);
    store.migrate()?;
    assert_m2_schema_guard(&mut to)?;
    let (device, scope) = store.resume_native(&PIN, &owner.credential)?;
    assert_eq!(device.id, owner.device.id);
    assert_eq!(store.legacy_file_account()?, Some(scope.account()));
    assert!(matches!(
        store.resume_native(&[0; 32], &owner.credential),
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        store.resume_native(&PIN, &revoked.credential),
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        store.history_changes(&scope, receipt.chat, &cursor)?,
        HistoryChanges::HistoryChanges { .. }
    ));
    let second = store.login_native(&PIN, USER, PASSWORD, "new device after M2 migration")?;
    assert_eq!(second.scope.account(), scope.account());
    let live = store.authenticate_integration(&token, &handle)?;
    assert_eq!(
        store.with_wire_attachment(&live, turn, attachment, |file| Ok(file.id))?,
        attachment.to_string()
    );
    store.recover_after_restart()?;
    assert_eq!(store.check_integration(&live), Err(Error::Unauthorized));
    assert!(store.final_claim(&token, &handle, receipt.chat, turn, "migrated late final")?);
    assert_eq!(store.inbox(&scope, 0, 10)?.len(), 1);
    assert_eq!(
        store.history(&second.scope, receipt.chat, 0)?[0]
            .1
            .answer
            .as_deref(),
        Some("migrated late final")
    );
    let other = seed_password_account(&mut to, "new M3 owner", scope.account().as_uuid())?;
    let new_owner = store.login_native(&PIN, "new M3 owner", PASSWORD, "new M3 device")?;
    assert_eq!(new_owner.scope.account().as_uuid(), other);
    assert!(!store.integration_status(&new_owner.scope)?.bound);
    assert!(matches!(
        store.history(&new_owner.scope, receipt.chat, 0),
        Err(Error::Missing)
    ));
    assert!(store.inbox(&new_owner.scope, 0, 10)?.is_empty());
    store.prepare_multi_agent(true)?;
    let migrated = format!("rothcold_ws_{}", scope.account().as_uuid().simple());
    let imported: bool = to
        .query_one(
            &format!(
                "SELECT EXISTS (SELECT FROM {migrated}.ma_attachments WHERE id=$1 AND round_id=$2)
             AND EXISTS (SELECT FROM {migrated}.ma_notices WHERE delivery=$2 AND unread=1)"
            ),
            &[&attachment, &turn.to_string()],
        )?
        .get(0);
    assert!(imported);
    Ok(())
}

#[test]
fn fresh_v7_database_has_an_m2_downgrade_guard() -> TestResult {
    let (config, _) = super::database()?;
    let mut db = config.connect(rothcold_host_store::postgres::NoTls)?;
    assert_m2_schema_guard(&mut db)
}

fn assert_m2_schema_guard(db: &mut rothcold_host_store::postgres::Client) -> TestResult {
    let mut tx = db.transaction()?;
    // The unchanged v6 preflight reaches its upper-bound rejection before business DDL.
    tx.query_one("SELECT pg_advisory_xact_lock(41351329266232508)", &[])?;
    tx.batch_execute("CREATE TABLE IF NOT EXISTS host_schema (version integer PRIMARY KEY)")?;
    let current = tx
        .query_one("SELECT COALESCE(max(version),0) FROM host_schema", &[])?
        .get::<_, i32>(0);
    assert_eq!(current, 7);
    tx.rollback()?;
    assert!(
        !db.query_one(
            "SELECT to_regclass('public.host_workspace') IS NOT NULL",
            &[]
        )?
        .get::<_, bool>(0)
    );
    assert!(
        !db.query_one("SELECT to_regclass('public.host_account') IS NOT NULL", &[])?
            .get::<_, bool>(0)
    );
    Ok(())
}
