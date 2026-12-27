use super::*;

#[test]
fn command_names_reject_arguments_paths_and_oversized_catalogs() -> Result<()> {
    let names = command_names(vec!["skill-1".into(), "model".into(), "model".into()])?;
    assert_eq!(names, ["model", "skill-1"]);
    for invalid in ["", "model x", "/model", "../file", "help\n", "Model"] {
        assert!(command_names(vec!["ok".into(), invalid.into()]).is_err());
    }
    assert!(command_names(vec!["a".repeat(65)]).is_err());
    assert!(command_names(vec!["a".into(); 385]).is_err());
    Ok(())
}

#[test]
#[ignore = "requires disposable PostgreSQL 17 socket"]
fn bio_refresh_coalesces_and_protects_manual_edits()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    use crate::multi::{
        db,
        import::{LegacyAgent, import_agent},
        postgres::Workspace,
    };
    use postgres::{Config, NoTls};
    use rothcold_noise_protocol::v1::multi_agent::{BIO_INTERVAL, Profile};

    let socket =
        std::env::var_os("ROTHCOLD_HOST_TEST_PG_SOCKET").ok_or("missing disposable test socket")?;
    let mut client = Config::new()
        .host_path(socket)
        .user("postgres")
        .dbname("postgres")
        .connect(NoTls)?;
    let mut tx = client.transaction()?;
    tx.batch_execute("CREATE TEMP TABLE fixture (id int); SET LOCAL search_path=pg_temp;")?;
    tx.batch_execute(db::SCHEMA)?;
    let db = &mut Workspace::new(&mut tx, None);
    let who = import_agent(
        db,
        LegacyAgent {
            display_name: "Atlas".into(),
            avatar: None,
            bound: true,
        },
    )?;
    let mut original = agent(db, &who)?;
    original.features.push(Feature::Bio);
    save_agent(db, &original)?;
    let claim = |db: &mut Workspace<'_, '_>, a: &Agent, time| match job(db, a, time)? {
        Some(runtime::Answer::Bio { job }) => Ok(job),
        _ => Err(Error::Missing),
    };
    let first = claim(db, &original, 1)?;
    bio::refresh(db, &original, 2)?;
    assert!(job(db, &original, 3)?.is_none());
    bio::complete(db, &original, &first, "Generated".into(), 4)?;
    let generated = agent(db, &who)?;
    assert_eq!(generated.about, "Generated");
    assert!(job(db, &generated, 3 + BIO_INTERVAL)?.is_none());
    let now = 4 + BIO_INTERVAL;
    let running = claim(db, &generated, now)?;
    let profile = |about: &str| Profile {
        username: original.username.clone(),
        display_name: original.display_name.clone(),
        avatar: None,
        about: about.into(),
    };
    bio::edit(db, generated, profile("Mine"), None)?;
    let manual = agent(db, &who)?;
    assert!(bio::complete(db, &manual, &running, "Stale".into(), now + 1).is_err());
    bio::refresh(db, &manual, now + 2)?;
    let current = claim(db, &manual, now + 3)?;
    bio::complete(db, &manual, &current, "Suggestion".into(), now + 4)?;
    let protected = agent(db, &who)?;
    assert_eq!(protected.about, "Mine");
    let suggestion = protected.suggestion.clone().ok_or(Error::Missing)?;
    assert_eq!(suggestion.about, "Suggestion");
    assert!(bio::dismiss(db, protected.clone(), "wrong").is_err());
    bio::edit(
        db,
        protected,
        profile(&suggestion.about),
        Some(&suggestion.id),
    )?;
    let adopted = agent(db, &who)?;
    assert!(adopted.manual && adopted.suggestion.is_none());
    assert_eq!(adopted.about, "Suggestion");
    let overdue = claim(db, &adopted, 10 * BIO_INTERVAL)?;
    assert!(job(db, &adopted, 10 * BIO_INTERVAL + 1)?.is_none());
    assert!(
        bio::complete(
            db,
            &adopted,
            &overdue,
            "Expired".into(),
            10 * BIO_INTERVAL + 120
        )
        .is_err()
    );
    // Simulate an imported bio whose provenance is unknown. Both the first
    // scheduled refresh and an explicit refresh must remain suggestions.
    db.execute(
        "UPDATE ma_agents SET payload=(payload::jsonb - 'manual')::text, bio_due=0",
        &[],
    )?;
    crate::multi::import::recover_bios(db)?;
    crate::multi::import::recover_bios(db)?;
    for (time, text) in [
        (11 * BIO_INTERVAL, "Periodic"),
        (11 * BIO_INTERVAL + 5, "Requested"),
    ] {
        let current = agent(db, &who)?;
        if text == "Requested" {
            bio::refresh(db, &current, time)?;
        }
        let job = claim(db, &current, time)?;
        bio::complete(db, &current, &job, text.into(), time + 1)?;
        let after = agent(db, &who)?;
        assert!(after.manual);
        assert_eq!(after.about, adopted.about);
        assert_eq!(after.suggestion.ok_or(Error::Missing)?.about, text);
    }
    tx.rollback()?;
    Ok(())
}
