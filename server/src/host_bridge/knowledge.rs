//! Hosted Knowledge (D6). POST JSON to `/integration/v2/knowledge` or
//! `/integration/v2/knowledge/attachment` on the dedicated HTTPS ingress.
//! Require exact Host, no Origin/query, `Content-Type: application/json`, and
//! `Authorization: Bearer <current v2 integration token>`. No claim, device,
//! connection-only authority or v1 fallback. Background reads and staging need
//! only the token. `hello` advertising `knowledge_v1` also needs the current
//! `X-Rothcold-Connection` to obtain `request_id`; `register_key` requires it.
//! Both the approved and currently negotiated Knowledge capability and a live
//! user grant are required. A disconnected or replaced token is unauthorized.
use super::{Bridge, CONNECTION, Failure, one, read_body, secret, token};
use crate::{
    host_state::HostedError,
    knowledge::{
        content,
        repo::{Oid, Repo},
        runtime::{Knowledge, SearchSource},
    },
};
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{StatusCode, header},
    routing::post,
};
use rothcold_host_store::knowledge::{
    AgentAttachment, AttachmentAccess, KeyOwner, agent::AgentContext, agent::Registered,
    parse_public_key,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Api {
    Legacy,
    Multi,
}

pub(super) fn multi_routes(router: Router<Bridge>) -> Router<Bridge> {
    router
        .route(
            "/integration/v2/knowledge",
            post(|State(state), req| command(state, req, Api::Multi)),
        )
        .route(
            "/integration/v2/knowledge/attachment",
            post(|State(state), req| download(state, req, Api::Multi)),
        )
}

fn require_json(req: &Request) -> Result<(), Failure> {
    if one(req.headers(), &header::CONTENT_TYPE)
        .and_then(|s| s.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"))
    {
        Ok(())
    } else {
        Err(Failure(StatusCode::UNSUPPORTED_MEDIA_TYPE))
    }
}

const REQUEST_LIMIT: usize = 64 * 1024;
const PAGE: usize = 200;
const SEARCH_PAGE: usize = 50;
const SEARCH_TIME: Duration = Duration::from_secs(3);

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Op {
    Hello {
        #[serde(default)]
        features: Vec<String>,
    },
    Libraries {},
    List {
        library: String,
        #[serde(default)]
        path: String,
        commit: Option<String>,
        cursor: Option<String>,
    },
    Search {
        query: String,
        library: Option<String>,
        cursor: Option<String>,
    },
    Read {
        library: String,
        path: String,
        commit: Option<String>,
    },
    RegisterKey {
        request_id: Uuid,
        public_key: String,
    },
    StageConflict {
        request_id: Uuid,
        library: String,
        #[serde(rename = "ref")]
        reference: String,
        base: String,
    },
}

fn status(status: &str) -> Json<Value> {
    Json(json!({ "status": status }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AttachmentRequest {
    library: Uuid,
    path: String,
    id: Uuid,
}

/// `POST knowledge/attachment`: raw bytes only for an attachment linked from this path in the
/// current formal commit of a library the Agent can read (D10).
pub(super) async fn attachment(
    State(state): State<Bridge>,
    req: Request,
) -> Result<axum::response::Response, Failure> {
    download(state, req, Api::Legacy).await
}

async fn download(
    state: Bridge,
    req: Request,
    api: Api,
) -> Result<axum::response::Response, Failure> {
    use axum::response::IntoResponse;
    let token = token(req.headers())?;
    if api == Api::Multi {
        require_json(&req)?;
    }
    let _permit = state
        .downloads
        .try_acquire()
        .map_err(|_| Failure(StatusCode::TOO_MANY_REQUESTS))?;
    let body = read_body(req.into_body(), REQUEST_LIMIT).await?;
    let deny = |code: StatusCode, status: &str| {
        Ok((code, Json(json!({"status": status}))).into_response())
    };
    let Some(knowledge) = state.host.knowledge().cloned() else {
        return deny(StatusCode::NOT_FOUND, "disabled");
    };
    let input: AttachmentRequest = serde_json::from_slice(&body)
        .map_err(|_| HostedError::Invalid("Invalid knowledge request"))?;
    let agent = Agent {
        state: &state,
        knowledge,
        token,
        api,
    };
    let Some(ctx) = agent.context().await? else {
        return deny(StatusCode::FORBIDDEN, "disabled");
    };
    let Some(Readable { repo, .. }) = agent.readable(&ctx, &input.library.to_string()) else {
        return deny(StatusCode::FORBIDDEN, "forbidden");
    };
    let Ok(Some(head)) = repo.head().await else {
        return deny(StatusCode::FORBIDDEN, "forbidden");
    };
    let (library, path, id, commit) = (input.library, input.path, input.id, head.to_string());
    let token = agent.token.clone();
    let download = state
        .host
        .run(move |host| {
            let attachment = match api {
                Api::Legacy => rothcold_host_store::Store::knowledge_agent_attachment,
                Api::Multi => rothcold_host_store::Store::multi_knowledge_attachment,
            };
            let link = attachment(
                host.store(),
                &token,
                library,
                &commit,
                &path,
                id,
                AttachmentAccess::Download,
            )?;
            Ok((link, host.knowledge_attachment_file(ctx.account, id)))
        })
        .await;
    let (link, file) = match download {
        Err(HostedError::Limit) => return deny(StatusCode::TOO_MANY_REQUESTS, "limit"),
        result => result?,
    };
    let attachment = match link {
        AgentAttachment::Forbidden => return deny(StatusCode::FORBIDDEN, "forbidden"),
        AgentAttachment::NotIndexed => return deny(StatusCode::CONFLICT, "not_ready"),
        AgentAttachment::Linked(attachment) => attachment,
    };
    let bytes = tokio::fs::read(&file)
        .await
        .map_err(|_| HostedError::Storage)?;
    if bytes.len() as u64 != attachment.size {
        return Err(HostedError::Storage.into());
    }
    agent.recheck(&ctx).await?;
    let mut response = bytes.into_response();
    let headers = response.headers_mut();
    let content_type = attachment.mime.parse().map_err(|_| HostedError::Storage)?;
    headers.insert(header::CONTENT_TYPE, content_type);
    let filename: String = attachment
        .filename
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    headers.insert(
        "x-rothcold-filename",
        filename.parse().map_err(|_| HostedError::Storage)?,
    );
    Ok(response)
}

pub(super) async fn knowledge(
    State(state): State<Bridge>,
    req: Request,
) -> Result<Json<Value>, Failure> {
    command(state, req, Api::Legacy).await
}

async fn command(state: Bridge, req: Request, api: Api) -> Result<Json<Value>, Failure> {
    let token = token(req.headers())?;
    let connection = one(req.headers(), &CONNECTION)
        .filter(|c| secret(c))
        .map(str::to_owned);
    require_json(&req)?;
    let _permit = state
        .bodies
        .try_acquire()
        .map_err(|_| Failure(StatusCode::TOO_MANY_REQUESTS))?;
    let body = read_body(req.into_body(), REQUEST_LIMIT).await?;
    let Some(knowledge) = state.host.knowledge().cloned() else {
        return Ok(status("disabled"));
    };
    let op: Op = serde_json::from_slice(&body)
        .map_err(|_| HostedError::Invalid("Invalid knowledge request"))?;
    let agent = Agent {
        state: &state,
        knowledge,
        token,
        api,
    };
    if api == Api::Legacy
        && let Op::Hello { features } = &op
    {
        let declared = features.iter().any(|f| f == "knowledge_v1");
        let connection = connection.filter(|_| declared);
        let token = agent.token.clone();
        let ctx = state
            .host
            .run(move |host| host.store().knowledge_hello(&token, connection.as_deref()))
            .await?;
        return Ok(Json(agent.hello(&ctx)));
    }
    let Some(ctx) = agent.context().await? else {
        return Ok(status("disabled"));
    };
    let answer = match op {
        Op::Hello { features } => {
            let mut result = agent.hello(&ctx);
            if let Some(connection) =
                connection.filter(|_| features.iter().any(|f| f == "knowledge_v1"))
            {
                let token = agent.token.clone();
                if let Some(request) = state
                    .host
                    .run(move |host| {
                        host.store()
                            .multi_knowledge_key_request(&token, &connection)
                    })
                    .await?
                {
                    result["request_id"] = json!(request);
                }
            }
            result
        }
        Op::Libraries {} => agent.libraries(&ctx).await?,
        Op::List {
            library,
            path,
            commit,
            cursor,
        } => {
            agent
                .list(&ctx, &library, &path, commit.as_deref(), cursor.as_deref())
                .await?
        }
        Op::Search {
            query,
            library,
            cursor,
        } => {
            agent
                .search(&ctx, &query, library.as_deref(), cursor.as_deref())
                .await?
        }
        Op::Read {
            library,
            path,
            commit,
        } => agent.read(&ctx, &library, &path, commit.as_deref()).await?,
        Op::RegisterKey {
            request_id,
            public_key,
        } => agent.register(request_id, &public_key, connection).await?,
        Op::StageConflict {
            request_id,
            library,
            reference,
            base,
        } => {
            agent
                .stage(&ctx, request_id, &library, &reference, &base)
                .await?
        }
    };
    agent.recheck(&ctx).await?;
    Ok(Json(answer))
}

struct Agent<'a> {
    state: &'a Bridge,
    knowledge: Arc<Knowledge>,
    token: String,
    api: Api,
}

/// A library this Agent may read, or `None` (reported as `forbidden`).
struct Readable {
    id: Uuid,
    writable: bool,
    repo: Repo,
}

impl Agent<'_> {
    async fn context(&self) -> Result<Option<AgentContext>, HostedError> {
        let token = self.token.clone();
        let api = self.api;
        self.state
            .host
            .run(move |host| {
                let store = host.store();
                let ctx = match api {
                    Api::Legacy => store.knowledge_agent_context(&token)?,
                    Api::Multi => match store.multi_knowledge_context(&token) {
                        Err(HostedError::Unauthorized) => {
                            // Only a valid current token can distinguish disabled access.
                            store.multi_scope(&token)?;
                            return Ok(None);
                        }
                        other => other?,
                    },
                };
                Ok(ctx.access.then_some(ctx))
            })
            .await
    }

    // Repository work runs outside the workspace lock. Do not release the result
    // if the grant changed while reading Git or loading a linked file.
    async fn recheck(&self, ctx: &AgentContext) -> Result<(), HostedError> {
        if self.api == Api::Multi
            && !self.context().await?.is_some_and(|current| {
                current.account == ctx.account
                    && current.generation == ctx.generation
                    && current.access_epoch == ctx.access_epoch
                    && current.library == ctx.library
            })
        {
            return Err(HostedError::Unauthorized);
        }
        Ok(())
    }

    fn hello(&self, ctx: &AgentContext) -> Value {
        let binding = ctx.library.map(|(_, binding)| binding.to_string());
        json!({
            "status": "ok",
            "enabled": true,
            "access": ctx.access,
            "key": ctx.key,
            "git": {
                "known_hosts": self.knowledge.config().known_hosts,
                "identity": binding,
                "proposal_prefix": binding.as_ref().map(|b| format!("refs/heads/proposals/{b}/")),
                "work_prefix": binding.as_ref().map(|b| format!("refs/heads/work/{b}/")),
            },
        })
    }

    fn readable(&self, ctx: &AgentContext, id: &str) -> Option<Readable> {
        let id = Uuid::parse_str(id).ok()?;
        let writable = match ctx.library {
            Some((library, _)) if library == id => true,
            _ if ctx.global == id => false,
            _ => return None,
        };
        Some(Readable {
            id,
            writable,
            repo: self.knowledge.repo(ctx.account.as_uuid(), id),
        })
    }

    async fn libraries(&self, ctx: &AgentContext) -> Result<Value, HostedError> {
        let mut out = Vec::new();
        let ids = std::iter::once(ctx.global).chain(ctx.library.map(|(id, _)| id));
        for id in ids {
            let Some(library) = self.readable(ctx, &id.to_string()) else {
                continue;
            };
            library
                .repo
                .init()
                .await
                .map_err(|_| HostedError::Storage)?;
            let commit = library
                .repo
                .head()
                .await
                .map_err(|_| HostedError::Storage)?;
            out.push(json!({
                "id": id,
                "kind": if library.writable { "agent" } else { "global" },
                "name": if library.writable { "Agent" } else { "Global" },
                "commit": commit.map(|c| c.to_string()),
                "clone_url": self.knowledge.clone_url(id),
                "access": if library.writable { "read_write" } else { "read_propose" },
                // Where this Agent pushes a change it cannot apply to main: work branches in
                // its own library, proposals in the global library.
                "branch_prefix": ctx.library.map(|(_, binding)| if library.writable {
                    format!("refs/heads/work/{binding}/")
                } else {
                    format!("refs/heads/proposals/{binding}/")
                }),
            }));
        }
        Ok(json!({"status": "ok", "libraries": out}))
    }

    /// The formal commit, or an ancestor of it. Proposals and work branches are never read here.
    async fn at(
        &self,
        repo: &Repo,
        commit: Option<&str>,
    ) -> Result<Option<Option<Oid>>, HostedError> {
        repo.init().await.map_err(|_| HostedError::Storage)?;
        let head = repo.head().await.map_err(|_| HostedError::Storage)?;
        let Some(commit) = commit else {
            return Ok(Some(head));
        };
        let (Some(commit), Some(head)) = (Oid::parse(commit), head) else {
            return Ok(None);
        };
        if commit == head || repo.is_ancestor(&commit, &head).await.unwrap_or(false) {
            Ok(Some(Some(commit)))
        } else {
            Ok(None)
        }
    }

    fn context_bytes(ctx: &AgentContext, parts: &[&[u8]]) -> Vec<Vec<u8>> {
        let mut context = vec![
            ctx.account.as_uuid().as_bytes().to_vec(),
            ctx.generation.to_be_bytes().to_vec(),
            ctx.access_epoch.to_be_bytes().to_vec(),
            b"agent".to_vec(),
        ];
        context.extend(parts.iter().map(|p| p.to_vec()));
        context
    }

    fn position(&self, context: &[Vec<u8>], cursor: Option<&str>) -> Option<usize> {
        let context: Vec<&[u8]> = context.iter().map(Vec::as_slice).collect();
        match cursor {
            None => Some(0),
            Some(cursor) => self
                .knowledge
                .position(&context, cursor)
                .map(|p| p as usize),
        }
    }

    fn next(&self, context: &[Vec<u8>], end: usize, total: usize) -> Value {
        let context: Vec<&[u8]> = context.iter().map(Vec::as_slice).collect();
        if end < total {
            Value::String(self.knowledge.cursor(&context, end as u64))
        } else {
            Value::Null
        }
    }

    async fn list(
        &self,
        ctx: &AgentContext,
        id: &str,
        path: &str,
        commit: Option<&str>,
        cursor: Option<&str>,
    ) -> Result<Value, HostedError> {
        let Some(library) = self.readable(ctx, id) else {
            return Ok(json!({"status": "forbidden"}));
        };
        if !path.is_empty() && content::path(path).is_err() {
            return Ok(json!({"status": "forbidden"}));
        }
        let Some(commit) = self.at(&library.repo, commit).await? else {
            return Ok(json!({"status": "forbidden"}));
        };
        let mut entries = match &commit {
            Some(commit) => match library.repo.entries(commit, path).await {
                Ok(entries) => entries,
                Err(_) => return Ok(json!({"status": "forbidden"})),
            },
            None => Vec::new(),
        };
        entries.sort_by(|a, b| {
            b.directory
                .cmp(&a.directory)
                .then_with(|| a.name.cmp(&b.name))
        });
        let head = commit.as_ref().map_or(String::new(), ToString::to_string);
        let context = Self::context_bytes(
            ctx,
            &[
                library.id.as_bytes(),
                head.as_bytes(),
                path.as_bytes(),
                b"list",
            ],
        );
        let Some(start) = self.position(&context, cursor) else {
            return Ok(json!({"status": "cursor_expired"}));
        };
        let total = entries.len();
        let end = (start + PAGE).min(total);
        let items: Vec<Value> = entries
            .into_iter()
            .skip(start)
            .take(PAGE)
            .map(|e| {
                json!({
                    "path": if path.is_empty() { e.name } else { format!("{path}/{}", e.name) },
                    "kind": if e.directory { "directory" } else { "file" },
                    "size": e.size,
                })
            })
            .collect();
        Ok(
            json!({"status": "ok", "library": library.id, "commit": commit.map(|c| c.to_string()), "entries": items, "next_cursor": self.next(&context, end, total)}),
        )
    }

    async fn search(
        &self,
        ctx: &AgentContext,
        query: &str,
        only: Option<&str>,
        cursor: Option<&str>,
    ) -> Result<Value, HostedError> {
        let deadline = tokio::time::Instant::now() + SEARCH_TIME;
        let result = tokio::time::timeout_at(
            deadline,
            self.search_until(ctx, query, only, cursor, deadline),
        )
        .await;
        // A final synchronous poll can finish after the timer is due.
        match result {
            Ok(result) if tokio::time::Instant::now() < deadline => result,
            _ => Ok(json!({"status": "limit", "rule": "search time"})),
        }
    }

    async fn search_until(
        &self,
        ctx: &AgentContext,
        query: &str,
        only: Option<&str>,
        cursor: Option<&str>,
        deadline: tokio::time::Instant,
    ) -> Result<Value, HostedError> {
        let terms: Vec<&str> = query.split_whitespace().collect();
        if terms.is_empty() || terms.len() > 8 || terms.iter().any(|t| t.chars().count() > 200) {
            return Ok(json!({"status": "limit", "rule": "search words"}));
        }
        let ids: Vec<String> = match only {
            Some(id) => vec![id.to_owned()],
            None => std::iter::once(ctx.global)
                .chain(ctx.library.map(|(id, _)| id))
                .map(|id| id.to_string())
                .collect(),
        };
        let Some(_slot) = self
            .knowledge
            .search_slot(ctx.account.as_uuid(), SearchSource::Agent)
        else {
            return Ok(json!({"status": "limit", "rule": "search rate"}));
        };
        let folded: Vec<String> = terms.iter().map(|t| t.to_lowercase()).collect();
        let mut parts: Vec<Vec<u8>> = vec![query.as_bytes().to_vec(), b"search".to_vec()];
        let (mut by_path, mut by_text) = (Vec::new(), Vec::new());
        for id in ids {
            let Some(library) = self.readable(ctx, &id) else {
                return Ok(json!({"status": "forbidden"}));
            };
            library
                .repo
                .init()
                .await
                .map_err(|_| HostedError::Storage)?;
            let Some(head) = library
                .repo
                .head()
                .await
                .map_err(|_| HostedError::Storage)?
            else {
                continue;
            };
            parts.push(library.id.as_bytes().to_vec());
            parts.push(head.as_str().as_bytes().to_vec());
            for file in library
                .repo
                .files(head.as_str())
                .await
                .map_err(|_| HostedError::Storage)?
            {
                let lower = file.path.to_lowercase();
                if folded.iter().all(|t| lower.contains(t.as_str())) {
                    by_path.push(json!({"library": library.id, "path": file.path, "commit": head.as_str(), "line": null, "snippet": null}));
                }
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Ok(json!({"status": "limit", "rule": "search time"}));
            }
            match library.repo.grep(&head, &terms, remaining).await {
                Ok(hits) => by_text.extend(hits.into_iter().map(|h| {
                    let snippet: String = h.text.trim().chars().take(200).collect();
                    json!({"library": library.id, "path": h.path, "commit": head.as_str(), "line": h.line, "snippet": snippet})
                })),
                Err(crate::knowledge::repo::Error::Limit) => return Ok(json!({"status": "limit", "rule": "search time"})),
                Err(_) => return Err(HostedError::Storage),
            }
        }
        by_path.extend(by_text);
        let refs: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
        let context = Self::context_bytes(ctx, &refs);
        let Some(start) = self.position(&context, cursor) else {
            return Ok(json!({"status": "cursor_expired"}));
        };
        let total = by_path.len();
        let end = (start + SEARCH_PAGE).min(total);
        let results: Vec<Value> = by_path.into_iter().skip(start).take(SEARCH_PAGE).collect();
        Ok(
            json!({"status": "ok", "results": results, "next_cursor": self.next(&context, end, total)}),
        )
    }

    async fn read(
        &self,
        ctx: &AgentContext,
        id: &str,
        path: &str,
        commit: Option<&str>,
    ) -> Result<Value, HostedError> {
        let Some(library) = self.readable(ctx, id) else {
            return Ok(json!({"status": "forbidden"}));
        };
        let explicit_version = commit.is_some();
        let Some(Some(commit)) = self.at(&library.repo, commit).await? else {
            return Ok(json!({"status": "forbidden"}));
        };
        let Ok(file) = library.repo.file(&commit, path).await else {
            return Ok(json!({"status": "forbidden"}));
        };
        let bytes = library
            .repo
            .blob(&file.oid, content::MAX_FILE)
            .await
            .map_err(|_| HostedError::Storage)?;
        let text = String::from_utf8(bytes).map_err(|_| HostedError::Storage)?;
        let mut references = Vec::new();
        for id in crate::knowledge::runtime::references(&text) {
            let token = self.token.clone();
            let (library_id, commit_id, file_path) =
                (library.id, commit.to_string(), path.to_owned());
            let api = self.api;
            let linked = self
                .state
                .host
                .run(move |host| {
                    let attachment = match api {
                        Api::Legacy => rothcold_host_store::Store::knowledge_agent_attachment,
                        Api::Multi => rothcold_host_store::Store::multi_knowledge_attachment,
                    };
                    attachment(
                        host.store(),
                        &token,
                        library_id,
                        &commit_id,
                        &file_path,
                        id,
                        AttachmentAccess::Metadata,
                    )
                })
                .await?;
            let attachment = match linked {
                AgentAttachment::Linked(attachment) => Some(attachment),
                AgentAttachment::Forbidden => None,
                AgentAttachment::NotIndexed => {
                    // Only the formal tree is indexed. An older version never grants a read.
                    if !explicit_version
                        || library
                            .repo
                            .head()
                            .await
                            .map_err(|_| HostedError::Storage)?
                            .as_ref()
                            == Some(&commit)
                    {
                        return Ok(json!({"status": "not_ready"}));
                    }
                    None
                }
            };
            references.push(json!({"id": id, "attachment": attachment}));
        }
        Ok(
            json!({"status": "ok", "library": library.id, "path": path, "commit": commit.as_str(), "size": file.size, "text": text, "references": references}),
        )
    }

    async fn register(
        &self,
        request: Uuid,
        public_key: &str,
        connection: Option<String>,
    ) -> Result<Value, HostedError> {
        let key = match parse_public_key(public_key, KeyOwner::Agent) {
            Ok(key) => key,
            Err(_) => return Ok(json!({"status": "limit", "rule": "ssh-ed25519 public key only"})),
        };
        let token = self.token.clone();
        let display = key.display_fingerprint();
        let api = self.api;
        match self
            .state
            .host
            .run(move |host| match api {
                Api::Legacy => host.store().register_agent_key(&token, request, &key),
                Api::Multi => host.store().multi_register_agent_key(
                    &token,
                    connection.as_deref().ok_or(HostedError::Unauthorized)?,
                    request,
                    &key,
                ),
            })
            .await?
        {
            Registered::Fingerprint(_) => Ok(json!({"status": "ok", "fingerprint": display})),
            Registered::Stale => Ok(json!({"status": "stale"})),
        }
    }

    /// Copies the Agent's own branch commit to a private ref before answering, so the user can
    /// resolve it even if the Agent goes offline or deletes the branch.
    async fn stage(
        &self,
        ctx: &AgentContext,
        request: Uuid,
        id: &str,
        reference: &str,
        base: &str,
    ) -> Result<Value, HostedError> {
        let Some(library) = self.readable(ctx, id) else {
            return Ok(json!({"status": "forbidden"}));
        };
        let Some((_, binding)) = ctx.library else {
            return Ok(json!({"status": "forbidden"}));
        };
        let namespace = if library.writable {
            "work"
        } else {
            "proposals"
        };
        let own = reference
            .strip_prefix(&format!("refs/heads/{namespace}/{binding}/"))
            .is_some_and(|name| !name.is_empty());
        if !own {
            return Ok(json!({"status": "forbidden"}));
        }
        // The owner's decisions on this library's items take the same lock.
        let _guard = self.knowledge.write_lock(library.id).await;
        library
            .repo
            .init()
            .await
            .map_err(|_| HostedError::Storage)?;
        let Some(candidate) = library
            .repo
            .resolve_branch(reference)
            .await
            .map_err(|_| HostedError::Storage)?
        else {
            return Ok(json!({"status": "forbidden"}));
        };
        let Some(base) = Oid::parse(base) else {
            return Ok(json!({"status": "forbidden"}));
        };
        let head = library
            .repo
            .head()
            .await
            .map_err(|_| HostedError::Storage)?;
        let base_in_history = match &head {
            Some(head) => {
                base == *head || library.repo.is_ancestor(&base, head).await.unwrap_or(false)
            }
            None => false,
        };
        if !base_in_history
            || !library
                .repo
                .is_ancestor(&base, &candidate)
                .await
                .unwrap_or(false)
        {
            return Ok(json!({"status": "forbidden"}));
        }
        let pending = Uuid::new_v4();
        let candidate_oid = candidate.clone();
        library
            .repo
            .update(&format!("refs/mimir/pending/{pending}"), &candidate, None)
            .await
            .map_err(|_| HostedError::Storage)?;
        let token = self.token.clone();
        let (library_id, reference, base, candidate) = (
            library.id,
            reference.to_owned(),
            base.to_string(),
            candidate.to_string(),
        );
        let api = self.api;
        let epoch = ctx.access_epoch;
        let stored = self
            .state
            .host
            .run(move |host| match api {
                Api::Legacy => host.store().stage_agent_conflict(
                    &token, request, pending, library_id, &reference, &base, &candidate,
                ),
                Api::Multi => host.store().multi_stage_agent_conflict(
                    &token, epoch, request, pending, library_id, &reference, &base, &candidate,
                ),
            })
            .await;
        if !matches!(stored, Ok(id) if id == pending) {
            // A retry or a failure: the new copy is not the recorded item's ref.
            let _ = library
                .repo
                .delete(&format!("refs/mimir/pending/{pending}"), &candidate_oid)
                .await;
        }
        match stored {
            Ok(id) => Ok(json!({"status": "ok", "pending": id})),
            Err(HostedError::Limit) => Ok(json!({"status": "limit", "rule": "open conflicts"})),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests;
