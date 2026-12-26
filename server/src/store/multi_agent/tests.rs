use super::*;
use crate::store::{self, count, init, rows};
use rothcold_host_store::multi::device;
use rothcold_noise_protocol::v1::multi_agent::{Command, Entry, Origin, Response};
use serde_json::json;

fn history_page(ws: &mut Workspace<'_, '_>, chat: &str) -> (Vec<Entry>, String) {
    let cmd = Command::History {
        chat: chat.into(),
        older: None,
    };
    let Ok(Response::History {
        items,
        older: None,
        revision,
    }) = device(ws, "local", "test", cmd)
    else {
        panic!("Expected one page of history");
    };
    (items, revision)
}

fn history(ws: &mut Workspace<'_, '_>, chat: &str) -> Vec<Entry> {
    history_page(ws, chat).0
}

fn fresh() -> store::Result<Connection> {
    let mut db = Connection::open_in_memory()?;
    init(&mut db)?;
    Ok(db)
}

#[test]
fn v10_install_and_activation_roll_back_independently() -> store::Result<()> {
    let mut db = fresh()?;
    restore_v9(&db)?;
    db.execute_batch(
        "INSERT INTO chats(id,title,activity_seq) VALUES('old','Legacy',2);
         INSERT INTO placement VALUES('old','general','general');
         INSERT INTO turns(id,chat,text,state,answer) VALUES('one','old','Hello','answered','Hi');
         INSERT INTO notifications VALUES('one',1,'Hi');
         CREATE TABLE ma_attachments(existing TEXT);",
    )?;
    assert!(init(&mut db).is_err());
    assert_eq!(count(&db, "PRAGMA user_version", [])?, 9);
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM sqlite_schema WHERE name='ma_state'",
            []
        )?,
        0
    );
    db.execute_batch("DROP TABLE ma_attachments")?;
    init(&mut db)?;
    assert_eq!(count(&db, "PRAGMA user_version", [])?, 10);
    assert_eq!(prepare(&mut db, false), Ok(()));
    assert!(!active(&db)?);
    assert_eq!(count(&db, "SELECT count(*) FROM ma_agents", [])?, 0);
    // V1 remains the only writer until the operator switches modes.
    store::enqueue(&mut db, "old", "two", "Next", None, &[])?;
    db.execute_batch(
        "CREATE TRIGGER abort_enable BEFORE UPDATE OF enabled ON ma_state WHEN NEW.enabled=1
         BEGIN SELECT RAISE(ABORT,'interrupted'); END;",
    )?;
    assert_eq!(prepare(&mut db, true), Err(Error::Storage));
    assert!(!active(&db)?);
    assert_eq!(count(&db, "SELECT seq FROM ma_state", [])?, 0);
    assert_eq!(count(&db, "SELECT count(*) FROM ma_agents", [])?, 0);
    assert_eq!(count(&db, "SELECT count(*) FROM ma_rounds", [])?, 0);
    assert_eq!(count(&db, "SELECT count(*) FROM ma_notices", [])?, 0);
    assert_eq!(count(&db, "SELECT count(*) FROM turns", [])?, 2);
    db.execute_batch("DROP TRIGGER abort_enable")?;
    assert_eq!(prepare(&mut db, true), Ok(()));
    assert!(active(&db)?);
    let snapshot = rows(&db, "SELECT default_agent,seq FROM ma_state", [])?;
    init(&mut db)?;
    assert!(matches!(prepare(&mut db, false), Err(Error::Conflict(_))));
    assert_eq!(prepare(&mut db, true), Ok(()));
    assert_eq!(
        rows(&db, "SELECT default_agent,seq FROM ma_state", [])?,
        snapshot
    );
    assert_eq!(count(&db, "SELECT count(*) FROM ma_agents", [])?, 1);
    assert_eq!(count(&db, "SELECT count(*) FROM ma_rounds", [])?, 2);
    assert_eq!(count(&db, "SELECT count(*) FROM ma_notices", [])?, 1);
    Ok(())
}

#[test]
fn python_v2_import_preserves_fifo_unknown_times_and_read_state() -> store::Result<()> {
    let mut db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("../../../../tests/fixtures/python-v2.sql"))?;
    db.pragma_update(None, "user_version", 2)?;
    init(&mut db)?;
    assert_eq!(prepare(&mut db, true), Ok(()));
    assert_eq!(
        json!(rows(
            &db,
            "SELECT id,state FROM ma_deliveries ORDER BY seq",
            []
        )?),
        json!([
            {"id":"one","state":"answered"}, {"id":"two","state":"unknown"}, {"id":"three","state":"queued"}
        ])
    );
    let tx = db.transaction()?;
    let mut ws = Workspace::new(&tx);
    let entries = history(&mut ws, "old");
    assert_eq!(entries.len(), 4);
    assert!(entries.iter().all(|entry| entry.at.is_none()));
    let Ok(Response::Inbox { items, .. }) =
        device(&mut ws, "local", "test", Command::Inbox { after: None })
    else {
        panic!("Expected the legacy Inbox");
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "one");
    assert_eq!(items[0].chat, "old");
    assert_eq!(items[0].preview, "旧回复");
    assert!(!items[0].unread);
    let Ok(Response::Conversations { items, .. }) = device(
        &mut ws,
        "local",
        "test",
        Command::Conversations { after: None },
    ) else {
        panic!("Expected the legacy directory");
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "old");
    assert_eq!(items[0].activity_seq, "4");
    assert_eq!(items[0].dm, None);
    Ok(())
}

#[test]
fn v8_import_preserves_late_final_push_activity_and_attachment_only_owner() -> store::Result<()> {
    let mut db = fresh()?;
    restore_v9(&db)?;
    db.execute_batch(
        "ALTER TABLE chats DROP COLUMN activity_seq; PRAGMA user_version=8;
         INSERT INTO channels VALUES ('cat','Projects',1);
         INSERT INTO chats VALUES('a','Old',0),('b','Other',0);
         INSERT INTO placement VALUES('a','cat','general'),('b','general','general');
         INSERT INTO turns VALUES
            ('late','a','Work','released','Late',1,7),
            ('file','a','','answered','Done',2,3),
            ('push','a','','answered','Push',NULL,4),
            ('live','b','Busy','accepted',NULL,5,NULL),
            ('approval','b','/approve','queued',NULL,6,NULL);
         INSERT INTO attachments VALUES
            ('image',NULL,'avatar','Me.png','image/png','image',7,NULL),
            ('two','file','turn','2.txt','text/plain','file',8,1),
            ('one','file','turn','1.txt','text/plain','file',9,0);
         INSERT INTO identities VALUES('agent','Atlas','image');
         INSERT INTO turn_updates VALUES('u','late','progress','Progress',NULL),('v','late','commentary','Note',2);
         INSERT INTO notifications VALUES('file',0,'Done'),('push',1,'Push'),('late',1,'Late');",
    )?;
    init(&mut db)?;
    assert_eq!(prepare(&mut db, true), Ok(()));
    assert_eq!(count(&db, "SELECT count(*) FROM ma_bindings", [])?, 0);
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM ma_participants WHERE agent=(SELECT default_agent FROM ma_state)",
            []
        )?,
        2
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM ma_deliveries WHERE id='live' AND state='unknown'",
            []
        )?,
        1
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM ma_deliveries WHERE id='late' AND state='released'",
            []
        )?,
        1
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM ma_attachments WHERE round_id='file' AND chat='a'",
            []
        )?,
        2
    );
    assert_eq!(
        json!(rows(
            &db,
            "SELECT delivery,unread FROM ma_notices ORDER BY seq",
            []
        )?),
        json!([{"delivery":"file","unread":0},{"delivery":"push","unread":1},{"delivery":"late","unread":1}])
    );
    let tx = db.transaction()?;
    let mut ws = Workspace::new(&tx);
    let Ok(Response::Roster { items, .. }) =
        device(&mut ws, "local", "test", Command::Roster { after: None })
    else {
        panic!("Expected the migrated Agent");
    };
    assert_eq!(items.len(), 1);
    let agent = &items[0];
    assert_eq!(agent.display_name, "Atlas");
    assert_eq!(agent.avatar.as_deref(), Some("image"));
    assert!(agent.about.is_empty());
    assert!(agent.backend.is_none());
    assert!(!agent.online);
    let a = history(&mut ws, "a");
    assert_eq!(a.len(), 5);
    assert_eq!(a[1].origin, Origin::Reply);
    assert_eq!(a[1].text, "Late");
    assert_eq!(a[1].at, Some(7));
    assert!(a[1].has_activity);
    assert_eq!(a[2].origin, Origin::Owner);
    assert_eq!(
        a[2].attachments
            .iter()
            .map(|file| file.id.as_str())
            .collect::<Vec<_>>(),
        ["one", "two"]
    );
    assert_eq!(a[4].origin, Origin::Push);
    assert_eq!(a[4].author.as_ref(), Some(&agent.id));
    let b = history(&mut ws, "b");
    assert_eq!(b[2].origin, Origin::System);
    assert!(b[2].author.is_none());
    let activity = Command::Activity {
        delivery: "late".into(),
        after: None,
    };
    let Ok(Response::Activity { items, .. }) = device(&mut ws, "local", "test", activity) else {
        panic!("Expected the original activity");
    };
    assert_eq!(
        items
            .iter()
            .map(|item| (item.id.as_str(), item.at))
            .collect::<Vec<_>>(),
        [("u", None), ("v", Some(2))]
    );
    assert_eq!(ws.thread("a"), Ok(("Old".into(), "cat".into(), true)));
    assert!(ws.attach("b", "live", &["one".into()]).is_err());
    Ok(())
}

#[test]
fn local_workspaces_do_not_share_agents_files_or_metadata() -> store::Result<()> {
    let mut first = fresh()?;
    let mut second = fresh()?;
    first.execute_batch("INSERT INTO identities VALUES('owner','Owner',NULL)")?;
    assert_eq!(prepare(&mut first, true), Ok(()));
    assert_eq!(count(&first, "SELECT count(*) FROM ma_agents", [])?, 0);
    assert!(!active(&second)?);
    second.execute_batch("INSERT INTO identities VALUES('agent','Atlas',NULL)")?;
    assert_eq!(prepare(&mut second, true), Ok(()));
    assert_eq!(count(&second, "SELECT count(*) FROM ma_agents", [])?, 1);
    first.execute_batch(
        "INSERT INTO attachments VALUES
            ('photo',NULL,'avatar','1.png','image/png','image',1,NULL),
            ('file',NULL,'turn','A.txt','text/plain','file',2,NULL);",
    )?;
    let tx = first.transaction()?;
    let mut a = Workspace::new(&tx);
    assert_eq!(a.check_avatar("photo"), Ok(()));
    assert!(a.check_avatar("file").is_err());
    assert!(a.category(" GENERAL ").is_err());
    assert!(a.category("Project").is_ok());
    let category: String =
        tx.query_row("SELECT id FROM channels WHERE name='Project'", [], |r| {
            r.get(0)
        })?;
    assert_eq!(a.create_thread("thread", &category, "Topic"), Ok(()));
    assert_eq!(a.thread("thread"), Ok(("Topic".into(), category, false)));
    assert_eq!(count(&tx, "SELECT count(*) FROM thread_title_jobs", [])?, 0);
    assert!(a.attach("thread", "round", &["photo".into()]).is_err());
    assert!(
        a.attach("thread", "round", &vec!["file".into(); 9])
            .is_err()
    );
    tx.execute_batch(
        "INSERT INTO ma_conversations(id,seq,payload) VALUES('thread',1,'{}');
         INSERT INTO ma_rounds(id,chat,seq,root,depth,payload) VALUES('round','thread',2,'round',0,'{}');",
    )?;
    assert!(a.attach("elsewhere", "round", &["file".into()]).is_err());
    assert!(a.attach("thread", "round", &["file".into()]).is_ok());
    assert!(a.attach("elsewhere", "other", &["file".into()]).is_err());
    let tx2 = second.transaction()?;
    let mut b = Workspace::new(&tx2);
    assert_eq!(b.thread("thread"), Err(Error::Missing));
    assert!(b.check_avatar("photo").is_err());
    assert!(b.attach("thread", "round", &["file".into()]).is_err());
    tx.rollback()?;
    assert_eq!(count(&first, "SELECT count(*) FROM ma_attachments", [])?, 0);
    assert_eq!(count(&first, "SELECT count(*) FROM chats", [])?, 0);
    assert_eq!(count(&first, "SELECT count(*) FROM channels", [])?, 1);
    Ok(())
}

#[test]
fn manual_rename_to_original_title_cancels_only_its_multi_agent_job() -> store::Result<()> {
    let mut db = fresh()?;
    db.execute_batch(
        "INSERT INTO chats(id,title,activity_seq) VALUES('a','First',1),('b','Second',2);
         INSERT INTO placement SELECT id,'general','general' FROM chats;",
    )?;
    assert_eq!(prepare(&mut db, true), Ok(()));
    db.execute_batch(
        "INSERT INTO ma_title_jobs(chat,agent,generation,job,opener,original_title)
         SELECT c.id,a.id,a.generation,c.id,c.title,c.title FROM chats c CROSS JOIN ma_agents a;",
    )?;
    store::rename(&mut db, "a", "First")?;
    assert_eq!(
        count(&db, "SELECT count(*) FROM ma_title_jobs WHERE chat='a'", [])?,
        0
    );
    assert_eq!(
        count(&db, "SELECT count(*) FROM ma_title_jobs WHERE chat='b'", [])?,
        1
    );
    let tx = db.transaction()?;
    let mut ws = Workspace::new(&tx);
    assert_eq!(ws.set_title("a", "Late"), Ok(()));
    assert_eq!(ws.set_title("b", "Fresh"), Ok(()));
    assert_eq!(store::title(&tx, "a")?, "First");
    assert_eq!(store::title(&tx, "b")?, "Fresh");
    Ok(())
}

#[test]
fn restart_interrupts_claims_and_clears_live_connection_state_only() -> store::Result<()> {
    let mut db = fresh()?;
    for chat in ["a", "b"] {
        store::enqueue(&mut db, chat, chat, "Work", Some("general"), &[])?;
    }
    store::enqueue(&mut db, "a", "next", "Next", None, &[])?;
    assert_eq!(prepare(&mut db, true), Ok(()));
    db.execute_batch(
        "INSERT INTO ma_bindings(agent,generation,verifier,features,connection)
         SELECT id,generation,'test-verifier','[]','stale' FROM ma_agents;
         UPDATE ma_agents SET seen=1,catalog_at=1;",
    )?;
    for (id, state) in [("a", "reserved"), ("b", "accepted")] {
        db.execute(
            "UPDATE ma_deliveries SET state=?1,payload=json_set(payload,'$.work.state',?1) WHERE id=?2",
            [state, id],
        )?;
    }
    assert_eq!(prepare(&mut db, true), Ok(()));
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM ma_bindings WHERE connection IS NULL",
            []
        )?,
        1
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM ma_agents WHERE seen IS NULL AND catalog_at IS NULL",
            []
        )?,
        1
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM ma_deliveries WHERE state='unknown' AND json_extract(payload,'$.work.state')='unknown'",
            []
        )?,
        2
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM ma_deliveries WHERE id='next' AND state='queued'",
            []
        )?,
        1
    );
    Ok(())
}

#[test]
fn resolving_work_advances_refresh_without_moving_the_conversation() -> store::Result<()> {
    use rothcold_noise_protocol::v1::multi_agent::State;

    let mut db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("../../../../tests/fixtures/python-v2.sql"))?;
    db.pragma_update(None, "user_version", 2)?;
    init(&mut db)?;
    assert_eq!(prepare(&mut db, true), Ok(()));
    let tx = db.transaction()?;
    let mut ws = Workspace::new(&tx);
    let generation: String = tx.query_row("SELECT generation FROM ma_agents", [], |r| r.get(0))?;
    let conversation = || {
        tx.query_row("SELECT payload FROM ma_conversations", [], |r| {
            r.get::<_, String>(0)
        })
    };
    let before = conversation()?;
    let (_, mut revision) = history_page(&mut ws, "old");
    for (delivery, expected) in [("two", State::Unknown), ("three", State::Queued)] {
        let resolve = Command::Resolve {
            delivery: delivery.into(),
            generation: generation.clone(),
            expected,
        };
        assert!(matches!(
            device(&mut ws, "local", "test", resolve),
            Ok(Response::Ok)
        ));
        let changes = Command::Changes {
            chat: "old".into(),
            since: revision.clone(),
        };
        let Ok(Response::Changes {
            items,
            revision: next,
            more: false,
        }) = device(&mut ws, "local", "test", changes)
        else {
            panic!("expected a work-only revision")
        };
        assert!(items.is_empty());
        assert_ne!(next, revision);
        revision = next;
    }
    assert_eq!(conversation()?, before);
    Ok(())
}

#[test]
fn individual_receipts_must_match_a_notice_in_the_named_chat() -> store::Result<()> {
    let mut db = fresh()?;
    for chat in ["a", "b"] {
        store::enqueue(&mut db, chat, chat, "Work", Some("general"), &[])?;
    }
    db.execute_batch(
        "UPDATE turns SET state='answered',answer='Done' WHERE id='a';
         INSERT INTO notifications VALUES('a',1,'Done');",
    )?;
    assert_eq!(prepare(&mut db, true), Ok(()));
    let tx = db.transaction()?;
    let mut ws = Workspace::new(&tx);
    let mut read = |chat: &str, delivery: &str| {
        device(
            &mut ws,
            "local",
            "test",
            Command::Read {
                chat: chat.into(),
                delivery: delivery.into(),
            },
        )
    };
    assert!(matches!(read("b", "a"), Err(Error::Missing)));
    assert!(matches!(read("b", "b"), Err(Error::Missing)));
    assert_eq!(count(&tx, "SELECT unread FROM ma_notices", [])?, 1);
    assert!(matches!(read("a", "a"), Ok(Response::Ok)));
    assert!(matches!(read("a", "a"), Ok(Response::Ok)));
    assert_eq!(count(&tx, "SELECT unread FROM ma_notices", [])?, 0);
    Ok(())
}

#[test]
#[ignore = "requires ROTHCOLD_MULTI_AGENT_BACKENDS=hermes"]
fn dm_fifo_preserves_the_original_claim_across_reconnect_and_release() -> Result<()> {
    use rothcold_host_store::multi::{pairing::digest, runtime};
    use rothcold_noise_protocol::v1::{
        Message,
        multi_agent::{
            Feature, Intent, State,
            runtime::{Answer, Call, Completion},
        },
    };

    let mut db = fresh()?;
    prepare(&mut db, true)?;
    let tx = db.transaction().map_err(storage)?;
    let mut ws = Workspace::new(&tx);
    let agent = import::import_agent(
        &mut ws,
        LegacyAgent {
            display_name: "Atlas".into(),
            avatar: None,
            bound: true,
        },
    )?;
    let token = digest("synthetic DM binding");
    let verifier = digest(&token);
    ws.execute(
        "INSERT INTO ma_bindings(agent,generation,verifier,features)
         SELECT id,generation,?,'[\"chat\"]' FROM ma_agents",
        &[&verifier],
    )?;
    ws.execute(
        "INSERT INTO ma_routes(verifier,account,agent,generation)
         SELECT verifier,'local',agent,generation FROM ma_bindings",
        &[],
    )?;
    let connect = |ws: &mut Workspace<'_, '_>| {
        runtime(
            ws,
            "local",
            &token,
            None,
            Call::Connect {
                features: vec![Feature::Chat],
            },
        )
    };
    let call = |ws: &mut Workspace<'_, '_>, connection: &str, call| {
        runtime(ws, "local", &token, Some(connection), call)
    };
    let Answer::Connected {
        connection: old,
        generation,
        ..
    } = connect(&mut ws)?
    else {
        panic!("missing connection")
    };
    let Response::Dm { chat } = device(&mut ws, "local", "test", Command::Dm { agent })? else {
        panic!("missing DM")
    };
    let Response::Conversations { items, .. } = device(
        &mut ws,
        "local",
        "test",
        Command::Conversations { after: None },
    )?
    else {
        panic!("missing directory")
    };
    for text in ["first", "second"] {
        device(
            &mut ws,
            "local",
            "test",
            Command::Send {
                chat: chat.clone(),
                revision: items[0].revision.clone(),
                intent: Intent::Auto,
                message: Message {
                    id: uuid::Uuid::new_v4().to_string(),
                    text: text.into(),
                    attachments: vec![],
                },
            },
        )?;
    }
    let Answer::Task { task: first } = call(&mut ws, &old, Call::Claim)? else {
        panic!("missing first delivery")
    };
    assert_eq!(first.text, "first");
    assert!(!first.workspace);
    call(
        &mut ws,
        &old,
        Call::Admit {
            delivery: first.delivery.clone(),
            claim: first.claim.clone(),
        },
    )?;
    let create = Call::Workspace {
        delivery: first.delivery.clone(),
        claim: first.claim.clone(),
        action: WorkspaceAction::CreateThread {
            target_id: "general".into(),
            name: "Not allowed".into(),
        },
    };
    assert!(matches!(
        call(&mut ws, &old, create),
        Err(Error::Unauthorized)
    ));
    let Answer::Connected {
        connection: current,
        ..
    } = connect(&mut ws)?
    else {
        panic!("missing reconnect")
    };
    assert!(matches!(
        call(&mut ws, &current, Call::Claim)?,
        Answer::Idle
    ));
    let finish = |text: &str| Call::Finish {
        delivery: first.delivery.clone(),
        claim: first.claim.clone(),
        result: Completion::Reply {
            text: text.into(),
            delegation: None,
        },
    };
    assert!(matches!(
        call(&mut ws, &current, finish("late")),
        Err(Error::Unauthorized)
    ));
    device(
        &mut ws,
        "local",
        "test",
        Command::Resolve {
            delivery: first.delivery.clone(),
            generation,
            expected: State::Unknown,
        },
    )?;
    let Answer::Task { task: second } = call(&mut ws, &current, Call::Claim)? else {
        panic!("missing second delivery")
    };
    assert_eq!(second.text, "second");
    let (_, revision) = history_page(&mut ws, &chat);
    for fresh in [true, false] {
        let receipt = call(&mut ws, &old, finish("late"))?;
        assert!(
            matches!(receipt, Answer::Finished { fresh: value, delegated: false } if value == fresh)
        );
    }
    assert!(matches!(
        call(&mut ws, &old, finish("different")),
        Err(Error::Conflict(_))
    ));
    let changes = Command::Changes {
        chat: chat.clone(),
        since: revision,
    };
    assert!(matches!(
        device(&mut ws, "local", "test", changes)?,
        Response::Reset
    ));
    let entries = history(&mut ws, &chat);
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.text.as_str())
            .collect::<Vec<_>>(),
        ["first", "late", "second"]
    );
    assert_eq!(entries[1].round, first.round);
    let Response::Inbox { items, .. } =
        device(&mut ws, "local", "test", Command::Inbox { after: None })?
    else {
        panic!("missing inbox")
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, first.delivery);
    let work = Command::Work {
        chat: Some(chat),
        agent: None,
        after: None,
    };
    let Response::Work { items, .. } = device(&mut ws, "local", "test", work)? else {
        panic!("missing work")
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].delivery, second.delivery);
    assert_eq!(items[0].state, State::Reserved);
    Ok(())
}
