//! Timeline pages use round order; refreshes and notifications use commit order.
use super::db::{Db, decode, encode, one};
use super::{Delivery, INVALID, cursor};
use crate::{Error, Result};
use rothcold_noise_protocol::v1::{
    MAX_HISTORY_ITEMS, MAX_RESULT, Outcome,
    multi_agent::{Command, Notice, Response},
};
use serde::Serialize;

#[cfg(test)]
mod tests;

pub(super) fn device(db: &mut impl Db, command: Command) -> Result<Response> {
    match command {
        Command::History { chat, older } => history(db, &chat, older),
        Command::Changes { chat, since } => changes(db, &chat, &since),
        Command::Work { chat, agent, after } => {
            work(db, chat.as_deref(), agent.as_deref(), after.as_deref())
        }
        Command::Activity { delivery, after } => PAGE.read(
            db,
            "SELECT CAST(seq AS TEXT) || ' ' || payload FROM ma_updates
             WHERE delivery=? AND seq>CAST(? AS BIGINT) ORDER BY seq",
            &[&delivery, &cursor(after.as_deref())?.to_string()],
            decode,
            |items, next| Response::Activity { items, next },
        ),
        Command::Inbox { after } => {
            let before = match after.as_deref() {
                Some(value) => cursor(Some(value))?,
                None => i64::MAX,
            };
            PAGE.read(
                db,
                "SELECT CAST(seq AS TEXT) || ' ' || CAST(unread AS TEXT) || ':' || payload
                 FROM ma_notices WHERE seq<CAST(? AS BIGINT) ORDER BY seq DESC",
                &[&before.to_string()],
                |row| {
                    let (unread, payload) = split(row)?;
                    let mut notice: Notice = decode(payload)?;
                    notice.unread = unread == "1";
                    Ok(notice)
                },
                |items, next| Response::Inbox { items, next },
            )
        }
        Command::Read { chat, delivery } => {
            if db.execute(
                "UPDATE ma_notices SET unread=0 WHERE chat=? AND delivery=?",
                &[&chat, &delivery],
            )? != 1
            {
                return Err(Error::Missing);
            }
            Ok(Response::Ok)
        }
        Command::ReadThread { chat } => {
            revision(db, &chat)?;
            db.execute(
                "UPDATE ma_notices SET unread=0 WHERE chat=? AND unread=1",
                &[&chat],
            )?;
            Ok(Response::Ok)
        }
        _ => Err(INVALID),
    }
}

fn revision(db: &mut impl Db, chat: &str) -> Result<String> {
    one(
        db,
        "SELECT CAST(seq AS TEXT) FROM ma_state WHERE singleton=1
         AND EXISTS (SELECT 1 FROM ma_conversations WHERE id=?)",
        &[chat],
    )?
    .ok_or(Error::Missing)
}

pub(super) fn history(db: &mut impl Db, chat: &str, older: Option<String>) -> Result<Response> {
    let (position, seq) = match older.as_deref() {
        Some(value) => {
            let (position, seq) = value.split_once(':').ok_or(INVALID)?;
            (cursor(Some(position))?, cursor(Some(seq))?)
        }
        None => (i64::MAX, i64::MAX),
    };
    let revision = revision(db, chat)?;
    PAGE.read(
        db,
        "SELECT CAST(position AS TEXT) || ':' || CAST(seq AS TEXT) || ' ' || payload
         FROM ma_entries WHERE chat=? AND (position,seq)<(CAST(? AS BIGINT),CAST(? AS BIGINT))
         ORDER BY position DESC,seq DESC",
        &[chat, &position.to_string(), &seq.to_string()],
        decode,
        |mut items, older| {
            items.reverse();
            Response::History {
                items,
                older,
                revision: revision.clone(),
            }
        },
    )
}

fn changes(db: &mut impl Db, chat: &str, since: &str) -> Result<Response> {
    let from = if since == "0" {
        0
    } else {
        cursor(Some(since))?
    };
    let revision = revision(db, chat)?;
    let high: i64 = revision.parse().map_err(|_| Error::Storage)?;
    if from > high {
        return Ok(Response::Reset);
    }
    // The wire entries don't carry positions. Only append when the entire delta
    // follows the previously visible timeline, including within this page.
    let mut position = 0;
    if from > 0 && from < high {
        let last = one(
            db,
            "SELECT CAST(position AS TEXT) FROM ma_entries
             WHERE chat=? AND seq<=CAST(? AS BIGINT) ORDER BY position DESC,seq DESC LIMIT 1",
            &[chat, since],
        )?;
        if let Some(last) = last {
            position = last.parse::<i64>().map_err(|_| Error::Storage)?;
        }
    }
    let mut reset = false;
    let page = PAGE.read(
        db,
        "SELECT CAST(seq AS TEXT) || ' ' || CAST(position AS TEXT) || ':' || payload
         FROM ma_entries WHERE chat=? AND seq>CAST(? AS BIGINT) ORDER BY seq",
        &[chat, since],
        |row| {
            let (current, payload) = split(row)?;
            let current = current.parse::<i64>().map_err(|_| Error::Storage)?;
            reset |= current < position;
            position = current;
            decode(payload)
        },
        |items, next| Response::Changes {
            items,
            more: next.is_some(),
            revision: match next {
                Some(seq) => seq,
                None => revision.clone(),
            },
        },
    )?;
    Ok(if reset { Response::Reset } else { page })
}

fn work(
    db: &mut impl Db,
    chat: Option<&str>,
    agent: Option<&str>,
    after: Option<&str>,
) -> Result<Response> {
    let mut sql = String::from(
        "SELECT CAST(seq AS TEXT) || ' ' || payload FROM ma_deliveries
         WHERE seq>CAST(? AS BIGINT) AND state IN ('queued','reserved','accepted','unknown')",
    );
    let after = cursor(after)?.to_string();
    let mut args = vec![after.as_str()];
    if let Some(chat) = chat {
        sql.push_str(" AND chat=?");
        args.push(chat);
    }
    if let Some(agent) = agent {
        sql.push_str(" AND agent=?");
        args.push(agent);
    }
    sql.push_str(" ORDER BY seq");
    WORK.read(
        db,
        &sql,
        &args,
        |row| {
            let mut work = decode::<Delivery>(row)?.work;
            work.approval = None;
            Ok(work)
        },
        |items, next| Response::Work { items, next },
    )
}

fn split(row: &str) -> Result<(&str, &str)> {
    row.split_once(':').ok_or(Error::Storage)
}

struct Limits {
    count: usize,
    bytes: usize,
}

const PAGE: Limits = Limits {
    count: MAX_HISTORY_ITEMS,
    bytes: MAX_RESULT,
};
// Leave room for transient approval cards added after the database read.
const WORK: Limits = Limits {
    count: 8,
    bytes: MAX_RESULT / 2,
};

impl Limits {
    // Each SQL row is "cursor payload". Probe one extra row and size the exact
    // Noise result, including cursor and envelope, without re-encoding old items.
    fn read<T: Serialize>(
        &self,
        db: &mut impl Db,
        sql: &str,
        args: &[&str],
        parse: impl FnMut(&str) -> Result<T>,
        response: impl Fn(Vec<T>, Option<String>) -> Response,
    ) -> Result<Response> {
        let rows = db.query(&format!("{sql} LIMIT {}", self.count + 1), args)?;
        self.fit(&rows, parse, response)
    }

    fn fit<T: Serialize>(
        &self,
        rows: &[String],
        mut parse: impl FnMut(&str) -> Result<T>,
        response: impl Fn(Vec<T>, Option<String>) -> Response,
    ) -> Result<Response> {
        let mut items = Vec::new();
        let mut bytes = 0;
        let mut next = None;
        for (index, row) in rows.iter().take(self.count).enumerate() {
            let (cursor, payload) = row.split_once(' ').ok_or(Error::Storage)?;
            let item = parse(payload)?;
            let continuation = (index + 1 < rows.len()).then(|| cursor.to_owned());
            let envelope = Outcome::MultiAgent {
                result: Box::new(response(Vec::new(), continuation.clone())),
            };
            bytes += usize::from(index > 0) + encode(&item)?.len();
            if bytes + encode(&envelope)?.len() > self.bytes {
                if items.is_empty() {
                    return Err(Error::Limit);
                }
                break;
            }
            items.push(item);
            next = continuation;
        }
        Ok(response(items, next))
    }
}
