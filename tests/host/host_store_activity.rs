use super::{NoTls, PASSWORD, PIN, Store, TestResult, USER, Uuid, database};
use rothcold_host_store::{DeviceScope, DirectoryCommand as D, DirectoryResult as Out, Enqueue};

// Retain page order here: only the device reorders threads, after collecting all pages.
fn activity(store: &mut Store, scope: &DeviceScope) -> TestResult<Vec<i64>> {
    store
        .threads(scope, true, 0, 20)?
        .into_iter()
        .map(|(_, t)| Ok(t.activity_seq.ok_or("missing activity")?.parse()?))
        .collect()
}

#[test]
fn migration_011_ranks_legacy_turns_late_finals_pushes_and_empty_threads() -> TestResult {
    let (config, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let scope = store.login_native(&PIN, USER, PASSWORD, "device")?.scope;
    let mut db = config.connect(NoTls)?;
    let mut tx = db.transaction()?;
    super::multi_agent::revert_012(&mut tx)?;
    tx.batch_execute(&format!(
        "SET LOCAL search_path TO rothcold_ws_{}, pg_temp;
         ALTER TABLE host_threads DROP COLUMN activity_seq;
         DELETE FROM rothcold_host.schema_version WHERE version=11",
        scope.account().as_uuid().simple()
    ))?;
    for name in [
        "empty first",
        "late",
        "waiting",
        "push",
        "empty after push",
        "new",
        "empty last",
    ] {
        tx.execute("INSERT INTO host_threads(id,channel,original_channel,title) VALUES($1,'general','general',$2)", &[&Uuid::new_v4(), &name])?;
    }
    for (title, origin, answer) in [
        ("late", "start", Some("late reply")),
        ("waiting", "start", None),
        ("push", "push", Some("push reply")),
        ("new", "start", None),
    ] {
        let state = if answer.is_some() {
            "answered"
        } else {
            "queued"
        };
        tx.execute(
            "INSERT INTO host_turns(id,chat,text,state,origin,answer,sent_at)
                    SELECT id,id,'',$2,$3,$4,NULL FROM host_threads WHERE title=$1",
            &[&title, &state, &origin, &answer],
        )?;
    }
    for title in ["push", "late"] {
        tx.execute("INSERT INTO host_inbox(request,preview) SELECT id,title FROM host_threads WHERE title=$1", &[&title])?;
    }
    tx.commit()?;
    store.migrate()?;
    store.migrate()?;
    // At anchor 3: the push, then the late final, then the empty thread created after the push.
    assert_eq!(activity(&mut store, &scope)?, [1, 4, 2, 3, 5, 6, 7]);
    let late = Uuid::parse_str(&store.threads(&scope, true, 0, 20)?[1].1.id)?;
    store.enqueue(
        &scope,
        Enqueue::Send { chat: late },
        Uuid::new_v4(),
        "next",
        &[],
    )?;
    assert_eq!(activity(&mut store, &scope)?, [1, 8, 2, 3, 5, 6, 7]);
    Ok(())
}

#[test]
fn activity_changes_only_on_commits_and_does_not_move_page_cursors() -> TestResult {
    let (_, mut store) = database()?;
    store.create_account(USER, PASSWORD)?;
    let scope = store.login_native(&PIN, USER, PASSWORD, "device")?.scope;
    let token = store.issue_integration(&scope)?;
    let handle = store.connect_integration(&token, false)?;
    let connector = store.authenticate_integration(&token, &handle)?;
    let start = || Enqueue::Start { channel: "general" };
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    store.enqueue(&scope, start(), first, "first", &[])?;
    let claim = store.claim(&connector)?.ok_or("no claim")?;
    store.admit(&connector, first, first, claim.claim_id, true)?;
    store.enqueue(&scope, start(), second, "second", &[])?;
    let Out::Thread(empty) = store.directory(
        &scope,
        D::CreateThread {
            channel: "general",
            title: "empty",
        },
    )?
    else {
        return Err("no named thread".into());
    };
    assert!(empty.activity_seq.is_none());
    assert_eq!(activity(&mut store, &scope)?, [1, 2, 3]);
    let page = store.threads(&scope, false, 0, 1)?;
    assert_eq!(page[0].1.id, first.to_string());

    let send = Uuid::new_v4();
    let target = || Enqueue::Send { chat: second };
    store.enqueue(&scope, target(), send, "again", &[])?;
    assert_eq!(activity(&mut store, &scope)?, [1, 4, 3]);
    let replacement = store.connect_integration(&token, false)?;
    store.release_turn(&scope, first, first)?;
    let current = store.authenticate_integration(&token, &replacement)?;
    let push = Uuid::new_v4();
    assert!(store.push(&current, second, push, "push")?);
    assert!(store.final_claim(&token, &handle, first, first, "late")?);
    assert_eq!(activity(&mut store, &scope)?, [6, 5, 3]);
    let rest = store.threads(&scope, false, page[0].0, 10)?;
    assert_eq!(rest.len(), 2);
    assert_eq!(rest[0].1.id, second.to_string());
    assert_eq!(rest[1].1.id, empty.id);
    let Out::Listed { threads, .. } = store.directory(
        &scope,
        D::List {
            include_archived: false,
            after: 0,
            limit: 10,
        },
    )?
    else {
        return Err("no listing".into());
    };
    assert!(threads.iter().all(|(_, t)| t.activity_seq.is_none()));
    let Out::ThreadPage(threads) = store.directory(
        &scope,
        D::ListThreads {
            category_id: "general",
            after: 0,
        },
    )?
    else {
        return Err("no thread page".into());
    };
    assert!(threads.iter().all(|(_, t)| t.activity_seq.is_none()));

    assert!(!store.enqueue(&scope, start(), first, "first", &[])?.fresh);
    assert!(!store.enqueue(&scope, target(), send, "again", &[])?.fresh);
    assert!(!store.push(&current, second, push, "push")?);
    assert!(!store.final_claim(&token, &handle, first, first, "late")?);
    store.directory(
        &scope,
        D::RenameThread {
            id: second,
            title: "renamed",
        },
    )?;
    store.directory(
        &scope,
        D::ArchiveThread {
            id: first,
            archived: true,
        },
    )?;
    assert_eq!(activity(&mut store, &scope)?, [6, 5, 3]);

    let newest = store.inbox(&scope, 0, 1)?;
    assert_eq!(newest[0].1.request, first.to_string());
    let next = Uuid::new_v4();
    assert!(store.push(&current, second, next, "new push")?);
    let older = store.inbox(&scope, newest[0].0, 10)?;
    assert_eq!(older.len(), 1);
    assert_eq!(older[0].1.request, push.to_string());
    assert!(store.inbox(&scope, older[0].0, 10)?.is_empty());
    let all = store.inbox(&scope, 0, 10)?;
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].1.request, next.to_string());
    assert!(all.iter().all(|(_, n)| n.unread));
    Ok(())
}
