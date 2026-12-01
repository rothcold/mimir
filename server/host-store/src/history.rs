use crate::{DeviceScope, Error, Result, Store, directory::check_thread, files::attachment};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use postgres::{Row, Transaction};
use ring::hmac;
use rothcold_noise_protocol::{
    Attachment,
    v1::{MAX_RESULT, Turn, TurnState},
};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const PAGE_SIZE: usize = 20;
const CURSOR_SIZE: usize = 1 + 16 + 8 + 8 + 32;
const OLDER: u8 = 1;
const CHANGES: u8 = 2;

#[derive(Serialize)]
pub struct WindowTurn {
    #[serde(flatten)]
    pub turn: Turn,
    pub order_seq: String,
    pub has_updates: bool,
}

#[derive(Serialize)]
pub struct LatestHistory {
    pub items: Vec<WindowTurn>,
    pub older: Option<String>,
    pub since: String,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HistoryChanges {
    HistoryChanges {
        items: Vec<WindowTurn>,
        since: String,
        more: bool,
    },
    HistoryReset,
}

impl Store {
    /// Ascending v1 history. The caller maps an exclusive sequence to the legacy Cursor.
    pub fn history(
        &mut self,
        scope: &DeviceScope,
        chat: Uuid,
        after: i64,
    ) -> Result<Vec<(i64, Turn)>> {
        self.with_device(scope, |tx| {
            check_thread(tx,chat,false)?;
            let rows = tx.query("SELECT seq,id,text,state,answer,sent_at,answered_at FROM host_turns WHERE chat=$1 AND seq>$2 ORDER BY seq LIMIT 2", &[&chat,&after])?;
            Ok(project(tx,&rows)?.into_iter().map(|(seq,_,turn)| (seq,turn)).collect())
        })
    }

    pub fn latest_history(
        &mut self,
        scope: &DeviceScope,
        chat: Uuid,
        older: Option<&str>,
    ) -> Result<LatestHistory> {
        self.with_device(scope, |tx| {
            check_thread(tx,chat,false)?;
            let key = cursor_key(tx)?;
            let boundary = older.map(|c| decode(&key,c,OLDER,chat).ok_or(Error::Invalid("Invalid older history cursor"))).transpose()?;
            let before = boundary.map(|(seq, _)| seq);
            let head = match boundary { Some((_, head)) => head, None => highwater(tx,chat)? };
            let since = encode(&key,CHANGES,chat,head,0);
            let rows = tx.query("SELECT seq,id,text,state,answer,sent_at,answered_at FROM host_turns WHERE chat=$1 AND ($2::bigint IS NULL OR seq<$2) ORDER BY seq DESC LIMIT 21", &[&chat,&before])?;
            let updated = updated_turns(tx,&rows)?;
            let mut out = LatestHistory { items: Vec::new(), older: None, since };
            let mut previous = None;
            for (n,(seq,id,turn)) in project(tx,&rows)?.into_iter().take(PAGE_SIZE).enumerate() {
                out.items.push(WindowTurn { turn, order_seq: seq.to_string(), has_updates: updated.contains(&id) });
                // A cursor must be present even if the next row alone does not fit this page.
                out.older = (n + 1 < rows.len()).then(|| encode(&key,OLDER,chat,seq,head));
                if latest_size(&out)? > MAX_RESULT {
                    out.items.pop();
                    out.older = previous;
                    break;
                }
                previous = out.older.clone();
            }
            if (out.items.is_empty() && !rows.is_empty()) || latest_size(&out)? > MAX_RESULT { return Err(Error::Limit); }
            out.items.reverse();
            Ok(out)
        })
    }

    /// A delta projects the latest state of each changed turn, including turns outside loaded pages.
    pub fn history_changes(
        &mut self,
        scope: &DeviceScope,
        chat: Uuid,
        since: &str,
    ) -> Result<HistoryChanges> {
        self.with_device(scope, |tx| {
            check_thread(tx,chat,false)?;
            let key = cursor_key(tx)?;
            let head = highwater(tx,chat)?;
            let Some((after,_)) = decode(&key,since,CHANGES,chat).filter(|(v,_)| *v <= head) else { return Ok(HistoryChanges::HistoryReset); };
            let rows = tx.query("SELECT seq,revision,id,text,state,answer,sent_at,answered_at FROM host_turns WHERE chat=$1 AND revision>$2 ORDER BY revision LIMIT 21", &[&chat,&after])?;
            let updated = updated_turns(tx,&rows)?;
            let mut items = Vec::new();
            let mut more = false;
            let mut since = encode(&key,CHANGES,chat,head,0);
            for (n, ((seq,id,turn),row)) in project(tx,&rows)?.into_iter().zip(&rows).take(PAGE_SIZE).enumerate() {
                items.push(WindowTurn { turn, order_seq: seq.to_string(), has_updates: updated.contains(&id) });
                more = n + 1 < rows.len();
                let cursor = encode(&key,CHANGES,chat,if more { row.get("revision") } else { head },0);
                if changes_size(&items,&cursor,more)? > MAX_RESULT {
                    items.pop();
                    if items.is_empty() { return Err(Error::Limit); }
                    more = true;
                    break;
                }
                since = cursor;
            }
            // Page selection is by change position; client merge/render order is by insertion.
            items.sort_unstable_by(|a,b| a.order_seq.len().cmp(&b.order_seq.len()).then_with(|| a.order_seq.cmp(&b.order_seq)));
            Ok(HistoryChanges::HistoryChanges { items, since, more })
        })
    }
}

fn size(value: &impl Serialize) -> Result<usize> {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut output = Count(0);
    serde_json::to_writer(&mut output, value).map_err(|_| Error::Storage)?;
    Ok(output.0)
}
fn latest_size(page: &LatestHistory) -> Result<usize> {
    #[derive(Serialize)]
    struct Latest<'a> {
        r#type: &'static str,
        page: &'a LatestHistory,
    }
    size(&Latest {
        r#type: "latest_history",
        page,
    })
}
fn changes_size(items: &[WindowTurn], since: &str, more: bool) -> Result<usize> {
    #[derive(Serialize)]
    struct Changes<'a> {
        r#type: &'static str,
        items: &'a [WindowTurn],
        since: &'a str,
        more: bool,
    }
    size(&Changes {
        r#type: "history_changes",
        items,
        since,
        more,
    })
}
fn highwater(tx: &mut Transaction<'_>, chat: Uuid) -> Result<i64> {
    Ok(tx
        .query_opt(
            "SELECT revision FROM host_turns WHERE chat=$1 ORDER BY revision DESC LIMIT 1",
            &[&chat],
        )?
        .map_or(0, |r| r.get(0)))
}
fn cursor_key(tx: &mut Transaction<'_>) -> Result<hmac::Key> {
    let key: Option<Vec<u8>> = tx
        .query_one("SELECT cursor_key FROM host_workspace WHERE id", &[])?
        .get(0);
    let key = if let Some(key) = key {
        key
    } else {
        let bytes = crate::random::<32>()?.to_vec();
        tx.execute(
            "UPDATE host_workspace SET cursor_key=$1 WHERE id",
            &[&bytes],
        )?;
        bytes
    };
    Ok(hmac::Key::new(hmac::HMAC_SHA256, &key))
}
fn encode(key: &hmac::Key, query: u8, chat: Uuid, position: i64, head: i64) -> String {
    let mut bytes = [0; CURSOR_SIZE];
    bytes[0] = query;
    bytes[1..17].copy_from_slice(chat.as_bytes());
    bytes[17..25].copy_from_slice(&position.to_be_bytes());
    bytes[25..33].copy_from_slice(&head.to_be_bytes());
    let tag = hmac::sign(key, &bytes[..33]);
    bytes[33..].copy_from_slice(tag.as_ref());
    URL_SAFE_NO_PAD.encode(bytes)
}
fn decode(key: &hmac::Key, cursor: &str, query: u8, chat: Uuid) -> Option<(i64, i64)> {
    if cursor.len() != 87 {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(cursor).ok()?;
    if bytes.len() != CURSOR_SIZE || bytes[0] != query || bytes[1..17] != *chat.as_bytes() {
        return None;
    }
    hmac::verify(key, &bytes[..33], &bytes[33..]).ok()?;
    let position = i64::from_be_bytes(bytes[17..25].try_into().ok()?);
    let head = i64::from_be_bytes(bytes[25..33].try_into().ok()?);
    (position >= 0 && head >= 0).then_some((position, head))
}
fn updated_turns(tx: &mut Transaction<'_>, turns: &[Row]) -> Result<HashSet<Uuid>> {
    let ids: Vec<Uuid> = turns.iter().map(|r| r.get("id")).collect();
    Ok(tx.query("SELECT id FROM unnest($1::uuid[]) AS t(id) WHERE EXISTS(SELECT 1 FROM host_updates u WHERE u.turn=t.id)", &[&ids])?.into_iter().map(|row| row.get(0)).collect())
}
fn project(tx: &mut Transaction<'_>, turns: &[Row]) -> Result<Vec<(i64, Uuid, Turn)>> {
    let ids: Vec<Uuid> = turns.iter().map(|r| r.get("id")).collect();
    let mut files = HashMap::<Uuid, Vec<Attachment>>::new();
    for row in tx.query("SELECT turn,id,filename,mime,kind,size FROM host_attachments WHERE turn=ANY($1) ORDER BY turn,position", &[&ids])? {
        files.entry(row.get("turn")).or_default().push(attachment(&row));
    }
    turns
        .iter()
        .zip(ids)
        .map(|(row, id)| {
            Ok((
                row.get("seq"),
                id,
                Turn {
                    id: id.to_string(),
                    text: row.get("text"),
                    answer: row.get("answer"),
                    sent_at: row.try_get("sent_at")?,
                    answered_at: row.try_get("answered_at")?,
                    attachments: files.remove(&id).unwrap_or_default(),
                    state: match row.get::<_, &str>("state") {
                        "queued" => TurnState::Queued,
                        "reserved" => TurnState::Reserved,
                        "accepted" => TurnState::Accepted,
                        "unknown" => TurnState::Unknown,
                        "released" => TurnState::Released,
                        "answered" => TurnState::Answered,
                        _ => return Err(Error::Storage),
                    },
                },
            ))
        })
        .collect()
}
