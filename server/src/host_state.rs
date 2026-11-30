use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use rothcold_host_store::Error as HostedError;
use rothcold_host_store::{DeviceScope, Integration, Store, postgres};
use rothcold_noise_protocol::v1::{ApprovalChoice, SlashCatalog, TurnUpdate};
use std::{sync::Arc, time::Instant};
use uuid::Uuid;

mod approvals;
pub(crate) use approvals::ApprovalCard;
use approvals::{ApprovalDecision, Approvals};
use tokio::sync::{mpsc, oneshot};

const WORKSPACE_QUEUE: usize = 16;

type Operation = Box<dyn FnOnce(&mut HostedStore) + Send>;

/// Hosted operations from both listeners share this serial, bounded executor.
#[derive(Clone)]
pub struct HostedState {
    queue: mpsc::Sender<Operation>,
}

pub struct HostedStore {
    store: Store,
    data_dir: PathBuf,
    attachment_dir: PathBuf,
    catalog: Option<(Instant, Integration, SlashCatalog)>,
    approvals: Approvals,
}

impl HostedState {
    pub async fn open(dsn: String, data_dir: PathBuf) -> Result<Self, HostedError> {
        let (queue, mut jobs) = mpsc::channel::<Operation>(WORKSPACE_QUEUE);
        let (ready, initialized) = oneshot::channel();
        std::thread::Builder::new()
            .name("hosted-workspace".into())
            .spawn(move || {
                let initialized: Result<HostedStore, HostedError> = (|| {
                    prepare_directory(&data_dir)?;
                    let attachment_dir = data_dir.join("attachments");
                    prepare_directory(&attachment_dir)?;
                    let mut store = open_database(&dsn)?;
                    store.recover_after_restart()?;
                    Ok(HostedStore {
                        store,
                        data_dir,
                        attachment_dir,
                        catalog: None,
                        approvals: Approvals::default(),
                    })
                })();
                let mut host = match initialized {
                    Ok(host) => host,
                    Err(err) => {
                        let _ = ready.send(Err(err));
                        return;
                    }
                };
                if ready.send(Ok(())).is_err() {
                    return;
                }
                while let Some(job) = jobs.blocking_recv() {
                    job(&mut host);
                }
            })
            .map_err(|_| HostedError::Storage)?;
        initialized.await.map_err(|_| HostedError::Storage)??;
        Ok(Self { queue })
    }

    pub async fn run<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut HostedStore) -> Result<T, HostedError> + Send + 'static,
    ) -> Result<T, HostedError> {
        let (reply, result) = oneshot::channel();
        self.queue
            .try_send(Box::new(move |host| {
                let _ = reply.send(operation(host));
            }))
            .map_err(|err| match err {
                mpsc::error::TrySendError::Full(_) => HostedError::Limit,
                mpsc::error::TrySendError::Closed(_) => HostedError::Storage,
            })?;
        result.await.map_err(|_| HostedError::Storage)?
    }
}

impl HostedStore {
    pub fn store(&mut self) -> &mut Store {
        &mut self.store
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn store_and_data_dir(&mut self) -> (&mut Store, &Path) {
        (&mut self.store, &self.data_dir)
    }

    pub fn attachment_dir(&self) -> &Path {
        &self.attachment_dir
    }

    pub fn store_and_attachment_dir(&mut self) -> (&mut Store, &Path) {
        (&mut self.store, &self.attachment_dir)
    }

    pub fn issue_integration(&mut self, scope: &DeviceScope) -> Result<String, HostedError> {
        let token = self.store.issue_integration(scope)?;
        self.reset_consumer();
        Ok(token)
    }

    pub fn revoke_integration(&mut self, scope: &DeviceScope) -> Result<(), HostedError> {
        self.store.revoke_integration(scope)?;
        self.reset_consumer();
        Ok(())
    }

    pub fn slash_catalog(
        &mut self,
        scope: &DeviceScope,
    ) -> Result<Option<SlashCatalog>, HostedError> {
        self.store.check_device(scope)?;
        let Some((published, integration, catalog)) = &self.catalog else {
            return Ok(None);
        };
        if published.elapsed() >= Duration::from_secs(30) {
            self.clear_catalog();
            return Ok(None);
        }
        match self.store.check_integration(integration) {
            Ok(()) => Ok(Some(SlashCatalog {
                commands: catalog.commands.clone(),
                skills: catalog.skills.clone(),
            })),
            Err(HostedError::Unauthorized) => {
                self.clear_catalog();
                Ok(None)
            }
            Err(err) => Err(err),
        }
    }

    pub fn decide_approval(
        &mut self,
        owner: Arc<DeviceScope>,
        chat: Uuid,
        id: &str,
        choice: ApprovalChoice,
    ) -> Result<(), HostedError> {
        self.approvals
            .decide(&mut self.store, owner, chat, id, choice)
    }

    pub fn live_approvals(
        &mut self,
        owner: &DeviceScope,
        chat: Uuid,
        turn: Uuid,
    ) -> Result<Vec<TurnUpdate>, HostedError> {
        self.approvals.current(&mut self.store, owner, chat, turn)
    }

    pub(crate) fn poll_approvals(
        &mut self,
        integration: &Integration,
        cards: Vec<ApprovalCard>,
    ) -> Result<Option<ApprovalDecision>, HostedError> {
        self.approvals.poll(&mut self.store, integration, cards)
    }

    pub(crate) fn reset_consumer(&mut self) {
        self.clear_catalog();
        self.approvals = Approvals::default();
    }

    fn clear_catalog(&mut self) {
        self.catalog = None;
    }

    pub(crate) fn publish_catalog(
        &mut self,
        integration: Integration,
        mut catalog: Option<SlashCatalog>,
    ) -> Result<(), HostedError> {
        fn names(values: &mut Vec<String>, limit: usize) -> Result<(), HostedError> {
            if values.len() > limit
                || values.iter().any(|v| {
                    v.is_empty()
                        || v.len() > 64
                        || !v.bytes().all(|b| {
                            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_')
                        })
                })
            {
                return Err(HostedError::Invalid("Invalid slash catalog"));
            }
            values.sort_unstable();
            values.dedup();
            Ok(())
        }
        self.store.check_integration(&integration)?;
        if let Some(catalog) = &mut catalog {
            names(&mut catalog.commands, 128)?;
            names(&mut catalog.skills, 256)?;
            catalog
                .skills
                .retain(|name| catalog.commands.binary_search(name).is_err());
        }
        self.catalog = catalog.map(|value| (Instant::now(), integration, value));
        Ok(())
    }
}

/// For local account administration only; call outside a Tokio reactor.
/// Opening for administration must not interrupt the running consumer.
pub fn open_database(dsn: &str) -> Result<Store, HostedError> {
    let mut config: postgres::Config = dsn.parse().map_err(|_| HostedError::Storage)?;
    config.connect_timeout(Duration::from_secs(5));
    let mut store = Store::new(config.connect(postgres::NoTls)?);
    store.migrate()?;
    Ok(store)
}

fn prepare_directory(path: &Path) -> Result<(), HostedError> {
    match DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => (),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(_) => return Err(HostedError::Storage),
    }
    let dir = fs::symlink_metadata(path).map_err(|_| HostedError::Storage)?;
    if !dir.is_dir()
        || dir.uid() != rustix::process::geteuid().as_raw()
        || dir.permissions().mode() & 0o077 != 0
    {
        return Err(HostedError::Invalid(
            "Hosted data directory must be private",
        ));
    }
    Ok(())
}
