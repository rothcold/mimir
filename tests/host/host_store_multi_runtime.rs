//! Joined Hosted runtime: use device scopes and integration tokens, never a selected schema.
use super::{
    Config, Error, NoTls, PASSWORD, PIN, Store, TestResult, USER, Uuid, database,
    host_pg_schema::seed_password_account, v1,
};
use rothcold_host_store::DeviceScope;
use std::time::Duration;
use v1::multi_agent::{
    Backend, CategoryChoice, Command, Conversation, Draft, Entry, Feature, HandoffState, Intent,
    Mode, Origin, Profile, Response, State,
    runtime::{Answer, Call, Claim, Completion, PairStart, Poll},
};

fn fixture() -> TestResult<(Config, Store, DeviceScope)> {
    let (config, mut store) = database()?;
    store.prepare_multi_agent(true)?;
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?.scope;
    Ok((config, store, owner))
}

#[test]
#[ignore = "run with the test-host-store multi-agent environment"]
fn migrated_grant_connects_only_to_the_preserved_agent() -> TestResult {
    let (_, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?.scope;
    let token = store.issue_integration(&owner)?;
    store.prepare_multi_agent(true)?;
    assert!(store.connect_integration(&token, false).is_err());
    let Response::Roster { items, .. } =
        store.multi_device(&owner, Command::Roster { after: None })?
    else {
        return Err("Expected roster".into());
    };
    assert_eq!(items.len(), 1);
    assert!(
        store
            .multi_call(
                &token,
                None,
                Call::Connect {
                    features: vec![Feature::Chat, Feature::Delegate]
                }
            )
            .is_err()
    );
    let Answer::Connected {
        agent, generation, ..
    } = store.multi_call(
        &token,
        None,
        Call::Connect {
            features: vec![Feature::Chat, Feature::History],
        },
    )?
    else {
        return Err("Expected connection".into());
    };
    assert_eq!(agent, items[0].id);
    assert_eq!(generation, items[0].generation);
    assert_eq!(
        store.multi_scope(&token)?,
        (owner.account().as_uuid().to_string(), agent)
    );
    assert!(store.connect_integration(&token, false).is_err());
    Ok(())
}

struct Peer {
    agent: String,
    generation: String,
    token: String,
    connection: String,
}

fn features() -> Vec<Feature> {
    vec![
        Feature::Chat,
        Feature::Decide,
        Feature::History,
        Feature::Handoff,
    ]
}

fn pair(store: &mut Store, owner: &DeviceScope, name: &str, backend: Backend) -> TestResult<Peer> {
    let features = features();
    let pair = store.multi_start(PairStart {
        backend,
        host: name.into(),
        features: features.clone(),
    })?;
    let Response::PairPreview { preview } = store.multi_device(
        owner,
        Command::PairPreview {
            code: pair.user_code.clone(),
        },
    )?
    else {
        panic!("missing preview")
    };
    assert_eq!(preview.code, pair.user_code);
    assert_eq!(preview.backend, backend);
    assert_eq!(preview.host, name);
    assert_eq!(preview.features, features);
    let approve = || Command::PairDecide {
        code: preview.code.clone(),
        revision: preview.revision.clone(),
        allow: true,
        target: None,
        generation: None,
        profile: Some(Profile {
            username: name.into(),
            display_name: name.into(),
            avatar: None,
            about: String::new(),
        }),
    };
    assert!(matches!(
        store.multi_device(owner, approve())?,
        Response::Ok
    ));
    assert!(matches!(
        store.multi_device(owner, approve()),
        Err(Error::Missing)
    ));
    // Respect the advertised poll interval; don't edit the fixture's pairing state.
    std::thread::sleep(Duration::from_secs(pair.interval.into()));
    let Poll::Approved {
        integration_token: token,
    } = store.multi_poll(&pair.device_code)?
    else {
        panic!("approved device did not receive a token")
    };
    assert!(matches!(
        store.multi_poll(&pair.device_code)?,
        Poll::Consumed
    ));
    assert_eq!(store.multi_scope(&token), Err(Error::Unauthorized));
    let Answer::Connected {
        agent,
        generation,
        connection,
    } = store.multi_call(&token, None, Call::Connect { features })?
    else {
        panic!("missing connection")
    };
    assert_eq!(
        store.multi_scope(&token)?,
        (owner.account().as_uuid().to_string(), agent.clone())
    );
    Ok(Peer {
        agent,
        generation,
        token,
        connection,
    })
}

impl Peer {
    fn call(&self, store: &mut Store, call: Call) -> rothcold_host_store::Result<Answer> {
        store.multi_call(&self.token, Some(&self.connection), call)
    }

    fn claim(&self, store: &mut Store, chat: &str, mode: Mode) -> TestResult<Claim> {
        let Answer::Task { task } = self.call(store, Call::Claim)? else {
            panic!("expected task")
        };
        assert_eq!(task.chat, chat);
        assert_eq!(task.mode, mode);
        assert!(matches!(
            self.call(
                store,
                Call::Admit {
                    delivery: task.delivery.clone(),
                    claim: task.claim.clone(),
                }
            )?,
            Answer::Ok
        ));
        Ok(task)
    }

    fn idle(&self, store: &mut Store) -> TestResult {
        assert!(matches!(self.call(store, Call::Claim)?, Answer::Idle));
        Ok(())
    }

    fn finish(
        &self,
        store: &mut Store,
        task: &Claim,
        result: Completion,
        expected_fresh: bool,
    ) -> TestResult {
        let Answer::Finished {
            fresh,
            delegated: false,
        } = self.call(store, finish_call(task, result))?
        else {
            panic!("expected finish receipt")
        };
        assert_eq!(fresh, expected_fresh);
        Ok(())
    }
}

fn finish_call(task: &Claim, result: Completion) -> Call {
    Call::Finish {
        delivery: task.delivery.clone(),
        claim: task.claim.clone(),
        result,
    }
}

fn reply(text: &str) -> Completion {
    Completion::Reply {
        text: text.into(),
        delegation: None,
    }
}

fn message(text: &str) -> v1::Message {
    v1::Message {
        id: Uuid::new_v4().to_string(),
        text: text.into(),
        attachments: vec![],
    }
}

fn start(store: &mut Store, owner: &DeviceScope, peers: &[&Peer]) -> TestResult<String> {
    let Response::Sent {
        chat, fresh: true, ..
    } = store.multi_device(
        owner,
        Command::Start {
            channel: "general".into(),
            members: peers.iter().map(|p| p.agent.clone()).collect(),
            message: message("first"),
            intent: Intent::Auto,
        },
    )?
    else {
        panic!("missing opening receipt")
    };
    Ok(chat)
}

fn conversations(store: &mut Store, owner: &DeviceScope) -> TestResult<Vec<Conversation>> {
    let Response::Conversations { items, next: None } =
        store.multi_device(owner, Command::Conversations { after: None })?
    else {
        panic!("expected one directory page")
    };
    Ok(items)
}

fn send(
    store: &mut Store,
    owner: &DeviceScope,
    chat: &str,
    text: &str,
    intent: Intent,
) -> TestResult<String> {
    let thread = conversations(store, owner)?
        .into_iter()
        .find(|c| c.id == chat)
        .ok_or("missing conversation")?;
    let id = Uuid::new_v4().to_string();
    let command = |text: &str| Command::Send {
        chat: chat.into(),
        revision: thread.revision.clone(),
        message: v1::Message {
            id: id.clone(),
            text: text.into(),
            attachments: vec![],
        },
        intent: intent.clone(),
    };
    for expected in [true, false] {
        let Response::Sent {
            chat: actual,
            round,
            fresh,
        } = store.multi_device(owner, command(text))?
        else {
            panic!("missing send receipt")
        };
        assert_eq!(actual, chat);
        assert_eq!(round, id);
        assert_eq!(fresh, expected);
    }
    assert!(matches!(
        store.multi_device(owner, command("different content")),
        Err(Error::Conflict(_))
    ));
    Ok(id)
}

fn history(store: &mut Store, owner: &DeviceScope, chat: &str) -> TestResult<Vec<Entry>> {
    let Response::History {
        items, older: None, ..
    } = store.multi_device(
        owner,
        Command::History {
            chat: chat.into(),
            older: None,
        },
    )?
    else {
        panic!("expected one history page")
    };
    Ok(items)
}

#[test]
#[ignore = "run with the test-host-store multi-agent environment"]
fn fifo_is_per_thread_and_agent_and_only_unanimous_decline_records_silence() -> TestResult {
    let (_, mut store, owner) = fixture()?;
    let a = pair(&mut store, &owner, "alpha", Backend::Hermes)?;
    let b = pair(&mut store, &owner, "bravo", Backend::Acp)?;
    let chat = start(&mut store, &owner, &[&a, &b])?;
    let second = send(&mut store, &owner, &chat, "second", Intent::All)?;
    let first = a.claim(&mut store, &chat, Mode::Decide)?;
    assert_eq!(first.text, "first");
    a.idle(&mut store)?;
    let other = start(&mut store, &owner, &[&a])?;
    let other_task = a.claim(&mut store, &other, Mode::Direct)?;
    a.finish(&mut store, &other_task, reply("parallel thread"), true)?;
    let decision = b.claim(&mut store, &chat, Mode::Decide)?;
    assert_eq!(decision.round, first.round);
    b.finish(&mut store, &decision, Completion::Declined, true)?;
    b.finish(&mut store, &decision, Completion::Declined, false)?;
    assert_eq!(history(&mut store, &owner, &chat)?.len(), 2);
    let direct = b.claim(&mut store, &chat, Mode::Direct)?;
    assert_eq!(direct.round, second);
    assert!(matches!(
        b.call(&mut store, finish_call(&direct, Completion::Declined)),
        Err(Error::Invalid(_))
    ));
    b.finish(&mut store, &direct, reply("parallel agent"), true)?;
    a.idle(&mut store)?;
    a.finish(&mut store, &first, Completion::Declined, true)?;
    a.finish(&mut store, &first, Completion::Declined, false)?;
    let next = a.claim(&mut store, &chat, Mode::Direct)?;
    assert_eq!(next.round, second);
    a.finish(&mut store, &next, reply("last"), true)?;
    let entries = history(&mut store, &owner, &chat)?;
    assert_eq!(
        entries.iter().map(|e| e.origin).collect::<Vec<_>>(),
        [
            Origin::Owner,
            Origin::Silence,
            Origin::Owner,
            Origin::Reply,
            Origin::Reply
        ]
    );
    assert_eq!(entries[1].round, first.round);
    assert_eq!(entries[3].author.as_ref(), Some(&b.agent));
    assert_eq!(entries[4].author.as_ref(), Some(&a.agent));
    Ok(())
}

#[test]
#[ignore = "run with the test-host-store multi-agent environment"]
fn release_unblocks_only_the_next_turn_and_late_finish_is_idempotent() -> TestResult {
    let (_, mut store, owner) = fixture()?;
    let a = pair(&mut store, &owner, "alpha", Backend::Hermes)?;
    let chat = start(&mut store, &owner, &[&a])?;
    let first = a.claim(&mut store, &chat, Mode::Direct)?;
    let second = send(&mut store, &owner, &chat, "second", Intent::Auto)?;
    let third = send(&mut store, &owner, &chat, "third", Intent::Auto)?;
    let Answer::Connected {
        connection,
        agent,
        generation,
    } = store.multi_call(
        &a.token,
        None,
        Call::Connect {
            features: features(),
        },
    )?
    else {
        panic!("missing reconnect receipt")
    };
    assert_eq!(agent, a.agent);
    assert_eq!(generation, a.generation);
    let current = Peer {
        connection,
        agent,
        generation,
        token: a.token.clone(),
    };
    assert!(matches!(
        a.call(&mut store, Call::Claim),
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        current.call(&mut store, finish_call(&first, reply("wrong connection"))),
        Err(Error::Unauthorized)
    ));
    let Response::Work { items, .. } = store.multi_device(
        &owner,
        Command::Work {
            chat: Some(chat.clone()),
            agent: None,
            after: None,
        },
    )?
    else {
        panic!("missing work")
    };
    assert_eq!(
        items.iter().map(|w| w.state).collect::<Vec<_>>(),
        [State::Unknown, State::Queued, State::Queued]
    );
    let release = |expected| Command::Resolve {
        delivery: first.delivery.clone(),
        generation: a.generation.clone(),
        expected,
    };
    assert!(matches!(
        store.multi_device(&owner, release(State::Accepted)),
        Err(Error::Conflict(_))
    ));
    current.idle(&mut store)?;
    assert!(matches!(
        store.multi_device(&owner, release(State::Unknown))?,
        Response::Ok
    ));
    let next = current.claim(&mut store, &chat, Mode::Direct)?;
    assert_eq!(next.round, second);
    a.finish(&mut store, &first, reply("late"), true)?;
    a.finish(&mut store, &first, reply("late"), false)?;
    assert!(matches!(
        a.call(&mut store, finish_call(&first, reply("rewrite"))),
        Err(Error::Conflict(_))
    ));
    current.idle(&mut store)?;
    let entries = history(&mut store, &owner, &chat)?;
    assert_eq!(entries.len(), 4);
    assert_eq!(entries[1].round, first.round);
    assert_eq!(entries[1].text, "late");
    let Response::Inbox { items, .. } =
        store.multi_device(&owner, Command::Inbox { after: None })?
    else {
        panic!("missing inbox")
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, first.delivery);
    current.finish(&mut store, &next, reply("second answer"), true)?;
    assert_eq!(current.claim(&mut store, &chat, Mode::Direct)?.round, third);
    Ok(())
}

#[test]
#[ignore = "run with the test-host-store multi-agent environment"]
fn pair_decision_connection_claim_and_history_do_not_cross_accounts() -> TestResult {
    let (config, mut store, owner) = fixture()?;
    seed_password_account(
        &mut config.connect(NoTls)?,
        "other-owner",
        owner.account().as_uuid(),
    )?;
    let other = store
        .login_native(&PIN, "other-owner", PASSWORD, "other device")?
        .scope;
    let pending = store.multi_start(PairStart {
        backend: Backend::OpenClaw,
        host: "pending".into(),
        features: features(),
    })?;
    std::thread::sleep(Duration::from_secs(pending.interval.into()));
    assert!(matches!(
        store.multi_poll(&pending.device_code)?,
        Poll::Pending
    ));
    let Response::PairPreview { preview } = store.multi_device(
        &owner,
        Command::PairPreview {
            code: pending.user_code,
        },
    )?
    else {
        panic!("missing preview")
    };
    let deny = || Command::PairDecide {
        code: preview.code.clone(),
        revision: preview.revision.clone(),
        allow: false,
        target: None,
        generation: None,
        profile: None,
    };
    assert!(matches!(
        store.multi_device(&other, deny()),
        Err(Error::Missing)
    ));
    assert!(matches!(store.multi_device(&owner, deny())?, Response::Ok));
    assert!(matches!(
        store.multi_poll(&pending.device_code)?,
        Poll::Denied
    ));

    let a = pair(&mut store, &owner, "alpha", Backend::Hermes)?;
    let b = pair(&mut store, &other, "alpha", Backend::Hermes)?;
    let chat = start(&mut store, &owner, &[&a])?;
    let task = a.claim(&mut store, &chat, Mode::Direct)?;
    assert!(matches!(
        store.multi_call(&a.token, Some(&b.connection), Call::Claim),
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        store.multi_device(
            &other,
            Command::History {
                chat: chat.clone(),
                older: None
            }
        ),
        Err(Error::Missing)
    ));
    assert!(matches!(
        b.call(
            &mut store,
            Call::History {
                chat: chat.clone(),
                older: None
            }
        ),
        Err(Error::Missing)
    ));
    assert!(matches!(
        b.call(&mut store, finish_call(&task, reply("foreign"))),
        Err(Error::Missing)
    ));
    assert!(matches!(
        store.multi_device(
            &other,
            Command::Resolve {
                delivery: task.delivery.clone(),
                generation: a.generation.clone(),
                expected: State::Accepted
            }
        ),
        Err(Error::Missing)
    ));
    b.idle(&mut store)?;
    a.finish(&mut store, &task, reply("only owner"), true)?;
    assert!(conversations(&mut store, &other)?.is_empty());
    assert_eq!(history(&mut store, &owner, &chat)?[1].text, "only owner");
    Ok(())
}

#[test]
#[ignore = "run with the test-host-store multi-agent environment"]
fn dm_handoff_delivers_only_the_confirmed_summary_once() -> TestResult {
    let (_, mut store, owner) = fixture()?;
    let a = pair(&mut store, &owner, "alpha", Backend::OpenClaw)?;
    let b = pair(&mut store, &owner, "bravo", Backend::OpenAiCompatible)?;
    let Response::Dm { chat: dm } = store.multi_device(
        &owner,
        Command::Dm {
            agent: a.agent.clone(),
        },
    )?
    else {
        panic!("missing DM")
    };
    let round = send(
        &mut store,
        &owner,
        &dm,
        "private DM marker",
        Intent::Mention {
            agents: vec![b.agent.clone()],
        },
    )?;
    b.idle(&mut store)?;
    let task = a.claim(&mut store, &dm, Mode::Handoff)?;
    assert_eq!(task.round, round);
    assert!(!task.handoff_summary);
    // The runtime can summarize for the chosen invitees, but has no invitation authority.
    let third = pair(&mut store, &owner, "charlie", Backend::Hermes)?;
    assert!(matches!(
        a.call(
            &mut store,
            Call::Finish {
                delivery: task.delivery.clone(),
                claim: task.claim.clone(),
                result: Completion::Handoff {
                    title: "Unexpected participant".into(),
                    summary: "Do not publish".into(),
                    category: None,
                    members: vec![third.agent.clone()],
                },
            },
        ),
        Err(Error::Invalid(_))
    ));
    third.idle(&mut store)?;
    a.finish(
        &mut store,
        &task,
        Completion::Handoff {
            title: "Suggested title".into(),
            summary: "Suggested summary".into(),
            category: Some("general".into()),
            members: vec![b.agent.clone()],
        },
        true,
    )?;
    let Response::Handoffs { items, .. } = store.multi_device(
        &owner,
        Command::Handoffs {
            dm: dm.clone(),
            after: None,
        },
    )?
    else {
        panic!("missing handoff")
    };
    assert_eq!(items.len(), 1);
    let h = &items[0];
    assert_eq!(h.state, HandoffState::Pending);
    assert_eq!(h.summary, "Suggested summary");
    assert!(h.created_chat.is_none());
    assert_eq!(conversations(&mut store, &owner)?.len(), 1);
    b.idle(&mut store)?;
    let draft = Draft {
        title: "Edited title".into(),
        summary: "Approved summary".into(),
        category: CategoryChoice::Existing {
            id: "general".into(),
        },
        members: h.members.clone(),
    };
    let confirm = |draft| Command::ConfirmHandoff {
        id: h.id.clone(),
        revision: h.revision.clone(),
        draft,
    };
    let Response::Handoff { proposal } = store.multi_device(&owner, confirm(draft.clone()))? else {
        panic!("missing confirmation")
    };
    assert_eq!(proposal.state, HandoffState::Created);
    let chat = proposal.created_chat.ok_or("missing created thread")?;
    let Response::Handoff { proposal } = store.multi_device(&owner, confirm(draft.clone()))? else {
        panic!("missing confirmation retry")
    };
    assert_eq!(proposal.created_chat.as_ref(), Some(&chat));
    assert!(matches!(
        store.multi_device(
            &owner,
            confirm(Draft {
                summary: "changed".into(),
                ..draft
            })
        ),
        Err(Error::Conflict(_))
    ));
    let directory = conversations(&mut store, &owner)?;
    assert_eq!(directory.len(), 2);
    assert_eq!(
        directory
            .iter()
            .find(|c| c.id == dm)
            .ok_or("missing DM")?
            .members,
        std::slice::from_ref(&a.agent)
    );
    assert_eq!(
        directory
            .iter()
            .find(|c| c.id == chat)
            .ok_or("missing thread")?
            .title,
        "Edited title"
    );
    assert!(matches!(
        b.call(
            &mut store,
            Call::History {
                chat: dm,
                older: None
            }
        ),
        Err(Error::Unauthorized)
    ));
    let Answer::History { items, .. } = b.call(
        &mut store,
        Call::History {
            chat: chat.clone(),
            older: None,
        },
    )?
    else {
        panic!("missing thread history")
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].origin, Origin::HandoffSummary);
    assert_eq!(items[0].text, "Approved summary");
    assert_eq!(items[0].author.as_ref(), Some(&a.agent));
    a.idle(&mut store)?;
    let invited = b.claim(&mut store, &chat, Mode::Direct)?;
    assert!(invited.handoff_summary);
    assert_eq!(invited.text, "Approved summary");
    assert_eq!(invited.round, items[0].round);
    b.finish(&mut store, &invited, reply("received"), true)?;
    b.idle(&mut store)?;
    Ok(())
}
