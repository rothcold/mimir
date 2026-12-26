use super::{Failure, Link, LinkResult, host_transfer::Transfers};
use crate::{
    Error, S, UNAUTHORIZED,
    host_onboarding::{GuestOutcome, HostedOnboarding},
};
use rothcold_agent::host_state::{HostedError, HostedState, HostedStore};
use rothcold_host_store::{
    BrowserProof, DeviceScope, DirectoryCommand, DirectoryResult, Enqueue, HistoryChanges,
    ProfileSyncStart, WindowTurn as StoredTurn,
};
use rothcold_noise_protocol::{
    Key,
    v1::{
        self, AgentPairPlatform, Capability, Cursor, LatestHistoryPage, Message, Outcome, Page,
        Record, Request, TurnUpdate, WindowTurn,
    },
};
use std::{sync::Arc, time::Duration};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

struct DeviceSession {
    id: String,
    scope: Arc<DeviceScope>,
}

impl From<HostedError> for Error {
    fn from(error: HostedError) -> Self {
        match error {
            HostedError::Unauthorized => UNAUTHORIZED,
            HostedError::Invalid(message) => Self(S::BAD_REQUEST, message),
            HostedError::Missing => Self(S::NOT_FOUND, "Workspace record not found"),
            HostedError::Conflict(message) => Self(S::CONFLICT, message),
            HostedError::Limit => Self(S::PAYLOAD_TOO_LARGE, "Workspace limit exceeded"),
            HostedError::RateLimited => Self(S::TOO_MANY_REQUESTS, "Try again later"),
            HostedError::Storage => Self(S::INTERNAL_SERVER_ERROR, "Workspace unavailable"),
        }
    }
}

pub(super) async fn serve(
    host: &HostedState,
    transfers: &Transfers,
    onboarding: Option<&HostedOnboarding>,
    link: &mut Link,
    pin: Key,
    binding: Key,
) -> LinkResult<()> {
    let browser = link.pipe.browser();
    let mut device = None;
    loop {
        let Record::Control(request) = link.receive().await? else {
            return Err(Failure::Close);
        };
        let outcome = match request {
            Request::Status => {
                let mut capabilities = vec![
                    Capability::HostedAccountV1,
                    Capability::HermesIntegrationV1,
                    Capability::HistoryWindowV1,
                    Capability::ChangePasswordV1,
                    Capability::SetPasswordV1,
                    Capability::HostedAccountMetadataV1,
                ];
                let multi = rothcold_host_store::multi::enabled();
                if multi {
                    capabilities.retain(|c| {
                        !matches!(
                            c,
                            Capability::HermesIntegrationV1 | Capability::HistoryWindowV1
                        )
                    });
                    capabilities.push(Capability::MultiAgentV1);
                }
                if host.account_deletion() {
                    capabilities.push(Capability::DeleteAccountV1);
                }
                if !multi && host.pairing_origin().is_some() {
                    capabilities.push(Capability::AgentPairingV1);
                }
                if host.knowledge().is_some() {
                    capabilities.push(Capability::KnowledgeBaseV1);
                }
                if let Some(onboarding) = onboarding {
                    capabilities.push(Capability::HostedRegistrationV1);
                    capabilities.push(Capability::PasswordRecoveryV1);
                    if onboarding.email_only() {
                        capabilities.push(Capability::HostedEmailOnlyV1);
                    }
                    if onboarding.invites() {
                        capabilities.push(Capability::HostedInvitesV1);
                    }
                }
                Ok(Outcome::Status {
                    service: "rothcold-agent".into(),
                    version: v1::VERSION,
                    capabilities,
                })
            }
            request if HostedOnboarding::guest_request(&request) => {
                match (onboarding, device.is_none()) {
                    (Some(onboarding), true) => onboarding
                        .guest(host, request, pin, binding, browser)
                        .await
                        .map(|result| match result {
                            GuestOutcome::Unauthenticated(outcome) => outcome,
                            GuestOutcome::Enrolled {
                                outcome,
                                device_id,
                                scope,
                            } => {
                                device = Some(Arc::new(DeviceSession {
                                    id: device_id,
                                    scope: Arc::new(scope),
                                }));
                                outcome
                            }
                        }),
                    _ => Err(HostedError::Unauthorized),
                }
            }
            Request::LoginNativePassword { .. }
            | Request::ResumeNative { .. }
            | Request::RegisterBrowserPassword { .. }
            | Request::ResumeBrowser { .. }
                if device.is_none() =>
            {
                host.run(move |host| authenticate(host.store(), request, browser, pin, binding))
                    .await
                    .map(|(session, outcome)| {
                        device = Some(Arc::new(session));
                        outcome
                    })
            }
            request => {
                let Some(session) = device.clone() else {
                    link.error(UNAUTHORIZED).await?;
                    continue;
                };
                if let Err(error) = super::multi::check(&request) {
                    link.error(error.into()).await?;
                    continue;
                }
                let is_logout = matches!(request, Request::Logout);
                let outcome = match request {
                    Request::AccountEmail => {
                        HostedOnboarding::read_account(host, session.scope.clone()).await
                    }
                    request if HostedOnboarding::binding_request(&request) => match onboarding {
                        Some(onboarding) => {
                            onboarding
                                .account(host, request, pin, session.scope.clone())
                                .await
                        }
                        None => Err(HostedError::Unauthorized),
                    },
                    request if HostedOnboarding::invite_request(&request) => match onboarding {
                        Some(onboarding) => {
                            onboarding
                                .invite(host, request, session.scope.clone())
                                .await
                        }
                        None => Err(HostedError::Unauthorized),
                    },
                    Request::SyncProfile { backend } => sync_profile(host, session, backend).await,
                    request
                        if super::knowledge::is_request(&request) && host.knowledge().is_some() =>
                    {
                        let knowledge = host.knowledge().cloned().ok_or(Failure::Close)?;
                        super::knowledge::handle(
                            host,
                            &knowledge,
                            session.scope.clone(),
                            link,
                            request,
                        )
                        .await?;
                        continue;
                    }
                    request @ Request::Upload { .. } => {
                        let result = transfers
                            .upload(host, session.scope.clone(), link, request)
                            .await;
                        link.transfer_result(result).await?;
                        continue;
                    }
                    Request::Download { id } => {
                        if let (Some(knowledge), Ok(text)) = (host.knowledge(), uuid(&id))
                            && let Some(result) =
                                super::knowledge::download(knowledge, &session.scope, link, text)
                                    .await
                        {
                            link.transfer_result(result).await?;
                            continue;
                        }
                        let result = transfers
                            .download(host, session.scope.clone(), link, id)
                            .await;
                        link.transfer_result(result).await?;
                        continue;
                    }
                    request => host.run(move |host| execute(host, &session, request)).await,
                };
                if is_logout && outcome.is_ok()
                    || matches!(
                        &outcome,
                        Ok(Outcome::Revoked { current: true }
                            | Outcome::PasswordChanged
                            | Outcome::AccountDeleted)
                    )
                {
                    device = None;
                }
                outcome
            }
        };
        match outcome {
            Ok(outcome) => link.outcome(outcome).await?,
            Err(error) => link.error(error.into()).await?,
        }
    }
}

async fn sync_profile(
    host: &HostedState,
    session: Arc<DeviceSession>,
    backend: Option<String>,
) -> rothcold_host_store::Result<Outcome> {
    let requester = session.clone();
    let start = host
        .run(move |host| {
            host.store()
                .request_profile_sync(&requester.scope, backend.as_deref())
        })
        .await?;
    let profile = match start {
        ProfileSyncStart::Ready(profile) => profile,
        ProfileSyncStart::Waiting { id, .. } => timeout(Duration::from_secs(4), async {
            loop {
                sleep(Duration::from_millis(100)).await;
                let session = session.clone();
                if let Some(profile) = host
                    .run(move |host| host.store().finish_profile_sync(&session.scope, id))
                    .await?
                {
                    return Ok::<_, HostedError>(profile);
                }
            }
        })
        .await
        .map_err(|_| HostedError::Storage)??,
    };
    Ok(Outcome::Profile { profile })
}

fn authenticate(
    store: &mut rothcold_host_store::Store,
    request: Request,
    browser: bool,
    pin: Key,
    binding: Key,
) -> rothcold_host_store::Result<(DeviceSession, Outcome)> {
    let (device, scope) = match request {
        Request::LoginNativePassword {
            pin: requested,
            username,
            password,
            name,
        } if !browser && pin == requested => {
            let login = store.login_native(&pin, &username, &password, &name)?;
            return Ok((
                DeviceSession {
                    id: login.device.id.clone(),
                    scope: Arc::new(login.scope),
                },
                Outcome::NativeLogin {
                    pin,
                    credential: login.credential,
                    device: login.device,
                },
            ));
        }
        Request::ResumeNative {
            pin: requested,
            credential,
        } if !browser && pin == requested => store.resume_native(&pin, &credential)?,
        Request::RegisterBrowserPassword {
            pin: requested,
            username,
            password,
            name,
            public_key,
            signature,
        } if browser && pin == requested => store.register_browser(
            BrowserProof {
                pin: &pin,
                binding: &binding,
                public_key: &public_key,
                signature: &signature,
            },
            &username,
            &password,
            &name,
        )?,
        Request::ResumeBrowser {
            pin: requested,
            id,
            public_key,
            signature,
        } if browser && pin == requested => store.resume_browser(
            BrowserProof {
                pin: &pin,
                binding: &binding,
                public_key: &public_key,
                signature: &signature,
            },
            uuid(&id).map_err(|_| HostedError::Unauthorized)?,
        )?,
        _ => return Err(HostedError::Unauthorized),
    };
    Ok((
        DeviceSession {
            id: device.id.clone(),
            scope: Arc::new(scope),
        },
        Outcome::Device { device },
    ))
}

const PAGE_SIZE: u16 = 16;

fn cursor(after: Option<Cursor>) -> i64 {
    after.map_or(0, Cursor::rowid)
}

fn page<T>(mut rows: Vec<(i64, T)>, count: u16) -> Page<T> {
    let count = usize::from(count);
    let next = if rows.len() > count {
        rows.truncate(count);
        rows.last().map(|(seq, _)| Cursor::from_rowid(*seq))
    } else {
        None
    };
    Page {
        items: rows.into_iter().map(|(_, item)| item).collect(),
        next,
    }
}

pub(super) fn uuid(id: &str) -> rothcold_host_store::Result<Uuid> {
    Uuid::parse_str(id)
        .ok()
        .filter(|uid| uid.to_string() == id)
        .ok_or(HostedError::Invalid("Invalid workspace identifier"))
}

fn window(turn: StoredTurn) -> rothcold_host_store::Result<WindowTurn> {
    Ok(WindowTurn {
        turn: turn.turn,
        order_seq: turn
            .order_seq
            .try_into()
            .map_err(|_| HostedError::Storage)?,
        has_updates: turn.has_updates,
    })
}

fn enqueue(
    store: &mut rothcold_host_store::Store,
    scope: &DeviceScope,
    target: Enqueue<'_>,
    message: Message,
) -> rothcold_host_store::Result<rothcold_host_store::Receipt> {
    let id = uuid(&message.id)?;
    let attachments = message
        .attachments
        .iter()
        .map(|id| uuid(id))
        .collect::<rothcold_host_store::Result<Vec<_>>>()?;
    store.enqueue(scope, target, id, &message.text, &attachments)
}

fn turn_updates(
    host: &mut HostedStore,
    scope: &DeviceScope,
    chat: Uuid,
    turn: Uuid,
    after: i64,
) -> rothcold_host_store::Result<Page<TurnUpdate>> {
    let mut result = page(host.store().turn_updates(scope, chat, turn, after, 2)?, 1);
    if !result.items.is_empty() {
        let live = host.live_approvals(scope, chat, turn)?;
        for update in &mut result.items {
            if let Some(card) = live.iter().find(|card| card.id == update.id) {
                update.choices.clone_from(&card.choices);
            }
        }
    }
    Ok(result)
}

fn execute(
    host: &mut HostedStore,
    session: &DeviceSession,
    request: Request,
) -> rothcold_host_store::Result<Outcome> {
    use DirectoryCommand as Command;
    use DirectoryResult::{Category, Thread};

    let scope = &session.scope;
    let store = host.store();
    let outcome = match request {
        Request::MultiAgent { command } => super::multi::hosted(store, scope, *command)?,
        Request::Me => Outcome::Device {
            device: store.check_device(scope)?,
        },
        Request::ChangePassword {
            current_password,
            new_password,
        } => {
            store.change_password(scope, current_password.as_str(), new_password.as_str())?;
            Outcome::PasswordChanged
        }
        Request::SetPassword { new_password } => {
            store.set_password(scope, new_password.as_str())?;
            Outcome::PasswordSet
        }
        Request::DeleteAccount { password } => {
            host.delete_account(scope, password.as_str())?;
            Outcome::AccountDeleted
        }
        Request::Logout => {
            store.logout(scope)?;
            Outcome::Ok
        }
        Request::Devices { after } => Outcome::Devices {
            current: session.id.clone(),
            page: page(
                store.devices(scope, cursor(after), PAGE_SIZE + 1)?,
                PAGE_SIZE,
            ),
        },
        Request::RevokeDevice { id } => {
            store.revoke_device(scope, uuid(&id)?)?;
            Outcome::Revoked {
                current: id == session.id,
            }
        }
        Request::IntegrationStatus => {
            let status = store.integration_status(scope)?;
            Outcome::IntegrationStatus {
                bound: status.bound,
                last_seen: status.last_seen,
            }
        }
        Request::IssueIntegration => Outcome::IntegrationIssued {
            token: host.issue_integration(scope)?,
        },
        Request::RevokeIntegration => {
            host.revoke_integration(scope)?;
            Outcome::Ok
        }
        Request::AgentPairPreview { user_code } => {
            let preview = store.pair_preview(scope, &user_code)?;
            Outcome::AgentPairPreview {
                instance_name: preview.instance_name,
                platform: AgentPairPlatform::Hermes,
                user_code,
                expires_at: preview.expires_at,
                workspace: preview.workspace,
                replacing: preview.replacing,
                generation: preview.generation,
            }
        }
        Request::AgentPairDecide {
            user_code,
            generation,
            decision,
            library,
        } => {
            // The store requires a library choice exactly when the knowledge base is on.
            store.pair_decide_with_library(
                scope,
                &user_code,
                &generation,
                decision,
                library.as_ref(),
            )?;
            Outcome::Ok
        }
        Request::AgentPairProgress { user_code } => Outcome::AgentPairProgress {
            status: store.pair_progress(scope, &user_code)?,
        },
        Request::AgentPairCancel { user_code } => {
            store.pair_cancel(scope, &user_code)?;
            Outcome::Ok
        }
        Request::AgentConnection {} => {
            let connection = store.agent_connection(scope)?;
            Outcome::AgentConnection {
                generation: connection.generation,
                bound: connection.bound,
                instance_name: connection.instance_name,
                last_seen: connection.last_seen,
                presence: Some(connection.presence),
                source_ip: connection.source_ip,
            }
        }
        Request::AgentDisconnect { generation } => {
            host.agent_disconnect(scope, &generation)?;
            Outcome::Ok
        }
        Request::SlashCatalog => Outcome::SlashCatalog {
            catalog: host.slash_catalog(scope)?,
        },
        Request::Profile => Outcome::Profile {
            profile: store.profile(scope)?,
        },
        Request::ProfileBackends { after } => Outcome::ProfileBackends {
            page: page(
                store.profile_backends(scope, cursor(after), PAGE_SIZE + 1)?,
                PAGE_SIZE,
            ),
        },
        Request::UpdateProfile { owner, agent } => Outcome::Profile {
            profile: store.update_profile(scope, owner, agent)?,
        },
        Request::Categories {
            include_archived,
            after,
        } => Outcome::Categories {
            page: page(
                store.categories(scope, include_archived, cursor(after), PAGE_SIZE + 1)?,
                PAGE_SIZE,
            ),
        },
        Request::Threads {
            include_archived,
            after,
        } => Outcome::Threads {
            page: page(
                store.threads(scope, include_archived, cursor(after), PAGE_SIZE + 1)?,
                PAGE_SIZE,
            ),
        },
        Request::CreateCategory { name } => {
            let Category(category) =
                store.directory(scope, Command::CreateCategory { name: &name })?
            else {
                return Err(HostedError::Storage);
            };
            Outcome::CategoryCreated { id: category.id }
        }
        Request::RenameCategory { id, name } => {
            let Category(category) = store.directory(
                scope,
                Command::RenameCategory {
                    id: &id,
                    name: &name,
                },
            )?
            else {
                return Err(HostedError::Storage);
            };
            Outcome::CategoryRenamed {
                name: category.name,
            }
        }
        Request::ArchiveCategory { id, archived } => {
            let Category(category) =
                store.directory(scope, Command::ArchiveCategory { id: &id, archived })?
            else {
                return Err(HostedError::Storage);
            };
            Outcome::Archived {
                archived: category.archived,
            }
        }
        Request::StartThread { channel, message } => {
            let receipt = enqueue(store, scope, Enqueue::Start { channel: &channel }, message)?;
            Outcome::ThreadStarted {
                id: receipt.chat.to_string(),
                title: receipt.title,
                channel: receipt.channel,
                fresh: receipt.fresh,
                sent_at: receipt.sent_at,
            }
        }
        Request::RenameThread { id, title } => {
            let Thread(thread) = store.directory(
                scope,
                Command::RenameThread {
                    id: uuid(&id)?,
                    title: &title,
                },
            )?
            else {
                return Err(HostedError::Storage);
            };
            Outcome::ThreadRenamed {
                title: thread.title,
            }
        }
        Request::MoveThread { id, channel } => {
            let Thread(thread) = store.directory(
                scope,
                Command::MoveThread {
                    id: uuid(&id)?,
                    channel: &channel,
                },
            )?
            else {
                return Err(HostedError::Storage);
            };
            Outcome::ThreadMoved {
                id: thread.id,
                channel: thread.channel,
            }
        }
        Request::ArchiveThread { id, archived } => {
            let Thread(thread) = store.directory(
                scope,
                Command::ArchiveThread {
                    id: uuid(&id)?,
                    archived,
                },
            )?
            else {
                return Err(HostedError::Storage);
            };
            Outcome::Archived {
                archived: thread.archived,
            }
        }
        Request::History { chat, after } => Outcome::History {
            page: page(store.history(scope, uuid(&chat)?, cursor(after))?, 1),
        },
        Request::LatestHistory { chat, older } => {
            let page =
                store.latest_history(scope, uuid(&chat)?, older.as_ref().map(AsRef::as_ref))?;
            Outcome::LatestHistory {
                page: LatestHistoryPage {
                    items: page
                        .items
                        .into_iter()
                        .map(window)
                        .collect::<rothcold_host_store::Result<_>>()?,
                    older: page.older.map(Into::into),
                    since: page.since.into(),
                },
            }
        }
        Request::HistoryChanges { chat, since } => {
            match store.history_changes(scope, uuid(&chat)?, since.as_ref())? {
                HistoryChanges::HistoryChanges { items, since, more } => Outcome::HistoryChanges {
                    items: items
                        .into_iter()
                        .map(window)
                        .collect::<rothcold_host_store::Result<_>>()?,
                    since: since.into(),
                    more,
                },
                HistoryChanges::HistoryReset => Outcome::HistoryReset,
            }
        }
        Request::TurnUpdates { chat, turn, after } => Outcome::TurnUpdates {
            page: turn_updates(host, scope, uuid(&chat)?, uuid(&turn)?, cursor(after))?,
        },
        Request::DecideApproval { chat, id, choice } => {
            host.decide_approval(session.scope.clone(), uuid(&chat)?, &id, choice)?;
            Outcome::Ok
        }
        Request::SendTurn { chat, message } => {
            let receipt = enqueue(store, scope, Enqueue::Send { chat: uuid(&chat)? }, message)?;
            Outcome::TurnSent {
                id: receipt.id.to_string(),
                fresh: receipt.fresh,
                sent_at: receipt.sent_at,
            }
        }
        Request::ReleaseTurn { chat, id } => {
            store.release_turn(scope, uuid(&chat)?, uuid(&id)?)?;
            Outcome::Ok
        }
        Request::Inbox { after } => Outcome::Inbox {
            page: page(store.inbox(scope, cursor(after), PAGE_SIZE + 1)?, PAGE_SIZE),
        },
        Request::ReadThread { chat } => {
            store.read_thread(scope, uuid(&chat)?)?;
            Outcome::Ok
        }
        Request::ReadReply { chat, id } => {
            store.read_reply(scope, uuid(&chat)?, uuid(&id)?)?;
            Outcome::Ok
        }
        _ => {
            store.check_device(scope)?;
            return Err(HostedError::Invalid(
                "Request not supported by this workspace",
            ));
        }
    };
    Ok(outcome)
}
