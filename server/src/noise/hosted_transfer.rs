use super::{Failure, Link, LinkResult, hosted::uuid};
use crate::{
    BAD, Error, S,
    attachments::{self, TransferSlots, noise::CancelCommit},
};
use rothcold_agent::host_state::{HostedError, HostedState};
use rothcold_host_store::{DeviceScope, Upload};
use rothcold_noise_protocol::v1::{CHUNK_BYTES, Record, Reply, Request, UploadPurpose};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::AsyncWriteExt,
    time::{Instant, timeout_at},
};
use uuid::Uuid;

const TRANSFER_TIMEOUT: Duration = Duration::from_secs(120);
const PENDING_PREFIX: &str = ".device-upload-";
const STORAGE: Error = Error(S::INTERNAL_SERVER_ERROR, "Attachment storage unavailable");

type StoreResult<T> = rothcold_host_store::Result<T>;

fn io_error(_: io::Error) -> HostedError {
    HostedError::Storage
}

async fn device(host: &HostedState, scope: &Arc<DeviceScope>) -> StoreResult<()> {
    let scope = scope.clone();
    host.run(move |host| host.store().check_device(&scope).map(|_| ()))
        .await
}

#[derive(Default)]
pub(super) struct Transfers(TransferSlots);

struct Pending(PathBuf);

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(crate) fn recover(root: &Path) -> StoreResult<()> {
    for entry in fs::read_dir(root).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        if entry.file_name().to_str().is_some_and(|name| {
            name.strip_prefix(PENDING_PREFIX)
                .is_some_and(|id| uuid(id).is_ok())
        }) {
            fs::remove_file(entry.path()).map_err(io_error)?;
        }
    }
    Ok(())
}

struct UploadRequest {
    purpose: UploadPurpose,
    filename: String,
    size: u64,
    mime: Option<String>,
}

impl Transfers {
    pub(super) async fn upload(
        &self,
        host: &HostedState,
        scope: Arc<DeviceScope>,
        link: &mut Link,
        request: Request,
    ) -> LinkResult<()> {
        let Request::Upload {
            purpose,
            filename,
            size,
            mime,
        } = request
        else {
            return Err(Failure::Close);
        };
        let _slot = self.0.upload()?;
        let deadline = link.deadline.min(Instant::now() + TRANSFER_TIMEOUT);
        let input = UploadRequest {
            purpose,
            filename,
            size,
            mime,
        };
        timeout_at(deadline, receive_upload(host, scope, link, input, deadline))
            .await
            .map_err(|_| Failure::Close)?
    }

    pub(super) async fn download(
        &self,
        host: &HostedState,
        scope: Arc<DeviceScope>,
        link: &mut Link,
        id: String,
    ) -> LinkResult<()> {
        let id = uuid(&id).map_err(Error::from)?;
        let _slot = self.0.download()?;
        let deadline = link.deadline.min(Instant::now() + TRANSFER_TIMEOUT);
        timeout_at(deadline, send_download(host, scope, link, id))
            .await
            .map_err(|_| Failure::Close)?
    }
}

async fn receive_upload(
    host: &HostedState,
    scope: Arc<DeviceScope>,
    link: &mut Link,
    input: UploadRequest,
    deadline: Instant,
) -> LinkResult<()> {
    let UploadRequest {
        purpose,
        filename,
        size,
        mime,
    } = input;
    let avatar = matches!(purpose, UploadPurpose::Avatar);
    let max = if avatar {
        attachments::AVATAR_LIMIT
    } else {
        attachments::FILE_LIMIT
    };
    if size == 0 || size > max as u64 {
        return Err(Error::from(HostedError::Limit).into());
    }
    if filename.len() > 1024
        || mime.as_ref().is_some_and(|mime| {
            mime.len() > 128 || !mime.is_ascii() || mime.bytes().any(|c| c.is_ascii_control())
        })
    {
        return Err(BAD.into());
    }
    let filename = attachments::sanitize_filename(&filename)?;
    let id = Uuid::new_v4();
    let uploader = scope.clone();
    let (pending, file) = host
        .run(move |host| {
            let (store, root) = host.store_and_attachment_dir();
            store.check_device(&uploader)?;
            let path = root.join(format!("{PENDING_PREFIX}{id}"));
            let file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&path)
                .map_err(io_error)?;
            Ok((Pending(path), file))
        })
        .await
        .map_err(Error::from)?;
    let mut file = tokio::fs::File::from_std(file);
    link.reply(Reply::UploadReady).await?;
    let mut remaining = size;
    let mut expected = 0;
    let mut media = ("application/octet-stream", "file");
    loop {
        let record = link.receive().await?;
        device(host, &scope).await.map_err(Error::from)?;
        match record {
            Record::Chunk { sequence, data }
                if remaining > 0
                    && sequence == expected
                    && data.len() as u64 == remaining.min(CHUNK_BYTES as u64) =>
            {
                if expected == 0 {
                    // Classification only needs the prefix of the first complete chunk.
                    media = attachments::classify(
                        &data,
                        mime.as_deref().unwrap_or_default(),
                        &filename,
                    );
                }
                file.write_all(&data).await.map_err(|_| STORAGE)?;
                remaining -= data.len() as u64;
                expected += 1;
                link.reply(Reply::UploadChunkAccepted { sequence }).await?;
            }
            Record::Control(Request::UploadCancel) => {
                drop(file);
                drop(pending);
                return link.reply(Reply::UploadCancelled).await;
            }
            Record::Control(Request::UploadFinish) if remaining == 0 => break,
            _ => return Err(Failure::Close),
        }
    }
    let cancel = CancelCommit::new(deadline);
    let boundary = cancel.0.clone();
    let (mime, kind) = media;
    let commit = async move {
        file.flush().await.map_err(|_| STORAGE)?;
        file.sync_all().await.map_err(|_| STORAGE)?;
        let attachment = host
            .run(move |host| {
                let (store, root) = host.store_and_attachment_dir();
                store.stage_attachment(
                    &scope,
                    avatar,
                    Upload {
                        id,
                        filename: &filename,
                        mime,
                        kind,
                        size,
                    },
                    || {
                        if !boundary.claim() {
                            return Err(HostedError::Storage);
                        }
                        // A hard link publishes atomically without replacing an existing UUID path.
                        // Keep a possibly committed blob on a lost database receipt; only a store-aware
                        // cleanup may decide that the resulting UUID path has no durable reference.
                        fs::hard_link(&pending.0, root.join(id.to_string())).map_err(io_error)?;
                        File::open(root)
                            .and_then(|dir| dir.sync_all())
                            .map_err(io_error)
                    },
                )
            })
            .await
            .map_err(Error::from)?;
        Ok::<_, Failure>(attachment)
    };
    let attachment = tokio::select! {
        biased;
        _ = link.pipe.wait_for_peer() => return Err(Failure::Close),
        result = commit => result?,
    };
    link.reply(Reply::UploadComplete { attachment }).await
}

async fn send_download(
    host: &HostedState,
    scope: Arc<DeviceScope>,
    link: &mut Link,
    id: Uuid,
) -> LinkResult<()> {
    let downloader = scope.clone();
    let (attachment, mut file) = host
        .run(move |host| {
            let (store, root) = host.store_and_attachment_dir();
            store.with_device_attachment(&downloader, id, |attachment| {
                let file = OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open(root.join(id.to_string()))
                    .map_err(io_error)?;
                let meta = file.metadata().map_err(io_error)?;
                if !meta.is_file() || meta.len() != attachment.size {
                    return Err(HostedError::Storage);
                }
                Ok((attachment, file))
            })
        })
        .await
        .map_err(Error::from)?;
    let mut remaining = attachment.size;
    let mut sequence = 0;
    link.reply(Reply::DownloadStart { attachment }).await?;
    loop {
        let request = link.receive().await?;
        let downloader = scope.clone();
        match request {
            Record::Control(Request::DownloadNext) if remaining > 0 => {
                let len = remaining.min(CHUNK_BYTES as u64) as usize;
                let (bytes, open_file) = host
                    .run(move |host| {
                        host.store().with_device_attachment(&downloader, id, |_| {
                            let mut bytes = vec![0; len];
                            file.read_exact(&mut bytes).map_err(io_error)?;
                            Ok((bytes, file))
                        })
                    })
                    .await
                    .map_err(Error::from)?;
                file = open_file;
                link.chunk(sequence, &bytes).await?;
                remaining -= len as u64;
                sequence += 1;
            }
            Record::Control(Request::DownloadNext | Request::DownloadCancel) => {
                host.run(move |host| {
                    host.store()
                        .with_device_attachment(&downloader, id, |_| Ok(()))
                })
                .await
                .map_err(Error::from)?;
                return if matches!(request, Record::Control(Request::DownloadCancel)) {
                    link.reply(Reply::DownloadCancelled).await
                } else {
                    link.reply(Reply::DownloadComplete).await
                };
            }
            _ => return Err(Failure::Close),
        }
    }
}
