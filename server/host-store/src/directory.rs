use crate::{DeviceScope, Error, Result, Store, limit, new_id};
use postgres::{Row, Transaction};
use rothcold_noise_protocol::v1::{Category, Thread};
use uuid::Uuid;

pub const WORKSPACE_PAGE_SIZE: usize = 32;

pub enum DirectoryCommand<'a> {
    ListCategories {
        after: i64,
    },
    ListThreads {
        category_id: &'a str,
        after: i64,
    },
    List {
        include_archived: bool,
        after: i64,
        limit: u16,
    },
    CreateCategory {
        name: &'a str,
    },
    RenameCategory {
        id: &'a str,
        name: &'a str,
    },
    ArchiveCategory {
        id: &'a str,
        archived: bool,
    },
    CreateThread {
        channel: &'a str,
        title: &'a str,
    },
    RenameThread {
        id: Uuid,
        title: &'a str,
    },
    MoveThread {
        id: Uuid,
        channel: &'a str,
    },
    ArchiveThread {
        id: Uuid,
        archived: bool,
    },
}

pub enum DirectoryResult {
    CategoryPage(Vec<(i64, Category)>),
    ThreadPage(Vec<(i64, Thread)>),
    Listed {
        categories: Vec<(i64, Category)>,
        threads: Vec<(i64, Thread)>,
    },
    Category(Category),
    Thread(Thread),
}

impl Store {
    pub fn categories(
        &mut self,
        scope: &DeviceScope,
        include_archived: bool,
        after: i64,
        amount: u16,
    ) -> Result<Vec<(i64, Category)>> {
        self.with_device(scope, |tx| {
            categories(tx, include_archived, after, limit(amount))
        })
    }
    pub fn threads(
        &mut self,
        scope: &DeviceScope,
        include_archived: bool,
        after: i64,
        amount: u16,
    ) -> Result<Vec<(i64, Thread)>> {
        self.with_device(scope, |tx| {
            let rows = thread_rows(tx, include_archived, after, limit(amount))?;
            Ok(rows
                .iter()
                .map(|row| {
                    let mut item = thread(row);
                    item.activity_seq = Some(row.get::<_, i64>("activity_seq").to_string());
                    (row.get("seq"), item)
                })
                .collect())
        })
    }
    pub fn directory(
        &mut self,
        scope: &DeviceScope,
        command: DirectoryCommand<'_>,
    ) -> Result<DirectoryResult> {
        self.with_device(scope, |tx| directory(tx, command))
    }
}

pub(crate) fn directory(
    tx: &mut Transaction<'_>,
    command: DirectoryCommand<'_>,
) -> Result<DirectoryResult> {
    use DirectoryCommand as Cmd;
    use DirectoryResult as Out;
    Ok(match command {
        Cmd::List { include_archived, after, limit: amount } => Out::Listed {
            categories: categories(tx, include_archived, after, limit(amount))?,
            threads: thread_rows(tx, include_archived, after, limit(amount))?.iter().map(|r| (r.get("seq"), thread(r))).collect(),
        },
        Cmd::ListCategories { after } => Out::CategoryPage(categories(tx, false, after, (WORKSPACE_PAGE_SIZE + 1) as i64)?),
        Cmd::ListThreads { category_id, after } => {
            active_category(tx, category_id)?;
            let rows = tx.query("SELECT seq,id,title,channel,archived FROM host_threads WHERE channel=$1 AND NOT archived AND seq>$2 ORDER BY seq LIMIT $3", &[&category_id,&after,&((WORKSPACE_PAGE_SIZE+1) as i64)])?;
            Out::ThreadPage(rows.iter().map(|r| (r.get("seq"), thread(r))).collect())
        }
        Cmd::CreateCategory { name } => {
            let row = tx.query_opt("INSERT INTO host_categories(id,name) VALUES($1,$2) ON CONFLICT DO NOTHING RETURNING id,name,archived", &[&new_id()?.to_string(), &label(name)?])?.ok_or(Error::Conflict("Category name already exists"))?;
            Out::Category(category(&row))
        }
        Cmd::RenameCategory { id, name } => {
            let name = label(name)?;
            if tx.query_opt("SELECT 1 FROM host_categories WHERE lower(name)=lower($1) AND id<>$2", &[&name, &id])?.is_some() { return Err(Error::Conflict("Category name already exists")); }
            Out::Category(category(&tx.query_opt("UPDATE host_categories SET name=$1 WHERE id=$2 RETURNING id,name,archived", &[&name,&id])?.ok_or(Error::Missing)?))
        }
        Cmd::ArchiveCategory { id, archived } => {
            if id == "general" && archived { return Err(Error::Conflict("General cannot be archived")); }
            Out::Category(category(&tx.query_opt("UPDATE host_categories SET archived=$1 WHERE id=$2 RETURNING id,name,archived", &[&archived,&id])?.ok_or(Error::Missing)?))
        }
        Cmd::CreateThread { channel, title } => Out::Thread(create_thread(tx, new_id()?, channel, label(title)?)?),
        Cmd::RenameThread { id, title } => {
            let row = tx.query_opt("UPDATE host_threads SET title=$1 WHERE id=$2 RETURNING id,title,channel,archived", &[&label(title)?, &id])?.ok_or(Error::Missing)?;
            tx.execute("UPDATE host_title_jobs SET state='done' WHERE chat=$1 AND state<>'done'", &[&id])?;
            tx.execute("DELETE FROM ma_title_jobs WHERE chat=$1::uuid::text", &[&id])?;
            Out::Thread(thread(&row))
        }
        Cmd::MoveThread { id, channel } => {
            active_category(tx, channel)?;
            Out::Thread(thread(&tx.query_opt("UPDATE host_threads SET channel=$1 WHERE id=$2 RETURNING id,title,channel,archived", &[&channel,&id])?.ok_or(Error::Missing)?))
        }
        Cmd::ArchiveThread { id, archived } => Out::Thread(thread(&tx.query_opt("UPDATE host_threads SET archived=$1 WHERE id=$2 RETURNING id,title,channel,archived", &[&archived,&id])?.ok_or(Error::Missing)?)),
    })
}

pub(crate) fn create_thread(
    tx: &mut Transaction<'_>,
    id: Uuid,
    channel: &str,
    title: &str,
) -> Result<Thread> {
    active_category(tx, channel)?;
    let row = tx.query_opt("INSERT INTO host_threads(id,channel,original_channel,title,activity_seq) VALUES($1,$2,$2,$3,(SELECT COALESCE(MAX(activity_seq),0)+1 FROM host_threads)) ON CONFLICT (id) DO NOTHING RETURNING id,title,channel,archived", &[&id,&channel,&title])?.ok_or(Error::Conflict("Thread already exists"))?;
    Ok(thread(&row))
}

// The workspace row lock serializes this and the identical allocation at creation.
pub(crate) fn record_activity(tx: &mut Transaction<'_>, chat: Uuid) -> Result<()> {
    tx.execute(
        "UPDATE host_threads SET activity_seq=(SELECT MAX(activity_seq)+1 FROM host_threads) WHERE id=$1",
        &[&chat],
    )?;
    Ok(())
}

pub(crate) fn check_thread(tx: &mut Transaction<'_>, id: Uuid, write: bool) -> Result<()> {
    let row = tx.query_opt("SELECT t.archived OR c.archived FROM host_threads t JOIN host_categories c ON c.id=t.channel WHERE t.id=$1", &[&id])?.ok_or(Error::Missing)?;
    if write && row.get::<_, bool>(0) {
        return Err(Error::Conflict("Thread is archived"));
    }
    Ok(())
}
fn active_category(tx: &mut Transaction<'_>, id: &str) -> Result<()> {
    if tx
        .query_opt("SELECT archived FROM host_categories WHERE id=$1", &[&id])?
        .ok_or(Error::Missing)?
        .get(0)
    {
        return Err(Error::Conflict("Category is archived"));
    }
    Ok(())
}
fn label(input: &str) -> Result<&str> {
    let value = input.trim();
    if value.is_empty() || value.chars().count() > 80 || value.chars().any(char::is_control) {
        return Err(Error::Invalid("Invalid workspace label"));
    }
    Ok(value)
}
fn category(row: &Row) -> Category {
    Category {
        id: row.get("id"),
        name: row.get("name"),
        archived: row.get("archived"),
    }
}
fn thread(row: &Row) -> Thread {
    Thread {
        id: row.get::<_, Uuid>("id").to_string(),
        title: row.get("title"),
        channel: row.get("channel"),
        activity_seq: None,
        archived: row.get("archived"),
    }
}
fn categories(
    tx: &mut Transaction<'_>,
    archived: bool,
    after: i64,
    limit: i64,
) -> Result<Vec<(i64, Category)>> {
    Ok(tx.query("SELECT seq,id,name,archived FROM host_categories WHERE ($1 OR NOT archived) AND seq>$2 ORDER BY seq LIMIT $3", &[&archived,&after,&limit])?.into_iter().map(|r| (r.get("seq"),category(&r))).collect())
}
fn thread_rows(
    tx: &mut Transaction<'_>,
    archived: bool,
    after: i64,
    limit: i64,
) -> Result<Vec<Row>> {
    Ok(tx.query("SELECT t.seq,t.id,t.title,t.channel,t.archived,t.activity_seq FROM host_threads t JOIN host_categories c ON c.id=t.channel WHERE ($1 OR NOT(t.archived OR c.archived)) AND t.seq>$2 ORDER BY t.seq LIMIT $3", &[&archived,&after,&limit])?)
}
