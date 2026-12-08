//! Wire contract shared by the two Hermes workspace bridges (not the device history API).
use rothcold_host_store::WORKSPACE_PAGE_SIZE;
use serde::{Deserialize, Deserializer, de::Error};
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum Listing {
    ListCategories {
        #[serde(default, deserialize_with = "cursor")]
        cursor: i64,
    },
    ListThreads {
        #[serde(deserialize_with = "category")]
        category_id: String,
        #[serde(default, deserialize_with = "cursor")]
        cursor: i64,
    },
}

fn cursor<'de, D: Deserializer<'de>>(de: D) -> Result<i64, D::Error> {
    let text = String::deserialize(de)?;
    text.parse::<i64>()
        .ok()
        .filter(|&n| n > 0 && n.to_string() == text)
        .ok_or_else(|| D::Error::custom("Invalid workspace listing cursor"))
}

fn category<'de, D: Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    let id = String::deserialize(de)?;
    if !crate::valid_workspace_id(&id) {
        return Err(D::Error::custom("Invalid category ID"));
    }
    Ok(id)
}

pub fn response(key: &str, rows: impl IntoIterator<Item = (i64, Value)>) -> Value {
    let mut rows = rows.into_iter();
    let mut last = 0;
    let items: Vec<_> = rows
        .by_ref()
        .take(WORKSPACE_PAGE_SIZE)
        .map(|(seq, item)| {
            last = seq;
            item
        })
        .collect();
    let next = rows.next().map(|_| last.to_string());
    json!({(key): items, "next_cursor": next})
}
