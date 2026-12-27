use super::super::validate_profile;
use super::{Agent, Db, Error, Feature, Result, id, next, routable, runtime, save_agent};
use rothcold_noise_protocol::v1::multi_agent::{BIO_INTERVAL, Profile, Suggestion};

const JOB_TIMEOUT: i64 = 120;

fn check_suggestion(agent: &Agent, expected: &str) -> Result<()> {
    if agent.suggestion.as_ref().is_some_and(|s| s.id == expected) {
        Ok(())
    } else {
        Err(Error::Conflict("Bio suggestion changed"))
    }
}

pub(super) fn edit(
    db: &mut impl Db,
    mut agent: Agent,
    profile: Profile,
    suggestion: Option<&str>,
) -> Result<()> {
    validate_profile(&profile)?;
    if let Some(expected) = suggestion {
        check_suggestion(&agent, expected)?;
    }
    if profile.avatar != agent.avatar
        && let Some(avatar) = &profile.avatar
    {
        db.check_avatar(avatar)?;
    }
    agent.manual |= profile.about != agent.about || suggestion.is_some();
    agent.username = profile.username;
    agent.display_name = profile.display_name;
    agent.avatar = profile.avatar;
    agent.about = profile.about;
    save_profile(db, agent)
}

pub(super) fn dismiss(db: &mut impl Db, agent: Agent, expected: &str) -> Result<()> {
    check_suggestion(&agent, expected)?;
    save_profile(db, agent)
}

fn save_profile(db: &mut impl Db, mut agent: Agent) -> Result<()> {
    agent.suggestion = None;
    agent.revision = next(db)?;
    db.execute(
        "UPDATE ma_agents SET bio_job=NULL, bio_base=NULL, bio_start=NULL WHERE id=?",
        &[&agent.id],
    )?;
    save_agent(db, &agent)
}

fn available(agent: &Agent) -> bool {
    routable(agent) && agent.features.contains(&Feature::Bio)
}

fn baseline(agent: &Agent) -> String {
    format!("{}:{}", agent.generation, agent.revision)
}

pub(super) fn refresh(db: &mut impl Db, agent: &Agent, now: i64) -> Result<()> {
    if !available(agent) {
        return Err(Error::Conflict("Bio refresh is unavailable"));
    }
    // A manual request shares a pending or running periodic job.
    db.execute(
        "UPDATE ma_agents SET bio_due=CAST(? AS BIGINT) WHERE id=? AND
         (bio_job IS NULL OR bio_start<=CAST(? AS BIGINT) OR bio_base<>?)",
        &[
            &now.to_string(),
            &agent.id,
            &now.saturating_sub(JOB_TIMEOUT).to_string(),
            &baseline(agent),
        ],
    )?;
    Ok(())
}

pub(super) fn claim(db: &mut impl Db, agent: &Agent, now: i64) -> Result<Option<runtime::Answer>> {
    if !available(agent) {
        return Ok(None);
    }
    // Schedule from this poll, not the previous due date: never replay missed
    // intervals, even if the runtime disappears before returning a result.
    let job = id()?;
    let clock = now.to_string();
    let changed = db.execute(
        "UPDATE ma_agents SET bio_job=?, bio_base=?, bio_start=CAST(? AS BIGINT), bio_due=CAST(? AS BIGINT)
         WHERE id=? AND generation=? AND COALESCE(bio_due, 0)<=CAST(? AS BIGINT)",
        &[&job, &baseline(agent), &clock, &now.saturating_add(BIO_INTERVAL).to_string(), &agent.id, &agent.generation, &clock],
    )?;
    Ok((changed == 1).then_some(runtime::Answer::Bio { job }))
}

pub(super) fn complete(
    db: &mut impl Db,
    agent: &Agent,
    job: &str,
    about: String,
    now: i64,
) -> Result<()> {
    if about.trim().is_empty() {
        return Err(Error::Invalid("Empty agent bio"));
    }
    let profile = Profile {
        username: agent.username.clone(),
        display_name: agent.display_name.clone(),
        avatar: agent.avatar.clone(),
        about,
    };
    validate_profile(&profile)?;
    let changed = db.execute(
        "UPDATE ma_agents SET bio_job=NULL, bio_base=NULL, bio_start=NULL, bio_due=CAST(? AS BIGINT)
         WHERE id=? AND generation=? AND bio_job=? AND bio_base=? AND bio_start>CAST(? AS BIGINT)",
        &[&now.saturating_add(BIO_INTERVAL).to_string(), &agent.id, &agent.generation, job, &baseline(agent), &now.saturating_sub(JOB_TIMEOUT).to_string()],
    )?;
    if changed != 1 {
        return Err(Error::Conflict("Bio job expired or profile changed"));
    }
    let mut updated = agent.clone();
    if updated.manual {
        updated.suggestion = Some(Suggestion {
            id: id()?,
            about: profile.about,
        });
    } else {
        updated.about = profile.about;
    }
    updated.revision = next(db)?;
    save_agent(db, &updated)
}
