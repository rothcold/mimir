//! PostgreSQL adapter for the portable engine. The caller selects and locks the
//! workspace; constructing a Workspace never changes the transaction's search path.
use super::{
    db::Db,
    import::{self, LegacyAgent, LegacyThread, LegacyTurn},
};
use crate::{
    AccountId, DirectoryCommand, DirectoryResult, Error, Result, Store, directory, files,
    workspaces::{directory_lock, lock_workspace},
};
use postgres::{Row, Transaction, types::ToSql};
use rothcold_noise_protocol::v1::{
    Attachment, Category, Thread,
    multi_agent::{Activity, runtime::WorkspaceAction},
};
use serde_json::{Value, json};
use uuid::Uuid;

pub struct Workspace<'a, 'db> {
    pub tx: &'a mut Transaction<'db>,
    device: Option<Uuid>,
}

impl<'a, 'db> Workspace<'a, 'db> {
    pub fn new(tx: &'a mut Transaction<'db>, device: Option<Uuid>) -> Self {
        Self { tx, device }
    }
}

// The portable SQL contract reserves every `?` for a text parameter, including
// inside explicit numeric casts. Never interpolate the argument values.
fn statement(sql: &str) -> String {
    let mut parts = sql.split('?');
    let mut out = parts.next().unwrap_or_default().to_owned();
    for (i, part) in parts.enumerate() {
        out.push_str(&format!("CAST(${} AS TEXT)", i + 1));
        out.push_str(part);
    }
    out
}

fn params<'a>(args: &'a [&str]) -> Vec<&'a (dyn ToSql + Sync)> {
    args.iter().map(|v| v as &(dyn ToSql + Sync)).collect()
}

fn uuid(id: &str) -> Result<Uuid> {
    id.parse().map_err(|_| Error::Invalid("Invalid identifier"))
}

fn workspace_result(result: DirectoryResult) -> Value {
    fn page(key: &str, mut rows: Vec<(i64, Value)>) -> Value {
        let next = (rows.len() > crate::WORKSPACE_PAGE_SIZE)
            .then(|| rows[crate::WORKSPACE_PAGE_SIZE - 1].0.to_string());
        rows.truncate(crate::WORKSPACE_PAGE_SIZE);
        json!({(key): rows.into_iter().map(|(_, item)| item).collect::<Vec<_>>(), "next_cursor": next})
    }
    let category = |item: Category| json!({"id": item.id, "name": item.name});
    let thread =
        |item: Thread| json!({"id": item.id, "title": item.title, "category_id": item.channel});
    match result {
        DirectoryResult::Listed {
            categories,
            threads,
        } => json!({
            "categories": categories.into_iter().map(|(_, item)| category(item)).collect::<Vec<_>>(),
            "threads": threads.into_iter().map(|(_, item)| thread(item)).collect::<Vec<_>>()
        }),
        DirectoryResult::CategoryPage(rows) => page(
            "categories",
            rows.into_iter()
                .map(|(seq, item)| (seq, category(item)))
                .collect(),
        ),
        DirectoryResult::ThreadPage(rows) => page(
            "threads",
            rows.into_iter()
                .map(|(seq, item)| (seq, thread(item)))
                .collect(),
        ),
        DirectoryResult::Category(item) => json!({"id": item.id}),
        DirectoryResult::Thread(item) => json!({"id": item.id}),
    }
}

impl Db for Workspace<'_, '_> {
    fn execute(&mut self, sql: &str, args: &[&str]) -> Result<u64> {
        Ok(self.tx.execute(&statement(sql), &params(args))?)
    }

    fn query(&mut self, sql: &str, args: &[&str]) -> Result<Vec<String>> {
        self.tx
            .query(&statement(sql), &params(args))?
            .into_iter()
            .map(|row| Ok(row.try_get(0)?))
            .collect()
    }

    fn check_category_membership(&mut self, category: &str, agent: &str) -> Result<()> {
        if self
            .tx
            .query_opt(
                "SELECT 1 FROM host_threads t WHERE t.channel=$1 AND NOT EXISTS (
                SELECT 1 FROM ma_participants p WHERE p.chat=t.id::text AND p.agent=$2
            ) LIMIT 1",
                &[&category, &agent],
            )?
            .is_some()
        {
            return Err(Error::Unauthorized);
        }
        Ok(())
    }

    fn workspace(&mut self, action: WorkspaceAction) -> Result<Value> {
        use DirectoryCommand as Cmd;
        use WorkspaceAction::*;
        let command = match &action {
            List {} => Cmd::List {
                include_archived: false,
                after: 0,
                limit: 128,
            },
            ListCategories { cursor } => Cmd::ListCategories { after: *cursor },
            ListThreads {
                category_id,
                cursor,
            } => Cmd::ListThreads {
                category_id,
                after: *cursor,
            },
            CreateCategory { name } => Cmd::CreateCategory { name },
            RenameCategory { target_id, name } => Cmd::RenameCategory {
                id: target_id,
                name,
            },
            ArchiveCategory { target_id } => Cmd::ArchiveCategory {
                id: target_id,
                archived: true,
            },
            RenameThread { target_id, name } => Cmd::RenameThread {
                id: uuid(target_id)?,
                title: name,
            },
            ArchiveThread { target_id } => Cmd::ArchiveThread {
                id: uuid(target_id)?,
                archived: true,
            },
            // Creation must also write the initial participant in messages::create.
            CreateThread { .. } => return Err(super::INVALID),
        };
        directory::directory(self.tx, command).map(workspace_result)
    }

    fn category(&mut self, name: &str) -> Result<String> {
        match directory::directory(self.tx, DirectoryCommand::CreateCategory { name })? {
            DirectoryResult::Category(category) => Ok(category.id),
            _ => Err(Error::Storage),
        }
    }

    fn create_thread(&mut self, id: &str, category: &str, title: &str) -> Result<()> {
        directory::create_thread(self.tx, uuid(id)?, category, title)?;
        Ok(())
    }

    fn thread(&mut self, chat: &str) -> Result<(String, String, bool)> {
        let row = self
            .tx
            .query_opt(
                "SELECT t.title,t.channel,t.archived OR c.archived FROM host_threads t
             JOIN host_categories c ON c.id=t.channel WHERE t.id=$1",
                &[&uuid(chat)?],
            )?
            .ok_or(Error::Missing)?;
        Ok((row.try_get(0)?, row.try_get(1)?, row.try_get(2)?))
    }

    fn attach(&mut self, chat: &str, round: &str, ids: &[String]) -> Result<Vec<Attachment>> {
        if ids.len() > 8 {
            return Err(Error::Limit);
        }
        let mut result = Vec::with_capacity(ids.len());
        for (position, id) in ids.iter().enumerate() {
            let device = self.device.ok_or(Error::Unauthorized)?;
            let row = self
                .tx
                .query_opt(
                    "WITH linked AS (
                     INSERT INTO ma_attachments(id,chat,round_id,position)
                     SELECT id,$1,$2,$3 FROM host_attachments
                     WHERE id=$4 AND device=$5 AND purpose='turn' AND turn IS NULL
                     ON CONFLICT DO NOTHING RETURNING id
                 ) SELECT id,filename,mime,kind,size FROM host_attachments JOIN linked USING(id)",
                    &[&chat, &round, &(position as i16), &uuid(id)?, &device],
                )?
                .ok_or(Error::Conflict("Attachment is not staged for this device"))?;
            result.push(files::attachment(&row));
        }
        Ok(result)
    }

    fn check_avatar(&mut self, id: &str) -> Result<()> {
        let device = self.device.ok_or(Error::Unauthorized)?;
        let id = uuid(id)?;
        self.tx
            .query_opt(
                "SELECT 1 FROM host_attachments a WHERE a.id=$1 AND a.kind='image'
             AND a.purpose IN ('avatar','backend_avatar') AND (a.device=$2
             OR EXISTS(SELECT FROM host_identities WHERE avatar=a.id)
             OR EXISTS(SELECT FROM host_backend_profiles WHERE avatar=a.id)
             OR EXISTS(SELECT FROM ma_avatars WHERE id=a.id))",
                &[&id, &device],
            )?
            .ok_or(Error::Missing)?;
        self.tx.execute(
            "INSERT INTO ma_avatars(id) VALUES($1) ON CONFLICT DO NOTHING",
            &[&id],
        )?;
        Ok(())
    }

    fn set_title(&mut self, chat: &str, title: &str) -> Result<()> {
        // Manual renames (even to the same text) cancel the job under this lock.
        if self.tx.execute(
            "UPDATE host_threads SET title=$1 WHERE id=$2",
            &[&title, &uuid(chat)?],
        )? != 1
        {
            return Err(Error::Missing);
        }
        Ok(())
    }
}

pub(crate) fn enabled(tx: &mut Transaction<'_>) -> Result<bool> {
    Ok(tx
        .query_opt(
            "SELECT 1 FROM rothcold_host.ma_enabled WHERE singleton",
            &[],
        )?
        .is_some())
}

impl Store {
    /// The directory lock fences provisioning. Commit the cutover for every
    /// workspace and the database-wide marker together, including an empty site.
    pub fn prepare_multi_agent(&mut self, requested: bool) -> Result<()> {
        let knowledge = self.knowledge;
        self.control(|tx| {
            directory_lock(tx)?;
            let active = enabled(tx)?;
            if active && !requested {
                return Err(Error::Conflict(
                    "Multi-agent storage requires multi-agent mode",
                ));
            }
            for row in tx.query("SELECT id FROM rothcold_host.accounts ORDER BY id", &[])? {
                let account = AccountId::from_database(row.try_get(0)?);
                lock_workspace(tx, account)?;
                let local = tx
                    .query_one("SELECT enabled=1 FROM ma_state WHERE singleton=1", &[])?
                    .try_get::<_, bool>(0)?;
                if local != active {
                    return Err(Error::Conflict("Inconsistent multi-agent storage state"));
                }
                if requested && !local {
                    let mut db = Workspace::new(tx, None);
                    backfill(&mut db, account, knowledge)?;
                    import::enable(&mut db)?;
                }
            }
            if requested && !active {
                tx.execute("INSERT INTO rothcold_host.ma_enabled VALUES(true)", &[])?;
            }
            Ok(())
        })
    }
}

// Keep history reads bounded while the workspace is write-locked. All legacy
// source tables use positive identity sequences; gaps are valid.
fn import_rows(
    db: &mut Workspace<'_, '_>,
    sql: &str,
    mut consume: impl FnMut(&mut Workspace<'_, '_>, Row) -> Result<()>,
) -> Result<()> {
    let mut after = 0_i64;
    loop {
        let rows = db.tx.query(sql, &[&after])?;
        if rows.is_empty() {
            return Ok(());
        }
        for row in rows {
            after = row.try_get("seq")?;
            consume(db, row)?;
        }
    }
}

fn backfill(db: &mut Workspace<'_, '_>, account: AccountId, knowledge: bool) -> Result<()> {
    let profile = db.tx.query_one(
        "SELECT i.name, i.avatar::text,
            EXISTS(SELECT FROM rothcold_host.grant_routes r WHERE r.account=$1 AND r.verifier=g.verifier) AS bound,
            (g.generation>0 OR i.revision>0 OR i.name<>'' OR i.avatar IS NOT NULL
             OR EXISTS(SELECT FROM host_threads) OR EXISTS(SELECT FROM host_backend_profiles)
             OR EXISTS(SELECT FROM host_knowledge_libraries WHERE binding IS NOT NULL)) AS history
         FROM host_identities i CROSS JOIN host_integration g WHERE i.role='agent' AND g.singleton",
        &[&account.as_uuid()],
    )?;
    let bound: bool = profile.try_get("bound")?;
    if !bound && !profile.try_get::<_, bool>("history")? {
        return Ok(());
    }
    let agent = import::import_agent(
        db,
        LegacyAgent {
            display_name: profile.try_get(0)?,
            avatar: profile.try_get(1)?,
            bound,
        },
    )?;
    if bound {
        let grant = db.tx.query_one(
            "DELETE FROM rothcold_host.grant_routes WHERE account=$1 RETURNING verifier",
            &[&account.as_uuid()],
        )?;
        let verifier = super::pairing::imported_key(grant.try_get(0)?);
        let generation = super::agent(db, &agent)?.generation;
        // The old grant never enables knowledge. Its owner must approve access
        // independently, after the upgraded runtime has advertised support.
        let ceiling =
            r#"["chat","history","approval","attachments","commands","title","push","knowledge"]"#;
        db.tx.execute(
            "INSERT INTO ma_bindings(agent,generation,verifier,features) VALUES($1,$2,$3,$4)",
            &[&agent, &generation, &verifier, &ceiling],
        )?;
        db.tx.execute(
            "INSERT INTO rothcold_host.ma_routes(account,agent,generation,verifier) VALUES($1,$2,$3,$4)",
            &[&account.as_uuid(), &agent, &generation, &verifier],
        )?;
        db.tx.execute("UPDATE host_integration SET verifier=NULL,connection=NULL,consumer_seen=NULL WHERE singleton", &[])?;
    }
    if let Some(row) = db.tx.query_opt(
        "SELECT id::text FROM host_knowledge_libraries WHERE binding IS NOT NULL",
        &[],
    )? {
        let mut imported = super::agent(db, &agent)?;
        imported.library = Some(row.try_get(0)?);
        super::save_agent(db, &imported)?;
        crate::knowledge::multi::sync(db.tx, &agent, knowledge)?;
    }
    db.tx.execute("INSERT INTO ma_avatars(id) SELECT avatar FROM host_identities WHERE role='agent' AND avatar IS NOT NULL", &[])?;
    import_rows(
        db,
        "SELECT seq,id::text,title,channel,archived,activity_seq FROM host_threads WHERE seq>$1 ORDER BY seq LIMIT 128",
        |db, row| {
            import::import_thread(
                db,
                &agent,
                LegacyThread {
                    id: row.try_get("id")?,
                    title: row.try_get("title")?,
                    channel: row.try_get("channel")?,
                    archived: row.try_get("archived")?,
                    activity_seq: row.try_get("activity_seq")?,
                },
            )
        },
    )?;
    import_rows(
        db,
        "SELECT seq,id,chat::text,text,answer,state,sent_at,answered_at,origin='push' AS push,
                EXISTS(SELECT FROM host_attachments a WHERE a.turn=t.id) AS files
         FROM host_turns t WHERE seq>$1 ORDER BY seq LIMIT 128",
        |db, row| {
            let id: Uuid = row.try_get("id")?;
            let attachments = if row.try_get("files")? {
                files::attachments(db.tx, id)?
            } else {
                Vec::new()
            };
            import::import_turn(
                db,
                &agent,
                LegacyTurn {
                    id: id.to_string(),
                    chat: row.try_get("chat")?,
                    text: row.try_get("text")?,
                    answer: row.try_get("answer")?,
                    state: row.try_get("state")?,
                    sent_at: row.try_get("sent_at")?,
                    answered_at: row.try_get("answered_at")?,
                    // Hosted origins are start, send and push; no persisted system turns.
                    push: row.try_get("push")?,
                    system: false,
                    attachments,
                },
            )
        },
    )?;
    db.tx.execute(
        "INSERT INTO ma_attachments(id,chat,round_id,position)
         SELECT a.id,t.chat::text,t.id::text,a.position FROM host_attachments a JOIN host_turns t ON t.id=a.turn",
        &[],
    )?;
    import_rows(
        db,
        "SELECT seq,turn::text,id,text,recorded_at FROM host_updates WHERE seq>$1 ORDER BY seq LIMIT 128",
        |db, row| {
            import::import_activity(
                db,
                row.try_get("turn")?,
                Activity {
                    id: row.try_get("id")?,
                    text: row.try_get("text")?,
                    at: row.try_get("recorded_at")?,
                },
            )
        },
    )?;
    import_rows(
        db,
        "SELECT n.seq,t.chat::text,n.request::text,n.preview,n.unread FROM host_inbox n
         JOIN host_turns t ON t.id=n.request WHERE n.seq>$1 ORDER BY n.seq LIMIT 128",
        |db, row| {
            import::import_inbox(
                db,
                &agent,
                row.try_get("chat")?,
                row.try_get("request")?,
                row.try_get("preview")?,
                row.try_get("unread")?,
            )
        },
    )
}
