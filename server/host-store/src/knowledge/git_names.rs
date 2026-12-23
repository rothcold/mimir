use crate::Result;
use postgres::Transaction;
use std::collections::HashSet;
use uuid::Uuid;

pub(super) const GLOBAL: &str = "knowledge-base";

/// A selector within the authenticated key's workspace, never a filesystem path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitTarget {
    Id(Uuid),
    Named { username: String, name: String },
}

impl From<Uuid> for GitTarget {
    fn from(id: Uuid) -> Self {
        Self::Id(id)
    }
}

impl GitTarget {
    pub fn parse(path: &str) -> Option<Self> {
        if let Some((username, name)) = path.split_once('/') {
            return Self::named(username, name);
        }
        let id = Uuid::parse_str(path).ok()?;
        (id.hyphenated().to_string() == path).then_some(Self::Id(id))
    }

    pub(super) fn named(username: &str, name: &str) -> Option<Self> {
        // Preserve exact usernames. Never map two accounts to the same normalized spelling.
        if username.is_empty()
            || username.len() > 128
            || username.starts_with(['.', '-'])
            || username.contains("..")
            || username.ends_with('.')
            || !username
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
            || name.is_empty()
            || name.len() > 240
            || name.starts_with('-')
            || !name.chars().all(|c| c.is_alphanumeric() || c == '-')
        {
            return None;
        }
        Some(Self::Named {
            username: username.into(),
            name: name.into(),
        })
    }
}

fn stem(display: &str) -> String {
    let mut name = display
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase();
    if name.is_empty() {
        return "agent".into();
    }
    // Leave room for the numeric suffix and .git in a local checkout's directory name.
    name.truncate(name.floor_char_boundary(210));
    name.trim_end_matches('-').to_owned()
}

fn available(base: String, taken: &HashSet<String>) -> String {
    let mut candidate = base.clone();
    let mut suffix = 2;
    while candidate == GLOBAL || taken.contains(&candidate) {
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
    candidate
}

/// Call with the workspace locked. Unbound libraries keep their names too.
pub(super) fn for_agent(tx: &mut Transaction<'_>, display: &str) -> Result<String> {
    let base = stem(display);
    let taken = tx
        .query(
            "SELECT git_name FROM host_knowledge_libraries WHERE starts_with(git_name,$1)",
            &[&base],
        )?
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    Ok(available(base, &taken))
}

pub(crate) fn migrate_git_names(tx: &mut Transaction<'_>) -> Result<()> {
    tx.batch_execute(include_str!("../../migrations/010_knowledge_git_names.sql"))?;
    let mut taken = HashSet::new();
    for row in tx.query(
        "SELECT id,kind,name FROM host_knowledge_libraries ORDER BY created_at,id",
        &[],
    )? {
        let name = if row.get::<_, &str>(1) == "global" {
            GLOBAL.to_owned()
        } else {
            available(stem(row.get(2)), &taken)
        };
        tx.execute(
            "UPDATE host_knowledge_libraries SET git_name=$2 WHERE id=$1",
            &[&row.get::<_, Uuid>(0), &name],
        )?;
        taken.insert(name);
    }
    tx.batch_execute("ALTER TABLE host_knowledge_libraries ALTER COLUMN git_name SET NOT NULL")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_preserve_the_user_and_normalize_only_the_agent() {
        assert_eq!(stem(" Hermes / LAB #1 "), "hermes-lab-1");
        assert_eq!(stem("研究 助手"), "研究-助手");
        assert_eq!(stem("..//"), "agent");
        assert!(GitTarget::parse("Roth.cold_1/研究-助手").is_some());
        assert!(GitTarget::parse("a/b/c").is_none());
        assert!(GitTarget::named("a/b", "agent").is_none());
        assert!(GitTarget::named("old@email.test", "agent").is_none());
        let taken = HashSet::from(["hermes".into(), "hermes-2".into()]);
        assert_eq!(available("hermes".into(), &taken), "hermes-3");
        assert_eq!(available(GLOBAL.into(), &taken), "knowledge-base-2");
    }
}
