//! The two runtime listeners use the same wire checks and live approval protocol.
use super::{Bridge, CONNECTION, Failure, INVALID, decode, one, read_body, secret, token};
use crate::multi_agent::{Pending, clear_agent, clear_delivery};
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rothcold_host_store::{Error, Result as StoreResult, Store};
use rothcold_noise_protocol::v1::multi_agent::runtime::{
    Answer, Call, Completion, PairStart, Poll, Started,
};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

pub const START: &str = "/pair/v2/start";
pub const POLL: &str = "/pair/v2/poll";
pub const AGENT: &str = "/integration/v2/agent";
const LIMIT: usize = 256 * 1024;

pub(super) fn routes(router: Router<Bridge>, pairing: bool) -> Router<Bridge> {
    let router = router.route(AGENT, post(command)).route(
        super::multi_files::PATH,
        get(super::multi_files::attachment),
    );
    if pairing {
        router
            .route(START, post(command))
            .route(POLL, post(command))
    } else {
        router
    }
}

async fn command(State(state): State<Bridge>, req: Request) -> Result<Response, Failure> {
    let pairing = req.uri().path() != AGENT;
    let slots = if pairing {
        &state.pairing_bodies
    } else {
        &state.bodies
    };
    handle(req, slots, |op| async {
        if pairing {
            state
                .host
                .run_public_pairing(move |db| op.execute(db))
                .await
        } else {
            state.host.run(move |host| op.execute(host.store())).await
        }
    })
    .await
}

pub trait Runtime {
    fn start(&mut self, request: PairStart) -> StoreResult<Started>;
    fn poll(&mut self, code: &str) -> StoreResult<Poll>;
    fn call(&mut self, token: &str, connection: Option<&str>, call: Call) -> StoreResult<Answer>;
    fn scope(&mut self, token: &str) -> StoreResult<(String, String)>;
}

impl Runtime for Store {
    fn start(&mut self, request: PairStart) -> StoreResult<Started> {
        self.multi_start(request)
    }
    fn poll(&mut self, code: &str) -> StoreResult<Poll> {
        self.multi_poll(code)
    }
    fn call(&mut self, token: &str, connection: Option<&str>, call: Call) -> StoreResult<Answer> {
        self.multi_call(token, connection, call)
    }
    fn scope(&mut self, token: &str) -> StoreResult<(String, String)> {
        self.multi_scope(token)
    }
}

pub enum Operation {
    Start(PairStart),
    Poll(String),
    Agent {
        token: String,
        connection: Option<String>,
        call: Call,
        recheck: bool,
    },
}

pub enum Reply {
    Ready(Response),
    Wait(Box<Wait>),
}

pub struct Wait {
    pending: Pending,
    recheck: Operation,
}

impl Operation {
    /// Serialize mailbox changes with delivery mutations inside the workspace executor.
    pub fn execute(self, db: &mut impl Runtime) -> StoreResult<Reply> {
        let response = match self {
            Self::Start(request) => Json(db.start(request)?).into_response(),
            Self::Poll(code) => Json(db.poll(&code)?).into_response(),
            Self::Agent {
                token,
                connection,
                call:
                    Call::Approve {
                        delivery,
                        claim,
                        request,
                    },
                recheck,
            } => {
                let call = Call::Approve {
                    delivery: delivery.clone(),
                    claim: claim.clone(),
                    request: request.clone(),
                };
                if !matches!(db.call(&token, connection.as_deref(), call)?, Answer::Ok) {
                    return Err(Error::Unauthorized);
                }
                if !recheck {
                    let (scope, agent) = db.scope(&token)?;
                    let pending = Pending::open(scope, agent, delivery.clone(), request.clone())?;
                    let recheck = Self::Agent {
                        token,
                        connection,
                        call: Call::Approve {
                            delivery,
                            claim,
                            request,
                        },
                        recheck: true,
                    };
                    return Ok(Reply::Wait(Box::new(Wait { pending, recheck })));
                }
                Json(Answer::Ok).into_response()
            }
            Self::Agent {
                token,
                connection,
                call,
                ..
            } => {
                let finish = match &call {
                    Call::Finish { delivery, .. } => Some(delivery.clone()),
                    _ => None,
                };
                let answer = db.call(&token, connection.as_deref(), call)?;
                if let Answer::Connected { agent, .. } = &answer {
                    let (scope, _) = db.scope(&token)?;
                    clear_agent(&scope, agent);
                } else if let Some(delivery) = finish {
                    let (scope, _) = db.scope(&token)?;
                    clear_delivery(&scope, &delivery);
                }
                Json(answer).into_response()
            }
        };
        Ok(Reply::Ready(response))
    }
}

pub async fn handle<F: Future<Output = StoreResult<Reply>>>(
    req: Request,
    slots: &Semaphore,
    run: impl Fn(Operation) -> F,
) -> Result<Response, Failure> {
    let op = read(req, slots).await?;
    match run(op).await? {
        Reply::Ready(response) => Ok(response),
        Reply::Wait(wait) => {
            // No executor thread, body permit, or database transaction spans the wait.
            let choice = wait.pending.wait().await?;
            run(wait.recheck).await?;
            Ok(Json(Answer::Decision { choice }).into_response())
        }
    }
}

async fn read(req: Request, slots: &Semaphore) -> Result<Operation, Failure> {
    let (parts, body) = req.into_parts();
    let headers = &parts.headers;
    if headers.contains_key(header::COOKIE) || headers.contains_key(header::PROXY_AUTHORIZATION) {
        return Err(Error::Unauthorized.into());
    }
    if headers.contains_key(header::CONTENT_ENCODING)
        || !one(headers, &header::CONTENT_TYPE)
            .is_some_and(|v| v.eq_ignore_ascii_case("application/json"))
    {
        return Err(Failure(StatusCode::UNSUPPORTED_MEDIA_TYPE));
    }
    let path = parts.uri.path();
    if path != AGENT && headers.contains_key(&CONNECTION) {
        return Err(INVALID.into());
    }
    let bearer = match path {
        START if headers.contains_key(header::AUTHORIZATION) => return Err(INVALID.into()),
        START => None,
        POLL | AGENT => Some(token(headers)?),
        _ => return Err(Error::Missing.into()),
    };
    let _permit = slots.try_acquire().map_err(|_| Error::Limit)?;
    let body = read_body(body, LIMIT).await?;
    match (path, bearer) {
        (START, None) => {
            let request = decode(&body)?;
            if decode::<Value>(&body)? != json!(request) {
                return Err(INVALID.into());
            }
            Ok(Operation::Start(request))
        }
        (POLL, Some(code)) if decode::<Value>(&body)? == json!({}) => Ok(Operation::Poll(code)),
        (AGENT, Some(token)) => {
            let call = decode_call(&body)?;
            let connection = if matches!(call, Call::Connect { .. } | Call::PushConnect) {
                if headers.contains_key(&CONNECTION) {
                    return Err(INVALID.into());
                }
                None
            } else {
                Some(
                    one(headers, &CONNECTION)
                        .filter(|v| secret(v))
                        .ok_or(Error::Unauthorized)?
                        .to_owned(),
                )
            };
            Ok(Operation::Agent {
                token,
                connection,
                call,
                recheck: false,
            })
        }
        _ => Err(INVALID.into()),
    }
}

fn decode_call(body: &[u8]) -> StoreResult<Call> {
    let call = decode(body)?;
    // Serde accepts positional structs and ignores extras on internally tagged unit
    // variants. Check the exact object form for these variants (no optional fields).
    match &call {
        Call::Claim
        | Call::Connect { .. }
        | Call::PushConnect
        | Call::Approve { .. }
        | Call::Workspace { .. }
            if decode::<Value>(body)? != json!(call) =>
        {
            return Err(INVALID);
        }
        Call::Finish {
            result:
                Completion::Failed
                | Completion::Declined
                | Completion::Reply {
                    delegation: Some(_),
                    ..
                },
            ..
        } if decode::<Value>(body)? != json!(call) => return Err(INVALID),
        _ => {}
    }
    Ok(call)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host_bridge::accepted_headers;
    use axum::{body::Body, http::HeaderValue};

    fn request(
        path: &str,
        body: &str,
        auth: bool,
        connected: bool,
    ) -> Result<Request, axum::http::Error> {
        let mut request = Request::post(path).header(header::CONTENT_TYPE, "application/json");
        if auth {
            request = request.header(header::AUTHORIZATION, format!("Bearer {}", "A".repeat(43)));
        }
        if connected {
            request = request.header(CONNECTION, "B".repeat(43));
        }
        request.body(Body::from(body.to_owned()))
    }

    #[tokio::test]
    async fn runtime_auth_and_json_are_endpoint_specific() -> Result<(), axum::http::Error> {
        let slots = Semaphore::new(1);
        let start = r#"{"backend":"hermes","host":"fixture","features":["chat"]}"#;
        let connect = r#"{"op":"connect","features":["chat"]}"#;
        let claim = r#"{"op":"claim"}"#;
        let workspace =
            r#"{"op":"workspace","delivery":"d","claim":"c","action":{"operation":"list"}}"#;
        for req in [
            request(START, start, false, false)?,
            request(POLL, "{}", true, false)?,
            request(AGENT, connect, true, false)?,
            request(AGENT, r#"{"op":"push_connect"}"#, true, false)?,
            request(AGENT, claim, true, true)?,
            request(AGENT, workspace, true, true)?,
        ] {
            assert!(read(req, &slots).await.is_ok());
        }
        for req in [
            request(START, start, true, false)?,
            request(START, r#"["hermes","fixture",["chat"]]"#, false, false)?,
            request(POLL, "{}", false, false)?,
            request(POLL, "[]", true, false)?,
            request(POLL, "{\"token\":1}", true, false)?,
            request(POLL, "{}", true, true)?,
            request(AGENT, connect, true, true)?,
            request(AGENT, r#"{"op":"push_connect"}"#, true, true)?,
            request(AGENT, claim, false, true)?,
            request(AGENT, claim, true, false)?,
            request(AGENT, workspace, true, false)?,
            request(AGENT, workspace, false, true)?,
            request(
                AGENT,
                r#"{"op":"workspace","delivery":"d","claim":"c","action":{"operation":"list","target_id":"other"}}"#,
                true,
                true,
            )?,
            request(AGENT, r#"{"op":"claim","token":1}"#, true, true)?,
            request(AGENT, r#"{"op":"claim","op":"claim"}"#, true, true)?,
            request(
                AGENT,
                r#"{"op":"approve","delivery":"d","claim":"c","request":["a","go?",["once"]]}"#,
                true,
                true,
            )?,
        ] {
            assert!(read(req, &slots).await.is_err());
        }
        for name in [
            header::COOKIE,
            header::PROXY_AUTHORIZATION,
            header::AUTHORIZATION,
            CONNECTION,
            header::CONTENT_TYPE,
        ] {
            let mut req = request(AGENT, claim, true, true)?;
            req.headers_mut()
                .append(name, HeaderValue::from_static("unexpected"));
            assert!(read(req, &slots).await.is_err());
        }
        let oversized = request(AGENT, &"a".repeat(LIMIT + 1), true, true)?;
        assert!(matches!(
            read(oversized, &slots).await,
            Err(Failure(StatusCode::PAYLOAD_TOO_LARGE))
        ));
        Ok(())
    }

    #[test]
    fn literal_loopback_requires_exact_origin_and_hosted_rejects_origin()
    -> Result<(), axum::http::Error> {
        const HOST: &str = "127.0.0.1:8766";
        const ORIGIN: &str = "http://127.0.0.1:8766";
        let mut req = request(START, "{}", false, false)?;
        req.headers_mut()
            .insert(header::HOST, HeaderValue::from_static(HOST));
        assert!(accepted_headers(HOST, None, &req));
        assert!(!accepted_headers(HOST, Some(ORIGIN), &req));
        req.headers_mut()
            .insert(header::ORIGIN, HeaderValue::from_static(ORIGIN));
        assert!(!accepted_headers(HOST, None, &req));
        assert!(accepted_headers(HOST, Some(ORIGIN), &req));
        assert!(!accepted_headers("localhost:8766", Some(ORIGIN), &req));
        req.headers_mut()
            .append(header::ORIGIN, HeaderValue::from_static(ORIGIN));
        assert!(!accepted_headers(HOST, Some(ORIGIN), &req));
        Ok(())
    }
}
