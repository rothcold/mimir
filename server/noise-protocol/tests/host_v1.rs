use rothcold_noise_protocol::{
    Key,
    v1::{self, Capability, Initiator, Outcome, Record, Reply, Request},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{error::Error, io};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

fn invalid_record(_: v1::InvalidRecord) -> io::Error {
    io::Error::other("unexpected invalid v1 record in fixture")
}

fn samples() -> TestResult<Value> {
    Ok(serde_json::from_str(include_str!(
        "../vectors/host-v1.json"
    ))?)
}

fn array(value: &Value) -> TestResult<&[Value]> {
    Ok(value.as_array().ok_or("expected a vector array")?)
}

#[test]
fn host_v1_vectors_round_trip() -> TestResult {
    fn check<T: for<'a> Deserialize<'a> + Serialize>(samples: &Value) -> TestResult {
        for sample in array(samples)? {
            let decoded: T = serde_json::from_value(sample.clone())?;
            assert_eq!(serde_json::to_value(decoded)?, *sample);
        }
        Ok(())
    }
    let vectors = samples()?;
    check::<Request>(&vectors["requests"])?;
    check::<Outcome>(&vectors["outcomes"])?;
    check::<Reply>(&vectors["replies"])
}

#[test]
fn status_negotiation_preserves_v1() -> TestResult {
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
    assert_eq!(serde_json::to_value(outcome(vec![]))?, base);
    assert!(matches!(serde_json::from_value::<Outcome>(base)?,
        Outcome::Status { version: 1, capabilities, .. } if capabilities.is_empty()));
    let advertised = serde_json::to_value(outcome(vec![Capability::HistoryWindowV1]))?;
    assert!(matches!(serde_json::from_value::<Legacy>(advertised)?,
        Legacy::Status { version: 1, service } if service == "rothcold-agent"));
    let future = json!({"type":"status","service":"rothcold-agent","version":1,
        "capabilities":["future_v2","hosted_account_v1"]});
    assert!(matches!(serde_json::from_value::<Outcome>(future)?,
        Outcome::Status { capabilities, .. }
        if capabilities == [Capability::Unknown, Capability::HostedAccountV1]));

    #[derive(Debug, Deserialize, PartialEq, Eq)]
    #[serde(rename_all = "snake_case")]
    enum BeforeEmailOnly {
        HostedRegistrationV1,
        #[serde(other)]
        Unknown,
    }
    let email_only = serde_json::to_value(outcome(vec![
        Capability::HostedRegistrationV1,
        Capability::HostedEmailOnlyV1,
    ]))?;
    assert_eq!(
        serde_json::from_value::<Vec<BeforeEmailOnly>>(email_only["capabilities"].clone())?,
        [
            BeforeEmailOnly::HostedRegistrationV1,
            BeforeEmailOnly::Unknown
        ]
    );
    Ok(())
}

#[test]
fn history_window_round_trips_large_order_and_keeps_legacy_history_shape() -> TestResult {
    let samples = samples()?;
    for request in array(&samples["requests"])?
        .iter()
        .filter(|request| request["type"] == "latest_history" && request.get("older").is_none())
        .chain(array(&samples["accepted_requests"])?)
    {
        assert!(matches!(
            serde_json::from_value::<Request>(request.clone())?,
            Request::LatestHistory { older: None, .. }
        ));
    }

    let results = array(&samples["outcomes"])?;
    let result = |name: &str| {
        results
            .iter()
            .find(|outcome| outcome["type"] == name)
            .cloned()
            .ok_or_else(|| format!("missing {name} result vector"))
    };
    let Outcome::LatestHistory { page } = serde_json::from_value(result("latest_history")?)? else {
        return Err("missing current window".into());
    };
    let unknown = page.items.first().ok_or("missing unknown turn")?;
    assert_eq!(unknown.order_seq.sequence(), 9_007_199_254_740_993);
    assert!(unknown.has_updates);
    assert!(matches!(unknown.turn.state, v1::TurnState::Unknown));
    let Outcome::HistoryChanges {
        items, more: true, ..
    } = serde_json::from_value(result("history_changes")?)?
    else {
        return Err("missing late final".into());
    };
    let answered = items.first().ok_or("missing answered turn")?;
    assert_eq!(answered.turn.id, unknown.turn.id);
    assert_eq!(answered.order_seq, unknown.order_seq);
    assert_eq!(answered.turn.answer.as_deref(), Some("Late reply"));
    assert!(matches!(answered.turn.state, v1::TurnState::Answered));

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct LegacyTurn {
        id: String,
        text: String,
        state: String,
        answer: Option<String>,
        attachments: Vec<Value>,
    }
    let legacy = result("history")?;
    let legacy: LegacyTurn = serde_json::from_value(legacy["page"]["items"][0].clone())?;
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
    let mut window = serde_json::to_value(unknown)?;
    for required in ["order_seq", "has_updates"] {
        let value = window
            .as_object_mut()
            .ok_or("expected a WindowTurn object")?
            .remove(required)
            .ok_or("missing required WindowTurn field")?;
        assert!(serde_json::from_value::<v1::WindowTurn>(window.clone()).is_err());
        window[required] = value;
    }
    Ok(())
}

#[test]
fn password_requests_require_verified_matching_pin_without_advancing_nonce_on_rejection()
-> TestResult {
    let identity = v1::generate_keypair()?;
    let pin: Key = identity.public.as_slice().try_into()?;
    let (initiator, first) = Initiator::start(pin)?;
    let mut server = v1::responder(identity.private.as_slice().try_into()?)?;
    assert_eq!(server.read_message(&first, &mut [])?, 0);
    let mut reply = [0; v1::HANDSHAKE_PACKET];
    assert_eq!(server.write_message(&[], &mut reply)?, reply.len());
    let mut client = initiator.verify(&reply).map_err(invalid_record)?;
    let mut server = server.into_transport_mode()?;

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
    let request = client.request(&native(pin)).map_err(invalid_record)?;
    assert!(
        matches!(v1::open::<Request>(&mut server, &request).map_err(invalid_record)?,
        Record::Control(Request::LoginNativePassword { password, .. }) if password == "vector-placeholder")
    );
    let request = client.request(&browser(pin)).map_err(invalid_record)?;
    assert!(
        matches!(v1::open::<Request>(&mut server, &request).map_err(invalid_record)?,
        Record::Control(Request::RegisterBrowserPassword { password, .. }) if password == "vector-placeholder")
    );
    Ok(())
}

#[test]
fn message_times_are_optional_v1_epoch_seconds() -> TestResult {
    let absent = json!({"id":"fixture", "text":"Example", "state":"released", "answer":"Late reply", "attachments":[]});
    let mut known = absent.clone();
    known["sent_at"] = json!(1_700_000_000);
    known["answered_at"] = json!(1_700_000_180);
    let turn: v1::Turn = serde_json::from_value(known.clone())?;
    assert_eq!(turn.sent_at, Some(1_700_000_000));
    assert_eq!(turn.answered_at, Some(1_700_000_180));
    assert_eq!(serde_json::to_value(turn)?, known);
    assert_eq!(
        serde_json::to_value(serde_json::from_value::<v1::Turn>(absent.clone())?)?,
        absent
    );

    for mut sample in [
        json!({"type":"thread_started","id":"fixture","title":"Example","channel":"general","fresh":true}),
        json!({"type":"turn_sent","id":"fixture","fresh":false}),
    ] {
        assert_eq!(
            serde_json::to_value(serde_json::from_value::<Outcome>(sample.clone())?)?,
            sample
        );
        sample["sent_at"] = json!(1_700_000_000);
        let decoded: Outcome = serde_json::from_value(sample.clone())?;
        assert!(matches!(
            decoded,
            Outcome::ThreadStarted {
                sent_at: Some(1_700_000_000),
                ..
            } | Outcome::TurnSent {
                sent_at: Some(1_700_000_000),
                ..
            }
        ));
        assert_eq!(serde_json::to_value(decoded)?, sample);
    }
    let mut update = json!({"id":"progress","kind":"progress","text":"Working","choices":[]});
    assert_eq!(
        serde_json::to_value(serde_json::from_value::<v1::TurnUpdate>(update.clone())?)?,
        update
    );
    update["recorded_at"] = json!(1_700_000_060);
    let decoded: v1::TurnUpdate = serde_json::from_value(update.clone())?;
    assert_eq!(decoded.recorded_at, Some(1_700_000_060));
    assert_eq!(serde_json::to_value(decoded)?, update);
    Ok(())
}

#[test]
fn host_onboarding_vectors_round_trip_and_prevent_pin_drift() -> TestResult {
    let samples: Value = serde_json::from_str(include_str!("../vectors/host-onboarding-v1.json"))?;
    for sample in array(&samples["outcomes"])? {
        let decoded: Outcome = serde_json::from_value(sample.clone())?;
        assert_eq!(serde_json::to_value(decoded)?, *sample);
    }
    let keys = v1::generate_keypair()?;
    let pin: Key = keys
        .public
        .try_into()
        .map_err(|_| "wrong public key size")?;
    let secret: Key = keys
        .private
        .try_into()
        .map_err(|_| "wrong private key size")?;
    let (init, first) = Initiator::start(pin)?;
    let mut responder = v1::responder(&secret)?;
    responder.read_message(&first, &mut [])?;
    let mut handshake = [0; v1::HANDSHAKE_PACKET];
    responder.write_message(&[], &mut handshake)?;
    let mut initiator = init.verify(&handshake).map_err(invalid_record)?;
    let mut responder = responder.into_transport_mode()?;
    for sample in array(&samples["requests"])? {
        let decoded: Request = serde_json::from_value(sample.clone())?;
        assert_eq!(serde_json::to_value(&decoded)?, *sample);
        let mut expected = sample.clone();
        if sample.get("pin").is_some() {
            assert!(initiator.request(&decoded).is_err());
            expected["pin"] = json!(pin);
        }
        let packet = initiator
            .request(&serde_json::from_value(expected.clone())?)
            .map_err(invalid_record)?;
        let Record::Control(decoded): Record<Request> =
            v1::open(&mut responder, &packet).map_err(invalid_record)?
        else {
            return Err("unexpected vector record".into());
        };
        assert_eq!(serde_json::to_value(decoded)?, expected);
    }
    let mut invalid = array(&samples["requests"])?
        .last()
        .ok_or("missing onboarding browser enrollment vector")?
        .clone();
    invalid["device"]["owner_token"] = json!("not-a-device-proof");
    assert!(serde_json::from_value::<Request>(invalid).is_err());
    Ok(())
}

#[test]
fn host_agent_pairing_v1_vectors_round_trip_without_ambient_authority() -> TestResult {
    let vectors: Value =
        serde_json::from_str(include_str!("../vectors/host-agent-pairing-v1.json"))?;
    for sample in array(&vectors["requests"])? {
        let decoded: Request = serde_json::from_value(sample.clone())?;
        assert_eq!(serde_json::to_value(decoded)?, *sample);
    }
    for sample in array(&vectors["outcomes"])? {
        let decoded: Outcome = serde_json::from_value(sample.clone())?;
        assert_eq!(serde_json::to_value(decoded)?, *sample);
    }
    for sample in array(&vectors["rejected_requests"])? {
        assert!(serde_json::from_value::<Request>(sample.clone()).is_err());
    }
    Ok(())
}

#[test]
fn host_account_vectors_round_trip_and_reject_extra_credentials() -> TestResult {
    let samples: Value = serde_json::from_str(include_str!("../vectors/host-account-v1.json"))?;
    for sample in array(&samples["outcomes"])? {
        let decoded: Outcome = serde_json::from_value(sample.clone())?;
        assert_eq!(serde_json::to_value(decoded)?, *sample);
    }
    for sample in array(&samples["requests"])? {
        let decoded: Request = serde_json::from_value(sample.clone())?;
        assert_eq!(serde_json::to_value(&decoded)?, *sample);
        // The authenticated device names the account; nothing else may select or prove it.
        for key in [
            "username",
            "pin",
            "id",
            "current_password",
            "confirm_password",
            "token",
        ] {
            let mut extra = sample.clone();
            extra[key] = json!("synthetic extra field");
            assert!(serde_json::from_value::<Request>(extra).is_err(), "{key}");
        }
    }
    Ok(())
}

#[test]
fn host_invite_vectors_round_trip_and_stay_account_scoped() -> TestResult {
    let samples: Value = serde_json::from_str(include_str!("../vectors/host-invites-v1.json"))?;
    for sample in array(&samples["outcomes"])? {
        let decoded: Outcome = serde_json::from_value(sample.clone())?;
        assert_eq!(serde_json::to_value(decoded)?, *sample);
    }
    for sample in array(&samples["requests"])? {
        let decoded: Request = serde_json::from_value(sample.clone())?;
        assert_eq!(serde_json::to_value(&decoded)?, *sample);
        // The authenticated device names the issuer; a request cannot choose another account.
        for key in ["username", "account", "issuer", "allowance", "code"] {
            let mut extra = sample.clone();
            extra[key] = json!("synthetic extra field");
            assert!(serde_json::from_value::<Request>(extra).is_err(), "{key}");
        }
    }
    for sample in array(&samples["guest_requests"])? {
        let decoded: Request = serde_json::from_value(sample.clone())?;
        assert_eq!(serde_json::to_value(&decoded)?, *sample);
        // Older clients omit the invite; it must stay optional on the wire.
        let mut without = sample.clone();
        without
            .as_object_mut()
            .ok_or("vector is not an object")?
            .remove("invite");
        let decoded: Request = serde_json::from_value(without.clone())?;
        assert_eq!(serde_json::to_value(&decoded)?, without);
    }
    Ok(())
}

#[test]
fn host_knowledge_v1_vectors_round_trip_without_client_selected_authority() -> TestResult {
    let vectors: Value = serde_json::from_str(include_str!("../vectors/host-knowledge-v1.json"))?;
    for sample in array(&vectors["requests"])? {
        let decoded: Request = serde_json::from_value(sample.clone())?;
        assert_eq!(serde_json::to_value(decoded)?, *sample);
        // The device or Git identity decides account, author and refs; a request cannot.
        for key in [
            "account",
            "workspace",
            "identity",
            "pusher",
            "ref",
            "force",
            "token",
        ] {
            let mut extra = sample.clone();
            extra[key] = json!("synthetic extra field");
            assert!(serde_json::from_value::<Request>(extra).is_err(), "{key}");
        }
    }
    for sample in array(&vectors["outcomes"])? {
        let decoded: Outcome = serde_json::from_value(sample.clone())?;
        assert_eq!(serde_json::to_value(decoded)?, *sample);
    }
    for sample in array(&vectors["rejected_requests"])? {
        assert!(
            serde_json::from_value::<Request>(sample.clone()).is_err(),
            "{sample}"
        );
    }
    // Clients without the knowledge base still decode the capability as unknown.
    let status = json!({"type":"status","service":"rothcold-agent","version":1,
        "capabilities":["knowledge_base_v1"]});
    assert!(matches!(serde_json::from_value::<Outcome>(status)?,
        Outcome::Status { capabilities, .. } if matches!(capabilities[..], [Capability::KnowledgeBaseV1])));
    Ok(())
}
