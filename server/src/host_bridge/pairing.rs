use super::{Bridge, Failure, INVALID, decode, one, token};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{ConnectInfo, Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use rothcold_host_store::pairing::{INTERVAL, PairPoll, TTL};
use rothcold_noise_protocol::v1::AgentPairPlatform;
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};

pub(super) fn routes(router: Router<Bridge>) -> Router<Bridge> {
    router
        .route("/pair/v1/start", post(start))
        .route("/pair/v1/poll", post(poll))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    platform: AgentPairPlatform,
    instance_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Poll {}

#[derive(Serialize)]
struct Started {
    device_code: String,
    user_code: String,
    verification_uri_complete: String,
    expires_in: i64,
    interval: i64,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Polled {
    Pending,
    Denied,
    Expired,
    Consumed,
    Approved { integration_token: String },
}

async fn start(State(state): State<Bridge>, req: Request) -> Response {
    reply(start_request(state, req).await)
}

async fn poll(State(state): State<Bridge>, req: Request) -> Response {
    reply(poll_request(state, req).await)
}

fn reply<T: Serialize>(result: Result<Json<T>, Failure>) -> Response {
    match result {
        Ok(value) => value.into_response(),
        Err(Failure(StatusCode::TOO_MANY_REQUESTS)) => {
            (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "60")]).into_response()
        }
        Err(err) => err.into_response(),
    }
}

async fn body(state: &Bridge, req: Request) -> Result<axum::body::Bytes, Failure> {
    let content_type = one(req.headers(), &header::CONTENT_TYPE).and_then(|s| s.split(';').next());
    if !content_type.is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json")) {
        return Err(Failure(StatusCode::UNSUPPORTED_MEDIA_TYPE));
    }
    let _permit = state
        .pairing_bodies
        .try_acquire()
        .map_err(|_| Failure(StatusCode::TOO_MANY_REQUESTS))?;
    tokio::time::timeout(Duration::from_secs(5), to_bytes(req.into_body(), 1024))
        .await
        .map_err(|_| Failure(StatusCode::REQUEST_TIMEOUT))?
        .map_err(|_| Failure(StatusCode::PAYLOAD_TOO_LARGE))
}

fn client_ip(req: &Request) -> Result<IpAddr, Failure> {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .ok_or(Failure(StatusCode::SERVICE_UNAVAILABLE))?
        .0
        .ip()
        .to_canonical();
    const SOURCE: header::HeaderName =
        header::HeaderName::from_static("x-rothcold-pairing-client-ip");
    // Only the dedicated loopback ingress proxy may replace this header with its observed peer IP.
    if peer.is_loopback() && req.headers().contains_key(&SOURCE) {
        return one(req.headers(), &SOURCE)
            .and_then(|s| s.parse::<IpAddr>().ok())
            .map(|ip| ip.to_canonical())
            .ok_or(INVALID.into());
    }
    Ok(peer)
}

async fn start_request(state: Bridge, req: Request) -> Result<Json<Started>, Failure> {
    let previous = req
        .headers()
        .contains_key(header::AUTHORIZATION)
        .then(|| token(req.headers()))
        .transpose()?;
    let origin = state
        .host
        .pairing_origin()
        .ok_or(Failure(StatusCode::NOT_FOUND))?;
    let source = client_ip(&req)?;
    let Start {
        platform: AgentPairPlatform::Hermes,
        instance_name,
    } = decode(&body(&state, req).await?)?;
    let pair = state
        .host
        .run_public_pairing(move |store| {
            store.rate_pair_connector(source, true)?;
            store.start_or_replace_pair(&instance_name, previous.as_deref())
        })
        .await?;
    Ok(Json(Started {
        device_code: pair.device_code,
        verification_uri_complete: format!("{origin}/connect#pair={}", pair.user_code),
        user_code: pair.user_code,
        expires_in: TTL,
        interval: INTERVAL,
    }))
}

async fn poll_request(state: Bridge, req: Request) -> Result<Json<Polled>, Failure> {
    let source = client_ip(&req)?;
    let credential = token(req.headers())?;
    let Poll {} = decode(&body(&state, req).await?)?;
    let pair = state
        .host
        .run_public_pairing(move |store| {
            store.rate_pair_connector(source, false)?;
            store.poll_pair(&credential)
        })
        .await?;
    Ok(Json(match pair {
        PairPoll::Pending => Polled::Pending,
        PairPoll::Denied => Polled::Denied,
        PairPoll::Expired => Polled::Expired,
        PairPoll::Consumed => Polled::Consumed,
        PairPoll::Approved(integration_token) => Polled::Approved { integration_token },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, from_str, from_value, to_value};

    #[test]
    fn connector_pairing_wire_matches_shared_vectors() -> Result<(), serde_json::Error> {
        let vectors: Value = from_str(include_str!(
            "../../noise-protocol/vectors/host-agent-pairing-v1.json"
        ))?;
        let vectors = &vectors["connector"];
        let Start {
            platform: AgentPairPlatform::Hermes,
            instance_name,
        } = from_value(vectors["start_request"].clone())?;
        assert_eq!(instance_name, "Fixture Gateway");
        let Poll {} = from_value(vectors["poll_request"].clone())?;
        let started = Started {
            device_code: "A".repeat(43),
            user_code: "ABCD-WXYZ".into(),
            verification_uri_complete: "https://browser.example.test/connect#pair=ABCD-WXYZ".into(),
            expires_in: TTL,
            interval: INTERVAL,
        };
        assert_eq!(to_value(started)?, vectors["start_response"]);
        let responses = [
            Polled::Pending,
            Polled::Denied,
            Polled::Expired,
            Polled::Consumed,
            Polled::Approved {
                integration_token: format!("{}A", "B".repeat(42)),
            },
        ];
        assert_eq!(to_value(responses)?, vectors["poll_responses"]);
        Ok(())
    }
}
