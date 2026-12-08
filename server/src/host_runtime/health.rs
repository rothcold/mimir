//! Operator probes over a service-UID-only Unix socket, never a business listener.
use rothcold_agent::host_state::HostedState;
use std::{
    env, fs, io,
    os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt},
    path::Path,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    sync::Semaphore,
    time::timeout,
};

const ENABLE: &str = "ROTHCOLD_HOST_HEALTH";
const SOCKET: &str = ".host-health.sock";
const LIVE: u8 = b'L';
const READY: u8 = b'R';

pub(super) fn enabled() -> io::Result<bool> {
    match env::var(ENABLE) {
        Err(env::VarError::NotPresent) => Ok(false),
        Ok(s) if s == "0" => Ok(false),
        Ok(s) if s == "1" => Ok(true),
        _ => Err(io::Error::other("ROTHCOLD_HOST_HEALTH must be 0 or 1")),
    }
}

/// The caller holds the private directory's workspace lock for the lifetime of the listener.
pub(super) async fn bind(dir: &Path) -> io::Result<UnixListener> {
    let path = dir.join(SOCKET);
    match fs::symlink_metadata(&path) {
        Ok(meta)
            if meta.file_type().is_socket()
                && meta.uid() == rustix::process::geteuid().as_raw() =>
        {
            match timeout(Duration::from_millis(500), UnixStream::connect(&path)).await {
                Ok(Err(err)) if err.kind() == io::ErrorKind::ConnectionRefused => {
                    fs::remove_file(&path)?
                }
                _ => return Err(io::Error::other("Hosted probe socket is in use")),
            }
        }
        Ok(_) => return Err(io::Error::other("Invalid Hosted probe socket file")),
        Err(err) if err.kind() == io::ErrorKind::NotFound => (),
        Err(err) => return Err(err),
    }
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

pub(super) async fn serve(listener: Option<UnixListener>, host: HostedState) -> io::Result<()> {
    let Some(listener) = listener else {
        return std::future::pending().await;
    };
    let connections = Arc::new(Semaphore::new(4));
    let database = Arc::new(Semaphore::new(1));
    loop {
        // A probe accept failure (for example, a full descriptor table) must not stop the service.
        let mut stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) => {
                eprintln!("Hosted probe accept failed: {error}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let Ok(permit) = connections.clone().try_acquire_owned() else {
            continue;
        };
        let database = database.clone();
        let host = host.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let _ = timeout(Duration::from_secs(2), async {
                let ok = match stream.read_u8().await? {
                    LIVE => true,
                    READY => match database.try_acquire_owned() {
                        Ok(slot) => host
                            .run(move |state| {
                                // Keep the slot until PG returns, even if the probe client times out.
                                let _slot = slot;
                                state.store().ready()
                            })
                            .await
                            .unwrap_or(false),
                        Err(_) => false,
                    },
                    _ => false,
                };
                stream.write_u8(u8::from(ok)).await
            })
            .await;
        });
    }
}

pub(super) async fn probe(dir: &Path, ready: bool) -> io::Result<()> {
    // A check must not create a workspace, touch an identity or load database credentials.
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir()
        || meta.uid() != rustix::process::geteuid().as_raw()
        || meta.mode() & 0o077 != 0
    {
        return Err(io::Error::other("Invalid Hosted probe directory"));
    }
    let path = dir.join(SOCKET);
    let socket = fs::symlink_metadata(&path)?;
    if !socket.file_type().is_socket() || socket.uid() != meta.uid() || socket.mode() & 0o077 != 0 {
        return Err(io::Error::other("Invalid Hosted probe socket file"));
    }
    let check = async {
        let mut stream = UnixStream::connect(&path).await?;
        stream.write_u8(if ready { READY } else { LIVE }).await?;
        stream.read_u8().await
    };
    match timeout(Duration::from_secs(3), check).await {
        Ok(Ok(1)) => {
            println!("{}", if ready { "ready" } else { "live" });
            Ok(())
        }
        _ => Err(io::Error::other("Hosted probe unavailable")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn probe_socket_never_replaces_other_files_or_a_live_listener() -> io::Result<()> {
        let root = tempfile::Builder::new()
            .prefix("probe-")
            .tempdir_in("/tmp")?;
        let path = root.path().join(SOCKET);
        fs::write(&path, b"keep")?;
        assert!(bind(root.path()).await.is_err());
        assert_eq!(fs::read(&path)?, b"keep");
        fs::rename(&path, root.path().join("other"))?;
        std::os::unix::fs::symlink("other", &path)?;
        assert!(bind(root.path()).await.is_err());
        assert!(fs::symlink_metadata(&path)?.file_type().is_symlink());
        fs::remove_file(&path)?;
        let first = bind(root.path()).await?;
        assert!(bind(root.path()).await.is_err());
        drop(first);
        let _restarted = bind(root.path()).await?;
        Ok(())
    }
}
