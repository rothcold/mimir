//! Account-scoped PostgreSQL persistence. Call from a blocking worker, not an async reactor.
use postgres::{Client, Transaction};
use ring::rand::{SecureRandom, SystemRandom};
use uuid::Uuid;

mod auth;
mod deletion;
mod delivery;
mod directory;
mod files;
mod history;
mod inbox;
mod integration;
pub mod knowledge;
pub mod multi;
pub mod onboarding;
pub mod pairing;
mod profile;
mod workspaces;
pub use auth::{BrowserProof, DeviceScope, NativeLogin};
pub use delivery::{Claim, Enqueue, IntegrationPoll, Receipt, TitleJob};
pub use directory::{DirectoryCommand, DirectoryResult, WORKSPACE_PAGE_SIZE};
pub use files::Upload;
pub use history::{HistoryChanges, LatestHistory, WindowTurn};
pub use integration::{Integration, IntegrationStatus};
pub use postgres;
pub use profile::{ProfileRequest, ProfileSyncStart};
pub use workspaces::AccountId;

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
    onboarding: bool,
    pairing: bool,
    knowledge: bool,
}

impl Store {
    /// Private readiness probe on the service's actual connection, without account data or writes.
    pub fn ready(&mut self) -> Result<bool> {
        self.control(|tx| {
            tx.batch_execute("SET LOCAL statement_timeout = '750ms'")?;
            Ok(tx.query_one("SELECT NOT pg_is_in_recovery() AND NOT current_setting('transaction_read_only')::boolean AND EXISTS (SELECT FROM rothcold_host.schema_version)", &[])?.try_get(0)?)
        })
    }

    /// The caller supplies a connection to the dedicated workspace database (including TLS policy).
    /// This does not implicitly migrate or interrupt delivery.
    pub fn new(client: Client) -> Self {
        Self {
            client,
            onboarding: false,
            pairing: false,
            knowledge: false,
        }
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
