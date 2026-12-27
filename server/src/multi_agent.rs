//! A decision belongs only to the currently waiting runtime HTTP request.
use rothcold_host_store::{Error, Result};
use rothcold_noise_protocol::v1::multi_agent::{Approval, Choice, Response, State};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio::sync::oneshot;
use uuid::Uuid;

const EXPIRED: Error = Error::Conflict("Approval is no longer active");
const LIFETIME: Duration = Duration::from_secs(90);

type Key = (String, String); // authenticated workspace, delivery
struct Prompt {
    agent: String,
    approval: Approval,
    expires: Instant,
    sender: oneshot::Sender<Choice>,
}

static PROMPTS: LazyLock<Mutex<HashMap<Key, Prompt>>> = LazyLock::new(Mutex::default);

fn prompts() -> MutexGuard<'static, HashMap<Key, Prompt>> {
    let mut prompts = match PROMPTS.lock() {
        Ok(prompts) => prompts,
        Err(poisoned) => {
            let mut prompts = poisoned.into_inner();
            prompts.clear();
            PROMPTS.clear_poison();
            prompts
        }
    };
    let now = Instant::now();
    prompts.retain(|_, prompt| now < prompt.expires && !prompt.sender.is_closed());
    prompts
}

pub(crate) struct Pending {
    key: Key,
    request: String,
    expires: Instant,
    receiver: oneshot::Receiver<Choice>,
}

impl Pending {
    pub(crate) fn open(
        scope: String,
        agent: String,
        delivery: String,
        mut approval: Approval,
    ) -> Result<Self> {
        if approval.id.trim().is_empty()
            || approval.id.chars().count() > 128
            || approval.id.chars().any(char::is_control)
            || approval.text.trim().is_empty()
            || approval.text.chars().count() > 4_000
            || !(1..=3).contains(&approval.choices.len())
            || approval
                .choices
                .iter()
                .enumerate()
                .any(|(i, choice)| approval.choices[..i].contains(choice))
        {
            return Err(Error::Invalid("Invalid approval request"));
        }
        let key = (scope, delivery);
        let mut prompts = prompts();
        if prompts.contains_key(&key) {
            return Err(Error::Conflict("Approval already pending"));
        }
        // A runtime may reuse its own ID. A stale device response must never answer a later wait.
        approval.id = Uuid::new_v4().to_string();
        let request = approval.id.clone();
        let expires = Instant::now() + LIFETIME;
        let (sender, receiver) = oneshot::channel();
        prompts.insert(
            key.clone(),
            Prompt {
                agent,
                approval,
                expires,
                sender,
            },
        );
        Ok(Self {
            key,
            request,
            expires,
            receiver,
        })
    }

    pub(crate) async fn wait(mut self) -> Result<Choice> {
        tokio::time::timeout_at(self.expires.into(), &mut self.receiver)
            .await
            .map_err(|_| EXPIRED)?
            .map_err(|_| EXPIRED)
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let mut prompts = prompts();
        if prompts
            .get(&self.key)
            .is_some_and(|p| p.approval.id == self.request)
        {
            prompts.remove(&self.key);
        }
    }
}

pub fn decorate(scope: &str, result: &mut Response) {
    let Response::Work { items, .. } = result else {
        return;
    };
    let prompts = prompts();
    for work in items {
        work.approval = prompts
            .get(&(scope.to_owned(), work.delivery.clone()))
            .filter(|p| work.state == State::Accepted && p.agent == work.agent)
            .map(|p| p.approval.clone());
    }
}

pub fn decide(scope: &str, delivery: &str, request: &str, choice: Choice) -> Result<()> {
    let mut prompts = prompts();
    let key = (scope.to_owned(), delivery.to_owned());
    let prompt = prompts
        .get(&key)
        .filter(|p| p.approval.id == request)
        .ok_or(EXPIRED)?;
    if !prompt.approval.choices.contains(&choice) {
        return Err(Error::Invalid("Unsupported approval choice"));
    }
    prompts
        .remove(&key)
        .ok_or(EXPIRED)?
        .sender
        .send(choice)
        .map_err(|_| EXPIRED)
}

pub fn clear_agent(scope: &str, agent: &str) {
    prompts().retain(|(workspace, _), p| workspace != scope || p.agent != agent);
}

pub fn clear_delivery(scope: &str, delivery: &str) {
    prompts().remove(&(scope.to_owned(), delivery.to_owned()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use rothcold_noise_protocol::v1::multi_agent::{Mode, Work};

    fn prompt() -> Approval {
        Approval {
            id: "runtime-id".into(),
            text: "Continue?".into(),
            choices: vec![Choice::Once, Choice::Deny],
        }
    }

    fn open(scope: &str) -> Result<Pending> {
        Pending::open(scope.into(), "agent".into(), "delivery".into(), prompt())
    }

    fn displayed(scope: &str, state: State) -> Option<Approval> {
        let mut response = Response::Work {
            items: vec![Work {
                delivery: "delivery".into(),
                generation: "g".into(),
                round: "r".into(),
                chat: "chat".into(),
                agent: "agent".into(),
                state,
                mode: Mode::Direct,
                at: None,
                progress: None,
                approval: None,
            }],
            next: None,
        };
        decorate(scope, &mut response);
        let Response::Work { mut items, .. } = response else {
            return None;
        };
        items.pop()?.approval
    }

    #[tokio::test]
    async fn only_the_displayed_live_request_can_receive_one_supported_choice() -> Result<()> {
        let wait = open("workspace")?;
        let id = displayed("workspace", State::Accepted)
            .ok_or(Error::Missing)?
            .id;
        assert_ne!(id, prompt().id);
        assert!(displayed("workspace", State::Unknown).is_none());
        assert!(displayed("other", State::Accepted).is_none());
        assert!(open("workspace").is_err());
        assert!(decide("other", "delivery", &id, Choice::Once).is_err());
        assert!(decide("workspace", "other", &id, Choice::Once).is_err());
        assert!(decide("workspace", "delivery", &id, Choice::Session).is_err());
        decide("workspace", "delivery", &id, Choice::Once)?;
        assert!(decide("workspace", "delivery", &id, Choice::Deny).is_err());
        assert_eq!(wait.wait().await?, Choice::Once);
        assert!(displayed("workspace", State::Accepted).is_none());
        Ok(())
    }

    #[tokio::test]
    async fn cancelled_expired_and_replaced_waiters_do_not_replay() -> Result<()> {
        let old = open("revoked")?;
        let stale = old.request.clone();
        clear_agent("revoked", "agent");
        let current = open("revoked")?;
        assert!(old.wait().await.is_err());
        assert!(decide("revoked", "delivery", &stale, Choice::Deny).is_err());
        assert!(displayed("revoked", State::Accepted).is_some());
        clear_delivery("revoked", "delivery");
        assert!(current.wait().await.is_err());
        drop(open("revoked")?);
        assert!(displayed("revoked", State::Accepted).is_none());
        let expired = open("revoked")?;
        prompts()
            .get_mut(&expired.key)
            .ok_or(Error::Missing)?
            .expires = Instant::now();
        assert!(decide("revoked", "delivery", &expired.request, Choice::Once).is_err());
        assert!(expired.wait().await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn revoked_claim_is_rechecked_before_returning_a_choice()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        use crate::host_bridge::multi_agent::{AGENT, Runtime, handle};
        use axum::{body::Body, extract::Request, http::StatusCode, response::IntoResponse};
        use rothcold_noise_protocol::v1::multi_agent::runtime::{
            Answer, Call, PairStart, Poll, Started,
        };
        use std::cell::RefCell;
        use tokio::sync::Semaphore;

        struct Claim {
            valid: bool,
        }
        impl Runtime for Claim {
            fn start(&mut self, _: PairStart) -> Result<Started> {
                Err(Error::Invalid("unexpected start"))
            }
            fn poll(&mut self, _: &str) -> Result<Poll> {
                Err(Error::Invalid("unexpected poll"))
            }
            fn scope(&mut self, _: &str) -> Result<(String, String)> {
                Ok(("recheck".into(), "agent".into()))
            }
            fn call(
                &mut self,
                token: &str,
                connection: Option<&str>,
                call: Call,
            ) -> Result<Answer> {
                assert_eq!(token, "A".repeat(43));
                assert_eq!(connection, Some("B".repeat(43).as_str()));
                let Call::Approve {
                    delivery,
                    claim,
                    request,
                } = call
                else {
                    return Err(Error::Storage);
                };
                assert_eq!(delivery, "delivery");
                assert_eq!(claim, "claim");
                assert_eq!(request, prompt());
                if self.valid {
                    Ok(Answer::Ok)
                } else {
                    Err(Error::Unauthorized)
                }
            }
        }

        let req = Request::post(AGENT)
            .header("Content-Type", "application/json")
            .header("Authorization", format!("Bearer {}", "A".repeat(43)))
            .header("X-Rothcold-Connection", "B".repeat(43))
            .body(Body::from(serde_json::to_vec(&Call::Approve {
                delivery: "delivery".into(),
                claim: "claim".into(),
                request: prompt(),
            })?))?;
        let db = RefCell::new(Claim { valid: true });
        let slots = Semaphore::new(1);
        let response = handle(req, &slots, |op| async {
            let reply = op.execute(&mut *db.borrow_mut())?;
            let id = displayed("recheck", State::Accepted)
                .ok_or(Error::Missing)?
                .id;
            decide("recheck", "delivery", &id, Choice::Once)?;
            db.borrow_mut().valid = false;
            Ok(reply)
        })
        .await
        .into_response();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(displayed("recheck", State::Accepted).is_none());
        Ok(())
    }

    #[test]
    fn invalid_prompts_are_not_published_or_truncated() {
        for invalid in [
            Approval {
                id: "a\nb".into(),
                ..prompt()
            },
            Approval {
                text: "a".repeat(4001),
                ..prompt()
            },
            Approval {
                choices: vec![],
                ..prompt()
            },
            Approval {
                choices: vec![Choice::Once, Choice::Once],
                ..prompt()
            },
        ] {
            assert!(
                Pending::open("invalid".into(), "agent".into(), "delivery".into(), invalid)
                    .is_err()
            );
        }
    }
}
