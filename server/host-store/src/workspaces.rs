use crate::{Error, Result, Store, multi, new_id};
use postgres::Transaction;
use uuid::Uuid;

const LEGACY_MIGRATIONS: &[&str] = &[
    include_str!("../migrations/001_identity.sql"),
    include_str!("../migrations/002_workspace.sql"),
    include_str!("../migrations/003_profile.sql"),
    include_str!("../migrations/004_claim_origin.sql"),
    include_str!("../migrations/005_released_final.sql"),
    include_str!("../migrations/006_message_times.sql"),
];

// PostgreSQL moves indexes, constraints and owned identity sequences with their table.
const LEGACY_TABLES: &[&str] = &[
    "host_workspace",
    "host_account",
    "host_devices",
    "host_integration",
    "host_push_handles",
    "host_categories",
    "host_threads",
    "host_turns",
    "host_attachments",
    "host_updates",
    "host_inbox",
    "host_title_jobs",
    "host_identities",
    "host_backend_profiles",
    "host_profile_sync",
];

/// An internal account/workspace identifier. Never resolve one from a business request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AccountId(Uuid);

impl AccountId {
    pub(crate) fn from_database(id: Uuid) -> Self {
        Self(id)
    }

    pub fn as_uuid(self) -> Uuid {
        self.0
    }

    pub(crate) fn schema(self) -> String {
        format!("rothcold_ws_{}", self.0.simple())
    }
}

impl Store {
    pub fn migrate(&mut self) -> Result<()> {
        let mut tx = self.client.transaction()?;
        control_path(&mut tx)?;
        directory_lock(&mut tx)?;
        if tx
            .query_one("SELECT to_regnamespace('rothcold_host') IS NOT NULL", &[])?
            .get::<_, bool>(0)
        {
            if !owns_private_schema(&mut tx, "rothcold_host")? {
                return Err(Error::Conflict("Unsupported hosted database schema"));
            }
        } else {
            let legacy = tx
                .query_one("SELECT to_regclass('public.host_schema') IS NOT NULL", &[])?
                .get::<_, bool>(0);
            if !legacy && tx.query_one("SELECT EXISTS (SELECT FROM pg_class WHERE relname IN ('host_schema','host_workspace'))", &[])?.get::<_, bool>(0) {
                return Err(Error::Conflict("Unrecognized legacy hosted database schema"));
            }
            tx.batch_execute(include_str!("../migrations/007_workspace_isolation.sql"))?;
            if legacy {
                migrate_legacy(&mut tx)?;
            }
        }
        let versions = tx
            .query(
                "SELECT version FROM rothcold_host.schema_version ORDER BY version",
                &[],
            )?
            .into_iter()
            .map(|row| row.get::<_, i32>(0))
            .collect::<Vec<_>>();
        match versions.as_slice() {
            [7] => {
                tx.batch_execute(include_str!("../migrations/008_device_activity.sql"))?;
                migrate_workspaces(&mut tx, 8)?;
            }
            [7, 8] => migrate_workspaces(&mut tx, 8)?,
            [7, 8, 9] => migrate_workspaces(&mut tx, 9)?,
            [7, 8, 9, 10] => migrate_workspaces(&mut tx, 10)?,
            [7, 8, 9, 10, 11] => migrate_workspaces(&mut tx, 11)?,
            [7, 8, 9, 10, 11, 12] => (),
            _ => return Err(Error::Conflict("Unsupported hosted database schema")),
        }
        install_legacy_guard(&mut tx)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn control<T>(
        &mut self,
        f: impl FnOnce(&mut Transaction<'_>) -> Result<T>,
    ) -> Result<T> {
        let mut tx = self.client.transaction()?;
        control_path(&mut tx)?;
        let value = f(&mut tx)?;
        tx.commit()?;
        Ok(value)
    }

    pub(crate) fn transaction<T>(
        &mut self,
        account: AccountId,
        f: impl FnOnce(&mut Transaction<'_>) -> Result<T>,
    ) -> Result<T> {
        self.control(|tx| {
            lock_workspace(tx, account)?;
            f(tx)
        })
    }

    pub fn legacy_file_account(&mut self) -> Result<Option<AccountId>> {
        self.control(|tx| {
            Ok(tx
                .query_opt(
                    "SELECT id FROM rothcold_host.accounts WHERE legacy_files",
                    &[],
                )?
                .map(|row| AccountId(row.get(0))))
        })
    }

    pub fn workspace_page(&mut self, after: Option<AccountId>) -> Result<Vec<AccountId>> {
        self.control(|tx| {
            Ok(tx.query("SELECT id FROM rothcold_host.accounts WHERE ($1::uuid IS NULL OR id > $1) ORDER BY id LIMIT 128", &[&after.map(AccountId::as_uuid)])?.into_iter().map(|row| AccountId(row.get(0))).collect())
        })
    }
}

const KNOWLEDGE_MIGRATION: &str = include_str!("../migrations/009_knowledge.sql");
const THREAD_ACTIVITY_MIGRATION: &str = include_str!("../migrations/011_thread_activity.sql");

fn install_multi_agent(tx: &mut Transaction<'_>) -> Result<()> {
    tx.batch_execute(multi::db::SCHEMA)?;
    tx.batch_execute(multi::db::BINDINGS)?;
    tx.batch_execute(include_str!("../migrations/012_multi_agent.sql"))?;
    tx.batch_execute(crate::knowledge::multi::SCHEMA)?;
    Ok(())
}

fn migrate_workspaces(tx: &mut Transaction<'_>, from: i32) -> Result<()> {
    control_path(tx)?;
    tx.batch_execute(multi::db::CONTROL)?;
    tx.batch_execute(
        "CREATE TABLE rothcold_host.ma_enabled (singleton boolean PRIMARY KEY CHECK (singleton))",
    )?;
    let accounts = tx
        .query("SELECT id FROM rothcold_host.accounts ORDER BY id", &[])?
        .into_iter()
        .map(|row| AccountId(row.get(0)))
        .collect::<Vec<_>>();
    for account in accounts {
        workspace_path(tx, account)?;
        if from < 9 {
            tx.batch_execute(KNOWLEDGE_MIGRATION)?;
        }
        if from < 10 {
            crate::knowledge::migrate_git_names(tx)?;
        }
        if from < 11 {
            tx.batch_execute(THREAD_ACTIVITY_MIGRATION)?;
        }
        install_multi_agent(tx)?;
    }
    control_path(tx)?;
    for version in (from + 1)..=12 {
        tx.execute(
            "INSERT INTO rothcold_host.schema_version VALUES ($1)",
            &[&version],
        )?;
    }
    Ok(())
}

pub(crate) fn directory_lock(tx: &mut Transaction<'_>) -> Result<()> {
    tx.query_one("SELECT pg_advisory_xact_lock(41351329266232508)", &[])?;
    Ok(())
}

pub(crate) fn control_path(tx: &mut Transaction<'_>) -> Result<()> {
    tx.batch_execute("SET LOCAL search_path TO pg_catalog, pg_temp")?;
    Ok(())
}

fn workspace_path(tx: &mut Transaction<'_>, account: AccountId) -> Result<()> {
    // UUID-derived identifier only. Never include public or the connection's ambient search_path.
    let schema = account.schema();
    if !owns_private_schema(tx, &schema)? {
        return Err(Error::Unauthorized);
    }
    tx.batch_execute(&format!("SET LOCAL search_path TO {schema}, pg_temp"))?;
    Ok(())
}

fn owns_private_schema(tx: &mut Transaction<'_>, schema: &str) -> Result<bool> {
    Ok(tx
        .query_opt(
            "SELECT 1 FROM pg_namespace n WHERE nspname=$1 AND nspowner=current_user::regrole AND NOT EXISTS (SELECT 1 FROM aclexplode(COALESCE(nspacl,acldefault('n',nspowner))) a WHERE a.grantee<>n.nspowner)",
            &[&schema],
        )?
        .is_some())
}

pub(crate) fn lock_workspace(tx: &mut Transaction<'_>, account: AccountId) -> Result<()> {
    if tx
        .query_opt(
            "SELECT id FROM rothcold_host.accounts WHERE id=$1",
            &[&account.0],
        )?
        .is_none()
    {
        return Err(Error::Unauthorized);
    }
    workspace_path(tx, account)?;
    // This lock orders workspace revisions and defines the revocation/commit boundary.
    if tx
        .query_opt(
            &format!(
                "SELECT id FROM {}.host_workspace WHERE id AND account_id=$1 FOR UPDATE",
                account.schema()
            ),
            &[&account.0],
        )?
        .is_none()
    {
        return Err(Error::Unauthorized);
    }
    Ok(())
}

pub(crate) fn account_for_username(
    tx: &mut Transaction<'_>,
    username: &str,
) -> Result<Option<AccountId>> {
    Ok(tx
        .query_opt(
            "SELECT id FROM rothcold_host.accounts WHERE username=$1",
            &[&username],
        )?
        .map(|row| AccountId(row.get(0))))
}

fn declare_account(
    tx: &mut Transaction<'_>,
    username: &str,
    legacy_files: bool,
) -> Result<AccountId> {
    let id = AccountId(new_id()?);
    if tx.execute("INSERT INTO rothcold_host.accounts (id,username,legacy_files) VALUES($1,$2,$3) ON CONFLICT (username) DO NOTHING", &[&id.0,&username,&legacy_files])? != 1 {
        return Err(Error::Conflict("Hosted username already exists"));
    }
    tx.batch_execute(&format!("CREATE SCHEMA {}", id.schema()))?;
    Ok(id)
}

pub(crate) fn create_workspace(
    tx: &mut Transaction<'_>,
    username: &str,
    password: Option<(&[u8], &[u8])>,
) -> Result<AccountId> {
    let id = declare_account(tx, username, false)?;
    workspace_path(tx, id)?;
    for sql in LEGACY_MIGRATIONS {
        tx.batch_execute(sql)?;
    }
    bind_workspace(tx, id)?;
    tx.batch_execute(KNOWLEDGE_MIGRATION)?;
    crate::knowledge::migrate_git_names(tx)?;
    tx.batch_execute(THREAD_ACTIVITY_MIGRATION)?;
    install_multi_agent(tx)?;
    if multi::postgres::enabled(tx)? {
        multi::import::enable(&mut multi::postgres::Workspace::new(tx, None))?;
    }
    let (salt, verifier) = password.map_or((None, None), |(salt, verifier)| {
        (Some(salt), Some(verifier))
    });
    tx.execute(
        "INSERT INTO host_account(singleton,username,salt,verifier) VALUES(true,$1,$2,$3)",
        &[&username, &salt, &verifier],
    )?;
    control_path(tx)?;
    Ok(id)
}

fn bind_workspace(tx: &mut Transaction<'_>, account: AccountId) -> Result<()> {
    tx.batch_execute("ALTER TABLE host_workspace ADD COLUMN account_id uuid")?;
    tx.execute(
        "UPDATE host_workspace SET account_id=$1 WHERE id",
        &[&account.0],
    )?;
    tx.batch_execute("ALTER TABLE host_workspace ALTER COLUMN account_id SET NOT NULL")?;
    tx.batch_execute("ALTER TABLE host_account ALTER COLUMN salt DROP NOT NULL, ALTER COLUMN verifier DROP NOT NULL, ADD CHECK ((salt IS NULL) = (verifier IS NULL))")?;
    Ok(())
}

/// Older binaries check public.host_schema before installing any legacy business tables.
fn install_legacy_guard(tx: &mut Transaction<'_>) -> Result<()> {
    if tx.query_one("SELECT EXISTS (SELECT FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public' AND (c.relname::text=ANY($1) OR c.relname='host_revision'))", &[&LEGACY_TABLES])?.get::<_, bool>(0) {
        return Err(Error::Conflict("Unexpected legacy hosted tables beside the account directory"));
    }
    if !tx
        .query_one("SELECT to_regclass('public.host_schema') IS NOT NULL", &[])?
        .get::<_, bool>(0)
    {
        tx.batch_execute("CREATE TABLE public.host_schema (version integer PRIMARY KEY)")?;
    }
    tx.execute(
        "INSERT INTO public.host_schema VALUES (7) ON CONFLICT DO NOTHING",
        &[],
    )?;
    if tx
        .query_one("SELECT max(version) FROM public.host_schema", &[])?
        .get::<_, i32>(0)
        != 7
    {
        return Err(Error::Conflict("Unsupported legacy hosted database schema"));
    }
    Ok(())
}

fn migrate_legacy(tx: &mut Transaction<'_>) -> Result<()> {
    let current: i32 = tx
        .query_one(
            "SELECT COALESCE(max(version),0) FROM public.host_schema",
            &[],
        )?
        .get(0);
    if current < 1 || current as usize > LEGACY_MIGRATIONS.len() {
        return Err(Error::Conflict("Unsupported legacy hosted database schema"));
    }
    let owners = tx.query("SELECT username FROM public.host_account LIMIT 2", &[])?;
    let [owner] = owners.as_slice() else {
        return Err(Error::Conflict(
            "Legacy hosted database requires exactly one owner",
        ));
    };
    let username: String = owner.get(0);
    tx.batch_execute("SET LOCAL search_path TO public, pg_temp")?;
    for (i, sql) in LEGACY_MIGRATIONS.iter().enumerate().skip(current as usize) {
        tx.batch_execute(sql)?;
        tx.execute(
            "INSERT INTO public.host_schema VALUES ($1)",
            &[&(i as i32 + 1)],
        )?;
    }
    let id = declare_account(tx, &username, true)?;
    let schema = id.schema();
    for table in LEGACY_TABLES {
        tx.batch_execute(&format!("ALTER TABLE public.{table} SET SCHEMA {schema}"))?;
    }
    tx.batch_execute(&format!(
        "ALTER SEQUENCE public.host_revision SET SCHEMA {schema}"
    ))?;
    workspace_path(tx, id)?;
    bind_workspace(tx, id)?;
    tx.execute("INSERT INTO rothcold_host.device_routes (id,account,pin,native_verifier) SELECT id,$1,pin,CASE WHEN connector='native' THEN verifier END FROM host_devices", &[&id.0])?;
    tx.execute("INSERT INTO rothcold_host.grant_routes (account,verifier) SELECT $1,verifier FROM host_integration WHERE verifier IS NOT NULL", &[&id.0])?;
    Ok(())
}
