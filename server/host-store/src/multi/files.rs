//! A runtime can read only the inputs of its live, accepted delivery.
use super::{Db, Entry, Feature, State, decode, delivery, must_be_active, one, pairing};
use crate::{AccountId, Error, Result, Store};
use rothcold_noise_protocol::Attachment;
use uuid::Uuid;

pub struct AttachmentRequest {
    pub token: String,
    pub connection: String,
    pub delivery: String,
    pub claim: String,
    pub id: Uuid,
}

impl AttachmentRequest {
    pub fn local(&self, db: &mut impl Db) -> Result<Attachment> {
        must_be_active(db)?;
        self.authorize(db, "local")
    }

    fn authorize(&self, db: &mut impl Db, account: &str) -> Result<Attachment> {
        let agent = pairing::authenticate(db, account, &self.token, &self.connection, false)?;
        if !agent.features.contains(&Feature::Attachments) {
            return Err(Error::Unauthorized);
        }
        let delivery = delivery::checked(
            db,
            &agent,
            &pairing::digest(&self.connection),
            &self.delivery,
            &self.claim,
        )?;
        let work = delivery.work;
        if work.state != State::Accepted {
            return Err(Error::Unauthorized);
        }
        // Require both the durable link and the exact input metadata returned by Claim.
        let id = self.id.to_string();
        let input: Entry = decode(
            &one(
                db,
                "SELECT e.payload FROM ma_entries e JOIN ma_attachments f ON f.round_id=e.round_id
             WHERE e.id=? AND f.chat=? AND f.round_id=? AND CAST(f.id AS TEXT)=?",
                &[
                    &format!("input:{}", work.round),
                    &work.chat,
                    &work.round,
                    &id,
                ],
            )?
            .ok_or(Error::Missing)?,
        )?;
        input
            .attachments
            .into_iter()
            .find(|item| item.id == id)
            .ok_or(Error::Missing)
    }
}

impl Store {
    /// Resolve the storage account and authorize a single chunk under the same workspace lock.
    pub fn multi_attachment(
        &mut self,
        request: &AttachmentRequest,
    ) -> Result<(AccountId, Attachment)> {
        self.multi_route(&request.token, |db, account| {
            let item = request.authorize(db, account)?;
            let account = AccountId::from_database(account.parse().map_err(|_| Error::Storage)?);
            Ok((account, item))
        })
    }
}
