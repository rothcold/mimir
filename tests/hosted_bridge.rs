//! Test the real hosted router against a disposable PostgreSQL 17 database.
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header, uri::Authority},
};
use rothcold_agent::{host_state::HostedState, hosted_bridge::router};
use rothcold_host_store::{Enqueue, postgres};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;
use uuid::Uuid;

const AUTHORITY: &str = "integration.example.test:8443";
const USER: &str = "fixture-owner";
const PASSWORD: &str = "synthetic hosted passphrase";
const PIN: [u8; 32] = [29; 32];

async fn hosted() -> (TempDir, HostedState, Router) {
    let socket = std::env::var("ROTHCOLD_HOST_TEST_PG_SOCKET")
        .expect("run script/test-host-bridge for disposable PostgreSQL 17");
    let database = format!("bridge_{}", Uuid::new_v4().simple());
    let name = database.clone();
    let root_dsn = format!("host={socket} user=postgres dbname=postgres");
    tokio::task::spawn_blocking(move || {
        let mut root =
            postgres::Client::connect(&root_dsn, postgres::NoTls).expect("private PostgreSQL");
        let row = root
            .query_one("SHOW server_version_num", &[])
            .expect("PG version");
        let version: String = row.get(0);
        assert!(version.starts_with("17"));
        root.batch_execute(&format!("CREATE DATABASE {name}"))
            .expect("disposable database");
    })
    .await
    .expect("database setup worker");
    let temp = tempfile::tempdir().expect("disposable working directory");
    let state = HostedState::open(
        format!("host={socket} user=postgres dbname={database}"),
        temp.path().join("private"),
    )
    .await
    .expect("open hosted workspace");
    let app = router(state.clone(), Authority::from_static(AUTHORITY));
    (temp, state, app)
}

fn request(route: &str, token: &str, connection: Option<&str>, json: Value) -> Request<Body> {
    let mut request = Request::post(format!("/integration/v1/{route}"))
        .header(header::HOST, AUTHORITY)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(connection) = connection {
        request = request.header("x-rothcold-connection", connection);
    }
    request
        .body(Body::from(json.to_string()))
        .expect("fixture request")
}

async fn send(app: &Router, req: Request<Body>, expected: StatusCode) -> Value {
    let response = app
        .clone()
        .oneshot(req)
        .await
        .expect("router service response");
    assert_eq!(response.status(), expected);
    let bytes = to_bytes(response.into_body(), 512 * 1024)
        .await
        .expect("bounded test result");
    if expected.is_success() {
        serde_json::from_slice(&bytes).expect("JSON success response")
    } else {
        assert!(bytes.is_empty());
        Value::Null
    }
}

#[tokio::test]
async fn dedicated_ingress_connect_push_title_and_revoke() {
    let (_temp, state, app) = hosted().await;
    let (scope, device_credential, token, chat) = state
        .run(|host| {
            let store = host.store();
            store.create_account(USER, PASSWORD)?;
            let login = store.login_native(&PIN, USER, PASSWORD, "fixture phone")?;
            let token = store.issue_integration(&login.scope)?;
            let receipt = store.enqueue(
                &login.scope,
                Enqueue::Start { channel: "general" },
                Uuid::new_v4(),
                "synthetic opener",
                &[],
            )?;
            Ok((login.scope, login.credential, token, receipt.chat))
        })
        .await
        .expect("seed account, integration and opening turn");

    let mut wrong_host = request("connect", &token, None, json!({}));
    wrong_host
        .headers_mut()
        .insert(header::HOST, "wrong.example.test".parse().expect("host"));
    wrong_host
        .headers_mut()
        .insert("x-forwarded-host", AUTHORITY.parse().expect("host"));
    send(&app, wrong_host, StatusCode::FORBIDDEN).await;
    let mut origin = request("connect", &token, None, json!({}));
    origin.headers_mut().insert(
        header::ORIGIN,
        "https://integration.example.test:8443"
            .parse()
            .expect("origin"),
    );
    send(&app, origin, StatusCode::FORBIDDEN).await;
    let mut duplicate_auth = request("connect", &token, None, json!({}));
    duplicate_auth.headers_mut().append(
        header::AUTHORIZATION,
        "Bearer invalid".parse().expect("header"),
    );
    send(&app, duplicate_auth, StatusCode::UNAUTHORIZED).await;
    let app_path = Request::post("/adapter/connect")
        .header(header::HOST, AUTHORITY)
        .body(Body::empty())
        .expect("legacy path");
    send(&app, app_path, StatusCode::NOT_FOUND).await;

    // Same width as an integration token, but signed by no integration grant.
    let wrong_class = device_credential
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    send(
        &app,
        request("connect", &wrong_class[..43], None, json!({})),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    let connection = send(
        &app,
        request("connect", &token, None, json!({})),
        StatusCode::OK,
    )
    .await;
    let connection = connection["connection"].as_str().expect("consumer handle");
    let push_only = send(
        &app,
        request("connect", &token, None, json!({"push_only":true})),
        StatusCode::OK,
    )
    .await;
    let push_only = push_only["connection"].as_str().expect("push-only handle");
    send(
        &app,
        request("title-claim", &token, Some(push_only), json!({})),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    let title = send(
        &app,
        request("title-claim", &token, Some(connection), json!({})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(title["text"], "synthetic opener");
    send(
        &app,
        request(
            "title-result",
            &token,
            Some(connection),
            json!({"claim":title["claim"],"title":"Synthetic title"}),
        ),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        send(
            &app,
            request("title-claim", &token, Some(connection), json!({})),
            StatusCode::OK
        )
        .await,
        Value::Null
    );

    let id = Uuid::new_v4();
    for _ in 0..2 {
        send(
            &app,
            request(
                "push",
                &token,
                Some(push_only),
                json!({"chat":chat,"id":id,"text":"synthetic push"}),
            ),
            StatusCode::OK,
        )
        .await;
    }
    send(
        &app,
        request(
            "push",
            &token,
            Some(push_only),
            json!({"chat":chat,"id":id,"text":"mismatched push"}),
        ),
        StatusCode::CONFLICT,
    )
    .await;
    state
        .run(move |host| {
            let store = host.store();
            let inbox = store.inbox(&scope, 0, 10)?;
            assert_eq!(inbox.len(), 1);
            store.revoke_integration(&scope)?;
            store.check_device(&scope)?;
            Ok(())
        })
        .await
        .expect("reject grant, not device");
    send(
        &app,
        request("title-claim", &token, Some(connection), json!({})),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    send(
        &app,
        request(
            "push",
            &token,
            Some(push_only),
            json!({"chat":chat,"id":id,"text":"synthetic push"}),
        ),
        StatusCode::UNAUTHORIZED,
    )
    .await;
}
