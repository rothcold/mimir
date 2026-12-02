//! Official Hosted onboarding over verified Noise. Provider connections are outbound only.

use crate::host_state::{HostedError, HostedState};
use rothcold_host_store::onboarding::{MailChallenge, OnboardingKey};
use rothcold_noise_protocol::{Key, v1::Outcome};
use std::{env, io, sync::Arc};
use tokio::sync::{Semaphore, SemaphorePermit};
use zeroize::Zeroizing;

mod providers;

const REGISTRATION: &str = "ROTHCOLD_HOST_REGISTRATION";
const ONBOARDING_KEY: &str = "ROTHCOLD_HOST_ONBOARDING_KEY";

pub struct HostedOnboarding {
    key: Arc<OnboardingKey>,
    providers: providers::Providers,
    mail_slots: Semaphore,
    exchange_slots: Semaphore,
}

impl HostedOnboarding {
    /// Only construct after the Hosted isolation migration has completed. An explicitly invalid
    /// operator configuration fails startup rather than falling back to another mode.
    pub async fn enable(
        host: &HostedState,
        browser_origin: Option<&str>,
    ) -> io::Result<Option<Self>> {
        match env::var(REGISTRATION) {
            Err(env::VarError::NotPresent) => return Ok(None),
            Ok(value) if value == "0" => return Ok(None),
            Ok(value) if value == "1" => (),
            _ => return Err(io::Error::other(format!("{REGISTRATION} must be 0 or 1"))),
        }
        let origin = browser_origin.ok_or_else(|| {
            io::Error::other("Registration requires a configured official Web Origin")
        })?;
        let value = Zeroizing::new(
            env::var(ONBOARDING_KEY)
                .map_err(|_| io::Error::other(format!("Missing or invalid {ONBOARDING_KEY}")))?,
        );
        let key = OnboardingKey::parse(&value)
            .ok_or_else(|| io::Error::other(format!("Missing or invalid {ONBOARDING_KEY}")))?;
        let providers = providers::Providers::load(origin)?;
        host.run(|host| host.store().install_onboarding_schema())
            .await
            .map_err(io::Error::other)?;
        Ok(Some(Self {
            key: Arc::new(key),
            providers,
            mail_slots: Semaphore::new(4),
            exchange_slots: Semaphore::new(8),
        }))
    }

    pub async fn signup_begin(
        &self,
        host: &HostedState,
        pin: Key,
        username: String,
        password: rothcold_noise_protocol::v1::PasswordChangeSecret,
        email: String,
    ) -> Result<Outcome, HostedError> {
        validate_email(&email)?;
        let _slot = provider_slot(&self.mail_slots)?;
        let key = self.key.clone();
        let challenge = host
            .run(move |host| {
                host.store().onboarding(&key, &pin).signup_begin(
                    &email,
                    &username,
                    password.as_str(),
                )
            })
            .await?;
        Ok(self.deliver(challenge, false).await)
    }

    pub async fn signup_resend(
        &self,
        host: &HostedState,
        pin: Key,
        challenge: String,
    ) -> Result<Outcome, HostedError> {
        let _slot = provider_slot(&self.mail_slots)?;
        let key = self.key.clone();
        let challenge = host
            .run(move |host| {
                host.store()
                    .onboarding(&key, &pin)
                    .signup_resend(&challenge)
            })
            .await?;
        Ok(self.deliver(challenge, false).await)
    }

    async fn deliver(&self, mail: MailChallenge, binding: bool) -> Outcome {
        let MailChallenge {
            challenge,
            expires_at,
            resend_at,
            recipient,
            code,
        } = mail;
        let delivery_accepted = self.providers.smtp.send(&recipient, &code).await.is_ok();
        if binding {
            Outcome::EmailBindChallenge {
                challenge,
                expires_at,
                resend_at,
                delivery_accepted,
            }
        } else {
            Outcome::SignupChallenge {
                challenge,
                expires_at,
                resend_at,
                delivery_accepted,
            }
        }
    }

    pub async fn github_begin(
        &self,
        host: &HostedState,
        pin: Key,
        nonce: Key,
    ) -> Result<Outcome, HostedError> {
        let nonce = Zeroizing::new(nonce);
        let key = self.key.clone();
        let intent = host
            .run(move |host| host.store().onboarding(&key, &pin).github_begin(&nonce))
            .await?;
        Ok(Outcome::GithubAuthorize {
            url: self
                .providers
                .github
                .authorize_url(&intent.state, &intent.s256_challenge),
            expires_at: intent.expires_at,
        })
    }

    pub async fn github_exchange(
        &self,
        host: &HostedState,
        pin: Key,
        nonce: Key,
        state: String,
        code: String,
    ) -> Result<Outcome, HostedError> {
        if !providers::opaque(&code, 512) {
            return Err(HostedError::Invalid("Invalid GitHub authorization"));
        }
        let _slot = provider_slot(&self.exchange_slots)?;
        let nonce = Zeroizing::new(nonce);
        let state = Zeroizing::new(state);
        let code = Zeroizing::new(code);
        let key = self.key.clone();
        let context = host
            .run(move |host| {
                host.store()
                    .onboarding(&key, &pin)
                    .github_claim(&nonce, &state)
            })
            .await?;
        let id = self
            .providers
            .github
            .identify(&code, &context.code_verifier)
            .await
            .map_err(|_| {
                HostedError::Invalid("GitHub sign-in could not be verified; start again")
            })?;
        let key = self.key.clone();
        let proof = host
            .run(move |host| {
                host.store()
                    .onboarding(&key, &pin)
                    .github_verified(context, id)
            })
            .await?;
        Ok(Outcome::GithubVerified {
            proof: proof.proof,
            needs_username: proof.needs_username,
            expires_at: proof.expires_at,
        })
    }
}

fn validate_email(email: &str) -> Result<(), HostedError> {
    if providers::mail_address(email).is_none() {
        return Err(HostedError::Invalid("Invalid email address"));
    }
    Ok(())
}

fn provider_slot(slots: &Semaphore) -> Result<SemaphorePermit<'_>, HostedError> {
    slots.try_acquire().map_err(|_| HostedError::RateLimited)
}
