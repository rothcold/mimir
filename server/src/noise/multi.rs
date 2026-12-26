//! Both transports dispatch under the same serialization boundary as the runtime.
use super::{
    auth::{Authorization, authorize},
    v1,
};
use crate::{App, Error, lock, store::multi_agent::Workspace};
use rothcold_agent::multi_agent as live;
use rothcold_host_store::{self as storage, DeviceScope, Store, multi};
use rusqlite::TransactionBehavior;
use v1::{
    Outcome, Request,
    multi_agent::{Command, Response},
};

pub(super) fn check(request: &Request) -> storage::Result<()> {
    let active = multi::enabled();
    let legacy = matches!(
        request,
        Request::IntegrationStatus
            | Request::IssueIntegration
            | Request::RevokeIntegration
            | Request::AgentPairPreview { .. }
            | Request::AgentPairDecide { .. }
            | Request::AgentPairProgress { .. }
            | Request::AgentPairCancel { .. }
            | Request::AgentConnection { .. }
            | Request::AgentDisconnect { .. }
            | Request::ProfileBackends { .. }
            | Request::UpdateProfile { agent: Some(_), .. }
            | Request::SyncProfile { .. }
            | Request::SlashCatalog
            | Request::StartThread { .. }
            | Request::History { .. }
            | Request::LatestHistory { .. }
            | Request::HistoryChanges { .. }
            | Request::TurnUpdates { .. }
            | Request::SendTurn { .. }
            | Request::ReleaseTurn { .. }
            | Request::DecideApproval { .. }
            | Request::Inbox { .. }
            | Request::ReadThread { .. }
            | Request::ReadReply { .. }
    );
    if active && legacy {
        return Err(storage::Error::Conflict(
            "Update Mimir to use this workspace.",
        ));
    }
    if !active && matches!(request, Request::MultiAgent { .. }) {
        return Err(storage::Error::Invalid(
            "Multi-agent access is unavailable.",
        ));
    }
    Ok(())
}

fn execute(
    scope: &str,
    command: Command,
    apply: impl FnOnce(Command) -> storage::Result<Response>,
) -> storage::Result<Outcome> {
    // Do not release the SQLite lock or return to the Hosted executor between
    // validating a decision and notifying its one live request.
    let mut result = match command {
        Command::Decide {
            delivery,
            request,
            choice,
        } => {
            let result = apply(Command::Decide {
                delivery: delivery.clone(),
                request: request.clone(),
                choice,
            })?;
            live::decide(scope, &delivery, &request, choice)?;
            result
        }
        Command::Resolve { ref delivery, .. } => {
            let id = delivery.clone();
            let result = apply(command)?;
            live::clear_delivery(scope, &id);
            result
        }
        Command::Manage { ref agent, .. } => {
            let id = agent.clone();
            let result = apply(command)?;
            live::clear_agent(scope, &id);
            result
        }
        command => apply(command)?,
    };
    live::decorate(scope, &mut result);
    Ok(Outcome::MultiAgent {
        result: Box::new(result),
    })
}

pub(super) fn local(app: &App, hash: &Authorization, command: Command) -> Result<Outcome, Error> {
    let mut db = lock(&app.db);
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let device = authorize(&tx, hash)?;
    Ok(execute("local", command, |cmd| {
        let response = multi::device(&mut Workspace::new(&tx), "local", &device.id, cmd)?;
        tx.commit().map_err(|_| storage::Error::Storage)?;
        Ok(response)
    })?)
}

pub(super) fn hosted(
    store: &mut Store,
    scope: &DeviceScope,
    command: Command,
) -> storage::Result<Outcome> {
    execute(&scope.account().as_uuid().to_string(), command, |cmd| {
        store.multi_device(scope, cmd)
    })
}
