use rothcold_noise_protocol::{
    Key,
    v1::{self, Capability, Initiator, Outcome, Record, Reply, Request},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[test]
fn host_v1_vectors_round_trip() {
    fn check<T: for<'a> Deserialize<'a> + Serialize>(samples: &Value) {
        for sample in samples.as_array().unwrap() {
            let decoded: T = serde_json::from_value(sample.clone()).unwrap();
            assert_eq!(serde_json::to_value(decoded).unwrap(), *sample);
        }
    }
    let vectors: Value = serde_json::from_str(include_str!("../vectors/host-v1.json")).unwrap();
    check::<Request>(&vectors["requests"]);
    check::<Outcome>(&vectors["outcomes"]);
    check::<Reply>(&vectors["replies"]);
}

#[test]
fn status_negotiation_preserves_v1() {
    // The previous v1 Status decoder ignored unknown fields.
    #[derive(Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case")]
    enum Legacy {
        Status { service: String, version: u16 },
    }

    let outcome = |capabilities| Outcome::Status {
        service: "rothcold-agent".into(),
        version: 1,
        capabilities,
    };
    let base = json!({"type":"status","service":"rothcold-agent","version":1});
    assert_eq!(serde_json::to_value(outcome(vec![])).unwrap(), base);
    assert!(matches!(serde_json::from_value::<Outcome>(base).unwrap(),
        Outcome::Status { version: 1, capabilities, .. } if capabilities.is_empty()));
    let advertised = serde_json::to_value(outcome(vec![Capability::HistoryWindowV1])).unwrap();
    assert!(
        matches!(serde_json::from_value::<Legacy>(advertised).unwrap(),
        Legacy::Status { version: 1, service } if service == "rothcold-agent")
    );
    let future = json!({"type":"status","service":"rothcold-agent","version":1,
        "capabilities":["future_v2","hosted_account_v1"]});
    assert!(matches!(serde_json::from_value::<Outcome>(future).unwrap(),
        Outcome::Status { capabilities, .. }
        if capabilities == [Capability::Unknown, Capability::HostedAccountV1]));
}

#[test]
fn history_window_round_trips_large_order_and_keeps_legacy_history_shape() {
    let samples: Value = serde_json::from_str(include_str!("../vectors/host-v1.json")).unwrap();
    for request in samples["requests"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|request| request["type"] == "latest_history" && request.get("older").is_none())
        .chain(samples["accepted_requests"].as_array().unwrap())
    {
        assert!(matches!(
            serde_json::from_value::<Request>(request.clone()).unwrap(),
            Request::LatestHistory { older: None, .. }
        ));
    }

    let results = samples["outcomes"].as_array().unwrap();
    let Outcome::LatestHistory { page } = serde_json::from_value(
        results
            .iter()
            .find(|outcome| outcome["type"] == "latest_history")
            .unwrap()
            .clone(),
    )
    .unwrap() else {
        panic!("missing current window")
    };
    let unknown = &page.items[0];
    assert_eq!(unknown.order_seq.sequence(), 9_007_199_254_740_993);
    assert!(unknown.has_updates);
    assert!(matches!(unknown.turn.state, v1::TurnState::Unknown));
    let Outcome::HistoryChanges {
        items, more: true, ..
    } = serde_json::from_value(
        results
            .iter()
            .find(|outcome| outcome["type"] == "history_changes")
            .unwrap()
            .clone(),
    )
    .unwrap()
    else {
        panic!("missing late final")
    };
    assert_eq!(items[0].turn.id, unknown.turn.id);
    assert_eq!(items[0].order_seq, unknown.order_seq);
    assert_eq!(items[0].turn.answer.as_deref(), Some("Late reply"));
    assert!(matches!(items[0].turn.state, v1::TurnState::Answered));

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct LegacyTurn {
        id: String,
        text: String,
        state: String,
        answer: Option<String>,
        attachments: Vec<Value>,
    }
    let legacy = results
        .iter()
        .find(|outcome| outcome["type"] == "history")
        .unwrap();
    let legacy: LegacyTurn = serde_json::from_value(legacy["page"]["items"][0].clone()).unwrap();
    assert_eq!(legacy.id, unknown.turn.id);
    assert_eq!(legacy.text, "First");
    assert_eq!(legacy.state, "answered");
    assert_eq!(legacy.answer.as_deref(), Some("Late reply"));
    assert!(legacy.attachments.is_empty());

    for invalid in [
        json!(1),
        json!(""),
        json!("0"),
        json!("01"),
        json!("-1"),
        json!("+1"),
        json!(" 1"),
        json!("9223372036854775808"),
    ] {
        assert!(serde_json::from_value::<v1::OrderSeq>(invalid).is_err());
    }
    let mut window = serde_json::to_value(&page.items[0]).unwrap();
    for required in ["order_seq", "has_updates"] {
        let value = window.as_object_mut().unwrap().remove(required).unwrap();
        assert!(serde_json::from_value::<v1::WindowTurn>(window.clone()).is_err());
        window[required] = value;
    }
}

#[test]
fn password_requests_require_verified_matching_pin_without_advancing_nonce_on_rejection() {
    let identity = v1::generate_keypair().unwrap();
    let pin: Key = identity.public.as_slice().try_into().unwrap();
    let (initiator, first) = Initiator::start(pin).unwrap();
    let mut server = v1::responder(identity.private.as_slice().try_into().unwrap()).unwrap();
    assert_eq!(server.read_message(&first, &mut []).unwrap(), 0);
    let mut reply = [0; v1::HANDSHAKE_PACKET];
    assert_eq!(server.write_message(&[], &mut reply).unwrap(), reply.len());
    let mut client = initiator.verify(&reply).unwrap();
    let mut server = server.into_transport_mode().unwrap();

    let native = |pin| Request::LoginNativePassword {
        pin,
        username: "fixture-owner".into(),
        password: "vector-placeholder".into(),
        name: "Fixture iPhone".into(),
    };
    let browser = |pin| Request::RegisterBrowserPassword {
        pin,
        username: "fixture-owner".into(),
        password: "vector-placeholder".into(),
        name: "Fixture Browser".into(),
        public_key: vec![],
        signature: vec![],
    };
    let mut wrong = pin;
    wrong[0] ^= 1;
    assert!(client.request(&native(wrong)).is_err());
    assert!(client.request(&browser(wrong)).is_err());
    assert!(
        matches!(v1::open::<Request>(&mut server, &client.request(&native(pin)).unwrap()).unwrap(),
        Record::Control(Request::LoginNativePassword { password, .. }) if password == "vector-placeholder")
    );
    assert!(
        matches!(v1::open::<Request>(&mut server, &client.request(&browser(pin)).unwrap()).unwrap(),
        Record::Control(Request::RegisterBrowserPassword { password, .. }) if password == "vector-placeholder")
    );
}
