use crate::{
    host_onboarding::HostedOnboarding,
    noise::{self, Config, Service, identity},
};
use rothcold_agent::{
    host_bridge,
    host_state::{HostedError, HostedState, open_database},
    knowledge,
};
use rothcold_host_store::knowledge::{KeyOwner, parse_public_key};
use std::{
    env,
    ffi::OsString,
    io::{self, BufRead, IsTerminal},
    net::SocketAddr,
    os::fd::{AsFd, AsRawFd, BorrowedFd},
    path::{Path, PathBuf},
};
use tokio::net::TcpListener;

mod health;
mod invites;

const USAGE: &str = "Usage: rothcold-agent [noise-pin | health live|ready | knowledge snapshot|restore STAGING | create-account USERNAME | reset-password [USERNAME] | invite create [DAYS] | invite list | invite revoke ID | invite allowance USERNAME COUNT]";

const DATA_DIR: &str = "ROTHCOLD_HOST_DATA_DIR";
const DATABASE_URL: &str = "ROTHCOLD_HOST_DATABASE_URL";
const INTEGRATION_BIND: &str = "ROTHCOLD_HOST_INTEGRATION_BIND";
const INTEGRATION_HOST: &str = "ROTHCOLD_HOST_INTEGRATION_HOST";
const PAIRING: &str = "ROTHCOLD_HOST_AGENT_PAIRING";
const DELETION_LEDGER: &str = "ROTHCOLD_HOST_DELETION_LEDGER";
const KNOWLEDGE: &str = "ROTHCOLD_HOST_KNOWLEDGE";
const GIT_SOCKET: &str = "ROTHCOLD_HOST_GIT_SOCKET";
const GIT_URL: &str = "ROTHCOLD_HOST_GIT_URL";
const GIT_HOST_KEYS: &str = "ROTHCOLD_HOST_GIT_HOST_KEYS";
const MAX_PASSWORD: usize = 512;

pub(super) async fn run() -> io::Result<()> {
    let args: Vec<OsString> = env::args_os().skip(1).take(5).collect();
    match args.as_slice() {
        [] => {
            rothcold_host_store::multi::validate_config()?;
            serve().await
        }
        [command] if command == "noise-pin" => identity::print_pin(&data_dir()?),
        [command, kind] if command == "health" && (kind == "live" || kind == "ready") => {
            health::probe(&configured_data_dir()?, kind == "ready").await
        }
        [command, action, path] if command == "knowledge" && action == "snapshot" => {
            knowledge::backup::request(&data_dir()?, Path::new(path)).await
        }
        [command, action, path] if command == "knowledge" && action == "restore" => {
            restore_knowledge(Path::new(path)).await
        }
        [command, username] if command == "create-account" => {
            let name = username
                .to_str()
                .ok_or_else(|| io::Error::other("Invalid username"))?
                .to_owned();
            administer(AccountAdministration::Create(name)).await
        }
        [command] if command == "reset-password" => {
            administer(AccountAdministration::Reset(None)).await
        }
        [command, username] if command == "reset-password" => {
            let name = username
                .to_str()
                .ok_or_else(|| io::Error::other("Invalid username"))?
                .to_owned();
            administer(AccountAdministration::Reset(Some(name))).await
        }
        [command, rest @ ..] if command == "invite" => {
            let rest = rest
                .iter()
                .map(|arg| arg.to_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| io::Error::other("Invalid invite arguments"))?;
            let command = invites::parse(&rest).ok_or_else(|| io::Error::other(USAGE))?;
            invites::run(required(DATABASE_URL)?, command).await
        }
        _ => Err(io::Error::other(USAGE)),
    }
}

async fn restore_knowledge(staging: &Path) -> io::Result<()> {
    let dir = data_dir()?;
    let _workspace = identity::workspace_lock(&dir)?;
    let marker = dir.join(knowledge::backup::RESTORE_REQUIRED);
    let block = std::fs::File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&marker)?;
    block.sync_all()?;
    std::fs::File::open(&dir)?.sync_all()?;
    // Unlike first-time setup, a restore must never initialize a missing ledger.
    let ledger = PathBuf::from(required(DELETION_LEDGER)?);
    if !std::fs::symlink_metadata(&ledger)?.is_file() || !staging.is_absolute() {
        return Err(io::Error::other(
            "Restore requires a deletion ledger and absolute staging path",
        ));
    }
    let state = HostedState::open_for_restore(required(DATABASE_URL)?, dir.clone(), ledger)
        .await
        .map_err(service_error)?;
    knowledge::backup::restore(&state, &dir, staging).await?;
    std::fs::remove_file(marker)?;
    std::fs::File::open(dir)?.sync_all()
}

fn configured_data_dir() -> io::Result<PathBuf> {
    env::var_os(DATA_DIR)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other(format!("Set {DATA_DIR} to a dedicated private directory")))
}

fn data_dir() -> io::Result<PathBuf> {
    let dir = configured_data_dir()?;
    identity::check_dir(&dir)?;
    reject_selfhost_dir(&dir)?;
    Ok(dir)
}

fn reject_selfhost_dir(dir: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(dir.join("history.sqlite3")) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(_) => Err(io::Error::other(
            "Hosted mode requires a separate data directory",
        )),
    }
}

fn required(name: &str) -> io::Result<String> {
    env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| io::Error::other(format!("Set {name}")))
}

fn integration_bind(value: &str) -> io::Result<SocketAddr> {
    value
        .parse::<SocketAddr>()
        .ok()
        .filter(|addr| addr.ip().is_loopback() && addr.port() != 8766)
        .ok_or_else(|| io::Error::other("Hosted integration requires a dedicated loopback IP:port behind trusted HTTPS ingress"))
}

fn integration_authority(value: &str) -> io::Result<axum::http::uri::Authority> {
    value
        .parse()
        .ok()
        .filter(|_| noise::exact_authority(value))
        .ok_or_else(|| io::Error::other("Hosted integration requires an exact Host authority"))
}

fn pairing_origin(
    mode: Option<&str>,
    browser_origin: Option<&str>,
    integration_host: &axum::http::uri::Authority,
) -> io::Result<Option<String>> {
    match mode {
        None | Some("0") => Ok(None),
        Some("1") => {
            let origin = browser_origin.ok_or_else(|| {
                io::Error::other("Agent pairing requires a configured HTTPS browser Origin")
            })?;
            let authority = origin
                .strip_prefix("https://")
                .and_then(|value| integration_authority(value).ok())
                .ok_or_else(|| {
                    io::Error::other("Agent pairing requires a configured HTTPS browser Origin")
                })?;
            if authority
                .host()
                .eq_ignore_ascii_case(integration_host.host())
                && authority.port_u16().unwrap_or(443) == integration_host.port_u16().unwrap_or(443)
            {
                return Err(io::Error::other(
                    "Agent pairing requires a separate integration origin",
                ));
            }
            Ok(Some(origin.to_owned()))
        }
        _ => Err(io::Error::other(format!("Invalid {PAIRING}"))),
    }
}

fn optional(name: &str) -> io::Result<Option<String>> {
    match env::var(name) {
        Ok(value) if !value.is_empty() => Ok(Some(value)),
        Ok(_) | Err(env::VarError::NotPresent) => Ok(None),
        Err(_) => Err(io::Error::other(format!("Invalid {name}"))),
    }
}

/// Off unless `ROTHCOLD_HOST_KNOWLEDGE=1`. The knowledge base follows Agent pairing and needs
/// the private Git socket, the public clone address and the Git host keys.
fn knowledge_config(
    mode: Option<&str>,
    pairing: bool,
    socket: Option<&str>,
    url: Option<&str>,
    host_keys: Option<&str>,
) -> io::Result<Option<knowledge::runtime::Config>> {
    match mode {
        None | Some("0") => return Ok(None),
        Some("1") => (),
        _ => return Err(io::Error::other(format!("Invalid {KNOWLEDGE}"))),
    }
    if !pairing {
        return Err(io::Error::other(
            "The knowledge base requires ROTHCOLD_HOST_AGENT_PAIRING=1",
        ));
    }
    let socket = socket
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && path.as_os_str().len() <= 100)
        .ok_or_else(|| io::Error::other(format!("Set {GIT_SOCKET} to an absolute socket path")))?;
    let url = url
        .filter(|url| {
            url.strip_prefix("ssh://git@")
                .is_some_and(|authority| integration_authority(authority).is_ok())
        })
        .ok_or_else(|| io::Error::other(format!("Set {GIT_URL} to ssh://git@HOST[:PORT]")))?;
    let keys = host_keys
        .ok_or_else(|| {
            io::Error::other(format!("Set {GIT_HOST_KEYS} to the Git host public keys"))
        })?
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            parse_public_key(line, KeyOwner::User)
                .map_err(|_| io::Error::other(format!("Invalid public key in {GIT_HOST_KEYS}")))
        })
        .collect::<io::Result<Vec<_>>>()?;
    let authority = url.trim_start_matches("ssh://git@");
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if port != "22" => format!("[{host}]:{port}"),
        Some((host, _)) => host.to_owned(),
        None => authority.to_owned(),
    };
    let known_hosts = keys
        .iter()
        .map(|key| format!("{host} {}", key.openssh()))
        .collect();
    let host_keys = keys
        .iter()
        .map(|key| knowledge::runtime::HostKey {
            algorithm: key.algorithm.clone(),
            fingerprint: key.display_fingerprint(),
        })
        .collect::<Vec<_>>();
    if host_keys.is_empty() {
        return Err(io::Error::other(format!(
            "{GIT_HOST_KEYS} lists no host key"
        )));
    }
    Ok(Some(knowledge::runtime::Config {
        socket,
        clone_base: url.to_owned(),
        host_keys,
        known_hosts,
    }))
}

async fn serve() -> io::Result<()> {
    let health_enabled = health::enabled()?;
    let config = Config::load_hosted()?;
    let integration_bind = integration_bind(&required(INTEGRATION_BIND)?)?;
    let integration_host = integration_authority(&required(INTEGRATION_HOST)?)?;
    let trusted_peer_header = match env::var("ROTHCOLD_HOST_TRUST_CONNECTOR_IP") {
        Err(env::VarError::NotPresent) => false,
        Ok(value) if value == "0" => false,
        Ok(value) if value == "1" => true,
        _ => {
            return Err(io::Error::other(
                "ROTHCOLD_HOST_TRUST_CONNECTOR_IP must be 0 or 1",
            ));
        }
    };
    let pairing_mode = match env::var(PAIRING) {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(_) => return Err(io::Error::other(format!("Invalid {PAIRING}"))),
    };
    let pairing = pairing_origin(
        pairing_mode.as_deref(),
        config.browser.as_ref().map(|browser| browser.origin()),
        &integration_host,
    )?;
    if rothcold_host_store::multi::enabled() && pairing.is_none() {
        return Err(io::Error::other(
            "Hosted multi-agent mode requires an agent pairing origin",
        ));
    }
    let host_keys = match optional(GIT_HOST_KEYS)? {
        Some(path) => Some(std::fs::read_to_string(path)?),
        None => None,
    };
    let knowledge = knowledge_config(
        optional(KNOWLEDGE)?.as_deref(),
        pairing.is_some(),
        optional(GIT_SOCKET)?.as_deref(),
        optional(GIT_URL)?.as_deref(),
        host_keys.as_deref(),
    )?;
    // Unset: owners cannot delete their accounts, because a restore could bring them back.
    let deletion_ledger = env::var_os(DELETION_LEDGER)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let dsn = required(DATABASE_URL)?;
    let onboarding =
        HostedOnboarding::preflight(config.browser.as_ref().map(|browser| browser.origin()))?;
    let dir = data_dir()?;
    let _workspace = identity::workspace_lock(&dir)?;
    if dir.join(knowledge::backup::RESTORE_REQUIRED).try_exists()? {
        return Err(io::Error::other(
            "Complete the knowledge restore before starting the Host",
        ));
    }
    let identity = identity::load_required(&dir)?;
    let native = TcpListener::bind(config.native).await?;
    let integration = TcpListener::bind(integration_bind).await?;
    let ws = if let Some(config) = config.browser {
        Some((TcpListener::bind(config.addr).await?, config))
    } else {
        None
    };
    let health_listener = if health_enabled {
        Some(health::bind(&dir).await?)
    } else {
        None
    };
    let mut state = HostedState::open_with_pairing(dsn, dir.clone(), pairing, deletion_ledger)
        .await
        .map_err(service_error)?;
    let git = match knowledge {
        Some(config) => {
            let runtime = knowledge::runtime::Knowledge::new(dir.clone(), config.clone())
                .map_err(|_| io::Error::other("Knowledge base unavailable"))?;
            state
                .enable_knowledge(runtime)
                .await
                .map_err(service_error)?;
            let knowledge = state
                .knowledge()
                .cloned()
                .ok_or_else(|| io::Error::other("Knowledge base unavailable"))?;
            knowledge::runtime::clear_socket(&config.socket)?;
            let listener = tokio::net::UnixListener::bind(&config.socket)?;
            // The Git container reaches the socket through a shared group, never other users.
            std::fs::set_permissions(
                &config.socket,
                std::os::unix::fs::PermissionsExt::from_mode(0o660),
            )?;
            let service = knowledge::git::Service::new(
                knowledge::runtime::HostAuthority {
                    state: state.clone(),
                    knowledge,
                },
                config.socket.clone(),
                dir.join("knowledge-hooks"),
                env::current_exe()?,
            )?;
            Some((service, listener, config.socket))
        }
        None => None,
    };
    state
        .run(|host| host.recover_attachment_paths(noise::recover_hosted_paths))
        .await
        .map_err(service_error)?;
    let snapshot_listener = state
        .knowledge()
        .map(|_| knowledge::backup::bind(&dir))
        .transpose()?;
    let snapshots = knowledge::backup::serve(snapshot_listener, state.clone(), &dir);
    let probes = health::serve(health_listener, state.clone());
    let router = host_bridge::router(state.clone(), integration_host, trusted_peer_header);
    let service = Service::new_hosted(state, identity, onboarding);
    println!(
        "Mimir hosted native Noise listening on {}",
        native.local_addr()?
    );
    println!(
        "Mimir hosted integration listening on {}",
        integration.local_addr()?
    );
    if let Some((listener, _)) = &ws {
        println!(
            "Mimir hosted browser Noise listening on {}",
            listener.local_addr()?
        );
    }
    if let Some((_, _, socket)) = &git {
        println!("Mimir hosted Git entry listening on {}", socket.display());
    }
    let integration = async {
        axum::serve(
            integration,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
    };
    let browser = async {
        if let Some((listener, config)) = ws {
            service.clone().browser(listener, config).await
        } else {
            std::future::pending().await
        }
    };
    let git = async {
        match git {
            Some((service, listener, _)) => service.listen(listener).await,
            None => std::future::pending().await,
        }
    };
    tokio::try_join!(
        integration,
        browser,
        service.clone().native(native),
        probes,
        snapshots,
        git
    )?;
    Ok(())
}

fn service_error(error: HostedError) -> io::Error {
    io::Error::other(error)
}

enum AccountAdministration {
    Create(String),
    Reset(Option<String>),
}

async fn administer(command: AccountAdministration) -> io::Result<()> {
    let dsn = required(DATABASE_URL)?;
    tokio::task::spawn_blocking(move || {
        let input = io::stdin();
        let echo = input
            .is_terminal()
            .then(|| TerminalEcho::suppress(input.as_fd()))
            .transpose()?;
        if echo.is_some() {
            eprint!("Password: ");
            io::Write::flush(&mut io::stderr())?;
        }
        let password = read_password(input.lock());
        if let Some(echo) = echo {
            drop(echo);
            eprintln!();
        }
        let password = password?;
        let mut store = open_database(&dsn).map_err(service_error)?;
        match command {
            AccountAdministration::Create(username) => store.create_account(&username, &password),
            AccountAdministration::Reset(username) => {
                store.reset_account_password(username.as_deref(), &password)
            }
        }
        .map_err(service_error)
    })
    .await
    .map_err(|_| io::Error::other("Account administration unavailable"))?
}

fn read_password(input: impl BufRead) -> io::Result<String> {
    let mut password = String::new();
    input
        .take((MAX_PASSWORD + 2) as u64)
        .read_line(&mut password)
        .map_err(|_| io::Error::other("Unable to read a UTF-8 password from stdin"))?;
    if password.ends_with('\n') {
        password.pop();
        if password.ends_with('\r') {
            password.pop();
        }
    }
    if password.is_empty() || password.len() > MAX_PASSWORD {
        return Err(io::Error::other(
            "Read a password of at most 512 bytes from stdin",
        ));
    }
    Ok(password)
}

struct TerminalEcho<'a> {
    fd: BorrowedFd<'a>,
    original: libc::termios,
}

impl<'a> TerminalEcho<'a> {
    fn suppress(fd: BorrowedFd<'a>) -> io::Result<Self> {
        let mut original = std::mem::MaybeUninit::<libc::termios>::uninit();
        // `tcgetattr` initializes the value on success and does not retain the pointer.
        if unsafe { libc::tcgetattr(fd.as_raw_fd(), original.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let original = unsafe { original.assume_init() };
        let mut hidden = original;
        hidden.c_lflag &= !(libc::ECHO | libc::ECHONL);
        if unsafe { libc::tcsetattr(fd.as_raw_fd(), libc::TCSAFLUSH, &hidden) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { fd, original })
    }
}

impl Drop for TerminalEcho<'_> {
    fn drop(&mut self) {
        unsafe { libc::tcsetattr(self.fd.as_raw_fd(), libc::TCSANOW, &self.original) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integration_bind_is_dedicated_loopback_not_the_adapter_port() {
        assert!(integration_bind("127.0.0.1:0").is_ok());
        assert!(integration_bind("[::1]:18766").is_ok());
        for invalid in [
            "127.0.0.1:8766",
            "0.0.0.0:18766",
            "192.0.2.10:18766",
            "localhost:18766",
        ] {
            assert!(integration_bind(invalid).is_err());
        }
    }

    #[test]
    fn integration_host_is_an_exact_authority() {
        assert!(integration_authority("gateway.fixture.example:8443").is_ok());
        for invalid in [
            "https://gateway.fixture.example",
            "user@gateway.fixture.example",
            "gateway.fixture.example?query",
            "gateway.fixture.example/",
        ] {
            assert!(integration_authority(invalid).is_err());
        }
    }

    #[test]
    fn knowledge_is_off_by_default_and_requires_complete_configuration() -> io::Result<()> {
        const HOST_KEY: &str =
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFFfA0OACR+mi0OznVXPok57YjiINlBKfyEjvGkSP2cX host";
        let full = |mode| {
            knowledge_config(
                mode,
                true,
                Some("/run/mimir-git/git.sock"),
                Some("ssh://git@agent.example:2222"),
                Some(HOST_KEY),
            )
        };
        assert!(full(None)?.is_none());
        assert!(full(Some("0"))?.is_none());
        let config = full(Some("1"))?.ok_or_else(|| io::Error::other("expected configuration"))?;
        assert_eq!(config.clone_base, "ssh://git@agent.example:2222");
        assert_eq!(
            config.host_keys[0].fingerprint,
            "SHA256:mskTYBA3qUJMLx2Et5Oa0JbOrkfALm/wd/HJNlxALqk"
        );
        assert!(config.known_hosts[0].starts_with("[agent.example]:2222 ssh-ed25519 AAAAC3"));
        assert!(full(Some("yes")).is_err());
        assert!(
            knowledge_config(
                Some("1"),
                false,
                Some("/run/git.sock"),
                Some("ssh://git@agent.example:2222"),
                Some(HOST_KEY)
            )
            .is_err()
        );
        for url in [
            "https://agent.example",
            "ssh://agent.example:2222",
            "ssh://git@agent.example/path",
            "ssh://git@user@agent.example",
        ] {
            assert!(
                knowledge_config(
                    Some("1"),
                    true,
                    Some("/run/git.sock"),
                    Some(url),
                    Some(HOST_KEY)
                )
                .is_err(),
                "{url}"
            );
        }
        assert!(
            knowledge_config(
                Some("1"),
                true,
                Some("relative.sock"),
                Some("ssh://git@agent.example"),
                Some(HOST_KEY)
            )
            .is_err()
        );
        assert!(
            knowledge_config(
                Some("1"),
                true,
                Some("/run/git.sock"),
                Some("ssh://git@agent.example"),
                Some("")
            )
            .is_err()
        );
        assert!(
            knowledge_config(
                Some("1"),
                true,
                Some("/run/git.sock"),
                Some("ssh://git@agent.example"),
                Some("-----BEGIN OPENSSH PRIVATE KEY-----")
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn local_password_preserves_spaces_and_limits_input() -> io::Result<()> {
        assert_eq!(
            read_password(&b" synthetic secret \r\n"[..])?,
            " synthetic secret "
        );
        assert!(read_password(&b"\n"[..]).is_err());
        assert!(read_password(&b"\xff\n"[..]).is_err());
        let mut longest = vec![b'a'; MAX_PASSWORD];
        longest.extend(b"\r\n");
        assert_eq!(read_password(longest.as_slice())?.len(), MAX_PASSWORD);
        assert!(read_password([b'a'; MAX_PASSWORD + 1].as_slice()).is_err());
        Ok(())
    }
}
