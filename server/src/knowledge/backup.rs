//! Hosted knowledge snapshots and explicit offline restore (ADR 0003 D2).
use super::{
    repo::{Oid, Repo, exec, isolated},
    runtime::{clear_socket, rebuild_links, repository},
};
use crate::host_state::HostedState;
use rothcold_host_store::AccountId;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::Path,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
};
use uuid::Uuid;

pub const RESTORE_REQUIRED: &str = ".knowledge-restore-required";
const SOCKET: &str = ".knowledge-snapshot.sock";
const MANIFEST: &str = "manifest.json";
const GIT_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    libraries: BTreeMap<String, Snapshot>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Snapshot {
    Empty,
    Bundle { sha256: String },
}

fn invalid() -> io::Error {
    io::Error::other("Incomplete or invalid knowledge snapshot")
}

async fn digest(path: &Path) -> io::Result<String> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(invalid());
    }
    let mut file = tokio::fs::File::open(path).await?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 65536];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            return Ok(format!("{:x}", hash.finalize()));
        }
        hash.update(&buf[..n]);
    }
}

async fn git(repo: &Repo, args: &[&str]) -> io::Result<Vec<u8>> {
    let mut command = isolated(Some(repo.dir()));
    command.args(args);
    match exec(command, None, 16 << 20, GIT_TIMEOUT).await {
        Ok((0, bytes)) => Ok(bytes),
        _ => Err(invalid()),
    }
}

/// The Git container cannot reach this socket or choose paths on the Host.
pub fn bind(dir: &Path) -> io::Result<UnixListener> {
    let path = dir.join(SOCKET);
    clear_socket(&path)?;
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

pub async fn serve(
    listener: Option<UnixListener>,
    state: HostedState,
    dir: &Path,
) -> io::Result<()> {
    let Some(listener) = listener else {
        return std::future::pending().await;
    };
    // Serialize snapshots, not writes to unrelated libraries.
    loop {
        let (mut stream, _) = match listener.accept().await {
            Ok(connection) => connection,
            Err(_) => {
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let mut nonce = [0; 16];
        if !matches!(
            tokio::time::timeout(Duration::from_secs(3), stream.read_exact(&mut nonce)).await,
            Ok(Ok(_))
        ) {
            continue;
        }
        let target = dir.join(format!(".snapshot-{}", Uuid::from_bytes(nonce)));
        if fs::DirBuilder::new().mode(0o700).create(&target).is_err() {
            continue;
        }
        if let Err(error) = snapshot(&state, &target).await {
            eprintln!("Knowledge snapshot failed: {}", error.kind());
            let _ = stream.write_u8(0).await;
            let _ = fs::remove_dir_all(target);
        } else if stream.write_u8(1).await.is_err() {
            let _ = fs::remove_dir_all(target);
        }
    }
}

/// Publish only a complete snapshot. The staging directory must be on the data filesystem.
pub async fn request(dir: &Path, staging: &Path) -> io::Result<()> {
    if !staging.is_absolute() || staging.try_exists()? {
        return Err(io::Error::other(
            "Use a new absolute knowledge staging path",
        ));
    }
    let nonce = Uuid::new_v4();
    let mut stream = UnixStream::connect(dir.join(SOCKET)).await?;
    stream.write_all(nonce.as_bytes()).await?;
    if stream.read_u8().await? != 1 {
        return Err(invalid());
    }
    let target = dir.join(format!(".snapshot-{nonce}"));
    if let Err(error) = fs::rename(&target, staging) {
        fs::remove_dir_all(target)?;
        return Err(error);
    }
    Ok(())
}

async fn snapshot(state: &HostedState, target: &Path) -> io::Result<()> {
    let knowledge = state.knowledge().ok_or_else(invalid)?;
    let libraries = state
        .run(|host| host.store().every_knowledge_library())
        .await
        .map_err(io::Error::other)?;
    let mut manifest = Manifest {
        version: 1,
        libraries: BTreeMap::new(),
    };
    for (account, id) in libraries {
        let name = format!("{}-{id}", account.as_uuid());
        let bundle = target.join(format!("{name}.bundle"));
        let repo = knowledge.repo(account.as_uuid(), id);
        let guard = knowledge.write_lock(id).await;
        // Newly bound libraries may have no bare repository until first use.
        let empty = !repo.dir().try_exists()?
            || git(
                &repo,
                &["for-each-ref", "--count=1", "--format=%(objectname)"],
            )
            .await?
            .is_empty();
        if empty
            && state
                .run(move |host| host.store().recorded_knowledge_main(account, id))
                .await
                .map_err(io::Error::other)?
                .is_some()
        {
            return Err(invalid());
        }
        if !empty {
            git(
                &repo,
                &[
                    "bundle",
                    "create",
                    "--quiet",
                    bundle.to_str().ok_or_else(invalid)?,
                    "--all",
                ],
            )
            .await?;
        }
        drop(guard);
        let entry = if empty {
            Snapshot::Empty
        } else {
            Snapshot::Bundle {
                sha256: digest(&bundle).await?,
            }
        };
        manifest.libraries.insert(name, entry);
    }
    fs::write(target.join(MANIFEST), serde_json::to_vec(&manifest)?)
}

/// The caller holds the workspace lock and has replayed the independent deletion ledger.
/// Only database-owned libraries are eligible. In particular, never recreate a deleted account.
pub async fn restore(state: &HostedState, dir: &Path, staging: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(staging)?;
    if !meta.is_dir()
        || meta.uid() != rustix::process::geteuid().as_raw()
        || meta.mode() & 0o077 != 0
    {
        return Err(invalid());
    }
    let file = staging.join(MANIFEST);
    if !fs::symlink_metadata(&file)?.is_file() {
        return Err(invalid());
    }
    let manifest: Manifest = serde_json::from_slice(&fs::read(file)?).map_err(|_| invalid())?;
    if manifest.version != 1 {
        return Err(invalid());
    }
    let libraries = state
        .run(|host| {
            host.store().install_knowledge_schema()?;
            host.store().every_knowledge_library()
        })
        .await
        .map_err(io::Error::other)?;
    let mut prepared = Vec::new();
    for (account, id) in libraries {
        let name = format!("{}-{id}", account.as_uuid());
        let entry = manifest.libraries.get(&name).ok_or_else(invalid)?;
        let bundle = staging.join(format!("{name}.bundle"));
        let repo = repository(dir, account.as_uuid(), id);
        if repo.dir().try_exists()? {
            return Err(io::Error::other(
                "Restore requires a clean knowledge directory",
            ));
        }
        let parent = repo.dir().parent().ok_or_else(invalid)?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
        let temporary = Repo::at(parent.join(format!(".restore-{id}")));
        if temporary.dir().try_exists()? {
            fs::remove_dir_all(temporary.dir())?;
        }
        temporary.init().await.map_err(|_| invalid())?;
        match entry {
            Snapshot::Empty if bundle.try_exists()? => return Err(invalid()),
            Snapshot::Empty => (),
            Snapshot::Bundle { sha256 } => {
                if digest(&bundle).await? != *sha256 {
                    return Err(invalid());
                }
                let path = bundle.to_str().ok_or_else(invalid)?;
                git(&temporary, &["bundle", "verify", path]).await?;
                git(
                    &temporary,
                    &[
                        "fetch",
                        "--quiet",
                        "--no-write-fetch-head",
                        path,
                        "refs/*:refs/*",
                    ],
                )
                .await?;
                git(&temporary, &["fsck", "--strict", "--no-dangling"]).await?;
            }
        }
        if let Some(recorded) = state
            .run(move |host| host.store().recorded_knowledge_main(account, id))
            .await
            .map_err(io::Error::other)?
        {
            let recorded = Oid::parse(&recorded).ok_or_else(invalid)?;
            let head = temporary
                .head()
                .await
                .map_err(|_| invalid())?
                .ok_or_else(invalid)?;
            if !temporary
                .is_ancestor(&recorded, &head)
                .await
                .map_err(|_| invalid())?
            {
                return Err(invalid());
            }
        }
        prepared.push((account, id, temporary, repo));
    }
    state
        .run(|host| host.store().invalidate_knowledge_keys())
        .await
        .map_err(io::Error::other)?;
    for (account, id, temporary, _) in &prepared {
        reconcile(state, temporary, *account, *id).await?;
        rebuild_links(state, temporary, *account, *id)
            .await
            .map_err(io::Error::other)?;
    }
    for (_, _, temporary, repo) in prepared {
        fs::rename(temporary.dir(), repo.dir())?;
        fs::File::open(repo.dir().parent().ok_or_else(invalid)?)?.sync_all()?;
    }
    Ok(())
}

async fn reconcile(
    state: &HostedState,
    repo: &Repo,
    account: AccountId,
    id: Uuid,
) -> io::Result<()> {
    let rows = state
        .run(move |host| host.store().open_knowledge_items(account, id))
        .await
        .map_err(io::Error::other)?;
    let out = git(
        repo,
        &["for-each-ref", "--format=%(objectname) %(refname)", "refs/"],
    )
    .await?;
    let mut refs = BTreeMap::new();
    for line in std::str::from_utf8(&out).map_err(|_| invalid())?.lines() {
        let (oid, name) = line.split_once(' ').ok_or_else(invalid)?;
        if name != super::repo::MAIN {
            refs.insert(name, Oid::parse(oid).ok_or_else(invalid)?);
        }
    }
    let mut keep = HashSet::new();
    let mut stale = Vec::new();
    for row in rows {
        let holder = if row.proposal {
            row.reference.clone().ok_or_else(invalid)?
        } else {
            format!("refs/mimir/pending/{}", row.id)
        };
        if refs
            .get(holder.as_str())
            .is_some_and(|oid| oid.as_str() == row.candidate)
        {
            keep.insert(holder);
            keep.extend(row.reference);
            keep.insert(format!("refs/mimir/preview/{}", row.id));
        } else {
            stale.push(row.id);
        }
    }
    if !stale.is_empty() {
        state
            .run(move |host| host.store().stale_knowledge_items(account, &stale))
            .await
            .map_err(io::Error::other)?;
    }
    for (reference, oid) in refs {
        if !keep.contains(reference) {
            repo.delete(reference, &oid).await.map_err(|_| invalid())?;
        }
    }
    Ok(())
}
