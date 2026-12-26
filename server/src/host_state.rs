use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use rothcold_host_store::Error as HostedError;
use rothcold_host_store::{AccountId, DeviceScope, Integration, IntegrationPoll, Store, postgres};
use rothcold_noise_protocol::v1::{ApprovalChoice, SlashCatalog, TurnUpdate};
use std::{collections::HashMap, sync::Arc, time::Instant};
use uuid::Uuid;

mod approvals;
mod ledger;
pub(crate) use approvals::ApprovalCard;
use approvals::{ApprovalDecision, Approvals, MAX_LIVE_CARDS};
use ledger::DeletionLedger;
use tokio::sync::{mpsc, oneshot};

const WORKSPACE_QUEUE: usize = 16;
const PAIRING_QUEUE: usize = 1;
const LIVE_WORKSPACES: usize = 128;
const CATALOG_LIFETIME: Duration = Duration::from_secs(30);

type Operation<T> = Box<dyn FnOnce(&mut T) + Send>;

/// Authenticated operations share a serial workspace executor; public pairing has its own.
#[derive(Clone)]
pub struct HostedState {
    queue: mpsc::Sender<Operation<HostedStore>>,
    pairing_queue: Option<mpsc::Sender<Operation<Store>>>,
    pairing_origin: Option<Arc<str>>,
    account_deletion: bool,
    knowledge: Option<Arc<crate::knowledge::runtime::Knowledge>>,
}

pub struct HostedStore {
    store: Store,
    data_dir: PathBuf,
    legacy_file_account: Option<AccountId>,
    ledger: Option<DeletionLedger>,
    catalogs: HashMap<AccountId, (Instant, Integration, SlashCatalog)>,
    approvals: HashMap<AccountId, Approvals>,
}

pub(crate) enum DeliveryPoll {
    Approval(ApprovalDecision),
    Durable(IntegrationPoll),
}

impl HostedState {
    pub async fn open(dsn: String, data_dir: PathBuf) -> Result<Self, HostedError> {
        Self::open_with_pairing(dsn, data_dir, None, None).await
    }

    /// With a deletion ledger path, accounts listed there are deleted again before serving,
    /// and owners can delete their accounts.
    pub async fn open_with_pairing(
        dsn: String,
        data_dir: PathBuf,
        pairing_origin: Option<String>,
        deletion_ledger: Option<PathBuf>,
    ) -> Result<Self, HostedError> {
        Self::open_inner(dsn, data_dir, pairing_origin, deletion_ledger, true).await
    }

    /// Restore requires the independent ledger, even when it contains no deletions.
    pub async fn open_for_restore(
        dsn: String,
        data_dir: PathBuf,
        ledger: PathBuf,
    ) -> Result<Self, HostedError> {
        Self::open_inner(dsn, data_dir, None, Some(ledger), false).await
    }

    async fn open_inner(
        dsn: String,
        data_dir: PathBuf,
        pairing_origin: Option<String>,
        deletion_ledger: Option<PathBuf>,
        allow_new_ledger: bool,
    ) -> Result<Self, HostedError> {
        let account_deletion = deletion_ledger.is_some();
        let pairing_dsn = pairing_origin.as_ref().map(|_| dsn.clone());
        let pairing_enabled = pairing_dsn.is_some();
        let (queue, mut jobs) = mpsc::channel::<Operation<HostedStore>>(WORKSPACE_QUEUE);
        let (ready, initialized) = oneshot::channel();
        std::thread::Builder::new()
            .name("hosted-workspace".into())
            .spawn(move || {
                let initialized: Result<HostedStore, HostedError> = (|| {
                    prepare_directory(&data_dir)?;
                    let mut store = open_database(&dsn)?;
                    store.install_onboarding_schema()?;
                    if pairing_enabled {
                        store.install_pairing_schema()?;
                    }
                    let legacy_file_account = store.legacy_file_account()?;
                    let mut host = HostedStore {
                        store,
                        data_dir,
                        legacy_file_account,
                        ledger: None,
                        catalogs: HashMap::new(),
                        approvals: HashMap::new(),
                    };
                    if let Some(path) = deletion_ledger {
                        host.open_ledger(&path, allow_new_ledger)?;
                    }
                    host.store
                        .prepare_multi_agent(rothcold_host_store::multi::enabled())?;
                    host.store.recover_after_restart()?;
                    Ok(host)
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
        let pairing_queue = match pairing_dsn {
            Some(dsn) => Some(open_pairing_worker(dsn).await?),
            None => None,
        };
        Ok(Self {
            queue,
            pairing_queue,
            pairing_origin: pairing_origin.map(Arc::from),
            account_deletion,
            knowledge: None,
        })
    }

    pub fn pairing_origin(&self) -> Option<&str> {
        self.pairing_origin.as_deref()
    }

    pub fn account_deletion(&self) -> bool {
        self.account_deletion
    }

    /// The knowledge base, only when the operator enabled it on this isolated Hosted service.
    pub fn knowledge(&self) -> Option<&Arc<crate::knowledge::runtime::Knowledge>> {
        self.knowledge.as_ref()
    }

    /// Installs the key schema and runs the first-upgrade steps in order before the capability
    /// is advertised: global libraries, Agent libraries for valid grants (repositories
    /// included), then key requests. Every step is rerunnable.
    pub async fn enable_knowledge(
        &mut self,
        knowledge: crate::knowledge::runtime::Knowledge,
    ) -> Result<(), HostedError> {
        self.run(|host| host.store.install_knowledge_schema())
            .await?;
        let libraries = self
            .run(|host| host.store.ensure_global_libraries())
            .await?;
        // Step 2: an Agent library for every still-valid grant; step 3 only after both exist.
        let agents = self.run(|host| host.store.ensure_agent_libraries()).await?;
        for (account, library) in libraries.into_iter().chain(agents) {
            knowledge
                .repo(account.as_uuid(), library)
                .init()
                .await
                .map_err(|_| HostedError::Storage)?;
        }
        self.run(|host| host.store.request_initial_agent_keys())
            .await?;
        let knowledge = Arc::new(knowledge);
        self.knowledge = Some(knowledge.clone());
        // Links are derived: mark them rebuilding (reads report not_ready), then rebuild from
        // each formal commit. Cleanup of knowledge attachments runs hourly.
        let libraries = self
            .run(|host| host.store.invalidate_knowledge_links())
            .await?;
        let state = self.clone();
        tokio::spawn(async move {
            for (account, library) in libraries {
                crate::knowledge::runtime::refresh_links(&state, &knowledge, account, library)
                    .await;
            }
            let mut hourly = tokio::time::interval(Duration::from_secs(3600));
            loop {
                hourly.tick().await;
                let _ = state.run(|host| host.purge_knowledge_attachments()).await;
            }
        });
        Ok(())
    }

    pub async fn run<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut HostedStore) -> Result<T, HostedError> + Send + 'static,
    ) -> Result<T, HostedError> {
        submit(&self.queue, operation).await
    }

    pub(crate) async fn run_public_pairing<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Store) -> Result<T, HostedError> + Send + 'static,
    ) -> Result<T, HostedError> {
        submit(
            self.pairing_queue
                .as_ref()
                .ok_or(HostedError::Unauthorized)?,
            operation,
        )
        .await
    }
}

async fn submit<W, T: Send + 'static>(
    queue: &mpsc::Sender<Operation<W>>,
    operation: impl FnOnce(&mut W) -> Result<T, HostedError> + Send + 'static,
) -> Result<T, HostedError> {
    let (reply, result) = oneshot::channel();
    queue
        .try_send(Box::new(move |worker| {
            let _ = reply.send(operation(worker));
        }))
        .map_err(|err| match err {
            mpsc::error::TrySendError::Full(_) => HostedError::Limit,
            mpsc::error::TrySendError::Closed(_) => HostedError::Storage,
        })?;
    result.await.map_err(|_| HostedError::Storage)?
}

async fn open_pairing_worker(dsn: String) -> Result<mpsc::Sender<Operation<Store>>, HostedError> {
    let (queue, mut jobs) = mpsc::channel::<Operation<Store>>(PAIRING_QUEUE);
    let (ready, initialized) = oneshot::channel();
    std::thread::Builder::new()
        .name("hosted-public-pairing".into())
        .spawn(move || {
            let initialize = || {
                let mut config = database_config(&dsn)?;
                config.application_name("rothcold-public-pairing");
                let mut client = config.connect(postgres::NoTls)?;
                client.batch_execute("SET lock_timeout='100ms'; SET statement_timeout='500ms'")?;
                let mut store = Store::new(client);
                store.install_pairing_schema()?;
                Ok::<_, HostedError>(store)
            };
            match initialize() {
                Ok(mut store) => {
                    if ready.send(Ok(())).is_ok() {
                        while let Some(job) = jobs.blocking_recv() {
                            job(&mut store);
                        }
                    }
                }
                Err(err) => {
                    let _ = ready.send(Err(err));
                }
            }
        })
        .map_err(|_| HostedError::Storage)?;
    initialized.await.map_err(|_| HostedError::Storage)??;
    Ok(queue)
}

impl HostedStore {
    pub fn store(&mut self) -> &mut Store {
        &mut self.store
    }

    fn open_ledger(&mut self, path: &Path, allow_create: bool) -> Result<(), HostedError> {
        let opened = DeletionLedger::open(path, &self.data_dir, allow_create).map_err(|err| {
            eprintln!("{err}");
            HostedError::Storage
        })?;
        if opened.created {
            eprintln!(
                "WARNING: deletion ledger {} did not exist and was created empty. Accounts deleted before now are not checked; a restored backup can contain them.",
                path.display()
            );
        }
        let purged = self.store.purge_deleted_accounts(&opened.accounts)?;
        if !purged.is_empty() {
            eprintln!(
                "Deleted {} account(s) listed in the deletion ledger",
                purged.len()
            );
        }
        for account in opened.accounts {
            self.remove_account_files(account);
        }
        self.ledger = Some(opened.ledger);
        Ok(())
    }

    /// Deletes the account after the password check. Connected devices and Hermes lose access
    /// at commit because every operation first resolves the account.
    pub fn delete_account(
        &mut self,
        scope: &DeviceScope,
        password: &str,
    ) -> Result<(), HostedError> {
        let ledger = self.ledger.as_mut().ok_or(HostedError::Invalid(
            "Account deletion is not enabled on this Host",
        ))?;
        let account = self.store.delete_account(scope, password, |account| {
            // Unconfirmed in the ledger means not confirmed to the owner.
            ledger
                .record(account.as_uuid())
                .map_err(|_| HostedError::Storage)
        })?;
        self.reset_consumer(account);
        self.remove_account_files(account.as_uuid());
        Ok(())
    }

    /// Best effort after commit; the ledger repeats it on the next start. The migrated owner's
    /// knowledge repositories are under `workspaces/` like every other account's.
    fn remove_account_files(&mut self, account: Uuid) {
        let mut dirs = vec![
            self.data_dir
                .join("workspaces")
                .join(account.simple().to_string()),
        ];
        if self.legacy_file_account.map(AccountId::as_uuid) == Some(account) {
            self.legacy_file_account = None;
            dirs.push(self.data_dir.join("attachments"));
        }
        for dir in dirs {
            match fs::remove_dir_all(&dir) {
                Ok(()) => (),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => (),
                Err(_) => eprintln!(
                    "Could not remove files of deleted account {}; they are removed again on the next start",
                    account.simple()
                ),
            }
        }
    }

    /// Deletes expired knowledge attachments (D10) and then their private files.
    pub fn purge_knowledge_attachments(&mut self) -> Result<(), HostedError> {
        for (account, id) in self.store.purge_knowledge_attachments()? {
            let _ = fs::remove_file(self.attachment_path(account).join(id.to_string()));
        }
        Ok(())
    }

    /// The private file of a knowledge attachment the store has just authorized.
    pub fn knowledge_attachment_file(&mut self, account: AccountId, id: Uuid) -> PathBuf {
        self.attachment_path(account).join(id.to_string())
    }

    pub fn device_attachment_storage(
        &mut self,
        scope: &DeviceScope,
    ) -> Result<(&mut Store, PathBuf), HostedError> {
        self.store.check_device(scope)?;
        let root = self.attachment_dir(scope.account())?;
        Ok((&mut self.store, root))
    }

    pub(crate) fn integration_attachment_storage(
        &mut self,
        integration: &Integration,
    ) -> Result<(&mut Store, PathBuf), HostedError> {
        self.store.check_integration(integration)?;
        let root = self.attachment_dir(integration.account())?;
        Ok((&mut self.store, root))
    }

    pub fn recover_attachment_paths(
        &mut self,
        recover: impl Fn(&Path) -> Result<(), HostedError>,
    ) -> Result<(), HostedError> {
        let mut after = None;
        loop {
            let page = self.store.workspace_page(after)?;
            if page.is_empty() {
                return Ok(());
            }
            for account in page {
                // Never walk an unrecognized namespace, or create one just to recover it.
                let dir = self.attachment_path(account);
                match fs::symlink_metadata(&dir) {
                    Ok(_) => recover(&self.attachment_dir(account)?)?,
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => (),
                    Err(_) => return Err(HostedError::Storage),
                }
                after = Some(account);
            }
        }
    }

    fn attachment_path(&self, account: AccountId) -> PathBuf {
        if self.legacy_file_account == Some(account) {
            self.data_dir.join("attachments")
        } else {
            self.data_dir
                .join("workspaces")
                .join(account.as_uuid().simple().to_string())
                .join("attachments")
        }
    }

    pub(crate) fn multi_attachment_dir(&self, account: AccountId) -> Result<PathBuf, HostedError> {
        self.attachment_dir(account)
    }

    fn attachment_dir(&self, account: AccountId) -> Result<PathBuf, HostedError> {
        let dir = self.attachment_path(account);
        if self.legacy_file_account != Some(account) {
            prepare_directory(&self.data_dir.join("workspaces"))?;
            prepare_directory(dir.parent().ok_or(HostedError::Storage)?)?;
        }
        prepare_directory(&dir)?;
        Ok(dir)
    }

    pub(crate) fn connect_integration(
        &mut self,
        token: &str,
        push_only: bool,
    ) -> Result<String, HostedError> {
        let (account, handle) = self.store.connect_integration_scoped(token, push_only)?;
        if !push_only {
            self.reset_consumer(account);
        }
        Ok(handle)
    }

    pub fn issue_integration(&mut self, scope: &DeviceScope) -> Result<String, HostedError> {
        let token = self.store.issue_integration(scope)?;
        self.reset_consumer(scope.account());
        Ok(token)
    }

    pub fn revoke_integration(&mut self, scope: &DeviceScope) -> Result<(), HostedError> {
        self.store.revoke_integration(scope)?;
        self.reset_consumer(scope.account());
        Ok(())
    }

    pub fn agent_disconnect(
        &mut self,
        scope: &DeviceScope,
        generation: &str,
    ) -> Result<(), HostedError> {
        self.store.agent_disconnect(scope, generation)?;
        self.reset_consumer(scope.account());
        Ok(())
    }

    pub fn slash_catalog(
        &mut self,
        scope: &DeviceScope,
    ) -> Result<Option<SlashCatalog>, HostedError> {
        self.store.check_device(scope)?;
        let account = scope.account();
        let Some((published, integration, catalog)) = self.catalogs.get(&account) else {
            return Ok(None);
        };
        if published.elapsed() >= CATALOG_LIFETIME {
            self.catalogs.remove(&account);
            return Ok(None);
        }
        match self.store.check_integration(integration) {
            Ok(()) => Ok(Some(SlashCatalog {
                commands: catalog.commands.clone(),
                skills: catalog.skills.clone(),
            })),
            Err(HostedError::Unauthorized) => {
                self.catalogs.remove(&account);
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
        let approvals = self.approvals.get_mut(&owner.account());
        match approvals {
            Some(approvals) => approvals.decide(&mut self.store, owner, chat, id, choice),
            None => Approvals::default().decide(&mut self.store, owner, chat, id, choice),
        }
    }

    pub fn live_approvals(
        &mut self,
        owner: &DeviceScope,
        chat: Uuid,
        turn: Uuid,
    ) -> Result<Vec<TurnUpdate>, HostedError> {
        match self.approvals.get_mut(&owner.account()) {
            Some(approvals) => approvals.current(&mut self.store, owner, chat, turn),
            None => Approvals::default().current(&mut self.store, owner, chat, turn),
        }
    }

    pub(crate) fn poll_delivery(
        &mut self,
        integration: &Integration,
        cards: Vec<ApprovalCard>,
    ) -> Result<DeliveryPoll, HostedError> {
        self.store.check_integration(integration)?;
        approvals::validate(&cards)?;
        let account = integration.account();
        let mut other_cards = 0;
        self.approvals.retain(|id, state| {
            let count = state.live_card_count();
            if *id != account {
                other_cards += count;
            }
            count > 0
        });
        if other_cards + cards.len() > MAX_LIVE_CARDS {
            return Err(HostedError::Limit);
        }
        if let Some(state) = self.approvals.get_mut(&account) {
            return state.poll(&mut self.store, integration, cards);
        }
        if cards.is_empty() {
            return self
                .store
                .poll_integration(integration)
                .map(DeliveryPoll::Durable);
        }
        let mut state = Approvals::default();
        let result = state.poll(&mut self.store, integration, cards)?;
        if state.live_card_count() > 0 {
            self.approvals.insert(account, state);
        }
        Ok(result)
    }

    fn reset_consumer(&mut self, account: AccountId) {
        self.catalogs.remove(&account);
        self.approvals.remove(&account);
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
        let account = integration.account();
        if let Some(catalog) = catalog {
            self.catalogs
                .retain(|_, (at, _, _)| at.elapsed() < CATALOG_LIFETIME);
            if !self.catalogs.contains_key(&account) && self.catalogs.len() >= LIVE_WORKSPACES {
                return Err(HostedError::Limit);
            }
            self.catalogs
                .insert(account, (Instant::now(), integration, catalog));
        } else {
            self.catalogs.remove(&account);
        }
        Ok(())
    }
}

/// For local account administration only; call outside a Tokio reactor.
/// Opening for administration must not interrupt the running consumer.
pub fn open_database(dsn: &str) -> Result<Store, HostedError> {
    let mut store = Store::new(database_config(dsn)?.connect(postgres::NoTls)?);
    store.migrate()?;
    Ok(store)
}

fn database_config(dsn: &str) -> Result<postgres::Config, HostedError> {
    let mut config: postgres::Config = dsn.parse().map_err(|_| HostedError::Storage)?;
    config.connect_timeout(Duration::from_secs(5));
    Ok(config)
}

fn prepare_directory(path: &Path) -> Result<(), HostedError> {
    let created = match DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => true,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(_) => return Err(HostedError::Storage),
    };
    let dir = fs::symlink_metadata(path).map_err(|_| HostedError::Storage)?;
    if !dir.is_dir()
        || dir.uid() != rustix::process::geteuid().as_raw()
        || dir.permissions().mode() & 0o077 != 0
    {
        return Err(HostedError::Invalid(
            "Hosted data directory must be private",
        ));
    }
    if created {
        let parent = path.parent().ok_or(HostedError::Storage)?;
        fs::File::open(parent)
            .and_then(|dir| dir.sync_all())
            .map_err(|_| HostedError::Storage)?;
    }
    Ok(())
}
