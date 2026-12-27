use super::{Bridge, Credentials, Failure, HostedError, INVALID, TURN, one, read_body};
use axum::{
    Json,
    body::{Body, Bytes},
    extract::{Path, Request, State},
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use rothcold_host_store::Upload;
use rothcold_noise_protocol::Attachment;
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::{FileExt, OpenOptionsExt},
    path::Path as FsPath,
};
use uuid::Uuid;

const AVATAR_LIMIT: usize = 5 * 1024 * 1024;
pub(super) const FILE_LIMIT: u64 = 25 * 1024 * 1024;
pub(super) const CHUNK: u64 = 64 * 1024;

pub(super) async fn avatar(State(state): State<Bridge>, req: Request) -> Result<Response, Failure> {
    let credentials = Credentials::read(req.headers())?;
    let filename = filename(
        one(
            req.headers(),
            &header::HeaderName::from_static("x-rothcold-filename"),
        )
        .ok_or(INVALID)?,
    )?;
    let content_type = one(req.headers(), &header::CONTENT_TYPE)
        .filter(|v| matches!(*v, "image/png" | "image/jpeg" | "image/gif" | "image/webp"))
        .ok_or(Failure(StatusCode::UNSUPPORTED_MEDIA_TYPE))?
        .to_owned();
    let _permit = state
        .uploads
        .try_acquire()
        .map_err(|_| HostedError::Limit)?;
    let credentials = state
        .host
        .run(move |host| {
            let integration = credentials.authenticate(host)?;
            host.store().check_integration(&integration)?;
            Ok(credentials)
        })
        .await?;
    let body = read_body(req.into_body(), AVATAR_LIMIT).await?;
    let mime = avatar_mime(&body)
        .filter(|mime| *mime == content_type)
        .ok_or(INVALID)?;
    let result = state
        .host
        .run(move |host| {
            let integration = credentials.authenticate(host)?;
            let (store, dir) = host.integration_attachment_storage(&integration)?;
            let id = Uuid::new_v4();
            let published = dir.join(id.to_string());
            store.stage_backend_avatar(
                &integration,
                Upload {
                    id,
                    filename: &filename,
                    mime,
                    kind: "image",
                    size: body.len() as u64,
                },
                || {
                    let mut file = OpenOptions::new()
                        .write(true)
                        .mode(0o600)
                        .create_new(true)
                        .open(&published)
                        .map_err(|_| HostedError::Storage)?;
                    if file
                        .write_all(&body)
                        .and_then(|_| file.sync_all())
                        .and_then(|_| File::open(&dir)?.sync_all())
                        .is_err()
                    {
                        let _ = fs::remove_file(published);
                        return Err(HostedError::Storage);
                    }
                    // An uncertain database commit may still have written the metadata. Leave the
                    // private UUID blob in place instead of deleting a potentially committed file.
                    Ok(())
                },
            )
        })
        .await?;
    Ok(Json(result).into_response())
}

pub(super) async fn attachment(
    State(state): State<Bridge>,
    Path(id): Path<Uuid>,
    req: Request,
) -> Result<Response, Failure> {
    if req.method() != Method::GET {
        return Err(Failure(StatusCode::METHOD_NOT_ALLOWED));
    }
    let credentials = Credentials::read(req.headers())?;
    let turn = one(req.headers(), &TURN)
        .and_then(|v| Uuid::try_parse(v).ok())
        .ok_or(HostedError::Unauthorized)?;
    let permit = state
        .downloads
        .clone()
        .try_acquire_owned()
        .map_err(|_| HostedError::Limit)?;
    let (transfer, mime) = state
        .host
        .run(move |host| {
            let integration = credentials.authenticate(host)?;
            let mut transfer = Download {
                integration,
                turn,
                id,
                offset: 0,
                size: 0,
            };
            let item = transfer.with_file(host, |item, _| Ok(item))?;
            transfer.size = item.size;
            Ok((transfer, item.mime))
        })
        .await?;
    let size = transfer.size;
    let stream = futures_util::stream::try_unfold(
        (transfer, state.host, permit),
        |(mut transfer, host, permit)| async move {
            if transfer.offset == transfer.size {
                return Ok(None);
            }
            let (next, chunk) = host
                .run(move |worker| {
                    let chunk = transfer.with_file(worker, |item, file| {
                        if transfer.size != item.size {
                            return Err(HostedError::Storage);
                        }
                        let mut bytes =
                            vec![0; (transfer.size - transfer.offset).min(CHUNK) as usize];
                        file.read_exact_at(&mut bytes, transfer.offset)
                            .map_err(|_| HostedError::Storage)?;
                        Ok(Bytes::from(bytes))
                    })?;
                    transfer.offset += chunk.len() as u64;
                    Ok((transfer, chunk))
                })
                .await
                .map_err(|_| std::io::Error::other("Attachment transfer ended"))?;
            Ok::<_, std::io::Error>(Some((chunk, (next, host, permit))))
        },
    );
    // A fenced stream that loses its authorization ends short of Content-Length. The caller
    // must handle a partial/error transfer as failure and never ingest incomplete bytes.
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CONTENT_LENGTH, size.to_string()),
            (header::CONTENT_DISPOSITION, "attachment".to_owned()),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

struct Download {
    integration: rothcold_host_store::Integration,
    turn: Uuid,
    id: Uuid,
    offset: u64,
    size: u64,
}
impl Download {
    fn with_file<T>(
        &self,
        host: &mut crate::host_state::HostedStore,
        read: impl FnOnce(Attachment, File) -> Result<T, HostedError>,
    ) -> Result<T, HostedError> {
        let (store, dir) = host.integration_attachment_storage(&self.integration)?;
        store.with_wire_attachment(&self.integration, self.turn, self.id, |item| {
            if item.size == 0 || item.size > FILE_LIMIT {
                return Err(HostedError::Storage);
            }
            let file = open_blob(&dir, self.id, item.size)?;
            read(item, file)
        })
    }
}

pub(super) fn open_blob(dir: &FsPath, id: Uuid, size: u64) -> Result<File, HostedError> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(id.to_string()))
        .map_err(|_| HostedError::Storage)?;
    let info = file.metadata().map_err(|_| HostedError::Storage)?;
    if !info.is_file() || info.len() != size {
        return Err(HostedError::Storage);
    }
    Ok(file)
}

fn avatar_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

fn filename(value: &str) -> Result<String, HostedError> {
    if value.len() > 3060 {
        return Err(INVALID);
    }
    let mut input = value.bytes();
    let mut bytes = Vec::with_capacity(value.len());
    while let Some(byte) = input.next() {
        let decoded = if byte == b'%' {
            let mut digit = || input.next().and_then(|v| char::from(v).to_digit(16));
            (digit().ok_or(INVALID)? * 16 + digit().ok_or(INVALID)?) as u8
        } else {
            byte
        };
        bytes.push(decoded);
    }
    let name = String::from_utf8(bytes).map_err(|_| INVALID)?;
    if matches!(name.as_str(), "" | "." | "..")
        || name.trim() != name
        || name.chars().count() > 255
        || name.chars().any(|c| {
            c.is_control()
                || matches!(c, '/' | '\\' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return Err(INVALID);
    }
    Ok(name)
}
