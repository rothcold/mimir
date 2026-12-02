use super::{AUTHORITY, hosted_with_dsn, hosted_with_pairing, send};
use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode, header},
};
use serde_json::json;
use std::net::SocketAddr;
use tower::ServiceExt;

const ORIGIN: &str = "https://browser.example.test";

fn start(path: &str, host: &str, extra: &[(&str, &str)]) -> Request<Body> {
    let peer: SocketAddr = ([127, 0, 0, 1], 35678).into();
    let mut request = Request::post(path)
        .header(header::HOST, host)
        .extension(ConnectInfo(peer))
        .header(header::CONTENT_TYPE, "application/json");
    for (key, value) in extra {
        request = request.header(*key, *value);
    }
    request
        .body(Body::from(
            json!({"platform":"hermes","instance_name":"Test Gateway"}).to_string(),
        ))
        .expect("fixture request")
}

#[tokio::test]
async fn agent_pairing_ingress_is_disabled_by_default_and_bounds_connector_requests() {
    let (_temp, _state, disabled, _) = hosted_with_dsn().await;
    let path = "/pair/v1/start";
    send(
        &disabled,
        start(path, AUTHORITY, &[]),
        StatusCode::NOT_FOUND,
    )
    .await;
    let (_temp, _state, app, _) = hosted_with_pairing(Some(ORIGIN.into())).await;
    for (path, host, headers) in [
        (path, "wrong.example.test", &[][..]),
        ("/pair/v1/start?user_code=ABCD-EFGH", AUTHORITY, &[][..]),
        (path, AUTHORITY, &[("origin", ORIGIN)][..]),
    ] {
        send(&app, start(path, host, headers), StatusCode::FORBIDDEN).await;
    }
    // A client-supplied X-Forwarded-For does not select a source bucket.
    for n in 1..=16 {
        let forwarded = format!("192.0.2.{n}");
        let value = send(
            &app,
            start(path, AUTHORITY, &[("x-forwarded-for", &forwarded)]),
            StatusCode::OK,
        )
        .await;
        let code = value["user_code"].as_str().expect("public user code");
        assert_eq!(
            value["verification_uri_complete"],
            format!("{ORIGIN}/connect#pair={code}")
        );
        assert_eq!(value["interval"], 5);
        assert_eq!(value["expires_in"], 600);
        let device_code = value["device_code"]
            .as_str()
            .expect("private polling credential");
        assert_eq!(device_code.len(), 43);
        assert!(
            !value["verification_uri_complete"]
                .as_str()
                .expect("verification URL")
                .contains(device_code)
        );
    }
    let limit = app
        .clone()
        .oneshot(start(path, AUTHORITY, &[("x-forwarded-for", "192.0.2.99")]))
        .await
        .expect("limited response");
    assert_eq!(limit.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limit.headers()[header::RETRY_AFTER], "60");
    assert_eq!(limit.headers()[header::CACHE_CONTROL], "no-store");
    send(
        &app,
        start(
            path,
            AUTHORITY,
            &[("x-rothcold-pairing-client-ip", "192.0.2.99")],
        ),
        StatusCode::OK,
    )
    .await;
}
