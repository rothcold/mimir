//! Bare-repository operations through the system `git`, with an isolated configuration.
//! Only the server process writes a repository; every ref update is a compare-and-swap.
use super::content;
use rothcold_noise_protocol::v1::{KnowledgeConflictKind as ConflictKind, KnowledgeRule as Rule};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

pub const MAIN: &str = "refs/heads/main";
const ZERO: &str = "0000000000000000000000000000000000000000";
const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_OUTPUT: usize = 16 << 20;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// A content rule rejected a path.
    Rule(Rule, String),
    Missing,
    /// The formal branch moved since the caller read it.
    Conflict,
    Limit,
    Git,
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Oid(String);

impl Oid {
    /// A full lowercase SHA-1 object name. Never resolves abbreviations or ref names.
    pub fn parse(value: &str) -> Option<Self> {
        (value.len() == 40
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        .then(|| Self(value.to_owned()))
    }

    /// Git's empty tree, which every SHA-1 repository can read without storing it.
    pub fn empty_tree() -> Self {
        Self("4b825dc642cb6eb9a060e54bf8d69288fbee4904".to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Oid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub struct Identity<'a> {
    pub name: &'a str,
    pub email: &'a str,
}

pub enum Edit<'a> {
    Write { path: &'a str, text: &'a [u8] },
    Delete { path: &'a str },
    Move { from: &'a str, to: &'a str },
}

#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub directory: bool,
    pub size: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct File {
    pub path: String,
    pub oid: Oid,
    pub size: u64,
}

#[derive(Debug)]
pub struct Commit {
    pub id: Oid,
    pub parents: Vec<Oid>,
    pub author: String,
    pub time: i64,
    pub message: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
}

#[derive(Debug)]
pub struct Change {
    pub path: String,
    pub kind: ChangeKind,
    pub previous: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

#[derive(Debug)]
pub struct Hunk {
    pub base: (u32, u32),
    pub head: (u32, u32),
    pub lines: Vec<(LineKind, String)>,
}

#[derive(Debug)]
pub struct Hit {
    pub path: String,
    pub line: u32,
    pub text: String,
}

#[derive(Debug)]
pub enum Merge {
    Clean(Oid),
    /// The tree (with conflict markers in content conflicts) and the conflicting paths.
    Conflicted(Oid, Vec<(String, ConflictKind)>),
}

pub struct Repo {
    dir: PathBuf,
}

impl Repo {
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Creates an empty bare repository whose `HEAD` names `main`. Idempotent: an existing
    /// repository is reused, never cleared.
    pub async fn init(&self) -> Result<()> {
        if self.dir.join("HEAD").is_file() {
            return Ok(());
        }
        let parent = self.dir.parent().ok_or(Error::Git)?;
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|_| Error::Git)?;
        let name = self.dir.file_name().ok_or(Error::Git)?;
        let staging = parent.join(format!(
            ".{}.{}",
            name.to_string_lossy(),
            uuid::Uuid::new_v4().simple()
        ));
        let mut command = isolated(None);
        command.args([
            "init",
            "--quiet",
            "--bare",
            "--initial-branch=main",
            "--template=",
        ]);
        command.arg(&staging);
        let created = exec(command, None, 4096, TIMEOUT).await;
        let result = match created {
            Ok((0, _)) => match tokio::fs::rename(&staging, &self.dir).await {
                Ok(()) => Ok(()),
                // A concurrent initializer won; keep its repository.
                Err(_) if self.dir.join("HEAD").is_file() => Ok(()),
                Err(_) => Err(Error::Git),
            },
            _ => Err(Error::Git),
        };
        if result.is_err() || staging.exists() {
            let _ = tokio::fs::remove_dir_all(&staging).await;
        }
        result
    }

    fn git(&self) -> Command {
        isolated(Some(&self.dir))
    }

    async fn run<I, S>(&self, args: I, input: Option<&[u8]>, max: usize) -> Result<(i32, Vec<u8>)>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut command = self.git();
        command.args(args);
        exec(command, input, max, TIMEOUT).await
    }

    async fn ok<I, S>(&self, args: I, input: Option<&[u8]>, max: usize) -> Result<Vec<u8>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        match self.run(args, input, max).await? {
            (0, out) => Ok(out),
            _ => Err(Error::Git),
        }
    }

    /// The formal commit, or `None` for an empty library.
    pub async fn head(&self) -> Result<Option<Oid>> {
        self.resolve(MAIN).await
    }

    /// Agent-supplied staging names must be literal refs, not revision expressions.
    pub(crate) async fn resolve_branch(&self, reference: &str) -> Result<Option<Oid>> {
        if !reference.starts_with("refs/heads/")
            || reference.contains('\0')
            || self
                .run(["check-ref-format", reference], None, 4096)
                .await?
                .0
                != 0
        {
            return Ok(None);
        }
        self.resolve(reference).await
    }

    pub async fn resolve(&self, reference: &str) -> Result<Option<Oid>> {
        match self
            .run(
                [
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("{reference}^{{commit}}"),
                ],
                None,
                4096,
            )
            .await?
        {
            (0, out) => line(&out)
                .and_then(|s| Oid::parse(&s))
                .map(Some)
                .ok_or(Error::Git),
            (1, _) => Ok(None),
            _ => Err(Error::Git),
        }
    }

    pub async fn is_commit(&self, oid: &Oid) -> Result<bool> {
        match self.run(["cat-file", "-t", oid.as_str()], None, 64).await? {
            (0, out) => Ok(out.trim_ascii() == b"commit"),
            _ => Ok(false),
        }
    }

    pub async fn is_ancestor(&self, ancestor: &Oid, descendant: &Oid) -> Result<bool> {
        match self
            .run(
                [
                    "merge-base",
                    "--is-ancestor",
                    ancestor.as_str(),
                    descendant.as_str(),
                ],
                None,
                64,
            )
            .await?
        {
            (0, _) => Ok(true),
            (1, _) => Ok(false),
            _ => Err(Error::Missing),
        }
    }

    /// Direct children of a directory (`""` for the root) at a commit.
    pub async fn entries(&self, commit: &Oid, dir: &str) -> Result<Vec<Entry>> {
        let treeish = if dir.is_empty() {
            format!("{commit}^{{tree}}")
        } else {
            content::path(dir).map_err(|_| Error::Missing)?;
            format!("{commit}:{dir}")
        };
        let out = match self
            .run(["ls-tree", "-z", "-l", &treeish], None, MAX_OUTPUT)
            .await?
        {
            (0, out) => out,
            _ => return Err(Error::Missing),
        };
        let mut entries = Vec::new();
        for record in records(&out) {
            let (mode, _, _, size, name) = tree_record(record)?;
            entries.push(Entry {
                name,
                directory: mode == "040000",
                size,
            });
        }
        Ok(entries)
    }

    /// Every file of a commit or tree, recursively.
    pub async fn files(&self, treeish: &str) -> Result<Vec<File>> {
        let out = match self
            .run(
                ["ls-tree", "-r", "-z", "-l", "--full-tree", treeish],
                None,
                MAX_OUTPUT,
            )
            .await?
        {
            (0, out) => out,
            _ => return Err(Error::Missing),
        };
        let mut files = Vec::new();
        for record in records(&out) {
            let (mode, kind, oid, size, path) = tree_record(record)?;
            content::mode(&mode).map_err(|rule| Error::Rule(rule, path.clone()))?;
            if kind != "blob" {
                return Err(Error::Rule(Rule::Submodule, path));
            }
            files.push(File {
                path,
                oid,
                size: size.ok_or(Error::Git)?,
            });
        }
        Ok(files)
    }

    /// One file at a commit, or `Missing` when the path is not a file there.
    pub async fn file(&self, commit: &Oid, path: &str) -> Result<File> {
        content::path(path).map_err(|_| Error::Missing)?;
        let out = match self
            .run(
                [
                    "ls-tree",
                    "-z",
                    "-l",
                    "--full-tree",
                    commit.as_str(),
                    "--",
                    path,
                ],
                None,
                4096,
            )
            .await?
        {
            (0, out) => out,
            _ => return Err(Error::Missing),
        };
        for record in records(&out) {
            let (mode, kind, oid, size, name) = tree_record(record)?;
            if name == path && kind == "blob" && mode == content::MODE_FILE {
                return Ok(File {
                    path: name,
                    oid,
                    size: size.ok_or(Error::Git)?,
                });
            }
        }
        Err(Error::Missing)
    }

    pub async fn blob(&self, oid: &Oid, max: usize) -> Result<Vec<u8>> {
        match self
            .run(["cat-file", "blob", oid.as_str()], None, max)
            .await
        {
            Ok((0, out)) => Ok(out),
            Ok(_) => Err(Error::Missing),
            Err(error) => Err(error),
        }
    }

    /// Builds a commit from `base` and the edits, after checking every D4 and D12 rule on the
    /// result. Returns `None` when the edits leave the tree unchanged. Does not move `main`.
    pub async fn commit(
        &self,
        base: Option<&Oid>,
        edits: &[Edit<'_>],
        identity: &Identity<'_>,
        message: &str,
        time: i64,
    ) -> Result<Option<Oid>> {
        self.commit_on(
            base.map(Oid::as_str),
            base.into_iter().collect(),
            edits,
            identity,
            message,
            time,
        )
        .await
    }

    /// Like `commit`, but starts from any tree-ish and takes explicit parents, for merges.
    pub async fn commit_on(
        &self,
        start: Option<&str>,
        parents: Vec<&Oid>,
        edits: &[Edit<'_>],
        identity: &Identity<'_>,
        message: &str,
        time: i64,
    ) -> Result<Option<Oid>> {
        content::message(message.as_bytes()).map_err(|rule| Error::Rule(rule, String::new()))?;
        match self.edit_tree(start, edits).await? {
            Some(tree) => self
                .commit_tree(&tree, parents, identity, message, time)
                .await
                .map(Some),
            None => Ok(None),
        }
    }

    /// The tree after applying `edits` to `start`, checked against D4 and the tree limits.
    /// `None` when nothing changed. The same files always give the same tree.
    pub async fn edit_tree(&self, start: Option<&str>, edits: &[Edit<'_>]) -> Result<Option<Oid>> {
        let original = match start {
            Some(start) => self.files(start).await?,
            None => Vec::new(),
        };
        let mut tree: BTreeMap<String, (Oid, u64)> = original
            .iter()
            .map(|f| (f.path.clone(), (f.oid.clone(), f.size)))
            .collect();
        for edit in edits {
            match *edit {
                Edit::Write { path, text } => {
                    checked_path(path)?;
                    content::text(text).map_err(|rule| Error::Rule(rule, path.to_owned()))?;
                    let oid = self.store_blob(text).await?;
                    place(&mut tree, path, (oid, text.len() as u64), true)?;
                }
                Edit::Delete { path } => {
                    checked_path(path)?;
                    if take(&mut tree, path).is_empty() {
                        return Err(Error::Missing);
                    }
                }
                Edit::Move { from, to } => {
                    checked_path(from)?;
                    checked_path(to)?;
                    if from == to {
                        continue;
                    }
                    if to.starts_with(&format!("{from}/")) {
                        return Err(Error::Rule(Rule::Path, to.to_owned()));
                    }
                    let moved = take(&mut tree, from);
                    if moved.is_empty() {
                        return Err(Error::Missing);
                    }
                    for (path, value) in moved {
                        let target = format!("{to}{}", &path[from.len()..]);
                        checked_path(&target)?;
                        place(&mut tree, &target, value, false)?;
                    }
                }
            }
        }
        limits(&tree)?;
        if original.len() == tree.len()
            && original
                .iter()
                .all(|f| tree.get(&f.path).is_some_and(|(oid, _)| *oid == f.oid))
        {
            return Ok(None);
        }
        self.write_tree(&tree).await.map(Some)
    }

    /// The parents of a commit, in order.
    pub async fn parents(&self, commit: &Oid) -> Result<Vec<Oid>> {
        let out = self
            .ok(
                ["rev-list", "--parents", "-n", "1", commit.as_str(), "--"],
                None,
                4096,
            )
            .await?;
        let text = std::str::from_utf8(&out).map_err(|_| Error::Git)?;
        let mut oids = text.split_ascii_whitespace().map(Oid::parse);
        match oids.next() {
            Some(Some(first)) if first == *commit => oids.map(|o| o.ok_or(Error::Git)).collect(),
            _ => Err(Error::Git),
        }
    }

    pub async fn merge_base(&self, a: &Oid, b: &Oid) -> Result<Option<Oid>> {
        match self
            .run(["merge-base", a.as_str(), b.as_str()], None, 4096)
            .await?
        {
            (0, out) => Ok(line(&out).and_then(|s| Oid::parse(&s))),
            (1, _) => Ok(None),
            _ => Err(Error::Missing),
        }
    }

    async fn store_blob(&self, text: &[u8]) -> Result<Oid> {
        let out = self
            .ok(["hash-object", "-w", "--stdin"], Some(text), 4096)
            .await?;
        line(&out).and_then(|s| Oid::parse(&s)).ok_or(Error::Git)
    }

    async fn write_tree(&self, tree: &BTreeMap<String, (Oid, u64)>) -> Result<Oid> {
        let index = self
            .dir
            .join(format!("mimir-index-{}", uuid::Uuid::new_v4().simple()));
        let result = async {
            let mut info = Vec::new();
            for (path, (oid, _)) in tree {
                info.extend_from_slice(
                    format!("{} {oid}\t{path}\0", content::MODE_FILE).as_bytes(),
                );
            }
            let mut update = self.git();
            update.env("GIT_INDEX_FILE", &index).args([
                "update-index",
                "-z",
                "--add",
                "--index-info",
            ]);
            if exec(update, Some(&info), 4096, TIMEOUT).await?.0 != 0 {
                return Err(Error::Git);
            }
            let mut write = self.git();
            write.env("GIT_INDEX_FILE", &index).arg("write-tree");
            match exec(write, None, 4096, TIMEOUT).await? {
                (0, out) => line(&out).and_then(|s| Oid::parse(&s)).ok_or(Error::Git),
                _ => Err(Error::Git),
            }
        }
        .await;
        let _ = tokio::fs::remove_file(&index).await;
        result
    }

    pub async fn commit_tree(
        &self,
        tree: &Oid,
        parents: Vec<&Oid>,
        identity: &Identity<'_>,
        message: &str,
        time: i64,
    ) -> Result<Oid> {
        let mut command = self.git();
        let date = format!("@{time} +0000");
        for (name, value) in [
            ("GIT_AUTHOR_NAME", identity.name),
            ("GIT_AUTHOR_EMAIL", identity.email),
            ("GIT_COMMITTER_NAME", identity.name),
            ("GIT_COMMITTER_EMAIL", identity.email),
        ] {
            command.env(name, value);
        }
        command
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .args(["commit-tree", tree.as_str()]);
        for parent in parents {
            command.args(["-p", parent.as_str()]);
        }
        command.args(["-F", "-"]);
        match exec(command, Some(message.as_bytes()), 4096, TIMEOUT).await? {
            (0, out) => line(&out).and_then(|s| Oid::parse(&s)).ok_or(Error::Git),
            _ => Err(Error::Git),
        }
    }

    /// Moves `reference` from `old` to `new` only if it still points at `old`.
    pub async fn update(&self, reference: &str, new: &Oid, old: Option<&Oid>) -> Result<()> {
        let expected = old.map_or(ZERO, Oid::as_str);
        if self
            .run(
                [
                    "update-ref",
                    "--no-deref",
                    reference,
                    new.as_str(),
                    expected,
                ],
                None,
                4096,
            )
            .await?
            .0
            == 0
        {
            return Ok(());
        }
        if self.resolve(reference).await?.as_ref() == Some(new) {
            return Ok(());
        }
        Err(Error::Conflict)
    }

    pub async fn delete(&self, reference: &str, old: &Oid) -> Result<()> {
        match self
            .run(
                ["update-ref", "--no-deref", "-d", reference, old.as_str()],
                None,
                4096,
            )
            .await?
        {
            (0, _) => Ok(()),
            _ => Err(Error::Conflict),
        }
    }

    /// First-parent history from `head`, optionally limited to one path.
    pub async fn log(
        &self,
        head: &Oid,
        path: Option<&str>,
        skip: usize,
        count: usize,
    ) -> Result<Vec<Commit>> {
        let mut args = vec![
            "log".to_owned(),
            "-z".to_owned(),
            "--format=%H%x1f%P%x1f%an%x1f%ct%x1f%B".to_owned(),
            format!("--skip={skip}"),
            format!("--max-count={count}"),
            head.to_string(),
        ];
        if let Some(path) = path {
            content::path(path).map_err(|_| Error::Missing)?;
            args.extend(["--".to_owned(), path.to_owned()]);
        }
        let out = self.ok(args, None, MAX_OUTPUT).await?;
        records(&out)
            .map(|record| {
                let text = std::str::from_utf8(record).map_err(|_| Error::Git)?;
                let mut fields = text.splitn(5, '\u{1f}');
                let id = fields.next().and_then(Oid::parse).ok_or(Error::Git)?;
                let parents = fields
                    .next()
                    .ok_or(Error::Git)?
                    .split_ascii_whitespace()
                    .map(|p| Oid::parse(p).ok_or(Error::Git))
                    .collect::<Result<_>>()?;
                let author = fields.next().ok_or(Error::Git)?.to_owned();
                let time = fields
                    .next()
                    .and_then(|t| t.parse().ok())
                    .ok_or(Error::Git)?;
                let message = fields.next().unwrap_or_default().trim_end().to_owned();
                Ok(Commit {
                    id,
                    parents,
                    author,
                    time,
                    message,
                })
            })
            .collect()
    }

    pub async fn changes(&self, base: &Oid, head: &Oid) -> Result<Vec<Change>> {
        let out = self
            .ok(
                [
                    "diff-tree",
                    "-r",
                    "-z",
                    "--no-commit-id",
                    "-M",
                    "--name-status",
                    base.as_str(),
                    head.as_str(),
                ],
                None,
                MAX_OUTPUT,
            )
            .await?;
        let mut fields = records(&out).map(|f| String::from_utf8_lossy(f).into_owned());
        let mut changes = Vec::new();
        while let Some(status) = fields.next() {
            let path = fields.next().ok_or(Error::Git)?;
            let change = match status.as_bytes().first() {
                Some(b'A') => Change {
                    path,
                    kind: ChangeKind::Added,
                    previous: None,
                },
                Some(b'D') => Change {
                    path,
                    kind: ChangeKind::Deleted,
                    previous: None,
                },
                Some(b'R') => {
                    let to = fields.next().ok_or(Error::Git)?;
                    Change {
                        path: to,
                        kind: ChangeKind::Renamed,
                        previous: Some(path),
                    }
                }
                _ => Change {
                    path,
                    kind: ChangeKind::Modified,
                    previous: None,
                },
            };
            changes.push(change);
        }
        Ok(changes)
    }

    pub async fn diff(&self, base: &Oid, head: &Oid, path: &str) -> Result<Vec<Hunk>> {
        content::path(path).map_err(|_| Error::Missing)?;
        let out = self
            .ok(
                [
                    "diff-tree",
                    "-p",
                    "-U3",
                    "--no-color",
                    "--no-ext-diff",
                    "--no-renames",
                    "--no-commit-id",
                    base.as_str(),
                    head.as_str(),
                    "--",
                    path,
                ],
                None,
                MAX_OUTPUT,
            )
            .await?;
        parse_hunks(&out)
    }

    /// Fixed-string, ASCII case-insensitive search; a file must contain every term.
    pub async fn grep(&self, commit: &Oid, terms: &[&str], limit: Duration) -> Result<Vec<Hit>> {
        let mut command = self.git();
        command.args([
            "grep",
            "-F",
            "-i",
            "-I",
            "-z",
            "-n",
            "--no-color",
            "--full-name",
            "--all-match",
        ]);
        for term in terms {
            command.args(["-e", term]);
        }
        command.arg(commit.as_str());
        let out = match exec(command, None, MAX_OUTPUT, limit).await? {
            (0, out) => out,
            (1, _) => return Ok(Vec::new()),
            _ => return Err(Error::Git),
        };
        let prefix = format!("{commit}:");
        let mut hits = Vec::new();
        for line in out.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
            let mut parts = line.splitn(3, |b| *b == 0);
            let (Some(name), Some(number), Some(text)) = (parts.next(), parts.next(), parts.next())
            else {
                return Err(Error::Git);
            };
            let name = String::from_utf8_lossy(name);
            let Some(path) = name.strip_prefix(&prefix) else {
                return Err(Error::Git);
            };
            hits.push(Hit {
                path: path.to_owned(),
                line: std::str::from_utf8(number)
                    .ok()
                    .and_then(|n| n.parse().ok())
                    .ok_or(Error::Git)?,
                text: String::from_utf8_lossy(text).into_owned(),
            });
        }
        Ok(hits)
    }

    /// Three-way merge without a working tree. A clean result is a tree object name.
    pub async fn merge(&self, base: &Oid, current: &Oid, candidate: &Oid) -> Result<Merge> {
        let out = self
            .run(
                [
                    "merge-tree",
                    "--write-tree",
                    "-z",
                    "--no-messages",
                    &format!("--merge-base={base}"),
                    current.as_str(),
                    candidate.as_str(),
                ],
                None,
                MAX_OUTPUT,
            )
            .await?;
        let (code, out) = out;
        let mut fields = records(&out);
        let tree = fields
            .next()
            .and_then(|f| std::str::from_utf8(f).ok())
            .and_then(Oid::parse)
            .ok_or(Error::Git)?;
        match code {
            0 => Ok(Merge::Clean(tree)),
            1 => {
                let mut stages: BTreeMap<String, [bool; 3]> = BTreeMap::new();
                for field in fields {
                    // "<mode> <object> <stage>\t<path>"
                    let text = String::from_utf8_lossy(field);
                    let Some((meta, path)) = text.split_once('\t') else {
                        break;
                    };
                    let stage: usize = meta
                        .rsplit(' ')
                        .next()
                        .and_then(|s| s.parse().ok())
                        .ok_or(Error::Git)?;
                    if !(1..=3).contains(&stage) {
                        return Err(Error::Git);
                    }
                    stages.entry(path.to_owned()).or_default()[stage - 1] = true;
                }
                Ok(Merge::Conflicted(
                    tree,
                    stages
                        .into_iter()
                        .map(|(path, [base, current, candidate])| {
                            let kind = match (base, current, candidate) {
                                (false, _, _) => ConflictKind::AddAdd,
                                (true, false, _) => ConflictKind::DeleteModify,
                                (true, _, false) => ConflictKind::ModifyDelete,
                                _ => ConflictKind::Content,
                            };
                            (path, kind)
                        })
                        .collect(),
                ))
            }
            _ => Err(Error::Git),
        }
    }

    pub async fn tree_of(&self, commit: &Oid) -> Result<Oid> {
        let out = self
            .ok(
                ["rev-parse", "--verify", &format!("{commit}^{{tree}}")],
                None,
                4096,
            )
            .await?;
        line(&out).and_then(|s| Oid::parse(&s)).ok_or(Error::Git)
    }
}

fn checked_path(path: &str) -> Result<()> {
    content::path(path).map_err(|rule| Error::Rule(rule, path.to_owned()))
}

/// Removes a file, or every file under a directory, and returns what was removed.
fn take(tree: &mut BTreeMap<String, (Oid, u64)>, path: &str) -> Vec<(String, (Oid, u64))> {
    if let Some(value) = tree.remove(path) {
        return vec![(path.to_owned(), value)];
    }
    let prefix = format!("{path}/");
    let keys: Vec<String> = tree
        .range(prefix.clone()..)
        .take_while(|(k, _)| k.starts_with(&prefix))
        .map(|(k, _)| k.clone())
        .collect();
    keys.into_iter()
        .filter_map(|k| tree.remove(&k).map(|v| (k, v)))
        .collect()
}

/// Adds a file. A file and a directory cannot share a path; only `replace` overwrites a file.
fn place(
    tree: &mut BTreeMap<String, (Oid, u64)>,
    path: &str,
    value: (Oid, u64),
    replace: bool,
) -> Result<()> {
    let collision = || Error::Rule(Rule::Collision, path.to_owned());
    let prefix = format!("{path}/");
    if tree
        .range(prefix.clone()..)
        .next()
        .is_some_and(|(k, _)| k.starts_with(&prefix))
    {
        return Err(collision());
    }
    let mut end = 0;
    for name in path.split('/') {
        end += name.len();
        if end < path.len() && tree.contains_key(&path[..end]) {
            return Err(collision());
        }
        end += 1;
    }
    if !replace && tree.contains_key(path) {
        return Err(collision());
    }
    tree.insert(path.to_owned(), value);
    Ok(())
}

fn limits(tree: &BTreeMap<String, (Oid, u64)>) -> Result<()> {
    content::tree_collisions(tree.keys().map(String::as_str))
        .map_err(|rule| Error::Rule(rule, String::new()))?;
    if tree.len() > content::MAX_FILES
        || tree.values().map(|(_, size)| size).sum::<u64>() > content::MAX_TREE_BYTES
    {
        return Err(Error::Limit);
    }
    Ok(())
}

pub(crate) fn isolated(dir: Option<&Path>) -> Command {
    let mut command = Command::new("git");
    command.env_clear();
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
    command
        .env("HOME", "/nonexistent")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("LC_ALL", "C");
    if let Some(dir) = dir {
        command.env("GIT_DIR", dir);
    }
    command
}

/// Runs a command with bounded output and time. The child is killed when dropped.
pub(crate) async fn exec(
    mut command: Command,
    input: Option<&[u8]>,
    max: usize,
    limit: Duration,
) -> Result<(i32, Vec<u8>)> {
    command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|_| Error::Git)?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().ok_or(Error::Git)?;
    let work = async move {
        let write = async move {
            if let (Some(mut stdin), Some(input)) = (stdin, input) {
                let _ = stdin.write_all(input).await;
            }
        };
        let read = async move {
            let mut out = Vec::new();
            stdout
                .take(max as u64 + 1)
                .read_to_end(&mut out)
                .await
                .map(|_| out)
        };
        let ((), out) = tokio::join!(write, read);
        let out = out.map_err(|_| Error::Git)?;
        if out.len() > max {
            return Err(Error::Limit);
        }
        let status = child.wait().await.map_err(|_| Error::Git)?;
        Ok((status.code().unwrap_or(-1), out))
    };
    tokio::time::timeout(limit, work)
        .await
        .map_err(|_| Error::Limit)?
}

fn records(out: &[u8]) -> impl Iterator<Item = &[u8]> {
    out.split(|b| *b == 0).filter(|r| !r.is_empty())
}

fn line(out: &[u8]) -> Option<String> {
    std::str::from_utf8(out).ok().map(|s| s.trim().to_owned())
}

/// `<mode> SP <type> SP <object> SP+ <size>\t<path>` from `ls-tree -l -z`.
fn tree_record(record: &[u8]) -> Result<(String, String, Oid, Option<u64>, String)> {
    let tab = record.iter().position(|b| *b == b'\t').ok_or(Error::Git)?;
    let meta = std::str::from_utf8(&record[..tab]).map_err(|_| Error::Git)?;
    let path = std::str::from_utf8(&record[tab + 1..])
        .map_err(|_| Error::Rule(Rule::Path, String::new()))?
        .to_owned();
    let mut fields = meta.split_ascii_whitespace();
    let mode = fields.next().ok_or(Error::Git)?.to_owned();
    let kind = fields.next().ok_or(Error::Git)?.to_owned();
    let oid = fields.next().and_then(Oid::parse).ok_or(Error::Git)?;
    let size = fields.next().and_then(|s| s.parse().ok());
    Ok((mode, kind, oid, size, path))
}

fn parse_hunks(out: &[u8]) -> Result<Vec<Hunk>> {
    let mut hunks: Vec<Hunk> = Vec::new();
    for raw in out.split(|b| *b == b'\n') {
        if let Some(header) = raw.strip_prefix(b"@@ ") {
            let header = std::str::from_utf8(header).map_err(|_| Error::Git)?;
            let mut ranges = header.split_ascii_whitespace();
            let base = range(ranges.next().and_then(|r| r.strip_prefix('-')))?;
            let head = range(ranges.next().and_then(|r| r.strip_prefix('+')))?;
            hunks.push(Hunk {
                base,
                head,
                lines: Vec::new(),
            });
            continue;
        }
        let Some(hunk) = hunks.last_mut() else {
            continue;
        };
        let (kind, text) = match raw.first() {
            Some(b' ') => (LineKind::Context, &raw[1..]),
            Some(b'+') => (LineKind::Added, &raw[1..]),
            Some(b'-') => (LineKind::Removed, &raw[1..]),
            _ => continue,
        };
        hunk.lines
            .push((kind, String::from_utf8_lossy(text).into_owned()));
    }
    Ok(hunks)
}

fn range(value: Option<&str>) -> Result<(u32, u32)> {
    let value = value.ok_or(Error::Git)?;
    let (start, count) = value.split_once(',').unwrap_or((value, "1"));
    Ok((
        start.parse().map_err(|_| Error::Git)?,
        count.parse().map_err(|_| Error::Git)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(count: usize, bytes: u64) -> BTreeMap<String, (Oid, u64)> {
        let each = bytes / count as u64;
        let remainder = bytes % count as u64;
        (0..count)
            .map(|index| {
                (
                    format!("file-{index:05}.txt"),
                    (
                        Oid::empty_tree(),
                        each + u64::from((index as u64) < remainder),
                    ),
                )
            })
            .collect()
    }

    #[test]
    fn formal_tree_file_count_and_total_bytes_accept_boundary_and_reject_plus_one() {
        assert_eq!(limits(&tree(content::MAX_FILES, 1)), Ok(()));
        assert_eq!(limits(&tree(content::MAX_FILES + 1, 1)), Err(Error::Limit));

        let at_bytes = tree(128, content::MAX_TREE_BYTES);
        assert!(
            at_bytes
                .values()
                .all(|(_, size)| *size <= content::MAX_FILE as u64)
        );
        assert_eq!(limits(&at_bytes), Ok(()));
        let over_bytes = tree(129, content::MAX_TREE_BYTES + 1);
        assert!(
            over_bytes
                .values()
                .all(|(_, size)| *size <= content::MAX_FILE as u64)
        );
        assert_eq!(limits(&over_bytes), Err(Error::Limit));
    }
}
