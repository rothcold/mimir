//! Server-owned `pre-receive` checks (ADR 0003 D3, D4 and D12). The hook process runs inside
//! `git receive-pack`; it receives its policy from the server, never from the client.
use super::content;
use super::repo::{Error as GitError, Oid, exec, isolated};
use rothcold_noise_protocol::v1::KnowledgeRule as Rule;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, time::Duration};
use tokio::process::Command;

pub const MAX_COMMITS: usize = 1000;
const MAX_OBJECT_BYTES: usize = 256 << 20;
const TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pusher {
    User,
    Agent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryKind {
    Global,
    Agent,
}

/// What one Git identity may do in one library. Built by the server for each session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub pusher: Pusher,
    /// The identity's ref prefix component: `user`, or the Agent binding ID.
    pub id: String,
    pub library: LibraryKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Update {
    pub old: Option<String>,
    pub new: Option<String>,
    pub reference: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Rejection(pub String);

impl Policy {
    /// `hideRefs` entries: hide everything, then expose what this identity may see.
    pub fn visible(&self) -> Vec<String> {
        let mut refs = vec!["refs/".to_owned(), "!refs/heads/main".to_owned()];
        match (self.pusher, self.library) {
            (Pusher::User, _) => {
                refs.push("!refs/heads/proposals/".into());
                refs.push("!refs/heads/work/".into());
            }
            (Pusher::Agent, LibraryKind::Global) => {
                refs.push(format!("!refs/heads/proposals/{}/", self.id));
            }
            (Pusher::Agent, LibraryKind::Agent) => {
                refs.push(format!("!refs/heads/work/{}/", self.id));
            }
        }
        refs
    }

    /// D3: who may create, fast-forward or delete each ref. Non-fast-forward updates are
    /// refused separately by `receive.denyNonFastForwards`.
    pub fn allows(&self, update: &Update) -> Result<(), Rejection> {
        let reference = update.reference.as_str();
        let deny = |reason: &str| Err(Rejection(format!("{reason} {reference}")));
        if reference == "refs/heads/main" {
            if update.new.is_none() {
                return deny("cannot delete");
            }
            return match (self.pusher, self.library) {
                (Pusher::User, _) | (Pusher::Agent, LibraryKind::Agent) => Ok(()),
                (Pusher::Agent, LibraryKind::Global) => deny(
                    "the global library accepts Agent changes only as proposals; push to refs/heads/proposals/<id>/<name>, not",
                ),
            };
        }
        let owned = |namespace: &str| {
            reference
                .strip_prefix(namespace)
                .and_then(|rest| rest.strip_prefix(self.id.as_str()))
                .and_then(|rest| rest.strip_prefix('/'))
                .is_some_and(|name| !name.is_empty())
        };
        let allowed = match (self.pusher, self.library) {
            (Pusher::Agent, LibraryKind::Global) => owned("refs/heads/proposals/"),
            (Pusher::Agent, LibraryKind::Agent) | (Pusher::User, _) => owned("refs/heads/work/"),
        };
        if allowed {
            Ok(())
        } else {
            deny("ref not allowed")
        }
    }
}

pub fn parse_updates(input: &str) -> Result<Vec<Update>, Rejection> {
    let zero = |v: &str| v.bytes().all(|b| b == b'0');
    input
        .lines()
        .filter(|l| !l.is_empty())
        .map(|line| {
            let mut fields = line.split(' ');
            match (fields.next(), fields.next(), fields.next(), fields.next()) {
                (Some(old), Some(new), Some(reference), None)
                    if Oid::parse(old).is_some() && Oid::parse(new).is_some() =>
                {
                    Ok(Update {
                        old: (!zero(old)).then(|| old.to_owned()),
                        new: (!zero(new)).then(|| new.to_owned()),
                        reference: reference.to_owned(),
                    })
                }
                _ => Err(Rejection("invalid update".into())),
            }
        })
        .collect()
}

/// The hook environment: either every object (quarantine plus repository) or only the new
/// objects of this push.
fn hook_git(new_only: bool) -> Command {
    let mut command = isolated(None);
    for name in ["GIT_DIR", "GIT_OBJECT_DIRECTORY", "GIT_QUARANTINE_PATH"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    if std::env::var_os("GIT_DIR").is_none() {
        command.env("GIT_DIR", ".");
    }
    if !new_only && let Some(value) = std::env::var_os("GIT_ALTERNATE_OBJECT_DIRECTORIES") {
        command.env("GIT_ALTERNATE_OBJECT_DIRECTORIES", value);
    }
    command
}

async fn git(
    new_only: bool,
    args: &[&str],
    input: Option<&[u8]>,
    max: usize,
) -> Result<Vec<u8>, Rejection> {
    let mut command = hook_git(new_only);
    command.args(args);
    match exec(command, input, max, TIMEOUT).await {
        Ok((0, out)) => Ok(out),
        Err(GitError::Limit) => Err(Rejection("push too large".into())),
        _ => Err(Rejection("unable to check push".into())),
    }
}

fn reject(rule: Rule, label: &str) -> Rejection {
    Rejection(format!("{} {label}", content::rule_name(rule)))
}

/// Over quota, allow ref deletion or a linear series of deletion-only commits.
/// Checking just the tip would allow new content in intermediate commits.
async fn deletions_only(update: &Update) -> Result<(), Rejection> {
    let Some(new) = &update.new else {
        return Ok(());
    };
    let limit = || Rejection("library storage limit reached; only deletions allowed".into());
    let old = update.old.as_deref().ok_or_else(limit)?;
    let history = git(
        false,
        &[
            "log",
            "--format=%P",
            "--name-status",
            "--no-renames",
            "--no-color",
            &format!("{old}..{new}"),
        ],
        None,
        64 << 20,
    )
    .await?;
    let mut needs_deletion = false;
    for line in history.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        if line.starts_with(b"D\t") {
            needs_deletion = false;
        } else if !needs_deletion && line.len() == 40 && line.iter().all(u8::is_ascii_hexdigit) {
            // Exactly one parent, followed by at least one deletion before the next commit.
            needs_deletion = true;
        } else {
            return Err(limit());
        }
    }
    if history.is_empty() || needs_deletion {
        return Err(limit());
    }
    Ok(())
}

/// Checks a whole push before any ref moves. Any violation rejects every update.
pub async fn check(
    policy: &Policy,
    updates: &[Update],
    delete_only: bool,
) -> Result<(), Rejection> {
    for update in updates {
        policy.allows(update)?;
        if delete_only {
            deletions_only(update).await?;
        }
    }
    let tips: Vec<&str> = updates.iter().filter_map(|u| u.new.as_deref()).collect();
    if tips.is_empty() {
        return Ok(());
    }
    let names = object_paths(&tips).await?;
    check_objects(&names, delete_only).await?;
    check_commits(&tips).await?;
    for tip in tips {
        check_tree(tip).await?;
    }
    Ok(())
}

/// Best-effort labels for rejection messages: new objects reachable from the pushed tips.
async fn object_paths(tips: &[&str]) -> Result<HashMap<String, String>, Rejection> {
    let mut args = vec!["rev-list", "--objects"];
    args.extend(tips.iter().copied());
    args.extend(["--not", "--all"]);
    let out = git(false, &args, None, 64 << 20).await?;
    Ok(String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(oid, path)| (oid.to_owned(), path.to_owned()))
        .collect())
}

/// D4: every object in the quarantine, reachable or not.
async fn check_objects(
    names: &HashMap<String, String>,
    delete_only: bool,
) -> Result<(), Rejection> {
    let listing = git(
        true,
        &[
            "cat-file",
            "--batch-all-objects",
            "--batch-check=%(objectname) %(objecttype) %(objectsize)",
        ],
        None,
        64 << 20,
    )
    .await?;
    let mut wanted = Vec::new();
    let mut total = 0usize;
    for line in String::from_utf8_lossy(&listing).lines() {
        let mut fields = line.split(' ');
        let (Some(oid), Some(kind), Some(size)) = (fields.next(), fields.next(), fields.next())
        else {
            return Err(Rejection("unable to check push".into()));
        };
        let size: usize = size
            .parse()
            .map_err(|_| Rejection("unable to check push".into()))?;
        let label = names.get(oid).map_or(oid, String::as_str);
        match kind {
            "blob" if delete_only => {
                return Err(Rejection(
                    "library storage limit reached; only deletions allowed".into(),
                ));
            }
            "blob" if size > content::MAX_FILE => return Err(reject(Rule::TooLarge, label)),
            "commit" if size > content::MAX_MESSAGE + 4096 => {
                return Err(reject(Rule::TooLarge, label));
            }
            "blob" | "tree" | "commit" => (),
            _ => return Err(Rejection(format!("tags are not allowed {label}"))),
        }
        total += size;
        if total > MAX_OBJECT_BYTES {
            return Err(Rejection("push too large".into()));
        }
        wanted.push(oid.to_owned());
    }
    if wanted.is_empty() {
        return Ok(());
    }
    let input = wanted.join("\n") + "\n";
    let out = git(
        true,
        &["cat-file", "--batch"],
        Some(input.as_bytes()),
        MAX_OBJECT_BYTES + wanted.len() * 128,
    )
    .await?;
    let mut rest = out.as_slice();
    while !rest.is_empty() {
        let end = rest
            .iter()
            .position(|b| *b == b'\n')
            .ok_or_else(|| Rejection("unable to check push".into()))?;
        let header = String::from_utf8_lossy(&rest[..end]).into_owned();
        let mut fields = header.split(' ');
        let (Some(oid), Some(kind), Some(size)) = (
            fields.next(),
            fields.next(),
            fields.next().and_then(|s| s.parse::<usize>().ok()),
        ) else {
            return Err(Rejection("unable to check push".into()));
        };
        let body = rest
            .get(end + 1..end + 1 + size)
            .ok_or_else(|| Rejection("unable to check push".into()))?;
        rest = rest.get(end + 2 + size..).unwrap_or_default();
        let path = names.get(oid).map(String::as_str);
        let label = path.unwrap_or(oid);
        match kind {
            "blob" => {
                content::text(body).map_err(|rule| reject(rule, label))?;
            }
            "tree" => check_tree_object(body, path, label)?,
            "commit" => {
                let message = body
                    .windows(2)
                    .position(|w| w == b"\n\n")
                    .map_or(&[][..], |at| &body[at + 2..]);
                content::message(message).map_err(|rule| reject(rule, label))?;
            }
            _ => return Err(Rejection("unable to check push".into())),
        }
    }
    Ok(())
}

/// Raw tree object: `<mode> <name>\0<20-byte id>` entries.
fn check_tree_object(mut body: &[u8], path: Option<&str>, label: &str) -> Result<(), Rejection> {
    let mut names = Vec::new();
    while !body.is_empty() {
        let space = body
            .iter()
            .position(|b| *b == b' ')
            .ok_or_else(|| Rejection("unable to check push".into()))?;
        let nul = body
            .iter()
            .position(|b| *b == 0)
            .ok_or_else(|| Rejection("unable to check push".into()))?;
        let mode = std::str::from_utf8(&body[..space])
            .map_err(|_| Rejection("unable to check push".into()))?;
        let name =
            std::str::from_utf8(&body[space + 1..nul]).map_err(|_| reject(Rule::Path, label))?;
        let entry = match path {
            Some("") | None => name.to_owned(),
            Some(path) => format!("{path}/{name}"),
        };
        content::mode(mode).map_err(|rule| reject(rule, &entry))?;
        content::segment(name).map_err(|rule| reject(rule, &entry))?;
        names.push(name.to_owned());
        body = body
            .get(nul + 21..)
            .ok_or_else(|| Rejection("unable to check push".into()))?;
    }
    content::collisions(names.iter().map(String::as_str)).map_err(|rule| reject(rule, label))
}

/// New commits: count limit, and full path rules on every path each one adds or changes.
async fn check_commits(tips: &[&str]) -> Result<(), Rejection> {
    let mut args = vec![
        "log",
        "-z",
        "--format=%x01%H",
        "--name-only",
        "--no-renames",
        "--diff-merges=first-parent",
    ];
    args.extend(tips.iter().copied());
    args.extend(["--not", "--all"]);
    let out = git(false, &args, None, 64 << 20).await?;
    let mut commits = 0;
    for field in out.split(|b| *b == 0) {
        for item in field.split(|b| *b == b'\n').filter(|i| !i.is_empty()) {
            if item.first() == Some(&1) {
                commits += 1;
                if commits > MAX_COMMITS {
                    return Err(Rejection(format!("more than {MAX_COMMITS} new commits")));
                }
                continue;
            }
            let path =
                std::str::from_utf8(item).map_err(|_| reject(Rule::Path, "(invalid UTF-8)"))?;
            content::path(path).map_err(|rule| reject(rule, path))?;
        }
    }
    Ok(())
}

/// D12 limits on the resulting tree of a pushed ref.
async fn check_tree(tip: &str) -> Result<(), Rejection> {
    let out = git(
        false,
        &["ls-tree", "-r", "-z", "-l", "--full-tree", tip],
        None,
        64 << 20,
    )
    .await?;
    let mut count = 0usize;
    let mut bytes = 0u64;
    for record in out.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        count += 1;
        let meta = record.split(|b| *b == b'\t').next().unwrap_or_default();
        bytes += String::from_utf8_lossy(meta)
            .split_ascii_whitespace()
            .nth(3)
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
    }
    if count > content::MAX_FILES || bytes > content::MAX_TREE_BYTES {
        return Err(Rejection("library too large".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(reference: &str, new: bool) -> Update {
        Update {
            old: None,
            new: new.then(|| "1".repeat(40)),
            reference: reference.to_owned(),
        }
    }

    #[test]
    fn ref_rules_follow_adr_0003_d3() {
        let user = Policy {
            pusher: Pusher::User,
            id: "user".into(),
            library: LibraryKind::Global,
        };
        let agent_global = Policy {
            pusher: Pusher::Agent,
            id: "a1".into(),
            library: LibraryKind::Global,
        };
        let agent_own = Policy {
            pusher: Pusher::Agent,
            id: "a1".into(),
            library: LibraryKind::Agent,
        };
        for policy in [&user, &agent_own] {
            assert!(policy.allows(&update("refs/heads/main", true)).is_ok());
        }
        assert!(
            agent_global
                .allows(&update("refs/heads/main", true))
                .is_err()
        );
        for policy in [&user, &agent_global, &agent_own] {
            assert!(policy.allows(&update("refs/heads/main", false)).is_err());
            for denied in [
                "refs/tags/v1",
                "refs/heads/other",
                "refs/mimir/pending/x",
                "refs/notes/commits",
                "refs/heads/work/",
                "HEAD",
            ] {
                assert!(policy.allows(&update(denied, true)).is_err(), "{denied}");
            }
        }
        assert!(
            agent_global
                .allows(&update("refs/heads/proposals/a1/fix", true))
                .is_ok()
        );
        assert!(
            agent_global
                .allows(&update("refs/heads/proposals/a1/fix", false))
                .is_ok()
        );
        assert!(
            agent_global
                .allows(&update("refs/heads/proposals/a2/fix", true))
                .is_err()
        );
        assert!(
            agent_global
                .allows(&update("refs/heads/proposals/a1/", true))
                .is_err()
        );
        assert!(
            agent_global
                .allows(&update("refs/heads/work/a1/x", true))
                .is_err()
        );
        assert!(
            agent_own
                .allows(&update("refs/heads/work/a1/x/y", true))
                .is_ok()
        );
        assert!(
            agent_own
                .allows(&update("refs/heads/proposals/a1/x", true))
                .is_err()
        );
        assert!(user.allows(&update("refs/heads/work/user/x", true)).is_ok());
        assert!(user.allows(&update("refs/heads/work/a1/x", true)).is_err());
        assert!(
            user.allows(&update("refs/heads/proposals/a1/x", true))
                .is_err()
        );
    }

    #[test]
    fn hidden_refs_expose_only_the_identity_namespaces() {
        let agent = Policy {
            pusher: Pusher::Agent,
            id: "a1".into(),
            library: LibraryKind::Global,
        };
        assert_eq!(
            agent.visible(),
            ["refs/", "!refs/heads/main", "!refs/heads/proposals/a1/"]
        );
    }

    #[test]
    fn update_lines_parse_creation_and_deletion() -> Result<(), Rejection> {
        let zero = "0".repeat(40);
        let one = "1".repeat(40);
        let updates = parse_updates(&format!(
            "{zero} {one} refs/heads/main\n{one} {zero} refs/heads/work/user/x\n"
        ))?;
        assert_eq!(updates[0].old, None);
        assert_eq!(updates[1].new, None);
        assert!(parse_updates("bad line\n").is_err());
        Ok(())
    }
}
