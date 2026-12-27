//! The route is a hint only. Revalidate it under the selected workspace lock.
use super::{pairing, postgres::Workspace, *};
use crate::{AccountId, DeviceScope, Store, knowledge, workspaces::lock_workspace};
use wire::runtime::{PairStart, Poll, Started};

impl Store {
    pub fn multi_start(&mut self, request: PairStart) -> Result<Started> {
        self.control(|tx| {
            if !self::postgres::enabled(tx)? {
                return Err(DISABLED);
            }
            pairing::start(&mut Workspace::new(tx, None), true, request, now())
        })
    }

    pub fn multi_poll(&mut self, code: &str) -> Result<Poll> {
        self.control(|tx| {
            if !self::postgres::enabled(tx)? {
                return Err(DISABLED);
            }
            pairing::poll(&mut Workspace::new(tx, None), true, code, now())
        })
    }

    pub(super) fn multi_route<T>(
        &mut self,
        token: &str,
        f: impl FnOnce(&mut Workspace<'_, '_>, &str) -> Result<T>,
    ) -> Result<T> {
        self.control(|tx| {
            let account = pairing::lookup(&mut Workspace::new(tx, None), true, token)?;
            let id = account.parse().map_err(|_| Error::Unauthorized)?;
            lock_workspace(tx, AccountId::from_database(id))?;
            let mut workspace = Workspace::new(tx, None);
            must_be_active(&mut workspace)?;
            f(&mut workspace, &account)
        })
    }

    pub fn multi_call(
        &mut self,
        token: &str,
        connection: Option<&str>,
        call: Call,
    ) -> Result<Answer> {
        let knowledge = self.knowledge;
        self.multi_route(token, |db, account| {
            let reply = runtime(db, account, token, connection, call)?;
            if let Answer::Connected { agent, .. } = &reply {
                knowledge::multi::sync(db.tx, agent, knowledge)?;
            }
            Ok(reply)
        })
    }

    pub fn multi_scope(&mut self, token: &str) -> Result<(String, String)> {
        self.multi_route(token, |db, account| active_scope(db, account, token))
    }

    pub fn multi_device(&mut self, scope: &DeviceScope, cmd: Command) -> Result<Response> {
        let knowledge = self.knowledge;
        let account = scope.account().as_uuid().to_string();
        self.with_device(scope, |tx| {
            if let Command::KnowledgeAccess {
                agent,
                generation,
                enabled,
            } = cmd
            {
                knowledge::multi::set_access(tx, &agent, &generation, enabled, knowledge)?;
                return Ok(Response::Ok);
            }
            let managed = match &cmd {
                Command::Manage { agent, .. } => Some(agent.clone()),
                _ => None,
            };
            let mut result = device(
                &mut Workspace::new(tx, Some(scope.id)),
                &account,
                &scope.id.to_string(),
                cmd,
            )?;
            if !knowledge && let Response::Roster { items, .. } = &mut result {
                for a in items {
                    a.library = None;
                    a.knowledge_access = None;
                }
            }
            if let Some(agent) = managed {
                knowledge::multi::sync(tx, &agent, knowledge)?;
            }
            Ok(result)
        })
    }
}
