//! Operator invite commands. They need the onboarding schema the running Host installs.

use super::service_error;
use rothcold_agent::host_state::open_database;
use rothcold_host_store::onboarding::{Invite, MAX_INVITE_DAYS};
use std::io;

const DEFAULT_DAYS: i64 = 14;

pub(super) enum Command {
    Create(i64),
    List,
    Revoke(uuid::Uuid),
    Allowance(String, i32),
}

pub(super) fn parse(args: &[String]) -> Option<Command> {
    match args {
        [create] if create == "create" => Some(Command::Create(DEFAULT_DAYS)),
        [create, days] if create == "create" => days
            .parse()
            .ok()
            .filter(|days| (1..=MAX_INVITE_DAYS).contains(days))
            .map(Command::Create),
        [list] if list == "list" => Some(Command::List),
        [revoke, id] if revoke == "revoke" => uuid::Uuid::parse_str(id).ok().map(Command::Revoke),
        [allowance, username, count] if allowance == "allowance" => count
            .parse()
            .ok()
            .map(|count| Command::Allowance(username.clone(), count)),
        _ => None,
    }
}

pub(super) async fn run(dsn: String, command: Command) -> io::Result<()> {
    tokio::task::spawn_blocking(move || {
        let mut store = open_database(&dsn).map_err(service_error)?;
        match command {
            Command::Create(days) => {
                let created = store.operator_create_invite(days).map_err(service_error)?;
                // Only the code goes to stdout, so it can be piped.
                println!("{}", created.code);
                eprintln!(
                    "Invite {} expires {}. Share it as https://<site>/#invite={}",
                    created.invite.id,
                    utc(created.invite.expires_at),
                    created.code
                );
            }
            Command::List => {
                for entry in store.operator_invites().map_err(service_error)? {
                    println!(
                        "{}  ...{}  {}  {}  {}",
                        entry.invite.id,
                        entry.invite.hint,
                        utc(entry.invite.created_at),
                        status(&entry.invite),
                        entry.issuer.as_deref().unwrap_or("operator"),
                    );
                }
            }
            Command::Revoke(id) => store.operator_revoke_invite(id).map_err(service_error)?,
            Command::Allowance(username, count) => store
                .set_invite_allowance(&username, count)
                .map_err(service_error)?,
        }
        Ok(())
    })
    .await
    .map_err(|_| io::Error::other("Invite administration unavailable"))?
}

fn status(invite: &Invite) -> String {
    match invite.redeemed_at {
        Some(time) => format!("used {}", utc(time)),
        None => format!("expires {}", utc(invite.expires_at)),
    }
}

/// `YYYY-MM-DD HH:MMZ` from UTC Unix seconds.
fn utc(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let minutes = seconds.rem_euclid(86_400) / 60;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}Z",
        minutes / 60,
        minutes % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_formats_known_instants() {
        assert_eq!(utc(0), "1970-01-01 00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29 00:00Z");
        assert_eq!(utc(1_796_688_000 + 3_660), "2026-12-08 01:01Z");
    }

    #[test]
    fn parse_accepts_only_bounded_commands() {
        let args = |list: &[&str]| list.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
        assert!(matches!(
            parse(&args(&["create"])),
            Some(Command::Create(14))
        ));
        assert!(matches!(
            parse(&args(&["create", "90"])),
            Some(Command::Create(90))
        ));
        assert!(parse(&args(&["create", "0"])).is_none());
        assert!(parse(&args(&["create", "91"])).is_none());
        assert!(matches!(parse(&args(&["list"])), Some(Command::List)));
        assert!(parse(&args(&["revoke", "not-a-uuid"])).is_none());
        assert!(matches!(
            parse(&args(&["allowance", "alice", "5"])),
            Some(Command::Allowance(_, 5))
        ));
        assert!(parse(&args(&["allowance", "alice"])).is_none());
    }
}
