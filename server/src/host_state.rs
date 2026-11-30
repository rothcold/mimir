use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use rothcold_host_store::Error as HostedError;
use rothcold_host_store::{Store, postgres};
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
