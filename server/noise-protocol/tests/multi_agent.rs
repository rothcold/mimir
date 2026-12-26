use rothcold_noise_protocol::v1::{
    Capability, Outcome, Reply, Request,
    multi_agent::{self, Command, Feature, Intent, Origin, Response, runtime},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{collections::BTreeSet, error::Error};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
struct Vectors {
    statuses: Vec<Value>,
    requests: Vec<Value>,
    outcomes: Vec<Value>,
    invalid_requests: Vec<Value>,
    errors: Vec<Value>,
    runtime: RuntimeVectors,
}

#[derive(Deserialize)]
struct RuntimeVectors {
    pair_start: Value,
    started: Value,
    polls: Vec<Value>,
    calls: Vec<Value>,
    answers: Vec<Value>,
    invalid_calls: Vec<Value>,
}

fn vectors() -> TestResult<Vectors> {
    Ok(serde_json::from_str(include_str!(
        "../vectors/multi-agent-v1.json"
    ))?)
}

fn round_trip<T: DeserializeOwned + Serialize>(sample: &Value) -> TestResult<T> {
    let decoded: T = serde_json::from_value(sample.clone())?;
    assert_eq!(serde_json::to_value(&decoded)?, *sample);
    Ok(decoded)
}

#[test]
fn status_requires_explicit_multi_agent_v1_and_errors_are_v1_replies() -> TestResult {
    let vectors = vectors()?;
    let [old, future, negotiated] = vectors.statuses.as_slice() else {
        return Err("expected old, future and negotiated statuses".into());
    };
    for (sample, expected) in [
        (old, vec![]),
        (future, vec![Capability::Unknown]),
        (
            negotiated,
            vec![Capability::HistoryWindowV1, Capability::MultiAgentV1],
        ),
    ] {
        // An unknown capability loses its original spelling on decode.
        let outcome: Outcome = serde_json::from_value(sample.clone())?;
        if !expected.contains(&Capability::Unknown) {
            assert_eq!(serde_json::to_value(&outcome)?, *sample);
        }
        let Outcome::Status {
            service,
            version,
            capabilities,
        } = outcome
        else {
            return Err("expected v1 status".into());
        };
        assert_eq!(service, "rothcold-agent");
        assert_eq!(version, 1);
        assert_eq!(capabilities, expected);
    }
    assert_eq!(vectors.errors.len(), 8);
    for error in vectors.errors {
        assert!(matches!(round_trip::<Reply>(&error)?, Reply::Error { .. }));
        assert!(serde_json::from_value::<Outcome>(error).is_err());
    }
    Ok(())
}

#[test]
fn device_commands_round_trip_with_explicit_routing() -> TestResult {
    let vectors = vectors()?;
    let mut ops = BTreeSet::new();
    let mut intents = BTreeSet::new();
    let mut lifecycle = BTreeSet::new();
    let mut confirmation = None;
    let mut lookup = None;
    for sample in &vectors.requests {
        let Request::MultiAgent { command } = round_trip::<Request>(sample)? else {
            return Err("expected multi_agent command".into());
        };
        let wire = &sample["command"];
        ops.insert(wire["op"].as_str().ok_or("missing op")?);
        match *command {
            Command::Start {
                intent, message, ..
            }
            | Command::Send {
                intent, message, ..
            } => {
                intents.insert(wire["intent"]["kind"].as_str().ok_or("missing intent")?);
                if let Intent::Command {
                    name, generation, ..
                } = intent
                {
                    assert_eq!(generation, "2");
                    assert_eq!(name, "map");
                    assert_eq!(message.text, format!("/{name}"));
                }
            }
            Command::Manage { .. } => {
                lifecycle.insert(wire["action"].as_str().ok_or("missing lifecycle action")?);
            }
            Command::ConfirmHandoff {
                id,
                revision,
                draft,
            } if id == "h2" => {
                confirmation = Some((id, revision, draft));
            }
            Command::HandoffStatus {
                id,
                revision,
                draft,
            } => lookup = Some((id, revision, draft)),
            _ => (),
        }
    }
    assert_eq!(
        ops,
        BTreeSet::from([
            "roster",
            "conversations",
            "knowledge_access",
            "default_agent",
            "edit",
            "refresh_bio",
            "dismiss_bio",
            "manage",
            "pair_preview",
            "pair_progress",
            "pair_decide",
            "dm",
            "dm_preferences",
            "members",
            "start",
            "send",
            "history",
            "changes",
            "work",
            "activity",
            "resolve",
            "decide",
            "inbox",
            "read",
            "read_thread",
            "handoffs",
            "confirm_handoff",
            "cancel_handoff",
            "handoff_status",
        ])
    );
    assert_eq!(
        intents,
        BTreeSet::from(["auto", "all", "mention", "command"])
    );
    assert_eq!(
        lifecycle,
        BTreeSet::from(["disconnect", "archive", "restore", "delete", "revoke"])
    );
    assert!(confirmation.is_some());
    assert_eq!(lookup, confirmation);
    Ok(())
}

#[test]
fn device_results_keep_sibling_replies_notices_and_large_cursors() -> TestResult {
    let vectors = vectors()?;
    let mut ops = BTreeSet::new();
    let mut sent = Vec::new();
    for sample in &vectors.outcomes {
        let Outcome::MultiAgent { result } = round_trip::<Outcome>(sample)? else {
            return Err("expected multi_agent result".into());
        };
        ops.insert(sample["result"]["op"].as_str().ok_or("missing op")?);
        match *result {
            Response::History {
                items,
                older,
                revision,
            } => {
                assert_eq!(older.as_deref(), Some("9007199254740995"));
                assert_eq!(revision, "9007199254740997");
                let [owner, west, east] = items.as_slice() else {
                    return Err("expected owner and two replies".into());
                };
                assert_eq!(owner.origin, Origin::Owner);
                assert_eq!(owner.at, None);
                for reply in [west, east] {
                    assert_eq!(reply.origin, Origin::Reply);
                    assert_eq!(reply.round, owner.round);
                    assert_eq!(reply.parent.as_ref(), Some(&owner.id));
                }
                assert_eq!(west.at, east.at);
                assert_ne!(west.id, east.id);
                assert_ne!(west.author, east.author);
            }
            Response::Inbox { items, .. } => {
                let [unread, seen] = items.as_slice() else {
                    return Err("expected two notices".into());
                };
                assert_eq!(unread.chat, seen.chat);
                assert_eq!(unread.id, "d2");
                assert_eq!(seen.id, "d1");
                assert!(unread.unread && !seen.unread);
            }
            Response::Sent { chat, round, fresh } => sent.push((chat, round, fresh)),
            Response::PairPreview { preview } => assert_eq!(preview.expires_at, 1_800_000_600),
            Response::Handoff { proposal } => {
                assert_eq!(proposal.created_chat.as_deref(), Some("t2"));
                assert_eq!(proposal.expires_at, 1_800_003_600);
            }
            _ => (),
        }
    }
    assert_eq!(
        ops,
        BTreeSet::from([
            "ok",
            "roster",
            "conversations",
            "pair_preview",
            "pair_progress",
            "dm",
            "sent",
            "history",
            "changes",
            "reset",
            "work",
            "activity",
            "inbox",
            "handoffs",
            "handoff",
        ])
    );
    assert_eq!(
        sent,
        [
            ("t1".into(), "r1".into(), true),
            ("t1".into(), "r1".into(), false)
        ]
    );
    assert_eq!(multi_agent::BIO_INTERVAL, 604_800);
    Ok(())
}

#[test]
fn malformed_envelopes_and_wrong_field_types_are_rejected() -> TestResult {
    let vectors = vectors()?;
    assert!(!vectors.invalid_requests.is_empty());
    for sample in vectors.invalid_requests {
        assert!(
            serde_json::from_value::<Request>(sample.clone()).is_err(),
            "accepted {sample}"
        );
    }
    for mut sample in vectors.requests {
        assert!(serde_json::from_value::<Outcome>(sample.clone()).is_err());
        sample["command"]["op"] = json!("future_op");
        assert!(serde_json::from_value::<Request>(sample).is_err());
    }
    for mut sample in vectors.outcomes {
        assert!(serde_json::from_value::<Request>(sample.clone()).is_err());
        let result = &mut sample["result"];
        match result["op"].as_str() {
            Some("history") => result["older"] = json!(9007199254740995_u64),
            Some("work") => {
                let item = result["items"][0].as_object_mut().ok_or("missing work")?;
                assert!(item.remove("generation").is_some());
            }
            Some("pair_progress") => result["status"] = json!("unknown"),
            Some("handoff") => result["proposal"]["expires_at"] = json!("never"),
            _ => result["op"] = json!("future_op"),
        }
        assert!(serde_json::from_value::<Outcome>(sample).is_err());
    }
    assert_eq!(
        serde_json::from_value::<Feature>(json!("future_feature"))?,
        Feature::Unknown
    );
    Ok(())
}

#[test]
fn runtime_vectors_round_trip_separately_from_device_commands() -> TestResult {
    let vectors = vectors()?.runtime;
    round_trip::<runtime::PairStart>(&vectors.pair_start)?;
    let started = round_trip::<runtime::Started>(&vectors.started)?;
    assert_eq!((started.expires_in, started.interval), (600, 5));
    for sample in vectors.polls {
        round_trip::<runtime::Poll>(&sample)?;
    }
    for sample in vectors.calls {
        round_trip::<runtime::Call>(&sample)?;
        assert!(serde_json::from_value::<Request>(sample).is_err());
    }
    for sample in vectors.answers {
        round_trip::<runtime::Answer>(&sample)?;
        assert!(serde_json::from_value::<Outcome>(sample).is_err());
    }
    for sample in vectors.invalid_calls {
        assert!(
            serde_json::from_value::<runtime::Call>(sample.clone()).is_err(),
            "accepted {sample}"
        );
    }
    Ok(())
}

#[test]
fn workspace_listing_matches_the_shared_hermes_fixture() -> TestResult {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/workspace-listing.json"
    ))?;
    for sample in cases["valid"].as_array().ok_or("missing valid actions")? {
        round_trip::<runtime::WorkspaceAction>(sample)?;
    }
    for sample in cases["invalid"]
        .as_array()
        .ok_or("missing invalid actions")?
    {
        assert!(
            serde_json::from_value::<runtime::WorkspaceAction>(sample.clone()).is_err(),
            "accepted {sample}"
        );
    }
    Ok(())
}
