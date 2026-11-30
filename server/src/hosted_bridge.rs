//! Dedicated HTTP ingress for the outbound Hermes connector. Client business traffic uses Noise.

use crate::host_state::{HostedError, HostedState, HostedStore};
use axum::{
    Json, Router,
    body::{Body, Bytes, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderName, StatusCode, header, uri::Authority},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::post,
};
use rothcold_host_store::Integration;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;
use uuid::Uuid;

const CONNECTION: HeaderName = HeaderName::from_static("x-rothcold-connection");
const JSON_LIMIT: usize = 512 * 1024;
const BODY_TIMEOUT: Duration = Duration::from_secs(15);
const INVALID: HostedError = HostedError::Invalid("Invalid integration request");

#[derive(Clone)]
struct Bridge {
    host: HostedState,
    authority: Authority,
    bodies: Arc<Semaphore>,
}

/// Serve only on its dedicated private listener, behind the configured HTTPS ingress.
pub fn router(host: HostedState, authority: Authority) -> Router {
    let bridge = Bridge {
        host,
        authority,
        bodies: Arc::new(Semaphore::new(8)),
    };
    Router::new()
        .route("/integration/v1/connect", post(command))
        .route("/integration/v1/push", post(command))
        .route("/integration/v1/title-claim", post(command))
        .route("/integration/v1/title-result", post(command))
        .layer(middleware::from_fn_with_state(bridge.clone(), ingress))
        .with_state(bridge)
}

async fn ingress(State(state): State<Bridge>, req: Request, next: Next) -> Response {
    if !accepted_ingress(&state.authority, &req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = next.run(req).await;
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    response
}

fn accepted_ingress(authority: &Authority, req: &Request) -> bool {
    one(req.headers(), &header::HOST) == Some(authority.as_str())
        && !req.headers().contains_key(header::ORIGIN)
        && req.uri().authority().is_none()
        && req.uri().query().is_none()
}

fn one<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

fn secret(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn token(headers: &HeaderMap) -> Result<String, Failure> {
    one(headers, &header::AUTHORIZATION)
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|v| secret(v))
        .map(str::to_owned)
        .ok_or(HostedError::Unauthorized.into())
}

struct Credentials {
    token: String,
    connection: String,
}
impl Credentials {
    fn read(headers: &HeaderMap) -> Result<Self, Failure> {
        Ok(Self {
            token: token(headers)?,
            connection: one(headers, &CONNECTION)
                .filter(|v| secret(v))
                .map(str::to_owned)
                .ok_or(HostedError::Unauthorized)?,
        })
    }

    fn authenticate(&self, host: &mut HostedStore) -> Result<Integration, HostedError> {
        host.store()
            .authenticate_integration(&self.token, &self.connection)
    }
}

struct Failure(StatusCode);
impl From<HostedError> for Failure {
    fn from(err: HostedError) -> Self {
        Self(match err {
            HostedError::Unauthorized => StatusCode::UNAUTHORIZED,
            HostedError::Invalid(_) => StatusCode::BAD_REQUEST,
            HostedError::Missing => StatusCode::NOT_FOUND,
            HostedError::Conflict(_) => StatusCode::CONFLICT,
            HostedError::Limit | HostedError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            HostedError::Storage => StatusCode::SERVICE_UNAVAILABLE,
        })
    }
}
impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        self.0.into_response()
    }
}

async fn read_body(body: Body, max: usize) -> Result<Bytes, Failure> {
    tokio::time::timeout(BODY_TIMEOUT, to_bytes(body, max))
        .await
        .map_err(|_| Failure(StatusCode::REQUEST_TIMEOUT))?
        .map_err(|_| Failure(StatusCode::PAYLOAD_TOO_LARGE))
}

async fn command(State(state): State<Bridge>, req: Request) -> Result<Json<Value>, Failure> {
    let path = req.uri().path().to_owned();
    let connecting = path == "/integration/v1/connect";
    let token = if connecting {
        if req.headers().contains_key(&CONNECTION) {
            return Err(INVALID.into());
        }
        Some(token(req.headers())?)
    } else {
        None
    };
    let credentials = if connecting {
        None
    } else {
        Some(Credentials::read(req.headers())?)
    };
    let content_type = one(req.headers(), &header::CONTENT_TYPE).and_then(|s| s.split(';').next());
    if !content_type.is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json")) {
        return Err(Failure(StatusCode::UNSUPPORTED_MEDIA_TYPE));
    }
    let _permit = state
        .bodies
        .try_acquire()
        .map_err(|_| Failure(StatusCode::TOO_MANY_REQUESTS))?;
    let body = read_body(req.into_body(), JSON_LIMIT).await?;
    if let Some(token) = token {
        let input: Connect = decode(&body)?;
        let value = state
            .host
            .run(move |host| {
                let connection = host.store().connect_integration(&token, input.push_only)?;
                Ok(json!({"connection": connection}))
            })
            .await?;
        return Ok(Json(value));
    }
    let credentials = credentials.ok_or(HostedError::Unauthorized)?;
    let input = Command::decode(&path, &body)?;
    let value = state
        .host
        .run(move |host| input.run(host, credentials))
        .await?;
    Ok(Json(value))
}

fn decode<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, HostedError> {
    serde_json::from_slice(body).map_err(|_| INVALID)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Connect {
    #[serde(default)]
    push_only: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Delivery {
    chat: Uuid,
    id: Uuid,
    text: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TitleResult {
    claim: Uuid,
    title: Option<String>,
}
enum Command {
    Push(Delivery),
    TitleClaim,
    TitleResult(TitleResult),
}
impl Command {
    fn decode(path: &str, body: &[u8]) -> Result<Self, HostedError> {
        Ok(match path {
            "/integration/v1/push" => Self::Push(decode(body)?),
            "/integration/v1/title-claim" => {
                decode::<Empty>(body)?;
                Self::TitleClaim
            }
            "/integration/v1/title-result" => Self::TitleResult(decode(body)?),
            _ => return Err(HostedError::Missing),
        })
    }

    fn run(self, host: &mut HostedStore, credentials: Credentials) -> Result<Value, HostedError> {
        let integration = credentials.authenticate(host)?;
        match self {
            Self::Push(v) => {
                host.store().push(&integration, v.chat, v.id, &v.text)?;
            }
            Self::TitleClaim => {
                return Ok(host.store().claim_title(&integration)?.map_or(
                    Value::Null,
                    |job| json!({"claim": job.id, "text": job.text}),
                ));
            }
            Self::TitleResult(v) => {
                host.store()
                    .finish_title(&integration, v.claim, v.title.as_deref())?;
            }
        }
        Ok(json!({}))
    }
}
