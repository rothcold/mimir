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
    let (_temp, _state, app, dsn) = hosted_with_pairing(Some(ORIGIN.into())).await;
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
    let global: i32 = sql(&dsn, |db| {
        db.query_one(
            "SELECT attempts FROM rothcold_host.agent_pair_limits WHERE bucket='start:global'",
            &[],
        )
        .expect("global paired quota")
        .get(0)
    })
    .await;
    assert_eq!(global, 16, "source rejection must not spend global quota");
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
    sql(&dsn, |db| {
        db.execute(
            "UPDATE rothcold_host.agent_pair_limits SET attempts=160 WHERE bucket='start:global'",
            &[],
        )
        .expect("full global bucket")
    })
    .await;
    send(
        &app,
        start(
            path,
            AUTHORITY,
            &[("x-rothcold-pairing-client-ip", "192.0.2.100")],
        ),
        StatusCode::TOO_MANY_REQUESTS,
    )
    .await;
    let sources: i64 = sql(&dsn, |db| db.query_one("SELECT count(*) FROM rothcold_host.agent_pair_limits WHERE bucket LIKE 'start:source:%'", &[]).expect("source quota rows").get(0)).await;
    assert_eq!(
        sources, 2,
        "global rejection must not charge another source"
    );
}

#[tokio::test]
async fn repeat_start_requires_the_old_private_device_code_not_the_display_code() {
    let (_temp, _state, app, _) = hosted_with_pairing(Some(ORIGIN.into())).await;
    let path = "/pair/v1/start";
    let first = send(&app, start(path, AUTHORITY, &[]), StatusCode::OK).await;
    for invalid in [
        first["user_code"]
            .as_str()
            .expect("fixture display code")
            .to_owned(),
        "A".repeat(43),
    ] {
        send(
            &app,
            start(
                path,
                AUTHORITY,
                &[("authorization", &format!("Bearer {invalid}"))],
            ),
            StatusCode::UNAUTHORIZED,
        )
        .await;
    }
    let bearer = format!(
        "Bearer {}",
        first["device_code"].as_str().expect("fixture device code")
    );
    let next = send(
        &app,
        start(path, AUTHORITY, &[("authorization", &bearer)]),
        StatusCode::OK,
    )
    .await;
    assert_ne!(first["user_code"], next["user_code"]);
    assert_ne!(first["device_code"], next["device_code"]);
}

async fn sql<T: Send + 'static>(
    dsn: &str,
    f: impl FnOnce(&mut super::postgres::Client) -> T + Send + 'static,
) -> T {
    let dsn = dsn.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut db =
            super::postgres::Client::connect(&dsn, super::postgres::NoTls).expect("disposable DB");
        f(&mut db)
    })
    .await
    .expect("fixture SQL worker")
}

async fn seed_manual_grant(state: &super::HostedState) -> String {
    state
        .run(|host| {
            host.store().create_account(super::USER, super::PASSWORD)?;
            let owner = host.store().login_native(
                &super::PIN,
                super::USER,
                super::PASSWORD,
                "fixture owner",
            )?;
            host.issue_integration(&owner.scope)
        })
        .await
        .expect("manual grant fixture")
}

#[tokio::test]
async fn stalled_pairing_bodies_do_not_use_delivery_or_database_capacity() {
    use futures_util::Stream;
    use std::{
        pin::Pin,
        task::{Context, Poll},
    };
    use tokio::sync::oneshot;

    struct GatedBody(Option<oneshot::Sender<()>>);
    impl Stream for GatedBody {
        type Item = Result<&'static [u8], std::io::Error>;
        fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            if let Some(entered) = self.0.take() {
                let _ = entered.send(());
            }
            Poll::Pending
        }
    }
    let (_temp, state, app, dsn) = hosted_with_pairing(Some(ORIGIN.into())).await;
    let grant = seed_manual_grant(&state).await;
    let path = "/pair/v1/start";
    let mut requests = Vec::new();
    for _ in 0..2 {
        let (signal, entered) = oneshot::channel();
        let mut req = start(path, AUTHORITY, &[]);
        *req.body_mut() = Body::from_stream(GatedBody(Some(signal)));
        let job = tokio::spawn(app.clone().oneshot(req));
        entered.await.expect("request reached body gate");
        requests.push(job);
    }
    send(
        &app,
        start(path, AUTHORITY, &[]),
        StatusCode::TOO_MANY_REQUESTS,
    )
    .await;
    let handle = super::connect(&app, &grant).await;
    assert_eq!(
        super::claim(&app, &grant, &handle).await,
        serde_json::Value::Null
    );
    let charges: i64 = sql(&dsn, |db| {
        db.query_one("SELECT count(*) FROM rothcold_host.agent_pair_limits", &[])
            .expect("quota rows")
            .get(0)
    })
    .await;
    assert_eq!(charges, 0, "no anonymous body wait occupies the database");
    for job in requests {
        job.abort();
    }
}

#[tokio::test]
async fn blocked_pairing_sql_is_bounded_on_its_own_connection_and_leaves_delivery_available() {
    use tokio::sync::oneshot;

    let (_temp, state, app, dsn) = hosted_with_pairing(Some(ORIGIN.into())).await;
    let grant = seed_manual_grant(&state).await;
    let handle = super::connect(&app, &grant).await;
    let (locked, ready) = oneshot::channel();
    let (release, done) = oneshot::channel();
    let lock = tokio::spawn(async move {
        sql(&dsn, move |db| {
            let mut tx = db.transaction().expect("fixture transaction");
            tx.batch_execute("LOCK TABLE rothcold_host.agent_pair_limits IN ACCESS EXCLUSIVE MODE")
                .expect("gate pairing quota SQL");
            locked.send(()).expect("notify test");
            done.blocking_recv().expect("release database gate");
            tx.rollback().expect("release table lock");
        })
        .await;
    });
    ready.await.expect("database gate held");
    let path = "/pair/v1/start";
    let paired = async {
        // A lock timeout must be returned without requiring the fixture gate to release.
        tokio::time::timeout(
            std::time::Duration::from_secs(3),
            send(
                &app,
                start(path, AUTHORITY, &[]),
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        )
        .await
        .expect("bounded database wait");
    };
    let claim = super::claim(&app, &grant, &handle);
    let (_, body) = tokio::join!(paired, claim);
    assert_eq!(body, serde_json::Value::Null);
    release.send(()).expect("release SQL gate");
    lock.await.expect("database gate worker");
    send(&app, start(path, AUTHORITY, &[]), StatusCode::OK).await;
}

const FAIL_READY: &str = "CREATE FUNCTION rothcold_host.fixture_fail_ready() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN RAISE EXCEPTION 'fixture readiness failure'; END; $$;
CREATE TRIGGER fixture_fail_ready BEFORE UPDATE ON rothcold_host.agent_pair_connections
FOR EACH ROW WHEN (NEW.ready_epoch IS NOT NULL) EXECUTE FUNCTION rothcold_host.fixture_fail_ready();";
const RESTORE_READY: &str =
    "DROP TRIGGER fixture_fail_ready ON rothcold_host.agent_pair_connections;
DROP FUNCTION rothcold_host.fixture_fail_ready();";

#[tokio::test]
async fn failed_pairing_readiness_rolls_back_delivery_and_preserves_the_transient_decision() {
    use rothcold_host_store::{Enqueue, pairing::PairPoll};
    use rothcold_noise_protocol::v1::{AgentPairDecision, AgentPairProgress, ApprovalChoice};
    use std::sync::Arc;
    use uuid::Uuid;

    let (_temp, state, app, dsn) = hosted_with_pairing(Some(ORIGIN.into())).await;
    let (owner, pair, turn) = state
        .run(|host| {
            let store = host.store();
            store.create_account(super::USER, super::PASSWORD)?;
            let owner =
                store.login_native(&super::PIN, super::USER, super::PASSWORD, "fixture owner")?;
            let pair = store.start_pair("Atomic readiness fixture")?;
            let preview = store.pair_preview(&owner.scope, &pair.user_code)?;
            store.pair_decide(
                &owner.scope,
                &pair.user_code,
                &preview.generation,
                AgentPairDecision::Allow,
            )?;
            let turn = store.enqueue(
                &owner.scope,
                Enqueue::Start { channel: "general" },
                Uuid::new_v4(),
                "fixture task",
                &[],
            )?;
            let scope = Arc::new(owner.scope);
            assert_eq!(
                store.pair_progress(&scope, &pair.user_code)?,
                AgentPairProgress::Waiting
            );
            Ok((scope, pair, turn))
        })
        .await
        .expect("paired pending delivery fixture");
    sql(&dsn, |db| {
        db.batch_execute("UPDATE rothcold_host.agent_pairs SET next_poll=0")
            .expect("poll deadline fixture")
    })
    .await;
    let device_code = pair.device_code;
    let token = state
        .run(move |host| {
            let PairPoll::Approved(token) = host.store().poll_pair(&device_code)? else {
                panic!("candidate token")
            };
            Ok(token)
        })
        .await
        .expect("fixture connector poll");
    let handle = super::connect(&app, &token).await;
    let code = pair.user_code;
    let assert_progress = |expected| {
        let scope = owner.clone();
        let code = code.clone();
        let state = state.clone();
        async move {
            let progress = state
                .run(move |host| host.store().pair_progress(&scope, &code))
                .await
                .expect("owner progress");
            assert_eq!(progress, expected);
        }
    };
    assert_progress(AgentPairProgress::Connecting).await;
    let account = owner.account().as_uuid().simple();
    let fail = || async {
        sql(&dsn, |db| {
            db.batch_execute(FAIL_READY)
                .expect("fault readiness update")
        })
        .await
    };
    let restore = || async {
        sql(&dsn, |db| {
            db.batch_execute(RESTORE_READY)
                .expect("restore readiness update")
        })
        .await
    };
    let poll = |cards| json!({"backend":"hermes","approvals":cards});
    let empty = poll(json!([]));
    fail().await;
    super::command(
        &app,
        &token,
        &handle,
        "claim",
        empty.clone(),
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    let (saved_state, claim): (String, Option<Uuid>) = sql(&dsn, move |db| {
        let row = db
            .query_one(
                &format!("SELECT state,claim_id FROM rothcold_ws_{account}.host_turns WHERE id=$1"),
                &[&turn.id],
            )
            .expect("queued task after failed claim");
        (row.get(0), row.get(1))
    })
    .await;
    assert_eq!((saved_state.as_str(), claim), ("queued", None));
    assert_progress(AgentPairProgress::Connecting).await;
    restore().await;

    // A profile sync is selected before queued tasks and must also remain retryable.
    let scope = owner.clone();
    let sync = state
        .run(move |host| {
            let rothcold_host_store::ProfileSyncStart::Waiting { id, .. } =
                host.store().request_profile_sync(&scope, Some("hermes"))?
            else {
                panic!("pending sync")
            };
            Ok(id)
        })
        .await
        .expect("fixture profile sync");
    fail().await;
    super::command(
        &app,
        &token,
        &handle,
        "claim",
        empty.clone(),
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    let sync_state: String = sql(&dsn, move |db| {
        db.query_one(
            &format!("SELECT state FROM rothcold_ws_{account}.host_profile_sync WHERE id=$1"),
            &[&sync],
        )
        .expect("pending sync after readiness failure")
        .get(0)
    })
    .await;
    assert_eq!(sync_state, "pending");
    restore().await;
    assert_eq!(
        super::command(&app, &token, &handle, "claim", empty, StatusCode::OK).await,
        json!({"sync_profile":true,"sync_id":sync})
    );
    assert_progress(AgentPairProgress::Connected).await;
    assert_eq!(
        super::claim(&app, &token, &handle).await["id"],
        json!(turn.id)
    );

    super::command(
        &app,
        &token,
        &handle,
        "admission",
        json!({"id":turn.id,"accepted":true}),
        StatusCode::OK,
    )
    .await;
    let id = Uuid::new_v4().to_string();
    super::command(&app, &token, &handle, "update", json!({"chat":turn.chat,"turn":turn.id,"id":id,"kind":"progress","text":"Fixture approval"}), StatusCode::OK).await;
    let approval = poll(json!([{"id":id,"chat":turn.chat,"choices":["once"]}]));
    super::command(
        &app,
        &token,
        &handle,
        "claim",
        approval.clone(),
        StatusCode::OK,
    )
    .await;
    let scope = owner.clone();
    let decision_id = id.clone();
    state
        .run(move |host| host.decide_approval(scope, turn.chat, &decision_id, ApprovalChoice::Once))
        .await
        .expect("live transient decision");
    // Make readiness need a write while leaving the exact accepted claim intact.
    sql(&dsn, |db| {
        db.batch_execute("UPDATE rothcold_host.agent_pair_connections SET ready_epoch=NULL")
            .expect("force another readiness write")
    })
    .await;
    fail().await;
    super::command(
        &app,
        &token,
        &handle,
        "claim",
        approval.clone(),
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    assert_progress(AgentPairProgress::Connecting).await;
    super::command(
        &app,
        &token,
        &handle,
        "claim",
        poll(json!([])),
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    restore().await;
    assert_eq!(
        super::command(
            &app,
            &token,
            &handle,
            "claim",
            approval.clone(),
            StatusCode::OK
        )
        .await,
        json!({"approval":id,"chat":turn.chat,"choice":"once"})
    );
    assert_progress(AgentPairProgress::Connected).await;
    assert_eq!(
        super::command(&app, &token, &handle, "claim", approval, StatusCode::OK).await,
        serde_json::Value::Null
    );
}
