//! Single-workspace PostgreSQL persistence. Call from a blocking worker, not an async reactor.
use postgres::{Client, Transaction};
use ring::rand::{SecureRandom, SystemRandom};
use uuid::Uuid;

mod auth;
mod delivery;
mod directory;
mod files;
mod history;
mod inbox;
mod integration;
pub mod onboarding;
mod profile;
pub use auth::{BrowserProof, DeviceScope, NativeLogin};
pub use delivery::{Claim, Enqueue, Receipt, TitleJob};
pub use directory::{DirectoryCommand, DirectoryResult};
pub use files::Upload;
pub use history::{HistoryChanges, LatestHistory, WindowTurn};
pub use integration::{Integration, IntegrationStatus};
pub use postgres;
pub use profile::{ProfileRequest, ProfileSyncStart};

pub type Result<T> = std::result::Result<T, Error>;

// Deliberately omit detailed database errors: even routine diagnostics can contain private values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Unauthorized,
    Invalid(&'static str),
    Missing,
    Conflict(&'static str),
    Limit,
    RateLimited,
    Storage,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(m) | Self::Conflict(m) => f.write_str(m),
            e => write!(f, "{e:?}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<postgres::Error> for Error {
    fn from(_: postgres::Error) -> Self {
        Self::Storage
    }
}

pub struct Store {
    client: Client,
}

impl Store {
    /// The caller supplies a connection to the dedicated workspace database (including TLS policy).
    /// This does not implicitly migrate or interrupt delivery.
    pub fn new(client: Client) -> Self {
        Self { client }
    }

    pub fn migrate(&mut self) -> Result<()> {
        let mut tx = self.client.transaction()?;
        tx.query_one("SELECT pg_advisory_xact_lock(41351329266232508)", &[])?;
        tx.batch_execute("CREATE TABLE IF NOT EXISTS host_schema (version integer PRIMARY KEY)")?;
        let current: i32 = tx
            .query_one("SELECT COALESCE(max(version),0) FROM host_schema", &[])?
            .get(0);
        let migrations = &[
            include_str!("../migrations/001_identity.sql"),
            include_str!("../migrations/002_workspace.sql"),
            include_str!("../migrations/003_profile.sql"),
            include_str!("../migrations/004_claim_origin.sql"),
            include_str!("../migrations/005_released_final.sql"),
            include_str!("../migrations/006_message_times.sql"),
        ];
        if current < 0 || current as usize > migrations.len() {
            return Err(Error::Conflict("Unsupported hosted database schema"));
        }
        for (i, sql) in migrations.iter().enumerate().skip(current as usize) {
            tx.batch_execute(sql)?;
            tx.execute("INSERT INTO host_schema VALUES ($1)", &[&(i as i32 + 1)])?;
        }
        tx.commit()?;
        Ok(())
    }

    // The singleton lock defines the revocation/commit boundary and orders workspace revisions.
    fn transaction<T>(&mut self, f: impl FnOnce(&mut Transaction<'_>) -> Result<T>) -> Result<T> {
        let mut tx = self.client.transaction()?;
        tx.query_one("SELECT id FROM host_workspace WHERE id FOR UPDATE", &[])?;
        let value = f(&mut tx)?;
        tx.commit()?;
        Ok(value)
    }
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| Error::Storage)?;
    Ok(bytes)
}

pub(crate) fn new_id() -> Result<Uuid> {
    Ok(uuid::Builder::from_random_bytes(random()?).into_uuid())
}

fn interrupt(tx: &mut Transaction<'_>) -> Result<()> {
    tx.execute("UPDATE host_turns SET state='unknown',revision=nextval('host_revision') WHERE state IN ('reserved','accepted')", &[])?;
    tx.execute(
        "UPDATE host_title_jobs SET state='done' WHERE state='claimed'",
        &[],
    )?;
    Ok(())
}

fn limit(value: u16) -> i64 {
    i64::from(value.clamp(1, 128))
}
