//! One disposable normal server, two independent bindings and a real Noise device.
use super::*;
use std::thread;

const FLAGS: &[(&str, &str)] = &[
    ("ROTHCOLD_MULTI_AGENT", "1"),
    ("ROTHCOLD_MULTI_AGENT_BACKENDS", "hermes,open_claw"),
];
const ENDPOINT: &str = "/integration/v2/agent";

fn post(
    path: &str,
    token: Option<&str>,
    connection: Option<&str>,
    body: Value,
    status: u16,
) -> Value {
    let addr = "127.0.0.1:8766";
    let mut stream = TcpStream::connect(addr).expect("runtime listener");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("bounded response");
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://{addr}\r\nConnection: close\r\n"
    )
    .expect("headers");
    if let Some(token) = token {
        write!(stream, "Authorization: Bearer {token}\r\n").expect("authorization");
    }
    if let Some(connection) = connection {
        write!(stream, "X-Rothcold-Connection: {connection}\r\n").expect("connection");
    }
    let data = body.to_string();
    write!(
        stream,
        "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{data}",
        data.len()
    )
    .expect("body");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("response");
    let (headers, body) = response.split_once("\r\n\r\n").expect("HTTP response");
    assert_eq!(
        headers.split_whitespace().nth(1),
        Some(status.to_string().as_str()),
        "{path}: {body}"
    );
    if status == 200 {
        serde_json::from_str(body).expect("runtime JSON")
    } else {
        Value::Null
    }
}

fn request(command: Value) -> Request {
    serde_json::from_value(json!({"type":"multi_agent","command":command})).expect("device command")
}

fn device(client: &mut Client, command: Value) -> Value {
    let outcome = result(client, request(command));
    let Outcome::MultiAgent { result } = outcome else {
        panic!("wrong outcome")
    };
    serde_json::to_value(result).expect("response")
}

struct Binding {
    agent: String,
    token: String,
    connection: String,
}

impl Binding {
    fn start(client: &mut Client, name: &str, features: Value) -> Value {
        let pairing = post(
            "/pair/v2/start",
            None,
            None,
            json!({"backend":"hermes","host":name,"features":features}),
            200,
        );
        let code = &pairing["user_code"];
        let preview = device(client, json!({"op":"pair_preview","code":code}));
        assert_eq!(preview["preview"]["host"], name);
        let receipt = device(
            client,
            json!({"op":"pair_decide","code":code,"revision":preview["preview"]["revision"],"allow":true,"profile":{"display_name":"Same name","username":name,"about":""}}),
        );
        assert_eq!(receipt["op"], "ok");
        pairing
    }

    fn activate(pairing: &Value, features: Value) -> Self {
        let code = pairing["device_code"].as_str();
        let poll = post("/pair/v2/poll", code, None, json!({}), 200);
        let token = poll["integration_token"].as_str().expect("approved");
        assert_eq!(
            post("/pair/v2/poll", code, None, json!({}), 200)["status"],
            "consumed"
        );
        let connected = post(
            ENDPOINT,
            Some(token),
            None,
            json!({"op":"connect","features":features}),
            200,
        );
        Self {
            token: token.into(),
            agent: connected["agent"].as_str().expect("agent").into(),
            connection: connected["connection"].as_str().expect("connection").into(),
        }
    }

    fn call(&self, body: Value) -> Value {
        post(
            ENDPOINT,
            Some(&self.token),
            Some(&self.connection),
            body,
            200,
        )
    }

    fn claim(&self) -> Value {
        let item = self.call(json!({"op":"claim"}));
        let task = &item["task"];
        assert_eq!(item["op"], "task");
        assert_eq!(
            self.call(json!({"op":"admit","claim":task["claim"],"delivery":task["delivery"]}))["op"],
            "ok"
        );
        task.clone()
    }

    fn finish(&self, task: &Value, completion: Value) -> Value {
        self.call(json!({"op":"finish","claim":task["claim"],"delivery":task["delivery"],"result":completion}))
    }
}

fn check_approvals(client: &mut Client, chat: &Value, agents: [(&Binding, &Value); 2]) {
    thread::scope(|scope| {
        let waits = agents.map(|(agent, task)| {
            scope.spawn(move || {
                agent.call(json!({
                    "op":"approve", "delivery":task["delivery"], "claim":task["claim"],
                    "request":{"id":"same-step","text":"Review action", "choices":["once","deny"]}
                }))
            })
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let prompts = loop {
            let page = device(client, json!({"op":"work","chat":chat}));
            let items = page["items"].as_array().expect("current work");
            if items.len() == 2 && items.iter().all(|w| w["approval"]["id"].is_string()) {
                break items.clone();
            }
            assert!(
                std::time::Instant::now() < deadline,
                "both live requests must appear"
            );
            thread::sleep(Duration::from_millis(25));
        };
        let decision = |to: usize, from: usize, choice: &str| json!({"op":"decide","delivery":prompts[to]["delivery"],"request":prompts[from]["approval"]["id"],"choice":choice});
        assert_ne!(prompts[0]["approval"]["id"], prompts[1]["approval"]["id"]);
        denied(client, request(decision(0, 1, "once")), ErrorCode::Conflict);
        denied(
            client,
            request(decision(0, 0, "session")),
            ErrorCode::Invalid,
        );
        for (index, choice) in ["once", "deny"].iter().enumerate() {
            device(client, decision(index, index, choice));
            denied(
                client,
                request(decision(index, index, choice)),
                ErrorCode::Conflict,
            );
        }
        for (i, wait) in waits.into_iter().enumerate() {
            let approved = wait.join().expect("approval request");
            let expected = if prompts[0]["delivery"] == agents[i].1["delivery"] {
                "once"
            } else {
                "deny"
            };
            assert_eq!(approved["choice"], expected);
        }
    });
}

fn revision(client: &mut Client, chat: &Value) -> Value {
    let list = device(client, json!({"op":"conversations"}));
    list["items"]
        .as_array()
        .expect("conversations")
        .iter()
        .find(|c| c["id"] == *chat)
        .expect("chat")["revision"]
        .clone()
}

#[test]
fn two_agents_share_only_the_confirmed_conversation() -> std::io::Result<()> {
    let _port = LOCAL_ADAPTER.lock().expect("exclusive adapter port");
    let scratch = tempfile::tempdir()?;
    let dir = scratch.path().join("workspace");
    let key = pin(&dir);
    let (process, native, _) = configured_server(&dir, FLAGS);
    let mut client = Client::connect(native, key)?;
    let Outcome::Status { capabilities, .. } = result(&mut client, Request::Status) else {
        panic!("status")
    };
    assert_eq!(capabilities, [v1::Capability::MultiAgentV1]);
    login(&mut client, OWNER);
    denied(
        &mut client,
        Request::Inbox { after: None },
        ErrorCode::Conflict,
    );
    assert_eq!(
        http(
            "127.0.0.1:8766",
            "/adapter/connect",
            ADAPTER,
            "http://127.0.0.1:8766",
            Some("{}")
        )
        .0,
        404
    );
    let features = json!([
        "chat", "history", "approval", "decide", "push", "delegate", "invite"
    ]);
    let first = Binding::start(&mut client, "first", features.clone());
    let second = Binding::start(&mut client, "second", features.clone());
    thread::sleep(Duration::from_secs(
        first["interval"].as_u64().expect("poll interval"),
    ));
    let a = Binding::activate(&first, features.clone());
    let b = Binding::activate(&second, features);
    assert_ne!(a.agent, b.agent);
    let participants = json!([a.agent, b.agent]);
    let start = json!({"op":"start","channel":"general","members":participants,"message":message("Any ideas?"),"intent":{"kind":"auto"}});
    let sent = device(&mut client, start.clone());
    assert_eq!(sent["fresh"], true);
    assert_eq!(device(&mut client, start)["fresh"], false);
    let chat = &sent["chat"];
    let ta = a.claim();
    let tb = b.claim();
    assert_ne!(ta["delivery"], tb["delivery"]);
    assert_eq!(ta["mode"], "decide");
    check_approvals(&mut client, chat, [(&a, &ta), (&b, &tb)]);
    let decline = json!({"kind":"declined"});
    assert_eq!(b.finish(&tb, decline.clone())["fresh"], true);
    let rev = revision(&mut client, chat);
    device(
        &mut client,
        json!({"op":"send","chat":chat,"revision":rev,"message":message("Everyone"),"intent":{"kind":"all"}}),
    );
    assert_eq!(a.call(json!({"op":"claim"}))["op"], "idle");
    let later = b.claim();
    let answer = json!({"kind":"reply","text":"Second reply"});
    assert_eq!(b.finish(&later, answer.clone())["fresh"], true);
    assert_eq!(b.finish(&later, answer)["fresh"], false);
    a.finish(&ta, decline);
    let held = a.claim();
    assert_eq!(held["round"], later["round"]);
    assert_eq!(held["workspace"], true);
    let create = json!({"op":"workspace","delivery":held["delivery"],"claim":held["claim"],"action":{"operation":"create_thread","target_id":"general","name":"Empty"}});
    let empty = a.call(create)["result"]["id"].clone();
    assert!(empty.is_string());
    let empty_history = device(&mut client, json!({"op":"history","chat":empty}));
    assert_eq!(empty_history["items"], json!([]));
    let push = post(
        ENDPOINT,
        Some(&a.token),
        None,
        json!({"op":"push_connect"}),
        200,
    );
    assert_eq!(push["op"], "push_connected");
    post(
        ENDPOINT,
        Some(&a.token),
        push["connection"].as_str(),
        json!({"op":"claim"}),
        401,
    );
    post(
        ENDPOINT,
        Some(&b.token),
        Some(&b.connection),
        json!({"op":"push","chat":empty,"id":Uuid::new_v4().to_string(),"text":"not a participant"}),
        401,
    );
    a.finish(&held, json!({"kind":"reply","text":"First reply"}));
    let history = device(&mut client, json!({"op":"history","chat":chat}));
    assert_eq!(history["items"][1]["text"], "No agents responded");
    assert_eq!(history["items"][4]["author"], a.agent);
    let inbox = device(&mut client, json!({"op":"inbox"}));
    assert_eq!(inbox["items"].as_array().expect("notices").len(), 2);
    device(
        &mut client,
        json!({"op":"read","chat":chat,"delivery":later["delivery"]}),
    );
    let notification =
        json!({"op":"push","chat":empty,"id":Uuid::new_v4().to_string(),"text":"Reminder"});
    assert_eq!(
        post(
            ENDPOINT,
            Some(&a.token),
            push["connection"].as_str(),
            notification.clone(),
            200
        )["fresh"],
        true
    );
    assert_eq!(a.call(notification)["fresh"], false);
    let rev = revision(&mut client, &empty);
    device(
        &mut client,
        json!({"op":"send","chat":empty,"revision":rev,"message":message("Ask a colleague"),"intent":{"kind":"auto"}}),
    );
    let parent = a.claim();
    assert!(parent.get("parent").is_none());
    let forward = json!({"kind":"reply","text":"Please review","delegation":{"id":"review","agents":[b.agent]}});
    assert_eq!(a.finish(&parent, forward.clone())["delegated"], true);
    assert_eq!(a.finish(&parent, forward)["fresh"], false);
    let child = b.claim();
    assert_eq!(child["parent"], parent["delivery"]);
    assert_eq!(child["author"], a.agent);
    assert_eq!(child["chat"], empty);
    assert!(child.get("workspace").is_none());
    b.finish(&child, json!({"kind":"reply","text":"Reviewed"}));
    let past = b.call(json!({"op":"history","chat":empty}));
    assert_eq!(past["items"][0]["text"], "Reminder");
    assert_eq!(b.call(json!({"op":"claim"}))["op"], "idle");
    let dm = device(&mut client, json!({"op":"dm","agent":a.agent}))["chat"].clone();
    let rev = revision(&mut client, &dm);
    device(
        &mut client,
        json!({"op":"send","chat":dm,"revision":rev,"message":message("private text not in summary"),"intent":{"kind":"mention","agents":[b.agent]}}),
    );
    assert_eq!(b.call(json!({"op":"claim"}))["op"], "idle");
    post(
        ENDPOINT,
        Some(&b.token),
        Some(&b.connection),
        json!({"op":"history","chat":dm}),
        401,
    );
    let proposal = &device(&mut client, json!({"op":"handoffs","dm":dm}))["items"][0];
    assert_eq!(proposal["manual"], true);
    let confirm = json!({"op":"confirm_handoff","id":proposal["id"],"revision":proposal["revision"],"draft":{"title":"New thread","summary":"Approved summary","category":{"kind":"new","name":"Shared"},"members":participants}});
    let created = device(&mut client, confirm.clone());
    assert_eq!(device(&mut client, confirm), created);
    let opened = b.claim();
    assert_eq!(opened["chat"], created["proposal"]["created_chat"]);
    assert_eq!(opened["text"], "Approved summary");
    assert_eq!(opened["handoff_summary"], true);
    assert_eq!(opened.get("workspace"), None);
    post(
        ENDPOINT,
        Some(&b.token),
        Some(&b.connection),
        json!({"op":"workspace","delivery":opened["delivery"],"claim":opened["claim"],"action":{"operation":"list"}}),
        401,
    );
    assert_eq!(a.call(json!({"op":"claim"}))["op"], "idle");
    let visible = b.call(json!({"op":"history","chat":opened["chat"]}));
    assert!(!visible.to_string().contains("private text"));
    assert!(!visible.to_string().contains(dm.as_str().expect("dm id")));
    drop(client);
    drop(process);
    let (restarted, addr, _) = configured_server(&dir, FLAGS);
    let mut client = Client::connect(addr, key)?;
    login(&mut client, OWNER);
    let work = device(&mut client, json!({"op":"work","chat":opened["chat"]}));
    assert_eq!(work["items"][0]["state"], "unknown");
    post(
        ENDPOINT,
        Some(&b.token),
        Some(&b.connection),
        json!({"op":"claim"}),
        401,
    );
    drop(restarted);
    let refused = Command::new(BINARY)
        .env_clear()
        .env("ROTHCOLD_DATA_DIR", &dir)
        .env("ROTHCOLD_AGENT_OWNER_TOKEN", OWNER)
        .env("ROTHCOLD_AGENT_ADAPTER_TOKEN", ADAPTER)
        .env("ROTHCOLD_NOISE_NATIVE_BIND", "127.0.0.1:0")
        .output()?;
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("ROTHCOLD_MULTI_AGENT"));
    Ok(())
}
