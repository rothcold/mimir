use rothcold_host_store::postgres;

pub fn install_legacy(
    tx: &mut postgres::Transaction<'_>,
    through: usize,
) -> Result<(), postgres::Error> {
    tx.batch_execute("CREATE TABLE host_schema (version integer PRIMARY KEY)")?;
    for (index, sql) in [
        include_str!("../../server/host-store/migrations/001_identity.sql"),
        include_str!("../../server/host-store/migrations/002_workspace.sql"),
        include_str!("../../server/host-store/migrations/003_profile.sql"),
        include_str!("../../server/host-store/migrations/004_claim_origin.sql"),
        include_str!("../../server/host-store/migrations/005_released_final.sql"),
        include_str!("../../server/host-store/migrations/006_message_times.sql"),
    ]
    .iter()
    .enumerate()
    .take(through)
    {
        tx.batch_execute(sql)?;
        tx.execute(
            "INSERT INTO host_schema VALUES ($1)",
            &[&(index as i32 + 1)],
        )?;
    }
    Ok(())
}

/// Test-only second account in the namespace selected by the real runtime's credential routes.
pub fn seed_password_account(
    db: &mut postgres::Client,
    username: &str,
    source: uuid::Uuid,
) -> Result<uuid::Uuid, postgres::Error> {
    let source = source.simple();
    let id = uuid::Uuid::new_v4();
    let target = format!("rothcold_ws_{}", id.simple());
    let mut tx = db.transaction()?;
    tx.execute(
        "INSERT INTO rothcold_host.accounts (id,username) VALUES ($1,$2)",
        &[&id, &username],
    )?;
    tx.batch_execute(&format!(
        "CREATE SCHEMA {target}; SET LOCAL search_path TO {target}, pg_temp"
    ))?;
    install_legacy(&mut tx, 6)?;
    tx.batch_execute(
        "ALTER TABLE host_workspace ADD COLUMN account_id uuid; DROP TABLE host_schema",
    )?;
    tx.execute("UPDATE host_workspace SET account_id=$1 WHERE id", &[&id])?;
    tx.batch_execute("ALTER TABLE host_workspace ALTER COLUMN account_id SET NOT NULL")?;
    tx.batch_execute(include_str!(
        "../../server/host-store/migrations/009_knowledge.sql"
    ))?;
    tx.batch_execute(include_str!(
        "../../server/host-store/migrations/010_knowledge_git_names.sql"
    ))?;
    tx.batch_execute("ALTER TABLE host_knowledge_libraries ALTER COLUMN git_name SET NOT NULL")?;
    tx.batch_execute(include_str!(
        "../../server/host-store/migrations/011_thread_activity.sql"
    ))?;
    tx.batch_execute(rothcold_host_store::multi::db::SCHEMA)?;
    tx.batch_execute(rothcold_host_store::multi::db::BINDINGS)?;
    tx.batch_execute(include_str!(
        "../../server/host-store/migrations/012_multi_agent.sql"
    ))?;
    tx.batch_execute(rothcold_host_store::knowledge::multi::SCHEMA)?;
    tx.execute(
        "UPDATE ma_state SET enabled=1 WHERE EXISTS(SELECT FROM rothcold_host.ma_enabled)",
        &[],
    )?;
    tx.execute(&format!("INSERT INTO host_account(singleton,username,salt,verifier) SELECT true,$1,salt,verifier FROM rothcold_ws_{source}.host_account"), &[&username])?;
    tx.commit()?;
    Ok(id)
}
