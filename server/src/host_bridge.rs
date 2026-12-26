//! Dedicated HTTP ingress for the outbound Hermes connector. Client business traffic uses Noise.
mod files;
mod knowledge;
pub mod multi_agent;
pub mod multi_files;
mod pairing;

use crate::host_state::{ApprovalCard, DeliveryPoll, HostedError, HostedState, HostedStore};
use axum::{
    Json, Router,
    body::{Body, Bytes, to_bytes},
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, HeaderName, StatusCode, header, uri::Authority},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rothcold_host_store::{DirectoryCommand, DirectoryResult, Integration, IntegrationPoll};
use rothcold_noise_protocol::v1::{SlashCatalog, UpdateKind};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::sync::Semaphore;
use uuid::Uuid;

const CONNECTION: HeaderName = HeaderName::from_static("x-rothcold-connection");
const TURN: HeaderName = HeaderName::from_static("x-rothcold-turn");
const JSON_LIMIT: usize = 512 * 1024;
const BODY_TIMEOUT: Duration = Duration::from_secs(15);
const INVALID: HostedError = HostedError::Invalid("Invalid integration request");

#[derive(Clone)]
struct Bridge {
    host: HostedState,
    authority: Authority,
    trusted_peer_header: bool,
    bodies: Arc<Semaphore>,
    pairing_bodies: Arc<Semaphore>,
    uploads: Arc<Semaphore>,
    downloads: Arc<Semaphore>,
}

/// Serve only on its dedicated private listener, behind the configured HTTPS ingress.
pub fn router(host: HostedState, authority: Authority, trusted_peer_header: bool) -> Router {
    let bridge = Bridge {
        host,
        authority,
        trusted_peer_header,
        bodies: Arc::new(Semaphore::new(8)),
        pairing_bodies: Arc::new(Semaphore::new(2)),
        uploads: Arc::new(Semaphore::new(2)),
        downloads: Arc::new(Semaphore::new(4)),
    };
    let router = Router::new();
    let router = if rothcold_host_store::multi::enabled() {
        let router = multi_agent::routes(router, bridge.host.pairing_origin().is_some());
        if bridge.host.knowledge().is_some() {
            knowledge::multi_routes(router)
        } else {
            router
        }
    } else {
        legacy_routes(router, &bridge)
    };
    router
        .layer(middleware::from_fn_with_state(bridge.clone(), ingress))
        .with_state(bridge)
}

fn legacy_routes(router: Router<Bridge>, bridge: &Bridge) -> Router<Bridge> {
    let router = if bridge.host.pairing_origin().is_some() {
        pairing::routes(router)
    } else {
        router
    };
    router
        .route("/integration/v1/connect", post(command))
        .route("/integration/v1/claim", post(command))
        .route("/integration/v1/admission", post(command))
        .route("/integration/v1/update", post(command))
        .route("/integration/v1/final", post(command))
        .route("/integration/v1/push", post(command))
        .route("/integration/v1/workspace", post(command))
        .route("/integration/v1/title-claim", post(command))
        .route("/integration/v1/title-result", post(command))
        .route("/integration/v1/profile", post(command))
        .route("/integration/v1/slash-catalog", post(command))
        .route("/integration/v1/knowledge", post(knowledge::knowledge))
        .route(
            "/integration/v1/knowledge/attachment",
            post(knowledge::attachment),
        )
        .route("/integration/v1/avatar", post(files::avatar))
        .route("/integration/v1/attachments/{id}", get(files::attachment))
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
    accepted_headers(authority.as_str(), None, req)
}

pub fn accepted_headers(host: &str, origin: Option<&str>, req: &Request) -> bool {
    one(req.headers(), &header::HOST) == Some(host)
        && match origin {
            Some(expected) => one(req.headers(), &header::ORIGIN) == Some(expected),
            None => !req.headers().contains_key(header::ORIGIN),
        }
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

pub struct Failure(StatusCode);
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
    let peer = if path == "/integration/v1/claim" && state.host.pairing_origin().is_some() {
        observed_peer(&req, state.trusted_peer_header)
    } else {
        None
    };
    let body = read_body(req.into_body(), JSON_LIMIT).await?;
    if let Some(token) = token {
        let input: Connect = decode(&body)?;
        let value = state
            .host
            .run(move |host| {
                let connection = host.connect_integration(&token, input.push_only)?;
                Ok(json!({"connection": connection}))
            })
            .await?;
        return Ok(Json(value));
    }
    let credentials = credentials.ok_or(HostedError::Unauthorized)?;
    let input = Command::decode(&path, &body)?;
    let value = state
        .host
        .run(move |host| input.run(host, credentials, peer))
        .await?;
    Ok(Json(value))
}

// Never display the loopback proxy as the agent, or trust an arbitrary forwarding header.
fn observed_peer(req: &Request, trusted_header: bool) -> Option<IpAddr> {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()?
        .0
        .ip()
        .to_canonical();
    if !peer.is_loopback() {
        return Some(peer);
    }
    if !trusted_header {
        return None;
    }
    let header = HeaderName::from_static("x-rothcold-connector-ip");
    one(req.headers(), &header)?
        .parse::<IpAddr>()
        .ok()
        .map(|ip| ip.to_canonical())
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
struct ClaimPoll {
    backend: Hermes,
    #[serde(default)]
    approvals: Vec<ApprovalCard>,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Hermes {
    Hermes,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Admission {
    id: Uuid,
    accepted: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    chat: Uuid,
    turn: Uuid,
    id: String,
    kind: UpdateKind,
    text: String,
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
struct Workspace {
    chat: Uuid,
    turn: Uuid,
    capability: String,
    action: WorkspaceAction,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum WorkspaceAction {
    Listing(crate::workspace_page::Listing),
    Existing(Action),
}
impl WorkspaceAction {
    fn command(&self) -> DirectoryCommand<'_> {
        use crate::workspace_page::Listing;
        match self {
            Self::Listing(Listing::ListCategories { cursor }) => {
                DirectoryCommand::ListCategories { after: *cursor }
            }
            Self::Listing(Listing::ListThreads {
                category_id,
                cursor,
            }) => DirectoryCommand::ListThreads {
                category_id,
                after: *cursor,
            },
            Self::Existing(action) => action.command(),
        }
    }
}
#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    List,
    CreateCategory { name: String },
    RenameCategory { target_id: String, name: String },
    ArchiveCategory { target_id: String },
    CreateThread { target_id: String, name: String },
    RenameThread { target_id: Uuid, name: String },
    ArchiveThread { target_id: Uuid },
}
impl Action {
    fn command(&self) -> DirectoryCommand<'_> {
        match self {
            Self::List => DirectoryCommand::List {
                include_archived: false,
                after: 0,
                limit: 128,
            },
            Self::CreateCategory { name } => DirectoryCommand::CreateCategory { name },
            Self::RenameCategory { target_id, name } => DirectoryCommand::RenameCategory {
                id: target_id,
                name,
            },
            Self::ArchiveCategory { target_id } => DirectoryCommand::ArchiveCategory {
                id: target_id,
                archived: true,
            },
            Self::CreateThread { target_id, name } => DirectoryCommand::CreateThread {
                channel: target_id,
                title: name,
            },
            Self::RenameThread { target_id, name } => DirectoryCommand::RenameThread {
                id: *target_id,
                title: name,
            },
            Self::ArchiveThread { target_id } => DirectoryCommand::ArchiveThread {
                id: *target_id,
                archived: true,
            },
        }
    }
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
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    backend: Hermes,
    kind: Hermes,
    name: String,
    avatar: Option<Uuid>,
    sync_id: Option<Uuid>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    catalog: Option<SlashCatalog>,
}

enum Command {
    Claim(ClaimPoll),
    Admission(Admission),
    Update(Update),
    Final(Delivery),
    Push(Delivery),
    Workspace(Workspace),
    TitleClaim,
    TitleResult(TitleResult),
    Profile(Profile),
    Slash(Catalog),
}
impl Command {
    fn decode(path: &str, body: &[u8]) -> Result<Self, HostedError> {
        Ok(match path {
            "/integration/v1/claim" => Self::Claim(decode(body)?),
            "/integration/v1/admission" => Self::Admission(decode(body)?),
            "/integration/v1/update" => Self::Update(decode(body)?),
            "/integration/v1/final" => Self::Final(decode(body)?),
            "/integration/v1/push" => Self::Push(decode(body)?),
            "/integration/v1/workspace" => Self::Workspace(decode(body)?),
            "/integration/v1/title-claim" => {
                decode::<Empty>(body)?;
                Self::TitleClaim
            }
            "/integration/v1/title-result" => Self::TitleResult(decode(body)?),
            "/integration/v1/profile" => Self::Profile(decode(body)?),
            "/integration/v1/slash-catalog" => Self::Slash(decode(body)?),
            _ => return Err(HostedError::Missing),
        })
    }

    fn run(
        self,
        host: &mut HostedStore,
        credentials: Credentials,
        peer: Option<IpAddr>,
    ) -> Result<Value, HostedError> {
        // Unlike every other operation, a final is checked against the original stored claim
        // rather than the current consumer. A same-generation reconnect must not take it over.
        if let Self::Final(v) = self {
            host.store().final_claim(
                &credentials.token,
                &credentials.connection,
                v.chat,
                v.id,
                &v.text,
            )?;
            return Ok(json!({}));
        }
        let integration = credentials.authenticate(host)?;
        match self {
            Self::Claim(ClaimPoll {
                backend: Hermes::Hermes,
                approvals,
            }) => {
                let integration = integration.with_observed_ip(peer);
                return Ok(match host.poll_delivery(&integration, approvals)? {
                    DeliveryPoll::Approval(decision) => {
                        json!({"approval": decision.id, "chat": decision.chat, "choice": decision.choice})
                    }
                    DeliveryPoll::Durable(IntegrationPoll::Profile(sync)) => {
                        json!({"sync_profile": true, "sync_id": sync.id})
                    }
                    DeliveryPoll::Durable(IntegrationPoll::KnowledgeKey(request)) => {
                        json!({"knowledge_key": true, "request_id": request.request,
                            "reason": if request.regenerate { "regenerate" } else { "initial" }})
                    }
                    DeliveryPoll::Durable(IntegrationPoll::Turn(claim)) => {
                        claim.map_or(Value::Null, |claim| {
                            let mut row = json!({"id": claim.id, "chat": claim.chat, "text": claim.text,
                            "title": claim.title, "attachments": claim.attachments,
                            "workspace_capability": claim.workspace_capability});
                            // Present only when on, so claims are unchanged while it is off.
                            if claim.knowledge {
                                row["knowledge"] = Value::Bool(true);
                            }
                            row
                        })
                    }
                });
            }
            Self::Admission(v) => host.store().admit_wire(&integration, v.id, v.accepted)?,
            Self::Update(v) => {
                host.store()
                    .update_wire(&integration, v.chat, v.turn, &v.id, v.kind, &v.text)?
            }
            Self::Final(_) => return Err(INVALID),
            Self::Push(v) => {
                host.store().push(&integration, v.chat, v.id, &v.text)?;
            }
            Self::Workspace(v) => {
                let result = host.store().owner_directory_wire(
                    &integration,
                    v.chat,
                    v.turn,
                    &v.capability,
                    v.action.command(),
                )?;
                return Ok(workspace_result(result));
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
            Self::Profile(Profile {
                backend: Hermes::Hermes,
                kind: Hermes::Hermes,
                name,
                avatar,
                sync_id,
            }) => host.store().report_profile(
                &integration,
                "hermes",
                "hermes",
                &name,
                avatar,
                sync_id,
            )?,
            Self::Slash(v) => host.publish_catalog(integration, v.catalog)?,
        }
        Ok(json!({}))
    }
}

fn workspace_result(result: DirectoryResult) -> Value {
    match result {
        DirectoryResult::Listed {
            categories,
            threads,
        } => json!({
            "categories": categories.into_iter().map(|(_, item)| json!({"id": item.id, "name": item.name})).collect::<Vec<_>>(),
            "threads": threads.into_iter().map(|(_, item)| json!({"id": item.id, "title": item.title, "category_id": item.channel})).collect::<Vec<_>>()
        }),
        DirectoryResult::CategoryPage(rows) => crate::workspace_page::response(
            "categories",
            rows.into_iter()
                .map(|(seq, item)| (seq, json!({"id":item.id,"name":item.name}))),
        ),
        DirectoryResult::ThreadPage(rows) => crate::workspace_page::response(
            "threads",
            rows.into_iter().map(|(seq, item)| {
                (
                    seq,
                    json!({"id":item.id,"title":item.title,"category_id":item.channel}),
                )
            }),
        ),
        DirectoryResult::Category(item) => json!({"id": item.id}),
        DirectoryResult::Thread(item) => json!({"id": item.id}),
    }
}

#[cfg(test)]
mod peer_tests {
    use super::*;

    #[test]
    fn display_ip_requires_one_attested_address_from_the_trusted_proxy()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut req = Request::builder()
            .header("x-forwarded-for", "192.0.2.10")
            .body(Body::empty())?;
        req.extensions_mut()
            .insert(ConnectInfo("127.0.0.1:4211".parse::<SocketAddr>()?));
        assert_eq!(observed_peer(&req, true), None);
        req.headers_mut()
            .insert("x-rothcold-connector-ip", "2001:db8::a".parse()?);
        assert_eq!(observed_peer(&req, false), None);
        assert_eq!(observed_peer(&req, true), Some("2001:db8::a".parse()?));
        req.headers_mut()
            .append("x-rothcold-connector-ip", "192.0.2.1".parse()?);
        assert_eq!(observed_peer(&req, true), None);
        req.headers_mut()
            .insert("x-rothcold-connector-ip", "not-an-IP".parse()?);
        assert_eq!(observed_peer(&req, true), None);
        req.extensions_mut()
            .insert(ConnectInfo("192.0.2.11:4211".parse::<SocketAddr>()?));
        assert_eq!(observed_peer(&req, true), Some("192.0.2.11".parse()?));
        Ok(())
    }
}
