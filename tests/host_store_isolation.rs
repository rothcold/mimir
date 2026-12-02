use super::TestResult;
use rothcold_host_store::postgres::Transaction;

pub(super) fn install_legacy(tx: &mut Transaction<'_>, through: usize) -> TestResult {
    tx.batch_execute("CREATE TABLE host_schema (version integer PRIMARY KEY)")?;
    for (index, sql) in [
        include_str!("../server/host-store/migrations/001_identity.sql"),
        include_str!("../server/host-store/migrations/002_workspace.sql"),
        include_str!("../server/host-store/migrations/003_profile.sql"),
        include_str!("../server/host-store/migrations/004_claim_origin.sql"),
        include_str!("../server/host-store/migrations/005_released_final.sql"),
        include_str!("../server/host-store/migrations/006_message_times.sql"),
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
