//! Claim-scoped, full-file downloads. Recheck the live grant and claim before each chunk.
use super::{
    Bridge, Credentials, Failure,
    files::{CHUNK, FILE_LIMIT, open_blob},
    one,
};
use axum::{
    body::{Body, Bytes},
    extract::{Path, Request, State},
    http::{HeaderName, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use rothcold_host_store::{Error, Result as StoreResult, multi::files::AttachmentRequest};
use rothcold_noise_protocol::Attachment;
use std::{os::unix::fs::FileExt, path::Path as FsPath, sync::Arc};
use tokio::sync::OwnedSemaphorePermit;
use uuid::Uuid;

pub const PATH: &str = "/integration/v2/attachments/{id}";
const DELIVERY: HeaderName = HeaderName::from_static("x-rothcold-delivery");
const CLAIM: HeaderName = HeaderName::from_static("x-rothcold-claim");

pub(super) async fn attachment(
    State(state): State<Bridge>,
    Path(id): Path<String>,
    req: Request,
) -> Result<Response, Failure> {
    let request = parse(&req, &id)?;
    let permit = state
        .downloads
        .try_acquire_owned()
        .map_err(|_| Error::Limit)?;
    download(request, permit, move |request, offset| {
        let host = state.host.clone();
        async move {
            host.run(move |worker| {
                let (account, item) = worker.store().multi_attachment(&request)?;
                read_chunk(
                    &worker.multi_attachment_dir(account)?,
                    &request,
                    &item,
                    offset,
                )
            })
            .await
        }
    })
    .await
}

pub fn parse(req: &Request, id: &str) -> Result<AttachmentRequest, Failure> {
    if req.method() != Method::GET {
        return Err(Failure(StatusCode::METHOD_NOT_ALLOWED));
    }
    let headers = req.headers();
    if headers.contains_key(header::COOKIE) || headers.contains_key(header::PROXY_AUTHORIZATION) {
        return Err(Error::Unauthorized.into());
    }
    if headers.contains_key(header::TRANSFER_ENCODING)
        || (headers.contains_key(header::CONTENT_LENGTH)
            && one(headers, &header::CONTENT_LENGTH) != Some("0"))
        || headers.contains_key(header::RANGE)
    {
        return Err(Failure(StatusCode::BAD_REQUEST));
    }
    let credentials = Credentials::read(headers)?;
    let delivery = one(headers, &DELIVERY)
        .filter(|v| crate::valid_workspace_id(v))
        .ok_or(Error::Unauthorized)?;
    let claim = one(headers, &CLAIM)
        .filter(|v| Uuid::try_parse(v).is_ok())
        .ok_or(Error::Unauthorized)?;
    let id = Uuid::try_parse(id)
        .ok()
        .filter(|value| value.to_string() == id)
        .ok_or(Error::Missing)?;
    Ok(AttachmentRequest {
        token: credentials.token,
        connection: credentials.connection,
        delivery: delivery.to_owned(),
        claim: claim.to_owned(),
        id,
    })
}

pub struct Chunk {
    size: u64,
    mime: String,
    bytes: Bytes,
}

pub fn read_chunk(
    dir: &FsPath,
    request: &AttachmentRequest,
    item: &Attachment,
    offset: u64,
) -> StoreResult<Chunk> {
    if item.size > FILE_LIMIT || offset >= item.size || item.id != request.id.to_string() {
        return Err(Error::Storage);
    }
    let file = open_blob(dir, request.id, item.size)?;
    let mut bytes = vec![0; (item.size - offset).min(CHUNK) as usize];
    file.read_exact_at(&mut bytes, offset)
        .map_err(|_| Error::Storage)?;
    Ok(Chunk {
        size: item.size,
        mime: item.mime.clone(),
        bytes: bytes.into(),
    })
}

pub async fn download<F, Fut>(
    request: AttachmentRequest,
    permit: OwnedSemaphorePermit,
    fetch: F,
) -> Result<Response, Failure>
where
    F: Fn(Arc<AttachmentRequest>, u64) -> Fut + Send + 'static,
    Fut: Future<Output = StoreResult<Chunk>> + Send,
{
    let request = Arc::new(request);
    let Chunk { size, mime, bytes } = fetch(request.clone(), 0).await?;
    let stream = futures_util::stream::try_unfold(
        (request, permit, fetch, 0, Some(bytes)),
        move |(request, permit, fetch, offset, first)| async move {
            if offset == size {
                return Ok(None);
            }
            let bytes = match first {
                Some(bytes) => bytes,
                None => {
                    let chunk = fetch(request.clone(), offset)
                        .await
                        .map_err(|_| std::io::Error::other("Attachment transfer ended"))?;
                    if chunk.size != size {
                        return Err(std::io::Error::other("Attachment changed"));
                    }
                    chunk.bytes
                }
            };
            let next = offset + bytes.len() as u64;
            Ok(Some((bytes, (request, permit, fetch, next, None))))
        },
    );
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::to_bytes, http::HeaderValue};
    use std::{fs, os::unix::fs::symlink};
    use tokio::sync::Semaphore;

    fn fixture() -> Result<Request, axum::http::Error> {
        Request::get("/")
            .header(header::AUTHORIZATION, format!("Bearer {}", "A".repeat(43)))
            .header(super::super::CONNECTION, "B".repeat(43))
            .header(DELIVERY, Uuid::new_v4().to_string())
            .header(CLAIM, Uuid::new_v4().to_string())
            .body(Body::empty())
    }

    #[test]
    fn get_requires_all_four_unique_credentials_and_uuid_file_id() -> Result<(), axum::http::Error>
    {
        let id = Uuid::new_v4().to_string();
        assert!(parse(&fixture()?, &id).is_ok());
        assert!(parse(&fixture()?, "../fixture").is_err());
        for name in [
            header::AUTHORIZATION,
            super::super::CONNECTION,
            DELIVERY,
            CLAIM,
        ] {
            let mut req = fixture()?;
            req.headers_mut()
                .append(&name, HeaderValue::from_static("duplicate"));
            assert!(parse(&req, &id).is_err());
            req.headers_mut().remove(&name);
            assert!(parse(&req, &id).is_err());
        }
        for name in [header::COOKIE, header::PROXY_AUTHORIZATION, header::RANGE] {
            let mut req = fixture()?;
            req.headers_mut()
                .insert(name, HeaderValue::from_static("unexpected"));
            assert!(parse(&req, &id).is_err());
        }
        let mut req = fixture()?;
        *req.method_mut() = Method::HEAD;
        assert!(parse(&req, &id).is_err());
        Ok(())
    }

    #[tokio::test]
    async fn transfer_stops_on_revocation_and_never_follows_a_symlink()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let dir = root.path().to_path_buf();
        let id = Uuid::new_v4().to_string();
        let metadata = || Attachment {
            id: id.clone(),
            filename: "ignored".into(),
            mime: "application/octet-stream".into(),
            kind: "file".into(),
            size: CHUNK + 1,
        };
        let request = parse(&fixture()?, &id).map_err(|_| "invalid fixture")?;
        let file = dir.join(&id);
        let other = dir.join("ignored");
        fs::write(&other, vec![1; CHUNK as usize + 1])?;
        symlink(&other, &file)?;
        assert!(read_chunk(&dir, &request, &metadata(), 0).is_err());
        fs::remove_file(&file)?;
        fs::write(&file, vec![2; CHUNK as usize + 1])?;
        let slots = Arc::new(Semaphore::new(1));
        for revoke in [false, true] {
            let item = metadata();
            let dir = dir.clone();
            let request = parse(&fixture()?, &id).map_err(|_| "invalid fixture")?;
            let response = download(
                request,
                slots.clone().try_acquire_owned()?,
                move |request, offset| {
                    let result = if revoke && offset != 0 {
                        Err(Error::Unauthorized)
                    } else {
                        read_chunk(&dir, &request, &item, offset)
                    };
                    std::future::ready(result)
                },
            )
            .await
            .map_err(|_| "first chunk failed")?;
            assert_eq!(slots.available_permits(), 0);
            assert_eq!(
                response.headers()[header::CONTENT_LENGTH],
                (CHUNK + 1).to_string()
            );
            let bytes = to_bytes(response.into_body(), FILE_LIMIT as usize).await;
            if revoke {
                assert!(bytes.is_err());
            } else {
                assert_eq!(bytes?.as_ref(), vec![2; CHUNK as usize + 1]);
            }
            assert_eq!(slots.available_permits(), 1);
        }
        Ok(())
    }
}
