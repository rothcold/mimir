//! Both implementations run in an existing workspace write transaction. The
//! portable queries use `?` once per string parameter, and return a single TEXT column.
use crate::{Error, Result};
use rothcold_noise_protocol::v1::{Attachment, multi_agent::runtime::WorkspaceAction};
use serde::{Serialize, de::DeserializeOwned};

pub const SCHEMA: &str = include_str!("schema.sql");
pub const BINDINGS: &str = include_str!("bindings.sql");
pub const CONTROL: &str = include_str!("control.sql");
pub const LOCAL_CONTROL: &str = include_str!("local_control.sql");

pub trait Db {
    fn execute(&mut self, sql: &str, args: &[&str]) -> Result<u64>;
    fn query(&mut self, sql: &str, args: &[&str]) -> Result<Vec<String>>;
    fn check_category_membership(&mut self, category: &str, agent: &str) -> Result<()>;
    fn workspace(&mut self, action: WorkspaceAction) -> Result<serde_json::Value>;
    fn category(&mut self, name: &str) -> Result<String>;
    fn create_thread(&mut self, id: &str, category: &str, title: &str) -> Result<()>;
    /// Current title, placement, effective archive state. Never resolves DMs.
    fn thread(&mut self, chat: &str) -> Result<(String, String, bool)>;
    fn attach(&mut self, chat: &str, round: &str, ids: &[String]) -> Result<Vec<Attachment>>;
    fn check_avatar(&mut self, id: &str) -> Result<()>;
    fn set_title(&mut self, chat: &str, title: &str) -> Result<()>;
}

pub(super) fn one(db: &mut impl Db, sql: &str, args: &[&str]) -> Result<Option<String>> {
    let mut rows = db.query(sql, args)?;
    if rows.len() > 1 {
        return Err(Error::Storage);
    }
    Ok(rows.pop())
}

pub(super) fn encode<T: Serialize + ?Sized>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|_| Error::Storage)
}

pub(super) fn decode<T: DeserializeOwned>(text: &str) -> Result<T> {
    serde_json::from_str(text).map_err(|_| Error::Storage)
}

pub(super) fn next(db: &mut impl Db) -> Result<String> {
    one(
        db,
        "UPDATE ma_state SET seq=seq+1 WHERE singleton=1 RETURNING CAST(seq AS TEXT)",
        &[],
    )?
    .ok_or(Error::Storage)
}

pub(super) fn id() -> Result<String> {
    Ok(crate::new_id()?.to_string())
}
