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
