//! Test the real hosted router against a disposable PostgreSQL 17 database.
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header, uri::Authority},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::StreamExt;
use rothcold_agent::{host_bridge::router, host_state::HostedState};
use rothcold_host_store::{Enqueue, ProfileSyncStart, Upload, postgres};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;
use uuid::Uuid;

const AUTHORITY: &str = "integration.example.test:8443";
const USER: &str = "fixture-owner";
const PASSWORD: &str = "synthetic hosted passphrase";
const PIN: [u8; 32] = [29; 32];

mod host_pg_schema;

#[path = "host_bridge_pairing.rs"]
mod pairing;

async fn hosted() -> (TempDir, HostedState, Router) {
    let (temp, state, app, _) = hosted_with_dsn().await;
    (temp, state, app)
}

async fn hosted_with_dsn() -> (TempDir, HostedState, Router, String) {
    hosted_with_pairing(None).await
}

async fn hosted_with_pairing(origin: Option<String>) -> (TempDir, HostedState, Router, String) {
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
    let dsn = format!("host={socket} user=postgres dbname={database}");
    let state =
        HostedState::open_with_pairing(dsn.clone(), temp.path().join("private"), origin, None)
            .await
            .expect("open hosted workspace");
    let app = router(state.clone(), Authority::from_static(AUTHORITY), false);
    (temp, state, app, dsn)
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
    let wrong_class = URL_SAFE_NO_PAD.encode(device_credential);
    send(
        &app,
        request("connect", &wrong_class, None, json!({})),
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

async fn connect(app: &Router, token: &str) -> String {
    send(
        app,
        request("connect", token, None, json!({})),
        StatusCode::OK,
    )
    .await["connection"]
        .as_str()
        .expect("consumer connection")
        .to_owned()
}

async fn command(
    app: &Router,
    token: &str,
    connection: &str,
    route: &str,
    payload: Value,
    expected: StatusCode,
) -> Value {
    send(
        app,
        request(route, token, Some(connection), payload),
        expected,
    )
    .await
}

async fn claim(app: &Router, token: &str, connection: &str) -> Value {
    command(
        app,
        token,
        connection,
        "claim",
        json!({"backend":"hermes"}),
        StatusCode::OK,
    )
    .await
}

fn file_request(
    route: &str,
    token: &str,
    connection: &str,
    turn: Option<Uuid>,
) -> axum::http::request::Builder {
    let mut req = Request::builder()
        .method(if turn.is_some() { "GET" } else { "POST" })
        .uri(format!("/integration/v1/{route}"))
        .header(header::HOST, AUTHORITY)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header("x-rothcold-connection", connection);
    if let Some(turn) = turn {
        req = req.header("x-rothcold-turn", turn.to_string());
    }
    req
}

#[tokio::test]
async fn workspace_list_pages_filter_by_category_before_the_page_limit() {
    use rothcold_host_store::{DirectoryCommand as D, DirectoryResult as R};
    let (_temp, state, app) = hosted().await;
    let turn = Uuid::new_v4();
    let (grant, chat, category, titles) = state
        .run(move |host| {
            let store = host.store();
            store.create_account(USER, PASSWORD)?;
            let scope = store
                .login_native(&PIN, USER, PASSWORD, "fixture owner")?
                .scope;
            let grant = store.issue_integration(&scope)?;
            let chat = store
                .enqueue(
                    &scope,
                    Enqueue::Start { channel: "general" },
                    turn,
                    "private opener",
                    &[],
                )?
                .chat;
            for _ in 0..128 {
                store.directory(
                    &scope,
                    D::CreateThread {
                        channel: "general",
                        title: "Unrelated",
                    },
                )?;
            }
            let mut category = String::new();
            for i in 1..=33 {
                let R::Category(c) = store.directory(
                    &scope,
                    D::CreateCategory {
                        name: &format!("Group {i}"),
                    },
                )?
                else {
                    panic!("fixture category")
                };
                category = c.id;
            }
            let mut titles = Vec::new();
            for i in 0..34 {
                let R::Thread(t) = store.directory(
                    &scope,
                    D::CreateThread {
                        channel: &category,
                        title: &format!("Report {i}"),
                    },
                )?
                else {
                    panic!("fixture thread")
                };
                if i == 0 {
                    store.directory(
                        &scope,
                        D::ArchiveThread {
                            id: t.id.parse().expect("fixture UUID"),
                            archived: true,
                        },
                    )?;
                } else {
                    titles.push(json!({"id":t.id,"title":t.title,"category_id":category}));
                }
            }
            Ok((grant, chat, category, titles))
        })
        .await
        .expect("seed isolated directory");
    let handle = connect(&app, &grant).await;
    let row = claim(&app, &grant, &handle).await;
    let body = |action: Value| json!({"chat":chat,"turn":turn,"capability":row["workspace_capability"],"action":action});
    let list =
        |action: Value, status| command(&app, &grant, &handle, "workspace", body(action), status);
    list(
        json!({"operation":"list_categories"}),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    command(
        &app,
        &grant,
        &handle,
        "admission",
        json!({"id":turn,"accepted":true}),
        StatusCode::OK,
    )
    .await;
    let cat = list(json!({"operation":"list_categories"}), StatusCode::OK).await;
    assert!(cat.get("threads").is_none());
    assert_eq!(
        cat["categories"].as_array().expect("category page").len(),
        32
    );
    let rest = list(
        json!({"operation":"list_categories","cursor":cat["next_cursor"]}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        rest["categories"][1],
        json!({"id":category,"name":"Group 33"})
    );
    assert!(rest["next_cursor"].is_null());
    let first = list(
        json!({"operation":"list_threads","category_id":category}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(first["threads"], json!(titles[..32]));
    let last = list(
        json!({"operation":"list_threads","category_id":category,"cursor":first["next_cursor"]}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(last, json!({"threads":&titles[32..],"next_cursor":null}));
    let mut fixture: Value =
        serde_json::from_str(include_str!("../fixtures/workspace-listing.json"))
            .expect("shared listing fixture");
    let Value::Array(invalid) = fixture["invalid"].take() else {
        panic!("fixture invalid cases")
    };
    assert!(!invalid.is_empty());
    for action in invalid
        .into_iter()
        .chain([json!({"operation":"list_categories","target_id":category})])
    {
        list(action, StatusCode::BAD_REQUEST).await;
    }
    list(
        json!({"operation":"list_threads","category_id":"missing"}),
        StatusCode::NOT_FOUND,
    )
    .await;
    list(
        json!({"operation":"archive_category","target_id":category}),
        StatusCode::OK,
    )
    .await;
    list(
        json!({"operation":"list_threads","category_id":category}),
        StatusCode::CONFLICT,
    )
    .await;
}

#[tokio::test]
async fn workspace_list_reads_a_legacy_category_id() {
    const LEGACY: &str = "Pre_v4-42";
    let (_temp, state, app, dsn) = hosted_with_dsn().await;
    let turn = Uuid::new_v4();
    let (scope, grant, chat) = state
        .run(move |host| {
            let store = host.store();
            store.create_account(USER, PASSWORD)?;
            let scope = store
                .login_native(&PIN, USER, PASSWORD, "fixture owner")?
                .scope;
            let grant = store.issue_integration(&scope)?;
            let chat = store
                .enqueue(
                    &scope,
                    Enqueue::Start { channel: "general" },
                    turn,
                    "private opener",
                    &[],
                )?
                .chat;
            Ok((scope, grant, chat))
        })
        .await
        .expect("seed owner and claim");
    let workspace = scope.account().as_uuid().simple();
    tokio::task::spawn_blocking(move || -> Result<u64, postgres::Error> {
        // Upgraded workspaces keep category IDs created before v4 UUIDs.
        postgres::Client::connect(&dsn, postgres::NoTls)?.execute(
            &format!(
                "INSERT INTO rothcold_ws_{workspace}.host_categories (id,name) VALUES ($1,'Legacy')"
            ),
            &[&LEGACY],
        )
    })
    .await
    .expect("legacy seed worker")
    .expect("legacy category row");
    let thread = state
        .run(move |host| {
            match host.store().directory(
                &scope,
                rothcold_host_store::DirectoryCommand::CreateThread {
                    channel: LEGACY,
                    title: "Old notes",
                },
            )? {
                rothcold_host_store::DirectoryResult::Thread(t) => Ok(t.id),
                _ => panic!("fixture thread"),
            }
        })
        .await
        .expect("thread in legacy category");
    let handle = connect(&app, &grant).await;
    let row = claim(&app, &grant, &handle).await;
    command(
        &app,
        &grant,
        &handle,
        "admission",
        json!({"id":turn,"accepted":true}),
        StatusCode::OK,
    )
    .await;
    let list = |action: Value| {
        command(
            &app,
            &grant,
            &handle,
            "workspace",
            json!({"chat":chat,"turn":turn,"capability":row["workspace_capability"],"action":action}),
            StatusCode::OK,
        )
    };
    let categories = list(json!({"operation":"list_categories"})).await;
    assert_eq!(
        categories["categories"][1],
        json!({"id":LEGACY,"name":"Legacy"})
    );
    assert_eq!(
        list(json!({"operation":"list_threads","category_id":LEGACY})).await,
        json!({"threads":[{"id":thread,"title":"Old notes","category_id":LEGACY}],"next_cursor":null})
    );
}

#[tokio::test]
async fn claim_files_workspace_fifo_and_late_final_use_the_originating_handle() {
    let (_temp, state, app) = hosted().await;
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let file = Uuid::new_v4();
    let file_bytes = 2 * 64 * 1024;
    let (scope, token, chat) = state
        .run(move |host| {
            let store = host.store();
            store.create_account(USER, PASSWORD)?;
            let login = store.login_native(&PIN, USER, PASSWORD, "fixture phone")?;
            let token = store.issue_integration(&login.scope)?;
            let (store, files) = host.device_attachment_storage(&login.scope)?;
            store.stage_attachment(
                &login.scope,
                false,
                Upload {
                    id: file,
                    filename: "fixture.txt",
                    mime: "application/octet-stream",
                    kind: "file",
                    size: file_bytes,
                },
                || {
                    std::fs::write(
                        files.join(file.to_string()),
                        vec![b'X'; file_bytes as usize],
                    )
                    .map_err(|_| rothcold_host_store::Error::Storage)
                },
            )?;
            let receipt = store.enqueue(
                &login.scope,
                Enqueue::Start { channel: "general" },
                first,
                "first",
                &[file],
            )?;
            store.enqueue(
                &login.scope,
                Enqueue::Send { chat: receipt.chat },
                second,
                "second",
                &[],
            )?;
            Ok((login.scope, token, receipt.chat))
        })
        .await
        .expect("seed FIFO and private blob");
    let original = connect(&app, &token).await;
    let row = claim(&app, &token, &original).await;
    assert_eq!(row["id"], json!(first));
    assert_eq!(row["attachments"][0]["id"], json!(file));
    let capability = row["workspace_capability"]
        .as_str()
        .expect("claim capability");
    let action = json!({"chat":chat,"turn":first,"capability":capability,
        "action":{"operation":"create_thread","target_id":"general","name":"metadata only"}});
    command(
        &app,
        &token,
        &original,
        "workspace",
        action.clone(),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    command(
        &app,
        &token,
        &original,
        "admission",
        json!({"id":second,"accepted":true}),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    command(
        &app,
        &token,
        &original,
        "admission",
        json!({"id":first,"accepted":true}),
        StatusCode::OK,
    )
    .await;
    let wrong_action = json!({"chat":chat,"turn":first,"capability":capability,"action":{"operation":"move_thread"}});
    command(
        &app,
        &token,
        &original,
        "workspace",
        wrong_action,
        StatusCode::BAD_REQUEST,
    )
    .await;
    let new_thread = command(
        &app,
        &token,
        &original,
        "workspace",
        action.clone(),
        StatusCode::OK,
    )
    .await;
    let listed = command(
        &app,
        &token,
        &original,
        "workspace",
        json!({"chat":chat,"turn":first,"capability":capability,"action":{"operation":"list"}}),
        StatusCode::OK,
    )
    .await;
    assert!(
        listed["threads"]
            .as_array()
            .expect("thread metadata")
            .iter()
            .any(|row| row["id"] == new_thread["id"]
                && row["category_id"] == "general"
                && row["title"] == "metadata only")
    );
    let update =
        json!({"chat":chat,"turn":first,"id":"progress-1","kind":"progress","text":"working"});
    command(
        &app,
        &token,
        &original,
        "update",
        update.clone(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(claim(&app, &token, &original).await, Value::Null);

    let route = format!("attachments/{file}");
    let unbound = file_request(&route, &token, &original, Some(second))
        .body(Body::empty())
        .expect("GET");
    send(&app, unbound, StatusCode::UNAUTHORIZED).await;
    let no_turn = Request::get(format!("/integration/v1/{route}"))
        .header(header::HOST, AUTHORITY)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header("x-rothcold-connection", &original)
        .body(Body::empty())
        .expect("GET without turn");
    send(&app, no_turn, StatusCode::UNAUTHORIZED).await;
    let claimed = file_request(&route, &token, &original, Some(first))
        .body(Body::empty())
        .expect("GET");
    let response = app
        .clone()
        .oneshot(claimed)
        .await
        .expect("origin authorized file");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_LENGTH],
        file_bytes.to_string()
    );
    let mut stream = response.into_body().into_data_stream();
    let chunk = stream
        .next()
        .await
        .expect("initial chunk")
        .expect("initial chunk succeeds");
    assert_eq!(chunk.as_ref(), vec![b'X'; 64 * 1024]);

    let unpolled = file_request(&route, &token, &original, Some(first))
        .body(Body::empty())
        .expect("second authorized GET");
    let unpolled = app.clone().oneshot(unpolled).await.expect("headers only");
    assert_eq!(unpolled.status(), StatusCode::OK);
    let mut unpolled = unpolled.into_body().into_data_stream();
    let replacement = connect(&app, &token).await;
    assert!(stream.next().await.expect("interrupted transfer").is_err());
    assert!(unpolled.next().await.expect("initial step fenced").is_err());
    command(
        &app,
        &token,
        &original,
        "update",
        update,
        StatusCode::UNAUTHORIZED,
    )
    .await;
    command(
        &app,
        &token,
        &replacement,
        "workspace",
        action,
        StatusCode::UNAUTHORIZED,
    )
    .await;
    assert_eq!(claim(&app, &token, &replacement).await, Value::Null);
    let late = json!({"chat":chat,"id":first,"text":"original late final"});
    command(
        &app,
        &token,
        &replacement,
        "final",
        late.clone(),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    command(
        &app,
        &token,
        &original,
        "final",
        late.clone(),
        StatusCode::OK,
    )
    .await;
    command(
        &app,
        &token,
        &original,
        "final",
        late.clone(),
        StatusCode::OK,
    )
    .await;
    command(
        &app,
        &token,
        &original,
        "final",
        json!({"chat":chat,"id":first,"text":"changed final"}),
        StatusCode::CONFLICT,
    )
    .await;
    let row = claim(&app, &token, &replacement).await;
    assert_eq!(row["id"], json!(second));
    state
        .run(move |host| {
            assert_eq!(host.store().inbox(&scope, 0, 10)?.len(), 1);
            host.revoke_integration(&scope)?;
            host.store().check_device(&scope)?;
            Ok(())
        })
        .await
        .expect("single inbox insertion and independent grant revoke");
    command(
        &app,
        &token,
        &original,
        "final",
        late,
        StatusCode::UNAUTHORIZED,
    )
    .await;
    command(
        &app,
        &token,
        &replacement,
        "admission",
        json!({"id":second,"accepted":true}),
        StatusCode::UNAUTHORIZED,
    )
    .await;
}

#[tokio::test]
async fn hosted_avatar_profile_sync_and_slash_use_only_the_current_consumer() {
    let (_temp, state, app) = hosted().await;
    let (scope, token) = state
        .run(|host| {
            host.store().create_account(USER, PASSWORD)?;
            let login = host
                .store()
                .login_native(&PIN, USER, PASSWORD, "fixture phone")?;
            let token = host.issue_integration(&login.scope)?;
            Ok((std::sync::Arc::new(login.scope), token))
        })
        .await
        .expect("seed profile owner");
    let original = connect(&app, &token).await;
    let avatar = |connection: &str, filename: &str, bytes: Body| {
        file_request("avatar", &token, connection, None)
            .header(header::CONTENT_TYPE, "image/png")
            .header("x-rothcold-filename", filename)
            .body(bytes)
            .expect("avatar request")
    };
    let png = b"\x89PNG\r\n\x1a\nfixture";
    send(
        &app,
        avatar(
            &original,
            "avatar.png",
            Body::from(vec![0; 5 * 1024 * 1024 + 1]),
        ),
        StatusCode::PAYLOAD_TOO_LARGE,
    )
    .await;
    send(
        &app,
        avatar(&original, "%2Favatar.png", Body::from(png.as_slice())),
        StatusCode::BAD_REQUEST,
    )
    .await;
    send(
        &app,
        avatar(&original, "avatar.png", Body::from("<svg/>")),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let result = send(
        &app,
        avatar(
            &original,
            "fixture%20avatar.png",
            Body::from(png.as_slice()),
        ),
        StatusCode::OK,
    )
    .await;
    assert_eq!(result["filename"], "fixture avatar.png");
    assert_eq!(result["mime"], "image/png");
    let avatar_id = result["id"].as_str().expect("avatar ID").to_owned();
    command(
        &app,
        &token,
        &original,
        "profile",
        json!({"backend":"hermes","kind":"hermes","name":"Synthetic Hermes","avatar":avatar_id}),
        StatusCode::OK,
    )
    .await;
    let request_scope = scope.clone();
    let sync = state
        .run(move |host| {
            let profile = host.store().profile(&request_scope)?;
            assert_eq!(profile.agent.name, "Synthetic Hermes");
            assert_eq!(
                profile.agent.avatar.as_deref(),
                Some(result["id"].as_str().expect("stored avatar"))
            );
            let ProfileSyncStart::Waiting { id, .. } =
                host.store().request_profile_sync(&request_scope, None)?
            else {
                panic!("online connector got offline profile")
            };
            Ok(id)
        })
        .await
        .expect("request online profile refresh");
    assert_eq!(claim(&app, &token, &original).await["sync_id"], json!(sync));
    for (sync_id, expect) in [
        (Uuid::new_v4(), StatusCode::CONFLICT),
        (sync, StatusCode::OK),
    ] {
        command(&app, &token, &original, "profile", json!({"backend":"hermes","kind":"hermes","name":"Fresh Hermes","avatar":null,"sync_id":sync_id}), expect).await;
    }
    let request_scope = scope.clone();
    state
        .run(move |host| {
            let profile = host
                .store()
                .finish_profile_sync(&request_scope, sync)?
                .expect("completed sync");
            assert_eq!(profile.agent.name, "Fresh Hermes");
            Ok(())
        })
        .await
        .expect("correlated report applied");
    command(&app, &token, &original, "slash-catalog", json!({"catalog":{"commands":["status","help","status"],"skills":["status","fixture-skill"]}}), StatusCode::OK).await;
    command(
        &app,
        &token,
        &original,
        "slash-catalog",
        json!({"catalog":{"commands":["/unsafe"],"skills":[]}}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let request_scope = scope.clone();
    state
        .run(move |host| {
            let catalog = host
                .slash_catalog(&request_scope)?
                .expect("published catalog");
            assert_eq!(catalog.commands, ["help", "status"]);
            assert_eq!(catalog.skills, ["fixture-skill"]);
            Ok(())
        })
        .await
        .expect("names-only catalog");
    let replacement = connect(&app, &token).await;
    command(
        &app,
        &token,
        &original,
        "profile",
        json!({"backend":"hermes","kind":"hermes","name":"stale","avatar":null}),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    command(
        &app,
        &token,
        &replacement,
        "profile",
        json!({"backend":"hermes","kind":"hermes","name":"stale avatar","avatar":avatar_id}),
        StatusCode::NOT_FOUND,
    )
    .await;
    state
        .run(move |host| {
            assert!(host.slash_catalog(&scope)?.is_none());
            Ok(())
        })
        .await
        .expect("catalog not replayed after replacement");
}

#[tokio::test]
async fn approvals_require_the_exact_live_update_device_and_advertised_choice() {
    use rothcold_host_store::Error;
    use rothcold_noise_protocol::v1::ApprovalChoice;
    use std::sync::Arc;

    let (_temp, state, app) = hosted().await;
    let (owner, other, other_id, token, chat, turn) = state
        .run(|host| {
            host.store().create_account(USER, PASSWORD)?;
            let owner = host
                .store()
                .login_native(&PIN, USER, PASSWORD, "owner fixture")?;
            let other = host
                .store()
                .login_native(&PIN, USER, PASSWORD, "other owner device")?;
            let token = host.issue_integration(&owner.scope)?;
            let turn = host.store().enqueue(
                &owner.scope,
                Enqueue::Start { channel: "general" },
                Uuid::new_v4(),
                "synthetic approval",
                &[],
            )?;
            Ok((
                Arc::new(owner.scope),
                Arc::new(other.scope),
                other.device.id,
                token,
                turn.chat,
                turn.id,
            ))
        })
        .await
        .expect("seed owner and second owner device");
    let connection = connect(&app, &token).await;
    assert_eq!(claim(&app, &token, &connection).await["id"], json!(turn));
    command(
        &app,
        &token,
        &connection,
        "admission",
        json!({"id":turn,"accepted":true}),
        StatusCode::OK,
    )
    .await;
    let id = Uuid::new_v4().to_string();
    let non_prompt = Uuid::new_v4().to_string();
    for (id, kind, text) in [
        (&id, "progress", "Synthetic live prompt"),
        (&non_prompt, "commentary", "not an approval"),
    ] {
        command(
            &app,
            &token,
            &connection,
            "update",
            json!({"chat":chat,"turn":turn,"id":id,"kind":kind,"text":text}),
            StatusCode::OK,
        )
        .await;
    }
    let card =
        |id: &str, chat: Uuid, choices: Value| json!({"chat":chat,"id":id,"choices":choices});
    let poll = |approvals| json!({"backend":"hermes","approvals":approvals});
    let fake = poll(json!([
        card(&id, Uuid::new_v4(), json!(["once"])),
        card(&Uuid::new_v4().to_string(), chat, json!(["once"])),
        card(&non_prompt, chat, json!(["once"])),
    ]));
    command(&app, &token, &connection, "claim", fake, StatusCode::OK).await;
    let scope = owner.clone();
    state
        .run(move |host| {
            assert!(host.live_approvals(&scope, chat, turn)?.is_empty());
            Ok(())
        })
        .await
        .expect("forged or non-progress card not exposed");
    let valid = poll(json!([card(&id, chat, json!(["once", "deny"]))]));
    command(
        &app,
        &token,
        &connection,
        "claim",
        valid.clone(),
        StatusCode::OK,
    )
    .await;
    let scope = other.clone();
    let decide_id = id.clone();
    state
        .run(move |host| {
            let updates = host.live_approvals(&scope, chat, turn)?;
            assert_eq!(updates.len(), 1);
            assert_eq!(updates[0].id, decide_id);
            assert_eq!(updates[0].text, "Synthetic live prompt");
            assert_eq!(
                serde_json::to_value(&updates[0].choices).expect("choices"),
                json!(["once", "deny"])
            );
            assert!(matches!(
                host.decide_approval(scope.clone(), chat, &decide_id, ApprovalChoice::Session),
                Err(Error::Conflict(_))
            ));
            host.decide_approval(scope, chat, &decide_id, ApprovalChoice::Once)
        })
        .await
        .expect("valid decision scoped to exact offered choice");
    let scope = owner.clone();
    state
        .run(move |host| {
            host.store()
                .revoke_device(&scope, other_id.parse().expect("device UUID"))?;
            Ok(())
        })
        .await
        .expect("revoke deciding device, not integration");
    let empty = command(
        &app,
        &token,
        &connection,
        "claim",
        valid.clone(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(empty, Value::Null);
    let scope = owner.clone();
    let decide_id = id.clone();
    state
        .run(move |host| host.decide_approval(scope, chat, &decide_id, ApprovalChoice::Once))
        .await
        .expect("still verified owner may decide");
    let changed = poll(json!([card(&id, chat, json!(["deny"]))]));
    let empty = command(
        &app,
        &token,
        &connection,
        "claim",
        changed.clone(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(empty, Value::Null);
    let scope = owner.clone();
    let decide_id = id.clone();
    state
        .run(move |host| host.decide_approval(scope, chat, &decide_id, ApprovalChoice::Deny))
        .await
        .expect("current choice");
    let delivered = command(
        &app,
        &token,
        &connection,
        "claim",
        changed.clone(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        delivered,
        json!({"approval":id,"chat":chat,"choice":"deny"})
    );
    assert_eq!(
        command(&app, &token, &connection, "claim", changed, StatusCode::OK).await,
        Value::Null
    );
    let scope = owner.clone();
    let decide_id = id.clone();
    state
        .run(move |host| {
            assert!(host.live_approvals(&scope, chat, turn)?.is_empty());
            assert!(matches!(
                host.decide_approval(scope, chat, &decide_id, ApprovalChoice::Deny),
                Err(Error::Conflict(_))
            ));
            Ok(())
        })
        .await
        .expect("decision consumed and never re-sent");

    let replacement = connect(&app, &token).await;
    assert_eq!(
        command(&app, &token, &replacement, "claim", valid, StatusCode::OK).await,
        Value::Null
    );
    state
        .run(move |host| {
            assert!(host.live_approvals(&owner, chat, turn)?.is_empty());
            assert!(matches!(
                host.decide_approval(owner, chat, &id, ApprovalChoice::Deny),
                Err(Error::Conflict(_))
            ));
            Ok(())
        })
        .await
        .expect("replacement consumer cannot inherit dormant card");
}

#[tokio::test]
async fn account_bound_ingress_keeps_identical_ids_files_profiles_and_live_decisions_private() {
    use rothcold_host_store::Error;
    use rothcold_noise_protocol::v1::{ApprovalChoice, IdentityPatch};
    use std::sync::Arc;

    const OTHER: &str = "fixture-other-owner";
    let (temp, state, app, dsn) = hosted_with_dsn().await;
    let login_a = state
        .run(|host| {
            host.store().create_account(USER, PASSWORD)?;
            host.store()
                .login_native(&PIN, USER, PASSWORD, "first account")
        })
        .await
        .expect("bootstrap one account");
    let source = login_a.scope.account().as_uuid();
    tokio::task::spawn_blocking(move || -> Result<Uuid, postgres::Error> {
        // Fixture seeding without an unverified public account-creation API.
        let mut db = postgres::Client::connect(&dsn, postgres::NoTls)?;
        host_pg_schema::seed_password_account(&mut db, OTHER, source)
    })
    .await
    .expect("fixture seed worker")
    .expect("fixture second directory namespace");

    let turn = Uuid::new_v4();
    let shared_file = Uuid::new_v4();
    let a_only = Uuid::new_v4();
    let a = Arc::new(login_a.scope);
    let seed_a = a.clone();
    let (b, token_a, token_b) = state
        .run(move |host| {
            let b = Arc::new(
                host.store()
                    .login_native(&PIN, OTHER, PASSWORD, "other account")?
                    .scope,
            );
            assert!(!host.store().integration_status(&b)?.bound);
            let mut tokens = Vec::new();
            for (scope, name, bytes, files) in [
                (&seed_a, "owner A", b"A", vec![shared_file, a_only]),
                (&b, "owner B", b"B", vec![shared_file]),
            ] {
                let (store, path) = host.device_attachment_storage(scope)?;
                store.update_profile(
                    scope,
                    Some(IdentityPatch {
                        name: Some(name.to_owned()),
                        avatar: None,
                    }),
                    None,
                )?;
                for id in &files {
                    store.stage_attachment(
                        scope,
                        false,
                        Upload {
                            id: *id,
                            filename: "fixture.txt",
                            mime: "application/octet-stream",
                            kind: "file",
                            size: 1,
                        },
                        || {
                            std::fs::write(path.join(id.to_string()), bytes)
                                .map_err(|_| Error::Storage)
                        },
                    )?;
                }
                assert_eq!(
                    store
                        .enqueue(
                            scope,
                            Enqueue::Start { channel: "general" },
                            turn,
                            name,
                            &files
                        )?
                        .chat,
                    turn
                );
                store.directory(
                    scope,
                    rothcold_host_store::DirectoryCommand::RenameCategory {
                        id: "general",
                        name,
                    },
                )?;
                tokens.push(store.issue_integration(scope)?);
            }
            let token_b = tokens.pop().ok_or(Error::Storage)?;
            let token_a = tokens.pop().ok_or(Error::Storage)?;
            Ok((b, token_a, token_b))
        })
        .await
        .expect("independent profiles, file bytes, and grants");
    assert_ne!(a.account(), b.account());
    assert!(!temp.path().join("private/attachments").exists());
    let connection_a = connect(&app, &token_a).await;
    let connection_b = connect(&app, &token_b).await;
    for (token, connection, expected) in [
        (&token_a, &connection_a, "owner A"),
        (&token_b, &connection_b, "owner B"),
    ] {
        let claimed = claim(&app, token, connection).await;
        assert_eq!(claimed["id"], json!(turn));
        assert_eq!(claimed["text"], expected);
        command(
            &app,
            token,
            connection,
            "admission",
            json!({"id":turn,"accepted":true}),
            StatusCode::OK,
        )
        .await;
        let scoped = |action| json!({"chat":turn,"turn":turn,"capability":claimed["workspace_capability"],"action":action});
        let categories = command(
            &app,
            token,
            connection,
            "workspace",
            scoped(json!({"operation":"list_categories"})),
            StatusCode::OK,
        )
        .await;
        assert_eq!(
            categories,
            json!({"categories":[{"id":"general","name":expected}],"next_cursor":null})
        );
        let threads = command(
            &app,
            token,
            connection,
            "workspace",
            scoped(json!({"operation":"list_threads","category_id":"general"})),
            StatusCode::OK,
        )
        .await;
        assert_eq!(
            threads,
            json!({"threads":[{"id":turn,"title":expected,"category_id":"general"}],"next_cursor":null})
        );
    }
    for (token, connection, id, expected, body) in [
        (
            &token_a,
            &connection_a,
            shared_file,
            StatusCode::OK,
            &b"A"[..],
        ),
        (
            &token_b,
            &connection_b,
            shared_file,
            StatusCode::OK,
            &b"B"[..],
        ),
        (
            &token_b,
            &connection_b,
            a_only,
            StatusCode::NOT_FOUND,
            &b""[..],
        ),
        (
            &token_a,
            &connection_b,
            shared_file,
            StatusCode::UNAUTHORIZED,
            &b""[..],
        ),
    ] {
        let request = file_request(&format!("attachments/{id}"), token, connection, Some(turn))
            .body(Body::empty())
            .expect("fixture file read");
        let response = app.clone().oneshot(request).await.expect("file response");
        assert_eq!(response.status(), expected);
        assert_eq!(
            to_bytes(response.into_body(), 1024)
                .await
                .expect("file body"),
            body
        );
    }
    let prompt = Uuid::new_v4().to_string();
    let approval =
        json!({"backend":"hermes","approvals":[{"id":prompt,"chat":turn,"choices":["once"]}]});
    command(&app, &token_a, &connection_a, "update", json!({"chat":turn,"turn":turn,"id":prompt,"kind":"progress","text":"Account A live prompt"}), StatusCode::OK).await;
    command(
        &app,
        &token_a,
        &connection_a,
        "claim",
        approval.clone(),
        StatusCode::OK,
    )
    .await;
    command(
        &app,
        &token_a,
        &connection_a,
        "slash-catalog",
        json!({"catalog":{"commands":["only-a"],"skills":[]}}),
        StatusCode::OK,
    )
    .await;
    command(
        &app,
        &token_b,
        &connection_b,
        "slash-catalog",
        json!({"catalog":{"commands":["only-b"],"skills":[]}}),
        StatusCode::OK,
    )
    .await;
    let denied = b.clone();
    let allowed = a.clone();
    let id = prompt.clone();
    state
        .run(move |host| {
            assert_eq!(host.store().profile(&denied)?.owner.name, "owner B");
            assert_eq!(host.store().profile(&allowed)?.owner.name, "owner A");
            assert_eq!(
                host.slash_catalog(&denied)?.ok_or(Error::Missing)?.commands,
                ["only-b"]
            );
            assert_eq!(
                host.slash_catalog(&allowed)?
                    .ok_or(Error::Missing)?
                    .commands,
                ["only-a"]
            );
            assert!(host.live_approvals(&denied, turn, turn)?.is_empty());
            assert!(matches!(
                host.decide_approval(denied, turn, &id, ApprovalChoice::Once),
                Err(Error::Conflict(_))
            ));
            host.decide_approval(allowed, turn, &id, ApprovalChoice::Once)
        })
        .await
        .expect("only A can see and decide A's approval");
    let replacement_b = connect(&app, &token_b).await;
    assert_eq!(
        command(
            &app,
            &token_b,
            &replacement_b,
            "claim",
            approval.clone(),
            StatusCode::OK
        )
        .await,
        Value::Null
    );
    assert_eq!(
        command(
            &app,
            &token_a,
            &connection_a,
            "claim",
            approval,
            StatusCode::OK
        )
        .await,
        json!({"approval":prompt,"chat":turn,"choice":"once"})
    );
}
