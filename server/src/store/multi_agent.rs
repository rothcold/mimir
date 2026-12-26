//! SQLite multi-agent workspace. Schema installation is independent of the
//! one-way, opt-in import of the last writable legacy snapshot.
use rothcold_host_store::{
    Error, Result,
    multi::{
        db::{BINDINGS, Db, LOCAL_CONTROL, SCHEMA},
        import::{self, LegacyAgent, LegacyThread, LegacyTurn},
    },
};
use rothcold_noise_protocol::v1::{
    Attachment,
    multi_agent::{Activity, runtime::WorkspaceAction},
};
use rusqlite::{
    Connection, OptionalExtension, Transaction, TransactionBehavior, params, params_from_iter,
};
use serde_json::{Value, json};

#[cfg(test)]
mod tests;

pub(super) fn migrate(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(SCHEMA)?;
    tx.execute_batch(BINDINGS)?;
    tx.execute_batch(LOCAL_CONTROL)?;
    tx.execute_batch(
        "CREATE TABLE ma_attachments (
            id TEXT PRIMARY KEY REFERENCES attachments(id),
            chat TEXT NOT NULL, round_id TEXT NOT NULL,
            position INTEGER NOT NULL CHECK(position BETWEEN 0 AND 7),
            UNIQUE(round_id,position),
            FOREIGN KEY(round_id,chat) REFERENCES ma_rounds(id,chat)
        );",
    )
}

#[cfg(test)]
pub(crate) fn restore_v9(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "DROP TABLE ma_attachments; DROP TABLE ma_pairs; DROP TABLE ma_routes;
         DROP TABLE ma_title_jobs; DROP TABLE ma_bindings; DROP TABLE ma_handoffs;
         DROP TABLE ma_notices; DROP TABLE ma_updates; DROP TABLE ma_entries;
         DROP TABLE ma_deliveries; DROP TABLE ma_rounds; DROP TABLE ma_participants;
         DROP TABLE ma_conversations; DROP TABLE ma_agents; DROP TABLE ma_state;
         PRAGMA user_version=9;",
    )
}

pub(super) fn active(db: &Connection) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT enabled FROM ma_state WHERE singleton=1",
        [],
        |row| row.get(0),
    )
}

pub(crate) struct Workspace<'a, 'db> {
    pub tx: &'a Transaction<'db>,
}

impl<'a, 'db> Workspace<'a, 'db> {
    pub fn new(tx: &'a Transaction<'db>) -> Self {
        Self { tx }
    }
}

fn storage(_: rusqlite::Error) -> Error {
    Error::Storage
}

impl From<super::Error> for Error {
    fn from(error: super::Error) -> Self {
        match error {
            super::Error::Missing => Self::Missing,
            super::Error::Conflict(message) => Self::Conflict(message),
            super::Error::Sql(_) => Self::Storage,
        }
    }
}

fn attachment(row: &rusqlite::Row<'_>) -> rusqlite::Result<Attachment> {
    Ok(Attachment {
        id: row.get(0)?,
        filename: row.get(1)?,
        mime: row.get(2)?,
        kind: row.get(3)?,
        size: row.get(4)?,
    })
}

impl Db for Workspace<'_, '_> {
    fn execute(&mut self, sql: &str, args: &[&str]) -> Result<u64> {
        self.tx
            .execute(sql, params_from_iter(args))
            .map(|n| n as u64)
            .map_err(storage)
    }

    fn query(&mut self, sql: &str, args: &[&str]) -> Result<Vec<String>> {
        self.tx
            .prepare(sql)
            .map_err(storage)?
            .query_map(params_from_iter(args), |row| row.get(0))
            .map_err(storage)?
            .collect::<rusqlite::Result<_>>()
            .map_err(storage)
    }

    fn check_category_membership(&mut self, category: &str, agent: &str) -> Result<()> {
        if !self
            .query(
                "SELECT t.chat FROM placement t WHERE t.channel=? AND NOT EXISTS (
                SELECT 1 FROM ma_participants p WHERE p.chat=t.chat AND p.agent=?
            ) LIMIT 1",
                &[category, agent],
            )?
            .is_empty()
        {
            return Err(Error::Unauthorized);
        }
        Ok(())
    }

    fn workspace(&mut self, action: WorkspaceAction) -> Result<Value> {
        use super::archive;
        use WorkspaceAction::*;
        use rothcold_agent::workspace_page::Listing;

        let id = match action {
            List {} => return Ok(archive::active_directory(self.tx)?),
            ListCategories { cursor } => {
                return Ok(archive::workspace_page(
                    self.tx,
                    Listing::ListCategories { cursor },
                )?);
            }
            ListThreads {
                category_id,
                cursor,
            } => {
                return Ok(archive::workspace_page(
                    self.tx,
                    Listing::ListThreads {
                        category_id,
                        cursor,
                    },
                )?);
            }
            CreateCategory { name } => self.category(&name)?,
            RenameCategory { target_id, name } => {
                archive::rename_category(self.tx, &target_id, name.trim())?;
                target_id
            }
            ArchiveCategory { target_id } => {
                archive::set_category_archived(self.tx, &target_id, true)?;
                target_id
            }
            RenameThread { target_id, name } => {
                // store::rename opens its own transaction; keep cancellation inside this claim's lock.
                if self.execute(
                    "UPDATE chats SET title=? WHERE id=?",
                    &[name.trim(), &target_id],
                )? == 0
                {
                    return Err(Error::Missing);
                }
                crate::thread_titles::cancel(self.tx, &target_id)?;
                self.execute("DELETE FROM ma_title_jobs WHERE chat=?", &[&target_id])?;
                target_id
            }
            ArchiveThread { target_id } => {
                archive::set_thread_archived(self.tx, &target_id, true)?;
                target_id
            }
            CreateThread { .. } => return Err(Error::Invalid("Use multi-agent thread creation")),
        };
        Ok(json!({"id": id}))
    }

    fn category(&mut self, name: &str) -> Result<String> {
        let name = crate::short_label(name).map_err(|_| Error::Invalid("Invalid category name"))?;
        Ok(super::insert_category(self.tx, name)?)
    }

    fn create_thread(&mut self, id: &str, category: &str, title: &str) -> Result<()> {
        super::check_new_thread(self.tx, id, category)?;
        Ok(super::insert_thread(self.tx, id, category, title)?)
    }

    fn thread(&mut self, chat: &str) -> Result<(String, String, bool)> {
        self.tx
            .query_row(
                &format!(
                    "SELECT title,channel,chats.archived OR channels.archived {} WHERE chats.id=?",
                    super::archive::CHAT_DIRECTORY
                ),
                [chat],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(storage)?
            .ok_or(Error::Missing)
    }

    fn attach(&mut self, chat: &str, round: &str, ids: &[String]) -> Result<Vec<Attachment>> {
        if ids.len() > 8 {
            return Err(Error::Limit);
        }
        let mut files = Vec::with_capacity(ids.len());
        for (position, id) in ids.iter().enumerate() {
            let file = self
                .tx
                .query_row(
                    "SELECT id,filename,mime,kind,size FROM attachments
                     WHERE id=? AND purpose='turn' AND turn IS NULL
                     AND NOT EXISTS(SELECT 1 FROM ma_attachments m WHERE m.id=attachments.id)",
                    [id],
                    attachment,
                )
                .optional()
                .map_err(storage)?
                .ok_or(Error::Conflict("Attachment is not available for this turn"))?;
            self.tx
                .execute(
                    "INSERT INTO ma_attachments(id,chat,round_id,position) VALUES(?,?,?,?)",
                    params![id, chat, round, position],
                )
                .map_err(storage)?;
            files.push(file);
        }
        Ok(files)
    }

    fn check_avatar(&mut self, id: &str) -> Result<()> {
        if !crate::attachments::avatar_exists(self.tx, id, false).map_err(storage)? {
            return Err(Error::Invalid("Expected an existing avatar attachment"));
        }
        Ok(())
    }

    fn set_title(&mut self, chat: &str, title: &str) -> Result<()> {
        self.tx
            .execute(
                "UPDATE chats SET title=? WHERE id=? AND EXISTS (
                    SELECT 1 FROM ma_title_jobs WHERE chat=chats.id AND original_title=chats.title
                )",
                [title, chat],
            )
            .map_err(storage)?;
        Ok(())
    }
}

pub(crate) fn prepare(db: &mut Connection, enabled: bool) -> Result<()> {
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage)?;
    let activated = active(&tx).map_err(storage)?;
    if enabled {
        let mut workspace = Workspace::new(&tx);
        if !activated {
            backfill(&mut workspace)?;
            import::enable(&mut workspace)?;
        }
        rothcold_host_store::multi::recover(&mut workspace)?;
    } else if activated {
        return Err(Error::Conflict(
            "Multi-agent workspace requires ROTHCOLD_MULTI_AGENT=1",
        ));
    }
    tx.commit().map_err(storage)
}

fn backfill(db: &mut Workspace<'_, '_>) -> Result<()> {
    let tx = db.tx;
    let identity = tx
        .query_row(
            "SELECT name,avatar FROM identities WHERE role='agent'",
            [],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
        )
        .optional()
        .map_err(storage)?;
    let history: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM chats) OR EXISTS(SELECT 1 FROM backend_profiles)",
            [],
            |row| row.get(0),
        )
        .map_err(storage)?;
    if identity.is_none() && !history {
        return Ok(());
    }
    let (display_name, avatar) = identity.unwrap_or_default();
    // A standalone adapter bearer grants no agent-specific binding.
    let agent = import::import_agent(
        db,
        LegacyAgent {
            display_name,
            avatar,
            bound: false,
        },
    )?;
    let mut threads = tx.prepare(&format!(
        "SELECT chats.id,title,channel,chats.archived OR channels.archived,activity_seq {} ORDER BY chats.rowid",
        super::archive::CHAT_DIRECTORY,
    )).map_err(storage)?;
    for thread in threads
        .query_map([], |row| {
            Ok(LegacyThread {
                id: row.get(0)?,
                title: row.get(1)?,
                channel: row.get(2)?,
                archived: row.get(3)?,
                activity_seq: row.get(4)?,
            })
        })
        .map_err(storage)?
    {
        import::import_thread(db, &agent, thread.map_err(storage)?)?;
    }
    import_turns(db, &agent)?;
    let mut updates = tx
        .prepare("SELECT turn,id,text,recorded_at FROM turn_updates ORDER BY rowid")
        .map_err(storage)?;
    for update in updates
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                Activity {
                    id: row.get(1)?,
                    text: row.get(2)?,
                    at: row.get(3)?,
                },
            ))
        })
        .map_err(storage)?
    {
        let (delivery, item) = update.map_err(storage)?;
        import::import_activity(db, &delivery, item)?;
    }
    let mut notices = tx.prepare(
        "SELECT t.chat,n.request,n.preview,n.unread FROM notifications n JOIN turns t ON t.id=n.request ORDER BY n.rowid",
    ).map_err(storage)?;
    for notice in notices
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, bool>(3)?,
            ))
        })
        .map_err(storage)?
    {
        let (chat, delivery, preview, unread) = notice.map_err(storage)?;
        import::import_inbox(db, &agent, &chat, &delivery, &preview, unread)?;
    }
    Ok(())
}

fn import_turns(db: &mut Workspace<'_, '_>, agent: &str) -> Result<()> {
    let tx = db.tx;
    let mut files = tx
        .prepare(
            "SELECT id,filename,mime,kind,size FROM attachments WHERE turn=? ORDER BY position",
        )
        .map_err(storage)?;
    let mut turns = tx
        .prepare("SELECT id,chat,text,answer,state,sent_at,answered_at FROM turns ORDER BY rowid")
        .map_err(storage)?;
    for turn in turns
        .query_map([], |row| {
            let id: String = row.get(0)?;
            let text: String = row.get(2)?;
            let answer: Option<String> = row.get(3)?;
            let attachments = files
                .query_map([&id], attachment)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let push = text.is_empty() && attachments.is_empty() && answer.is_some();
            let system = crate::approvals::is_control(&text)
                && answer.as_deref() == Some(super::EXPIRED_APPROVAL_REPLY);
            Ok(LegacyTurn {
                id,
                chat: row.get(1)?,
                text,
                answer,
                state: row.get(4)?,
                sent_at: row.get(5)?,
                answered_at: row.get(6)?,
                push,
                system,
                attachments,
            })
        })
        .map_err(storage)?
    {
        import::import_turn(db, agent, turn.map_err(storage)?)?;
    }
    tx.execute(
        "INSERT INTO ma_attachments(id,chat,round_id,position)
         SELECT a.id,t.chat,t.id,a.position FROM attachments a JOIN turns t ON t.id=a.turn",
        [],
    )
    .map_err(storage)?;
    Ok(())
}
