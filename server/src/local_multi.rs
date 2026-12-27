//! Self-hosted v2 runtime ingress on the adapter's literal loopback listener.
use crate::{App, HOST, ORIGIN, lock, sessions, store::multi_agent::Workspace};
use axum::{
    Router,
    extract::{Path, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rothcold_agent::host_bridge::{
    accepted_headers,
    multi_agent::{self, AGENT, POLL, Runtime, START},
    multi_files,
};
use rothcold_host_store::{Error, Result, multi};
use rothcold_noise_protocol::v1::multi_agent::runtime::{Answer, Call, PairStart, Poll, Started};
use rusqlite::TransactionBehavior;
use tokio::sync::Semaphore;

static BODIES: Semaphore = Semaphore::const_new(8);
static PAIRING_BODIES: Semaphore = Semaphore::const_new(2);

pub fn routes() -> Router<App> {
    Router::new()
        .route(START, post(command))
        .route(POLL, post(command))
        .route(AGENT, post(command))
        .route(multi_files::PATH, get(attachment))
}

async fn attachment(State(app): State<App>, Path(id): Path<String>, req: Request) -> Response {
    if !accepted_headers(HOST, Some(ORIGIN), &req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let request = match multi_files::parse(&req, &id) {
        Ok(request) => request,
        Err(err) => return err.into_response(),
    };
    let permit = match app.attachment_slots.download() {
        Ok(permit) => permit,
        Err(err) => return err.into_response(),
    };
    let response = multi_files::download(request, permit, move |request, offset| {
        let app = app.clone();
        async move {
            tokio::task::spawn_blocking(move || {
                let mut db = lock(&app.db);
                let tx = db
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(|_| Error::Storage)?;
                let item = request.local(&mut Workspace::new(&tx))?;
                let chunk = multi_files::read_chunk(&app.attachments, &request, &item, offset)?;
                tx.commit().map_err(|_| Error::Storage)?;
                Ok(chunk)
            })
            .await
            .map_err(|_| Error::Storage)?
        }
    })
    .await
    .into_response();
    no_store(response)
}

async fn command(State(app): State<App>, req: Request) -> Response {
    if !accepted_headers(HOST, Some(ORIGIN), &req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let slots = if req.uri().path() == AGENT {
        &BODIES
    } else {
        &PAIRING_BODIES
    };
    let response = multi_agent::handle(req, slots, |op| async {
        let mut db = lock(&app.db);
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| Error::Storage)?;
        let reply = op.execute(&mut Workspace::new(&tx))?;
        tx.commit().map_err(|_| Error::Storage)?;
        Ok(reply)
    })
    .await
    .into_response();
    no_store(response)
}

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

impl Runtime for Workspace<'_, '_> {
    fn start(&mut self, request: PairStart) -> Result<Started> {
        multi::pairing::start(self, false, request, sessions::now())
    }
    fn poll(&mut self, code: &str) -> Result<Poll> {
        multi::pairing::poll(self, false, code, sessions::now())
    }
    fn call(&mut self, token: &str, connection: Option<&str>, call: Call) -> Result<Answer> {
        multi::runtime(self, "local", token, connection, call)
    }
    fn scope(&mut self, token: &str) -> Result<(String, String)> {
        multi::scope(self, token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi::files::AttachmentRequest;
    use rothcold_noise_protocol::v1::{
        Message,
        multi_agent::{
            Backend, Command, Feature, Intent, Profile, Response as DeviceResponse,
            runtime::{Completion, WorkspaceAction},
        },
    };
    use uuid::Uuid;

    type TestResult<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

    fn connected_owner(tx: &rusqlite::Transaction<'_>) -> TestResult<(String, String, String)> {
        tx.execute("INSERT INTO device_sessions(id,hash,name,created_at,expires_at) VALUES('owner',X'00','fixture',0,?)", [sessions::now() + 600])?;
        let mut ws = Workspace::new(tx);
        let features = vec![Feature::Chat, Feature::Attachments];
        let start = ws.start(PairStart {
            backend: Backend::Hermes,
            host: "fixture".into(),
            features: features.clone(),
        })?;
        let DeviceResponse::PairPreview { preview } = multi::device(
            &mut ws,
            "local",
            "owner",
            Command::PairPreview {
                code: start.user_code,
            },
        )?
        else {
            return Err("missing preview".into());
        };
        multi::device(
            &mut ws,
            "local",
            "owner",
            Command::PairDecide {
                code: preview.code,
                revision: preview.revision,
                allow: true,
                target: None,
                generation: None,
                profile: Some(Profile {
                    username: "alice".into(),
                    display_name: "Alice".into(),
                    avatar: None,
                    about: String::new(),
                }),
            },
        )?;
        let Poll::Approved {
            integration_token: token,
        } = multi::pairing::poll(
            &mut ws,
            false,
            &start.device_code,
            sessions::now() + i64::from(start.interval),
        )?
        else {
            return Err("missing token".into());
        };
        let Answer::Connected {
            agent, connection, ..
        } = ws.call(&token, None, Call::Connect { features })?
        else {
            return Err("not connected".into());
        };
        Ok((agent, token, connection))
    }

    #[test]
    #[ignore = "requires ROTHCOLD_MULTI_AGENT_BACKENDS=hermes"]
    fn attachment_is_readable_only_during_its_accepted_claim() -> TestResult {
        let mut db = rusqlite::Connection::open_in_memory()?;
        crate::store::init(&mut db).map_err(|_| Error::Storage)?;
        crate::store::multi_agent::prepare(&mut db, true)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (agent, token, connection) = connected_owner(&tx)?;
        let mut ws = Workspace::new(&tx);
        let ids = [Uuid::new_v4(), Uuid::new_v4()];
        for id in ids {
            tx.execute("INSERT INTO attachments(id,purpose,filename,mime,kind,size) VALUES(?,'turn','fixture','application/octet-stream','file',32)", [id.to_string()])?;
            multi::device(
                &mut ws,
                "local",
                "owner",
                Command::Start {
                    channel: "general".into(),
                    members: vec![agent.clone()],
                    intent: Intent::Auto,
                    message: Message {
                        id: Uuid::new_v4().to_string(),
                        text: "read".into(),
                        attachments: vec![id.to_string()],
                    },
                },
            )?;
        }
        let Answer::Task { task } = ws.call(&token, Some(&connection), Call::Claim)? else {
            return Err("missing task".into());
        };
        let mut request = AttachmentRequest {
            token,
            connection,
            delivery: task.delivery,
            claim: task.claim,
            id: ids[0],
        };
        assert!(request.local(&mut ws).is_err());
        ws.call(
            &request.token,
            Some(&request.connection),
            Call::Admit {
                delivery: request.delivery.clone(),
                claim: request.claim.clone(),
            },
        )?;
        assert_eq!(request.local(&mut ws)?.size, 32);
        for mutation in [
            "UPDATE ma_agents SET payload=json_set(payload, '$.features', json_array('chat'))",
            "UPDATE ma_conversations SET payload=json_set(payload, '$.members', json_array())",
            "UPDATE ma_bindings SET connection=NULL",
            "DELETE FROM ma_attachments",
        ] {
            tx.execute_batch("SAVEPOINT revoked")?;
            tx.execute(mutation, [])?;
            assert!(request.local(&mut ws).is_err(), "accepted after {mutation}");
            tx.execute_batch("ROLLBACK TO revoked; RELEASE revoked")?;
        }
        assert_eq!(request.local(&mut ws)?.size, 32);
        request.id = ids[1];
        assert!(request.local(&mut ws).is_err());
        request.id = ids[0];
        let claim = std::mem::replace(&mut request.claim, Uuid::new_v4().to_string());
        assert!(request.local(&mut ws).is_err());
        request.claim = claim;
        let connection = std::mem::replace(&mut request.connection, "B".repeat(43));
        assert!(request.local(&mut ws).is_err());
        request.connection = connection;
        ws.call(
            &request.token,
            Some(&request.connection),
            Call::Finish {
                delivery: request.delivery.clone(),
                claim: request.claim.clone(),
                result: Completion::Failed,
            },
        )?;
        assert!(request.local(&mut ws).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "requires ROTHCOLD_MULTI_AGENT_BACKENDS=hermes"]
    fn workspace_requires_an_accepted_direct_owner_claim() -> TestResult {
        use WorkspaceAction::*;
        use serde_json::json;
        let mut db = rusqlite::Connection::open_in_memory()?;
        crate::store::init(&mut db).map_err(|_| Error::Storage)?;
        crate::store::multi_agent::prepare(&mut db, true)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (agent, token, connection) = connected_owner(&tx)?;
        let mut ws = Workspace::new(&tx);
        let message = || Message {
            id: Uuid::new_v4().to_string(),
            text: "Organize routes".into(),
            attachments: vec![],
        };
        multi::device(
            &mut ws,
            "local",
            "owner",
            Command::Start {
                channel: "general".into(),
                members: vec![agent.clone()],
                message: message(),
                intent: Intent::Auto,
            },
        )?;
        let Answer::Task { task } = ws.call(&token, Some(&connection), Call::Claim)? else {
            return Err("missing task".into());
        };
        assert!(task.workspace);
        let call = |ws: &mut Workspace<'_, '_>, action| -> Result<serde_json::Value> {
            let Answer::Workspace { result } = ws.call(
                &token,
                Some(&connection),
                Call::Workspace {
                    delivery: task.delivery.clone(),
                    claim: task.claim.clone(),
                    action,
                },
            )?
            else {
                return Err(Error::Storage);
            };
            Ok(result)
        };
        let create = || CreateThread {
            target_id: "general".into(),
            name: "  New route  ".into(),
        };
        assert!(matches!(call(&mut ws, create()), Err(Error::Unauthorized)));
        ws.call(
            &token,
            Some(&connection),
            Call::Admit {
                delivery: task.delivery.clone(),
                claim: task.claim.clone(),
            },
        )?;
        assert!(
            ws.call(
                &token,
                Some(&connection),
                Call::Workspace {
                    delivery: task.delivery.clone(),
                    claim: Uuid::new_v4().to_string(),
                    action: create()
                }
            )
            .is_err()
        );
        for mutation in [
            "UPDATE ma_rounds SET payload=json_set(payload, '$.author', 'agent')",
            "UPDATE ma_rounds SET payload=json_set(payload, '$.parent', 'delegation')",
            "UPDATE ma_rounds SET payload=json_set(payload, '$.handoff_summary', json('true'))",
            "UPDATE ma_rounds SET payload=json_set(payload, '$.text', ' /command')",
            "UPDATE ma_deliveries SET payload=json_set(payload, '$.work.mode', 'decide')",
            "UPDATE ma_deliveries SET payload=json_set(payload, '$.work.state', 'unknown')",
            "UPDATE ma_entries SET payload=json_set(payload, '$.origin', 'push')",
            "UPDATE ma_conversations SET payload=json_set(payload, '$.members', json_array())",
            "UPDATE ma_agents SET payload=json_set(payload, '$.backend', 'acp')",
            "UPDATE ma_bindings SET connection=NULL",
        ] {
            tx.execute_batch("SAVEPOINT revoked")?;
            tx.execute(mutation, [])?;
            assert!(
                matches!(call(&mut ws, create()), Err(Error::Unauthorized)),
                "accepted after {mutation}"
            );
            tx.execute_batch("ROLLBACK TO revoked; RELEASE revoked")?;
        }
        for name in [" ".into(), "a\nb".into(), "a".repeat(81)] {
            assert!(
                call(
                    &mut ws,
                    CreateThread {
                        target_id: "general".into(),
                        name
                    }
                )
                .is_err()
            );
        }
        let DeviceResponse::Dm { chat: dm } = multi::device(
            &mut ws,
            "local",
            "owner",
            Command::Dm {
                agent: agent.clone(),
            },
        )?
        else {
            return Err("missing dm".into());
        };
        let created = call(&mut ws, create())?;
        let chat = created["id"].as_str().ok_or("missing id")?.to_owned();
        assert_eq!(created, json!({"id": chat}));
        assert_eq!(
            call(&mut ws, List {})?["threads"],
            json!([
                {"id":chat,"title":"New route","category_id":"general"},
                {"id":task.chat,"title":"Organize routes","category_id":"general"},
            ])
        );
        let DeviceResponse::Conversations { items, .. } = multi::device(
            &mut ws,
            "local",
            "owner",
            Command::Conversations { after: None },
        )?
        else {
            return Err("missing conversations".into());
        };
        let thread = items
            .iter()
            .find(|c| c.id == chat)
            .ok_or("missing thread")?;
        assert_eq!(thread.members, [agent]);
        let empty: bool = tx.query_row(
            "SELECT NOT EXISTS (SELECT 1 FROM ma_rounds WHERE chat=?1)
            AND NOT EXISTS (SELECT 1 FROM ma_deliveries WHERE chat=?1)
            AND NOT EXISTS (SELECT 1 FROM ma_title_jobs WHERE chat=?1)
            AND NOT EXISTS (SELECT 1 FROM ma_notices WHERE chat=?1)",
            [&chat],
            |row| row.get(0),
        )?;
        assert!(empty);
        let rename = || RenameThread {
            target_id: chat.clone(),
            name: "Updated".into(),
        };
        assert_eq!(call(&mut ws, rename())?, created);
        multi::device(
            &mut ws,
            "local",
            "owner",
            Command::Members {
                chat: chat.clone(),
                revision: thread.revision.clone(),
                members: vec![],
            },
        )?;
        for action in [
            rename(),
            ArchiveThread { target_id: chat },
            ArchiveThread {
                target_id: dm.clone(),
            },
            RenameCategory {
                target_id: "general".into(),
                name: "Routes".into(),
            },
        ] {
            assert!(matches!(call(&mut ws, action), Err(Error::Unauthorized)));
        }
        ws.call(
            &token,
            Some(&connection),
            Call::Finish {
                delivery: task.delivery.clone(),
                claim: task.claim.clone(),
                result: Completion::Failed,
            },
        )?;
        assert!(matches!(call(&mut ws, create()), Err(Error::Unauthorized)));
        let revision = items
            .iter()
            .find(|c| c.id == dm)
            .ok_or("missing dm")?
            .revision
            .clone();
        multi::device(
            &mut ws,
            "local",
            "owner",
            Command::Send {
                chat: dm,
                revision,
                message: message(),
                intent: Intent::Auto,
            },
        )?;
        let Answer::Task { task } = ws.call(&token, Some(&connection), Call::Claim)? else {
            return Err("missing dm task".into());
        };
        assert!(!task.workspace);
        ws.call(
            &token,
            Some(&connection),
            Call::Admit {
                delivery: task.delivery.clone(),
                claim: task.claim.clone(),
            },
        )?;
        assert!(matches!(
            ws.call(
                &token,
                Some(&connection),
                Call::Workspace {
                    delivery: task.delivery,
                    claim: task.claim,
                    action: create()
                }
            ),
            Err(Error::Unauthorized)
        ));
        Ok(())
    }
}
