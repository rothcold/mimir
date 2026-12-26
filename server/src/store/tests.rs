use super::{archive::active_chats as chats, inbox::notifications, *};

fn empty() -> Result<Connection> {
    let mut db = Connection::open_in_memory()?;
    init(&mut db)?;
    Ok(db)
}

fn drop_message_times(db: &Connection) -> SqlResult<()> {
    multi_agent::restore_v9(db)?;
    db.execute_batch(
        "ALTER TABLE chats DROP COLUMN activity_seq;
         ALTER TABLE turns DROP COLUMN sent_at;
         ALTER TABLE turns DROP COLUMN answered_at;
         ALTER TABLE turn_updates DROP COLUMN recorded_at;",
    )
}

fn restore_v4_shape(db: &Connection) -> SqlResult<()> {
    drop_message_times(db)?;
    db.execute_batch(
        "DROP TABLE thread_title_jobs; DROP TABLE backend_profiles; DROP TABLE identities; DROP TABLE attachments;
        ALTER TABLE placement DROP COLUMN original_channel;
        ALTER TABLE chats DROP COLUMN archived; ALTER TABLE channels DROP COLUMN archived;
        ALTER TABLE notifications DROP COLUMN preview; PRAGMA user_version=4;",
    )
}

#[test]
fn legacy_upgrade_rolls_back_then_preserves_ids_and_answers() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE chats(id TEXT PRIMARY KEY,title TEXT NOT NULL);
      CREATE TABLE turns(id TEXT PRIMARY KEY,chat TEXT NOT NULL REFERENCES chats(id),text TEXT NOT NULL,state TEXT NOT NULL,answer TEXT);
      INSERT INTO chats VALUES ('old','Legacy'); INSERT INTO turns VALUES ('msg','old','Question','answered','Reply');
      CREATE TABLE notifications(existing TEXT);")?;
    assert!(init(&mut db).is_err());
    assert_eq!(count(&db, "PRAGMA user_version", [])?, 0);
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM sqlite_master WHERE name='channels'",
            []
        )?,
        0
    );
    db.execute_batch("DROP TABLE notifications")?;
    for _ in 0..2 {
        init(&mut db)?;
        assert_eq!(
            chats(&db)?,
            json!([{"id":"old","title":"Legacy","channel":"general"}])
        );
        assert_eq!(
            history(&db, "old")?,
            json!([{"id":"msg","text":"Question","state":"answered","answer":"Reply","updates":[]}])
        );
        assert!(!enqueue(&mut db, "old", "msg", "Question", None, &[])?.0);
        finish(&mut db, "old", "msg", "Reply")?;
        assert_eq!(notifications(&db)?, json!([]));
    }
    Ok(())
}

#[test]
fn hermes_listing_wire_contract() -> serde_json::Result<()> {
    #[derive(serde::Deserialize)]
    struct Cases {
        valid: Vec<Value>,
        invalid: Vec<Value>,
    }
    let cases: Cases = serde_json::from_str(include_str!(
        "../../../tests/fixtures/workspace-listing.json"
    ))?;
    for (expected, actions) in [(true, cases.valid), (false, cases.invalid)] {
        for action in actions {
            let parsed =
                serde_json::from_value::<rothcold_agent::workspace_page::Listing>(action.clone());
            assert_eq!(parsed.is_ok(), expected, "{action}");
        }
    }
    Ok(())
}

#[test]
fn hermes_directory_pages_are_scoped_and_metadata_only() -> Result<()> {
    use rothcold_agent::workspace_page::Listing;
    let db = empty()?;
    for i in 0..34 {
        db.execute(
            "INSERT INTO channels(id,name,archived) VALUES(?1,?1,?2)",
            params![format!("c{i}"), i == 0],
        )?;
    }
    for i in 0..68 {
        let channel = if i % 2 == 0 { "c1" } else { "c2" };
        insert_thread(&db, &format!("thread{i}"), channel, &format!("Title {i}"))?;
    }
    archive::set_thread_archived(&db, "thread0", true)?;
    let read = |args| {
        archive::workspace_page(
            &db,
            serde_json::from_value::<Listing>(args).expect("valid fixture listing"),
        )
    };
    let cat = read(json!({"operation":"list_categories"}))?;
    let rows = cat["categories"].as_array().expect("category page");
    assert_eq!(rows.len(), 32);
    assert!(cat.get("threads").is_none() && rows.iter().all(|r| r["id"] != "c0"));
    let rest = read(json!({"operation":"list_categories","cursor":cat["next_cursor"]}))?;
    assert_eq!(
        rest,
        json!({"categories":[{"id":"c32","name":"c32"},{"id":"c33","name":"c33"}],"next_cursor":null})
    );
    let first = read(json!({"operation":"list_threads","category_id":"c1"}))?;
    let threads = first["threads"].as_array().expect("thread page");
    assert_eq!(threads.len(), 32);
    for (row, i) in threads.iter().zip((2..=64).step_by(2)) {
        assert_eq!(
            row,
            &json!({"id":format!("thread{i}"),"title":format!("Title {i}"),"category_id":"c1"})
        );
    }
    let last =
        read(json!({"operation":"list_threads","category_id":"c1","cursor":first["next_cursor"]}))?;
    assert_eq!(
        last,
        json!({"threads":[{"id":"thread66","title":"Title 66","category_id":"c1"}],"next_cursor":null})
    );
    assert_eq!(
        read(json!({"operation":"list_threads","category_id":"c3"}))?,
        json!({"threads":[],"next_cursor":null})
    );
    assert!(matches!(
        read(json!({"operation":"list_threads","category_id":"unknown"})),
        Err(Error::Missing)
    ));
    assert!(matches!(
        read(json!({"operation":"list_threads","category_id":"c0"})),
        Err(Error::Conflict(_))
    ));
    Ok(())
}

#[test]
fn version_one_does_not_replay_old_admissions() -> Result<()> {
    let mut db = empty()?;
    enqueue(&mut db, "old", "old", "work", Some("general"), &[])?;
    claim(&mut db)?;
    admission(&db, "old", true)?;
    restore_v4_shape(&db)?;
    db.execute_batch("DROP TABLE device_sessions; PRAGMA user_version=1")?;
    init(&mut db)?;
    assert_eq!(history(&db, "old")?[0]["state"], "unknown");
    assert_eq!(claim(&mut db)?, Value::Null);
    Ok(())
}

#[test]
fn upgrade_expires_unbound_approval_without_running_it_or_notifying() -> Result<()> {
    let mut db = empty()?;
    enqueue(&mut db, "a", "a", "first", Some("general"), &[])?;
    enqueue(&mut db, "a", "b", " /Approve session", None, &[])?;
    enqueue(&mut db, "a", "c", "later", None, &[])?;
    init(&mut db)?;
    assert_eq!(claim(&mut db)?["id"], "a");
    assert!(claim(&mut db)?.is_null());
    assert_eq!(
        history(&db, "a")?[1]["answer"],
        "Expired approval reply. Not sent to Hermes."
    );
    assert_eq!(notifications(&db)?, json!([]));
    finish(&mut db, "a", "a", "done")?;
    assert_eq!(claim(&mut db)?["id"], "c");
    Ok(())
}

#[test]
fn queued_work_is_fifo_per_thread_and_uncertain_claims_block_only_their_thread() -> Result<()> {
    let mut db = empty()?;
    enqueue(&mut db, "a", "a", "one", Some("general"), &[])?;
    enqueue(&mut db, "a", "b", "two", None, &[])?;
    enqueue(&mut db, "c", "c", "three", Some("general"), &[])?;
    assert_eq!(claim(&mut db)?["id"], "a");
    interrupt(&db)?;
    assert!(finish(&mut db, "a", "b", "early").is_err());
    assert_eq!(claim(&mut db)?["id"], "c");
    assert!(claim(&mut db)?.is_null());
    assert!(finish(&mut db, "c", "a", "wrong thread").is_err());
    finish(&mut db, "a", "a", "late")?;
    assert_eq!(claim(&mut db)?["id"], "b");
    assert!(claim(&mut db)?.is_null());
    Ok(())
}

#[test]
fn owner_can_release_only_an_unknown_turn_and_late_final_stays_correlated() -> Result<()> {
    let mut db = empty()?;
    enqueue(&mut db, "a", "a", "original", Some("general"), &[])?;
    enqueue(&mut db, "a", "b", "continue", None, &[])?;
    enqueue(&mut db, "a", "c", "third", None, &[])?;
    assert!(stop_waiting(&db, "a", "b").is_err());
    claim(&mut db)?;
    assert!(stop_waiting(&db, "a", "a").is_err());
    admission(&db, "a", true)?;
    assert!(stop_waiting(&db, "a", "a").is_err());
    interrupt(&db)?;
    assert!(stop_waiting(&db, "other", "a").is_err());
    assert!(claim(&mut db)?.is_null());
    stop_waiting(&db, "a", "a")?;
    init(&mut db)?;
    stop_waiting(&db, "a", "a")?;
    assert_eq!(notifications(&db)?, json!([]));
    assert_eq!(claim(&mut db)?["id"], "b");
    finish(&mut db, "a", "a", "late reply")?;
    finish(&mut db, "a", "a", "late reply")?;
    assert!(finish(&mut db, "a", "a", "conflicting").is_err());
    assert!(claim(&mut db)?.is_null());
    let rows = history(&db, "a")?;
    assert_eq!(rows[0]["state"], "released");
    assert_eq!(rows[0]["answer"], "late reply");
    assert!(rows[1]["answer"].is_null());
    assert_eq!(
        notifications(&db)?,
        json!([{"chat":"a","request":"a","channel":"general","unread":1,"title":"original","preview":"late reply"}])
    );
    finish(&mut db, "a", "b", "next final")?;
    assert!(stop_waiting(&db, "a", "b").is_err());
    assert_eq!(claim(&mut db)?["id"], "c");
    Ok(())
}

#[test]
fn opening_and_final_are_atomic_and_replay_safe() -> Result<()> {
    let mut db = empty()?;
    db.execute_batch(
        "CREATE TRIGGER fail BEFORE INSERT ON turns BEGIN SELECT RAISE(ABORT,'full'); END",
    )?;
    assert!(enqueue(&mut db, "a", "a", "hello", Some("general"), &[]).is_err());
    assert_eq!(chats(&db)?, json!([]));
    db.execute_batch("DROP TRIGGER fail")?;
    enqueue(&mut db, "a", "a", "hello", Some("general"), &[])?;
    claim(&mut db)?;
    db.execute_batch(
        "CREATE TRIGGER fail BEFORE INSERT ON notifications BEGIN SELECT RAISE(ABORT,'full'); END",
    )?;
    assert!(finish(&mut db, "a", "a", "reply").is_err());
    assert!(history(&db, "a")?[0]["answer"].is_null());
    db.execute_batch("DROP TRIGGER fail")?;
    finish(&mut db, "a", "a", "reply")?;
    mark_read(&db, "a")?;
    finish(&mut db, "a", "a", "reply")?;
    assert!(finish(&mut db, "a", "a", "changed").is_err());
    assert_eq!(
        notifications(&db)?,
        json!([{"chat":"a","request":"a","channel":"general","unread":0,"title":"hello","preview":"reply"}])
    );
    Ok(())
}

#[test]
fn visible_receipts_only_clear_the_named_reply_in_its_thread() -> Result<()> {
    let mut db = empty()?;
    enqueue(&mut db, "a", "a", "first", Some("general"), &[])?;
    enqueue(&mut db, "b", "b", "other", Some("general"), &[])?;
    push(&mut db, "a", "one", "first delivery")?;
    push(&mut db, "a", "two", "racing delivery")?;
    mark_reply_read(&db, "b", "two")?;
    for _ in 0..2 {
        mark_reply_read(&db, "a", "one")?;
    }
    let inbox = notifications(&db)?;
    assert_eq!(inbox[0]["request"], "two");
    assert_eq!(inbox[0]["unread"], 1);
    assert_eq!(inbox[1]["unread"], 0);
    Ok(())
}

#[test]
fn mid_turn_updates_upsert_in_order_and_reject_inactive_turns() -> Result<()> {
    let mut db = empty()?;
    enqueue(&mut db, "a", "a", "build", Some("general"), &[])?;
    enqueue(&mut db, "a", "b", "queued", None, &[])?;
    // Queued turn cannot accept updates yet.
    assert!(record_update(&mut db, "a", Some("a"), "u1", "progress", "step 1").is_err());
    claim(&mut db)?;
    admission(&db, "a", true)?;
    // Progress bubble upserts in place; commentary appends after it.
    record_update(&mut db, "a", None, "u1", "progress", "step 1")?;
    record_update(&mut db, "a", Some("a"), "u1", "progress", "step 1\nstep 2")?;
    record_update(&mut db, "a", Some("a"), "u2", "commentary", "Halfway done.")?;
    record_update(&mut db, "a", None, "u3", "progress", "step 3")?;
    // Wrong kind or wrong chat/turn rejected; notifications remain empty.
    assert!(record_update(&mut db, "a", Some("a"), "u1", "commentary", "bad").is_err());
    assert!(record_update(&mut db, "a", Some("b"), "u4", "progress", "queued").is_err());
    assert!(record_update(&mut db, "other", Some("a"), "u4", "progress", "wrong chat").is_err());
    assert_eq!(notifications(&db)?, json!([]));
    assert_eq!(
        history(&db, "a")?[0]["updates"],
        json!([
            {"id":"u1","kind":"progress","text":"step 1\nstep 2"},
            {"id":"u2","kind":"commentary","text":"Halfway done."},
            {"id":"u3","kind":"progress","text":"step 3"}
        ])
    );
    finish(&mut db, "a", "a", "Final reply")?;
    // Once answered, further updates are rejected and existing updates stay intact.
    assert!(record_update(&mut db, "a", Some("a"), "u4", "progress", "late").is_err());
    assert!(record_update(&mut db, "a", None, "u4", "progress", "late").is_err());
    assert_eq!(
        history(&db, "a")?[0]["updates"]
            .as_array()
            .ok_or(Error::Conflict("history updates must be an array"))?
            .len(),
        3
    );
    Ok(())
}

#[test]
fn unsolicited_push_commits_with_notification_and_respects_unknown_turns() -> Result<()> {
    let mut db = empty()?;
    assert!(push(&mut db, "missing", "p1", "cron").is_err());
    enqueue(&mut db, "a", "a", "hello", Some("general"), &[])?;
    claim(&mut db)?;
    finish(&mut db, "a", "a", "hi")?;
    mark_read(&db, "a")?;
    // Push commits atomically with an unread notification and replays idempotently.
    push(&mut db, "a", "p1", "Cron report")?;
    push(&mut db, "a", "p1", "Cron report")?;
    assert!(push(&mut db, "a", "p1", "Changed").is_err());
    assert_eq!(
        notifications(&db)?,
        json!([
            {"request":"p1","chat":"a","channel":"general","unread":1,"title":"hello","preview":"Cron report"},
            {"request":"a","chat":"a","channel":"general","unread":0,"title":"hello","preview":"hi"}
        ])
    );
    // Does not block subsequent queued user turns.
    enqueue(&mut db, "a", "b", "follow-up", None, &[])?;
    assert_eq!(claim(&mut db)?["id"], "b");
    // Unsettled unknown turn blocks unsolicited pushes on that thread.
    interrupt(&db)?;
    assert!(push(&mut db, "a", "p2", "Blocked while unknown").is_err());
    Ok(())
}

#[test]
fn version_three_adds_device_sessions_without_touching_workspace() -> Result<()> {
    let mut db = empty()?;
    restore_v4_shape(&db)?;
    db.execute_batch(
        "DROP TABLE device_sessions;
         PRAGMA user_version=3;
         INSERT INTO chats VALUES ('legacy','Title');
         INSERT INTO placement VALUES ('legacy','general');
         INSERT INTO turns VALUES ('turn','legacy','Question','answered','Reply');
         INSERT INTO turn_updates VALUES ('update','turn','commentary','Note');
         INSERT INTO notifications VALUES ('turn',0);",
    )?;
    init(&mut db)?;
    assert_eq!(count(&db, "PRAGMA user_version", [])?, 10);
    assert_eq!(count(&db, "SELECT count(*) FROM device_sessions", [])?, 0);
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM turn_updates WHERE id='update'",
            []
        )?,
        1
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM notifications WHERE request='turn' AND unread=0",
            []
        )?,
        1
    );
    Ok(())
}

#[test]
fn version_four_migrates_move_and_preserves_original_enqueue_receipt_and_notifications()
-> Result<()> {
    let mut db = empty()?;
    let to = category(&mut db, "Other")?["id"]
        .as_str()
        .ok_or(Error::Conflict("new category ID must be a string"))?
        .to_string();
    enqueue(
        &mut db,
        "chat",
        "chat",
        "Original title",
        Some("general"),
        &[],
    )?;
    claim(&mut db)?;
    finish(&mut db, "chat", "chat", "Reply")?;
    let history_before = history(&db, "chat")?;
    restore_v4_shape(&db)?;
    init(&mut db)?;
    init(&mut db)?;
    assert_eq!(count(&db, "PRAGMA user_version", [])?, 10);
    assert!(matches!(
        move_thread(&db, "missing", &to),
        Err(Error::Missing)
    ));
    assert!(matches!(
        move_thread(&db, "chat", "missing"),
        Err(Error::Missing)
    ));
    move_thread(&db, "chat", &to)?;
    let receipt = enqueue(
        &mut db,
        "chat",
        "chat",
        "Original title",
        Some("general"),
        &[],
    )?;
    assert_eq!(
        receipt,
        (
            false,
            json!({"id":"chat","title":"Original title","channel":to,"sent_at":null})
        )
    );
    assert!(enqueue(&mut db, "chat", "chat", "Original title", Some(&to), &[]).is_err());
    assert_eq!(history(&db, "chat")?, history_before);
    assert_eq!(
        notifications(&db)?,
        json!([{"request":"chat","chat":"chat","channel":to,"unread":1,"title":"Original title","preview":"Reply"}])
    );
    Ok(())
}

#[test]
fn attachments_link_atomically_and_only_exact_replay_can_reuse_them() -> Result<()> {
    let mut db = empty()?;
    db.execute_batch("INSERT INTO attachments(id,turn,purpose,filename,mime,kind,size) VALUES('other',NULL,'turn','other.wav','audio/wav','audio',23),('file',NULL,'turn','A Report.pdf','application/octet-stream','file',42),('avatar',NULL,'avatar','photo.png','image/png','image',9);")?;
    for ids in [
        &["file", "missing"][..],
        &["file", "avatar"][..],
        &["file", "file"][..],
    ] {
        assert!(enqueue(&mut db, "chat", "chat", "", Some("general"), ids).is_err());
        assert_eq!(chats(&db)?, json!([]));
        assert_eq!(
            count(
                &db,
                "SELECT count(*) FROM attachments WHERE turn IS NOT NULL",
                []
            )?,
            0
        );
    }
    let ids = &["file", "other"];
    let first = enqueue(&mut db, "chat", "chat", "", Some("general"), ids)?;
    let sent_at = first.1["sent_at"].as_i64().ok_or(Error::Missing)?;
    assert_eq!(
        first,
        (
            true,
            json!({"id":"chat","title":"A Report.pdf","channel":"general","sent_at":sent_at})
        )
    );
    assert_eq!(
        enqueue(&mut db, "chat", "chat", "", Some("general"), ids)?,
        (false, first.1)
    );
    assert!(enqueue(&mut db, "chat", "chat", "", Some("general"), &["file"]).is_err());
    assert!(enqueue(&mut db, "chat", "next", "reuse", None, &["file"]).is_err());
    assert!(
        enqueue(
            &mut db,
            "chat",
            "chat",
            "",
            Some("general"),
            &["other", "file"]
        )
        .is_err()
    );
    let claimed = claim(&mut db)?;
    assert_eq!(claimed["text"], "");
    assert_eq!(
        claimed["attachments"]
            .as_array()
            .ok_or(Error::Conflict("claimed attachments must be an array"))?
            .len(),
        2
    );
    assert_eq!(claimed["attachments"][0]["id"], "file");
    assert_eq!(
        history(&db, "chat")?[0]["attachments"],
        claimed["attachments"]
    );
    assert_eq!(
        history(&db, "chat")?
            .as_array()
            .ok_or(Error::Conflict("thread history must be an array"))?
            .len(),
        1
    );
    Ok(())
}

#[test]
fn version_six_adds_independent_archive_flags_and_previews_without_creating_notices() -> Result<()>
{
    let mut db = empty()?;
    let from = category(&mut db, "Original")?["id"]
        .as_str()
        .ok_or(Error::Missing)?
        .to_string();
    enqueue(&mut db, "chat", "chat", "A saved thread", Some(&from), &[])?;
    claim(&mut db)?;
    finish(&mut db, "chat", "chat", "**Present reply**")?;
    push(&mut db, "chat", "push", "# Delivery")?;
    push(&mut db, "chat", "historical", "Not a notice")?;
    db.execute("DELETE FROM notifications WHERE request='historical'", [])?;
    mark_reply_read(&db, "chat", "chat")?;
    move_thread(&db, "chat", "general")?;
    let before = history(&db, "chat")?;
    drop_message_times(&db)?;
    db.execute_batch(
        "ALTER TABLE channels DROP COLUMN archived;
        ALTER TABLE chats DROP COLUMN archived;
        ALTER TABLE notifications DROP COLUMN preview;
        PRAGMA user_version=6;",
    )?;

    init(&mut db)?;
    assert_eq!(count(&db, "PRAGMA user_version", [])?, 10);
    assert_eq!(history(&db, "chat")?, before);
    let directory = archive::directory(&db)?;
    assert_eq!(
        directory["chats"],
        json!([{"id":"chat","title":"A saved thread","channel":"general","archived":0}])
    );
    assert_eq!(
        directory["channels"][1],
        json!({"id":from,"name":"Original","archived":0})
    );
    assert!(!enqueue(&mut db, "chat", "chat", "A saved thread", Some(&from), &[])?.0);
    assert_eq!(
        notifications(&db)?,
        json!([
            {"request":"push","chat":"chat","channel":"general","title":"A saved thread","preview":"Delivery","unread":1},
            {"request":"chat","chat":"chat","channel":"general","title":"A saved thread","preview":"Present reply","unread":0}
        ])
    );
    archive::set_thread_archived(&db, "chat", true)?;
    archive::set_category_archived(&db, &from, true)?;
    let archived = archive::directory(&db)?;
    init(&mut db)?;
    assert_eq!(archive::directory(&db)?, archived);
    assert_eq!(history(&db, "chat")?, before);
    Ok(())
}

#[test]
fn thread_activity_upgrades_v8_and_moves_only_on_new_messages() -> Result<()> {
    let mut db = empty()?;
    multi_agent::restore_v9(&db)?;
    db.execute_batch(
        "ALTER TABLE chats DROP COLUMN activity_seq;
         PRAGMA user_version=8;
         INSERT INTO chats(id,title) VALUES ('a','A'),('b','B'),('c','C'),('d','Empty'),('e','E');
         INSERT INTO placement SELECT id,'general','general' FROM chats;
         INSERT INTO turns(id,chat,text,state,answer) VALUES
             ('a','a','First','released','Late'),('b','b','Second','answered','Early'),
             ('c','c','Third','queued',NULL),('e','e','Fourth','queued',NULL),
             ('more','c','Another','queued',NULL);
         INSERT INTO notifications(request,unread) VALUES ('b',0),('a',1);",
    )?;
    let order = |db: &Connection| rows(db, "SELECT id FROM chats ORDER BY activity_seq DESC", []);
    for _ in 0..2 {
        init(&mut db)?;
        assert_eq!(count(&db, "PRAGMA user_version", [])?, 10);
        assert_eq!(
            json!(order(&db)?),
            json!([{"id":"c"},{"id":"e"},{"id":"d"},{"id":"a"},{"id":"b"}])
        );
    }
    assert_eq!(count(&db, "SELECT sum(unread) FROM notifications", [])?, 1);
    let empty = create_empty_thread(&mut db, "general", "Named")?;
    assert_eq!(order(&db)?[0]["id"], empty);
    enqueue(&mut db, "a", "next", "New", None, &[])?;
    assert_eq!(order(&db)?[0]["id"], "a");
    assert_eq!(claim(&mut db)?["id"], "c");
    interrupt(&db)?;
    stop_waiting(&db, "c", "c")?;
    push(&mut db, "b", "push", "Delivery")?;
    assert_eq!(order(&db)?[0]["id"], "b");
    finish(&mut db, "c", "c", "Late final")?;
    assert_eq!(order(&db)?[0]["id"], "c");
    let before = rows(&db, "SELECT id,activity_seq FROM chats ORDER BY id", [])?;
    finish(&mut db, "c", "c", "Late final")?;
    push(&mut db, "b", "push", "Delivery")?;
    enqueue(&mut db, "a", "next", "New", None, &[])?;
    assert!(enqueue(&mut db, "a", "failed", "Bad attachment", None, &["missing"]).is_err());
    rename(&mut db, "b", "Renamed")?;
    mark_read(&db, "b")?;
    init(&mut db)?;
    assert_eq!(
        rows(&db, "SELECT id,activity_seq FROM chats ORDER BY id", [])?,
        before
    );
    Ok(())
}

#[test]
fn message_times_upgrade_v7_without_backfill_and_preserve_first_commit() -> Result<()> {
    let mut db = empty()?;
    enqueue(&mut db, "old", "old", "Old question", Some("general"), &[])?;
    claim(&mut db)?;
    record_update(
        &mut db,
        "old",
        Some("old"),
        "old-update",
        "commentary",
        "Old note",
    )?;
    finish(&mut db, "old", "old", "Old reply")?;
    drop_message_times(&db)?;
    db.pragma_update(None, "user_version", 7)?;
    init(&mut db)?;
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM turns WHERE sent_at IS NOT NULL OR answered_at IS NOT NULL",
            []
        )?,
        0
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM turn_updates WHERE recorded_at IS NOT NULL",
            []
        )?,
        0
    );

    let (fresh, receipt) = enqueue(&mut db, "old", "new", "New question", None, &[])?;
    assert!(fresh);
    let sent_at = receipt["sent_at"].as_i64().ok_or(Error::Missing)?;
    assert!(sent_at > 0);
    claim(&mut db)?;
    admission(&db, "new", true)?;
    record_update(&mut db, "old", Some("new"), "note", "progress", "New note")?;
    let recorded_at: i64 = db.query_row(
        "SELECT recorded_at FROM turn_updates WHERE id='note'",
        [],
        |r| r.get(0),
    )?;
    assert!(recorded_at >= sent_at);
    // Let the clock advance so a retry that rewrites the time would fail this test.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    record_update(
        &mut db,
        "old",
        Some("new"),
        "note",
        "progress",
        "New note edited",
    )?;
    let (fresh, retry) = enqueue(&mut db, "old", "new", "New question", None, &[])?;
    assert!(!fresh);
    assert_eq!(retry["sent_at"].as_i64(), Some(sent_at));
    let update = rows(
        &db,
        "SELECT recorded_at,text FROM turn_updates WHERE id='note'",
        [],
    )?
    .pop()
    .ok_or(Error::Missing)?;
    assert_eq!(
        update,
        json!({"recorded_at":recorded_at,"text":"New note edited"})
    );
    interrupt(&db)?;
    stop_waiting(&db, "old", "new")?;
    finish(&mut db, "old", "new", "Late reply")?;
    push(&mut db, "old", "push", "Delivery")?;
    let times = |db: &Connection| {
        rows(
            db,
            "SELECT sent_at,answered_at,state FROM turns WHERE id IN ('new','push') ORDER BY rowid",
            [],
        )
    };
    let first = times(&db)?;
    assert_eq!(first[0]["sent_at"].as_i64(), Some(sent_at));
    assert_eq!(first[0]["state"], "released");
    assert!(first[0]["answered_at"].as_i64().ok_or(Error::Missing)? > recorded_at);
    assert!(first[1]["sent_at"].is_null());
    assert!(first[1]["answered_at"].as_i64().ok_or(Error::Missing)? > recorded_at);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    finish(&mut db, "old", "new", "Late reply")?;
    push(&mut db, "old", "push", "Delivery")?;
    assert_eq!(times(&db)?, first);
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM notifications WHERE request IN ('new','push')",
            []
        )?,
        2
    );
    Ok(())
}
