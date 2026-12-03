use super::DeliveryPoll;
use rothcold_host_store::{DeviceScope, Error, Integration, Store};
use rothcold_noise_protocol::v1::{ApprovalChoice, TurnUpdate, UpdateKind};
use serde::Deserialize;
use std::{
    collections::HashSet,
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub(super) const MAX_LIVE_CARDS: usize = 128;
const LIVE: Duration = Duration::from_secs(5);
const STALE: Error = Error::Conflict("No matching live approval; nothing was approved");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ApprovalCard {
    id: String,
    chat: Uuid,
    choices: Vec<ApprovalChoice>,
}

#[derive(Default)]
pub(super) struct Approvals {
    poll: Option<Instant>,
    live: Vec<LiveCard>,
}

struct LiveCard {
    turn: Uuid,
    chat: Uuid,
    update: TurnUpdate,
    response: Response,
}

#[derive(Clone)]
enum Response {
    Open,
    Waiting {
        choice: ApprovalChoice,
        owner: Arc<DeviceScope>,
    },
    Delivered,
}

pub(crate) struct ApprovalDecision {
    pub(crate) id: String,
    pub(crate) chat: Uuid,
    pub(crate) choice: ApprovalChoice,
}

impl Approvals {
    pub(super) fn poll(
        &mut self,
        store: &mut Store,
        integration: &Integration,
        cards: Vec<ApprovalCard>,
    ) -> Result<DeliveryPoll, Error> {
        store.check_integration(integration)?;
        self.prune();
        let mut next = Vec::with_capacity(cards.len());
        for card in cards {
            let Some((turn, mut update)) =
                store.live_approval_update(integration, card.chat, &card.id)?
            else {
                continue;
            };
            let response = self
                .live
                .iter()
                .find(|prior| {
                    prior.turn == turn && prior.chat == card.chat && prior.update.id == card.id
                })
                .map_or(Response::Open, |prior| match prior.response.clone() {
                    Response::Waiting { choice, .. } if !offered(&card.choices, choice) => {
                        Response::Open
                    }
                    retained => retained,
                });
            update.choices = card.choices;
            next.push(LiveCard {
                chat: card.chat,
                turn,
                update,
                response,
            });
        }
        let mut decision = None;
        for card in &mut next {
            let Response::Waiting { choice, owner } = &card.response else {
                continue;
            };
            // Keep the mailbox unchanged if local readiness cannot commit. Once this
            // succeeds the decision is not replayed, even if the HTTP response is lost.
            match store.confirm_approval_poll(integration, owner, card.chat, card.turn) {
                Ok(()) => {
                    decision = Some(ApprovalDecision {
                        chat: card.chat,
                        id: card.update.id.clone(),
                        choice: *choice,
                    });
                    card.response = Response::Delivered;
                    break;
                }
                Err(Error::Unauthorized) => card.response = Response::Open,
                Err(err) => return Err(err),
            }
        }
        let result = match decision {
            Some(decision) => DeliveryPoll::Approval(decision),
            None => DeliveryPoll::Durable(store.poll_integration(integration)?),
        };
        self.live = next;
        self.poll = Some(Instant::now());
        Ok(result)
    }

    pub(super) fn decide(
        &mut self,
        store: &mut Store,
        owner: Arc<DeviceScope>,
        chat: Uuid,
        id: &str,
        choice: ApprovalChoice,
    ) -> Result<(), Error> {
        store.check_device(&owner)?;
        self.prune();
        let card = self
            .live
            .iter_mut()
            .find(|card| {
                card.chat == chat && card.update.id == id && matches!(card.response, Response::Open)
            })
            .filter(|card| offered(&card.update.choices, choice))
            .ok_or(STALE)?;
        store
            .with_device_live_claim(&owner, chat, card.turn, || Ok(()))
            .map_err(|err| {
                if err == Error::Unauthorized {
                    STALE
                } else {
                    err
                }
            })?;
        card.response = Response::Waiting { choice, owner };
        Ok(())
    }

    pub(super) fn current(
        &mut self,
        store: &mut Store,
        owner: &DeviceScope,
        chat: Uuid,
        turn: Uuid,
    ) -> Result<Vec<TurnUpdate>, Error> {
        store.check_device(owner)?;
        self.prune();
        let cards: Vec<_> = self
            .live
            .iter()
            .filter(|card| {
                card.chat == chat && card.turn == turn && matches!(card.response, Response::Open)
            })
            .collect();
        if cards.is_empty() {
            return Ok(Vec::new());
        }
        match store.with_device_live_claim(owner, chat, turn, || Ok(())) {
            Ok(()) => Ok(cards
                .into_iter()
                .map(|card| TurnUpdate {
                    id: card.update.id.clone(),
                    kind: UpdateKind::Progress,
                    text: card.update.text.clone(),
                    choices: card.update.choices.clone(),
                    recorded_at: card.update.recorded_at,
                })
                .collect()),
            Err(Error::Unauthorized) => Ok(Vec::new()),
            Err(err) => Err(err),
        }
    }

    pub(super) fn live_card_count(&mut self) -> usize {
        self.prune();
        self.live.len()
    }

    fn prune(&mut self) {
        if self.poll.is_some_and(|at| at.elapsed() >= LIVE) {
            *self = Self::default();
        }
    }
}

fn offered(choices: &[ApprovalChoice], choice: ApprovalChoice) -> bool {
    choices.iter().any(|v| choice_key(*v) == choice_key(choice))
}

fn choice_key(choice: ApprovalChoice) -> u8 {
    match choice {
        ApprovalChoice::Once => 1,
        ApprovalChoice::Session => 2,
        ApprovalChoice::Deny => 4,
    }
}

pub(super) fn validate(cards: &[ApprovalCard]) -> Result<(), Error> {
    if cards.len() > MAX_LIVE_CARDS {
        return Err(Error::Limit);
    }
    let mut ids = HashSet::with_capacity(cards.len());
    for card in cards {
        let unique_choices = card.choices.iter().fold(0, |mask, v| mask | choice_key(*v));
        if card.id.is_empty()
            || card.id.len() > 128
            || card.id.chars().any(char::is_control)
            || !ids.insert((card.chat, card.id.as_str()))
            || card.choices.is_empty()
            || unique_choices.count_ones() as usize != card.choices.len()
        {
            return Err(Error::Invalid("Invalid approval card directory"));
        }
    }
    Ok(())
}
