//! Real Hosted router, two paired Agents, disposable PG 17 and private local Git.
use super::*;
use crate::{
    host_bridge::router,
    host_state::HostedState,
    knowledge::{
        repo::{Edit, Identity, MAIN},
        runtime::{Config, refresh_links},
    },
};
use axum::{
    body::{Body, to_bytes},
    http::uri::Authority,
};
use rothcold_host_store::{DeviceScope, Upload, postgres};
use rothcold_noise_protocol::v1::multi_agent::{
    Backend, Command, Feature, Profile, Response,
    runtime::{Answer, Call, PairStart, Poll},
};
use tower::ServiceExt;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const HOST: &str = "knowledge.example.test:8769";
const PATH: &str = "/integration/v2/knowledge";
const ATTACHMENT: &str = "/integration/v2/knowledge/attachment";
const PUBLIC_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFFfA0OACR+mi0OznVXPok57YjiINlBKfyEjvGkSP2cX";

struct Peer {
    agent: String,
    generation: String,
    token: String,
    connection: String,
}

async fn pair(
    state: &HostedState,
    owner: Arc<DeviceScope>,
    name: &'static str,
) -> Result<Peer, HostedError> {
    let features = vec![Feature::Chat, Feature::Knowledge];
    let offer = features.clone();
    let pair = state
        .run(move |host| {
            let store = host.store();
            let pair = store.multi_start(PairStart {
                backend: Backend::Hermes,
                host: name.into(),
                features: offer,
            })?;
            let Response::PairPreview { preview } = store.multi_device(
                &owner,
                Command::PairPreview {
                    code: pair.user_code.clone(),
                },
            )?
            else {
                panic!("preview")
            };
            store.multi_device(
                &owner,
                Command::PairDecide {
                    code: preview.code,
                    revision: preview.revision,
                    allow: true,
                    target: None,
                    generation: None,
                    profile: Some(Profile {
                        username: name.into(),
                        display_name: name.into(),
                        avatar: None,
                        about: String::new(),
                    }),
                },
            )?;
            Ok(pair)
        })
        .await?;
    tokio::time::sleep(Duration::from_secs(pair.interval.into())).await;
    state
        .run(move |host| {
            let store = host.store();
            let Poll::Approved {
                integration_token: token,
            } = store.multi_poll(&pair.device_code)?
            else {
                panic!("poll")
            };
            let Answer::Connected {
                agent,
                generation,
                connection,
            } = store.multi_call(&token, None, Call::Connect { features })?
            else {
                panic!("connect")
            };
            Ok(Peer {
                agent,
                generation,
                token,
                connection,
            })
        })
        .await
}

async fn grant(
    state: &HostedState,
    owner: Arc<DeviceScope>,
    peer: &Peer,
    enabled: bool,
) -> Result<(), HostedError> {
    let cmd = Command::KnowledgeAccess {
        agent: peer.agent.clone(),
        generation: peer.generation.clone(),
        enabled,
    };
    state
        .run(move |host| host.store().multi_device(&owner, cmd))
        .await?;
    Ok(())
}

async fn post(
    app: &Router,
    path: &str,
    token: &str,
    connection: Option<&str>,
    body: Value,
    status: StatusCode,
) -> TestResult<Value> {
    let mut req = Request::post(path)
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    if let Some(c) = connection {
        req = req.header(&CONNECTION, c);
    }
    let response = app
        .clone()
        .oneshot(req.body(Body::from(body.to_string()))?)
        .await?;
    assert_eq!(response.status(), status);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = to_bytes(response.into_body(), 512 * 1024).await?;
    if !status.is_success() {
        return Ok(Value::Null);
    }
    if path == ATTACHMENT {
        assert_eq!(body, b"private".as_slice());
        return Ok(Value::Null);
    }
    Ok(serde_json::from_slice(&body)?)
}

#[tokio::test]
#[ignore = "requires disposable PG17, ROTHCOLD_MULTI_AGENT=1 and ROTHCOLD_MULTI_AGENT_BACKENDS=hermes"]
async fn multi_knowledge_routes_isolate_reads_staging_attachments_and_key_registration()
-> TestResult {
    let socket = std::env::var("ROTHCOLD_HOST_TEST_PG_SOCKET")?;
    let database = format!("bridge_kb_{}", Uuid::new_v4().simple());
    let dsn = format!("host={socket} user=postgres dbname={database}");
    let root = format!("host={socket} user=postgres dbname=postgres");
    let name = database.clone();
    let mut admin = tokio::task::spawn_blocking(move || -> TestResult<_> {
        let mut admin = postgres::Client::connect(&root, postgres::NoTls)?;
        assert!(
            admin
                .query_one("SHOW server_version_num", &[])?
                .try_get::<_, &str>(0)?
                .starts_with("17")
        );
        admin.batch_execute(&format!("CREATE DATABASE {name}"))?;
        Ok(admin)
    })
    .await??;
    let result = tokio::spawn(exercise(dsn)).await;
    tokio::task::spawn_blocking(move || {
        admin.batch_execute(&format!("DROP DATABASE {database} WITH (FORCE)"))
    })
    .await??;
    result?
}

async fn exercise(dsn: String) -> TestResult {
    use StatusCode as Code;
    let dir = tempfile::tempdir()?;
    let mut state = HostedState::open(dsn, dir.path().join("private")).await?;
    let make_router =
        |state: &HostedState| router(state.clone(), Authority::from_static(HOST), false);
    let hello = json!({"op":"hello","features":["knowledge_v1"]});
    post(
        &make_router(&state),
        PATH,
        &"a".repeat(43),
        None,
        hello.clone(),
        Code::NOT_FOUND,
    )
    .await?;
    let runtime = Knowledge::new(
        dir.path().join("data"),
        Config {
            socket: dir.path().join("unused"),
            clone_base: "ssh://git@knowledge.example.test".into(),
            host_keys: vec![],
            known_hosts: vec![],
        },
    )
    .map_err(|_| "failed to initialize Knowledge runtime")?;
    state.enable_knowledge(runtime).await?;
    let app = make_router(&state);
    let owner = state
        .run(|host| {
            host.store()
                .create_account("fixture-owner", "synthetic test passphrase")?;
            Ok(Arc::new(
                host.store()
                    .login_native(
                        &[18; 32],
                        "fixture-owner",
                        "synthetic test passphrase",
                        "fixture",
                    )?
                    .scope,
            ))
        })
        .await?;
    let (a, b) = tokio::try_join!(
        pair(&state, owner.clone(), "alpha"),
        pair(&state, owner.clone(), "bravo")
    )?;
    let call = |peer: &Peer, body| {
        let token = peer.token.clone();
        let app = app.clone();
        async move { post(&app, PATH, &token, None, body, Code::OK).await }
    };
    assert_eq!(call(&a, hello.clone()).await?["status"], "disabled");
    grant(&state, owner.clone(), &a, true).await?;
    grant(&state, owner.clone(), &b, true).await?;
    post(
        &app,
        "/integration/v1/knowledge",
        &a.token,
        None,
        hello.clone(),
        Code::NOT_FOUND,
    )
    .await?;
    post(
        &app,
        PATH,
        &a.connection,
        None,
        hello.clone(),
        Code::UNAUTHORIZED,
    )
    .await?;
    assert!(call(&a, hello.clone()).await?.get("request_id").is_none());
    post(
        &app,
        PATH,
        &a.token,
        Some(&b.connection),
        hello.clone(),
        Code::UNAUTHORIZED,
    )
    .await?;
    let info = post(
        &app,
        PATH,
        &a.token,
        Some(&a.connection),
        hello.clone(),
        Code::OK,
    )
    .await?;
    assert!(info["request_id"].is_string());
    let registration =
        json!({"op":"register_key","request_id":info["request_id"],"public_key":PUBLIC_KEY});
    for connection in [None, Some(b.connection.as_str())] {
        post(
            &app,
            PATH,
            &a.token,
            connection,
            registration.clone(),
            Code::UNAUTHORIZED,
        )
        .await?;
    }
    assert_eq!(
        post(
            &app,
            PATH,
            &a.token,
            Some(&a.connection),
            registration.clone(),
            Code::OK
        )
        .await?["status"],
        "ok"
    );
    let libraries = call(&a, json!({"op":"libraries"})).await?;
    let library = Uuid::parse_str(
        libraries["libraries"][1]["id"]
            .as_str()
            .ok_or("missing Agent library ID")?,
    )?;
    let global = libraries["libraries"][0]["id"].clone();
    let theirs = call(&b, json!({"op":"libraries"})).await?;
    assert_eq!(theirs["libraries"][0]["id"], global);
    assert_ne!(theirs["libraries"][1]["id"], library.to_string());
    let account = owner.account();
    let id = Uuid::new_v4();
    let device = owner.clone();
    state
        .run(move |host| {
            let file = host.knowledge_attachment_file(account, id);
            host.store().stage_knowledge_attachment(
                &device,
                library,
                Upload {
                    id,
                    filename: "note.txt",
                    mime: "text/plain",
                    kind: "file",
                    size: 7,
                },
                || {
                    std::fs::create_dir_all(file.parent().ok_or(HostedError::Storage)?)
                        .and_then(|_| std::fs::write(file, b"private"))
                        .map_err(|_| HostedError::Storage)
                },
            )?;
            Ok(())
        })
        .await?;
    let knowledge = state.knowledge().ok_or("Knowledge not enabled")?;
    let repo = knowledge.repo(account.as_uuid(), library);
    let identity = Identity {
        name: "fixture",
        email: "fixture@example.test",
    };
    let text = format!(
        "{}mimir://attachment/{id}",
        "testphrase\n".repeat(SEARCH_PAGE + 1)
    );
    let head = repo
        .commit(
            None,
            &[Edit::Write {
                path: "note.md",
                text: text.as_bytes(),
            }],
            &identity,
            "initial",
            1715000000,
        )
        .await
        .map_err(|error| format!("initial commit: {error:?}"))?
        .ok_or("initial commit made no changes")?;
    repo.update(MAIN, &head, None)
        .await
        .map_err(|error| format!("update main: {error:?}"))?;
    refresh_links(&state, knowledge, account, library).await;
    let read = json!({"op":"read","library":library,"path":"note.md"});
    let result = call(&a, read.clone()).await?;
    assert_eq!(result["text"], text);
    assert_eq!(result["references"][0]["attachment"]["id"], id.to_string());
    assert_eq!(call(&b, read.clone()).await?["status"], "forbidden");
    let search = json!({"op":"search","query":"testphrase"});
    let page = call(&a, search.clone()).await?;
    assert_eq!(page["results"][0]["library"], library.to_string());
    assert!(page["next_cursor"].is_string());
    let next = json!({"op":"search","query":"testphrase","cursor":page["next_cursor"]});
    assert_eq!(
        call(&a, next.clone()).await?["results"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(call(&b, search.clone()).await?["results"], json!([]));
    assert_eq!(call(&b, next.clone()).await?["status"], "cursor_expired");
    let download = json!({"library":library,"id":id,"path":"note.md"});
    post(
        &app,
        ATTACHMENT,
        &b.token,
        None,
        download.clone(),
        Code::FORBIDDEN,
    )
    .await?;
    post(&app, ATTACHMENT, &a.token, None, download, Code::OK).await?;
    let reference = format!(
        "{}draft",
        info["git"]["work_prefix"]
            .as_str()
            .ok_or("missing work ref prefix")?
    );
    repo.update(&reference, &head, None)
        .await
        .map_err(|error| format!("update draft: {error:?}"))?;
    let mut stage = json!({"op":"stage_conflict","library":library,"request_id":Uuid::new_v4(),"base":head.as_str(),"ref":reference});
    let first = call(&a, stage.clone()).await?;
    assert_eq!(first["status"], "ok");
    assert_eq!(call(&a, stage.clone()).await?, first);
    assert_eq!(call(&b, stage.clone()).await?["status"], "forbidden");
    stage["ref"] = json!(format!("{reference}^{{commit}}"));
    assert_eq!(call(&a, stage).await?["status"], "forbidden");
    let device = owner.clone();
    let generation = a.generation.clone();
    state
        .run(move |host| host.store().regenerate_agent_key(&device, &generation))
        .await?;
    let rotated = post(&app, PATH, &a.token, Some(&a.connection), hello, Code::OK).await?;
    assert!(rotated["request_id"].is_string());
    assert_ne!(rotated["request_id"], info["request_id"]);
    assert_eq!(rotated["git"], info["git"]);
    assert_eq!(
        post(
            &app,
            PATH,
            &a.token,
            Some(&a.connection),
            registration,
            Code::OK
        )
        .await?["status"],
        "stale"
    );
    assert_eq!(call(&a, next).await?["status"], "cursor_expired");
    let page = call(&a, search).await?;
    assert!(page["next_cursor"].is_string());
    let next = json!({"op":"search","query":"testphrase","cursor":page["next_cursor"]});
    grant(&state, owner.clone(), &a, false).await?;
    assert_eq!(call(&a, read).await?["status"], "disabled");
    assert_eq!(call(&b, json!({"op":"libraries"})).await?, theirs);
    grant(&state, owner, &a, true).await?;
    assert_eq!(call(&a, next).await?["status"], "cursor_expired");

    // A known proposal OID isn't a read capability. Only publishing it to
    // formal main makes the global page readable to B's background worker.
    let global_id = Uuid::parse_str(global.as_str().ok_or("global ID")?)?;
    let shared = knowledge.repo(account.as_uuid(), global_id);
    let proposal = shared
        .commit(
            None,
            &[Edit::Write {
                path: "shared.md",
                text: b"proposed",
            }],
            &identity,
            "proposal",
            1715000001,
        )
        .await
        .map_err(|error| format!("proposal commit: {error:?}"))?
        .ok_or("empty proposal")?;
    let prefix = info["git"]["proposal_prefix"]
        .as_str()
        .ok_or("proposal prefix")?;
    shared
        .update(&format!("{prefix}draft"), &proposal, None)
        .await
        .map_err(|error| format!("create proposal: {error:?}"))?;
    let proposed =
        json!({"op":"read","library":global,"path":"shared.md","commit":proposal.as_str()});
    assert_eq!(call(&b, proposed.clone()).await?["status"], "forbidden");
    shared
        .update(MAIN, &proposal, None)
        .await
        .map_err(|error| format!("publish proposal: {error:?}"))?;
    assert_eq!(call(&b, proposed).await?["text"], "proposed");
    Ok(())
}
