//! Official Hosted onboarding over verified Noise. Provider connections are outbound only.

use rothcold_agent::host_state::{HostedError, HostedState};
use rothcold_host_store::{
    BrowserProof, DeviceScope,
    onboarding::{
        AccountEmail, GithubDevice, GithubEnrollment, Invite, InviteList, MailChallenge,
        OnboardingKey,
    },
};
use rothcold_noise_protocol::{
    Key,
    v1::{self, OnboardingDevice, Outcome, Request},
};
use std::{env, io, sync::Arc};
use tokio::sync::{Semaphore, SemaphorePermit};
use zeroize::Zeroizing;

mod providers;

const REGISTRATION: &str = "ROTHCOLD_HOST_REGISTRATION";
const ONBOARDING_KEY: &str = "ROTHCOLD_HOST_ONBOARDING_KEY";
const INVITES: &str = "ROTHCOLD_HOST_INVITES";

pub(crate) struct HostedOnboarding {
    key: Arc<OnboardingKey>,
    providers: providers::Providers,
    mail_slots: Semaphore,
    recovery_slots: Arc<Semaphore>,
    exchange_slots: Semaphore,
    invites: bool,
}

pub(crate) enum GuestOutcome {
    Unauthenticated(Outcome),
    Enrolled {
        outcome: Outcome,
        device_id: String,
        scope: DeviceScope,
    },
}

impl HostedOnboarding {
    /// Validate opted-in settings before workspace changes, without contacting providers.
    /// Expose these handlers only after the Hosted isolation schema is ready.
    pub(crate) fn preflight(browser_origin: Option<&str>) -> io::Result<Option<Self>> {
        let invites = match env::var(INVITES) {
            Err(env::VarError::NotPresent) => false,
            Ok(value) if value == "0" => false,
            Ok(value) if value == "1" => true,
            _ => return Err(io::Error::other(format!("{INVITES} must be 0 or 1"))),
        };
        let github_enabled = match env::var(REGISTRATION) {
            Err(env::VarError::NotPresent) => None,
            Ok(value) if value == "0" => None,
            Ok(value) if value == "1" => Some(true),
            Ok(value) if value == "email" => Some(false),
            _ => {
                return Err(io::Error::other(format!(
                    "{REGISTRATION} must be 0, 1 or email"
                )));
            }
        };
        let Some(github_enabled) = github_enabled else {
            if invites {
                return Err(io::Error::other(format!(
                    "{INVITES}=1 requires {REGISTRATION}"
                )));
            }
            return Ok(None);
        };
        let origin = browser_origin.ok_or_else(|| {
            io::Error::other("Registration requires a configured official Web Origin")
        })?;
        let value = Zeroizing::new(
            env::var(ONBOARDING_KEY)
                .map_err(|_| io::Error::other(format!("Missing or invalid {ONBOARDING_KEY}")))?,
        );
        let key = OnboardingKey::parse(&value)
            .ok_or_else(|| io::Error::other(format!("Missing or invalid {ONBOARDING_KEY}")))?;
        let providers = providers::Providers::load(origin, github_enabled)?;
        Ok(Some(Self {
            key: Arc::new(key),
            providers,
            mail_slots: Semaphore::new(4),
            recovery_slots: Arc::new(Semaphore::new(4)),
            exchange_slots: Semaphore::new(8),
            invites,
        }))
    }

    pub(crate) fn email_only(&self) -> bool {
        self.providers.github.is_none()
    }

    pub(crate) fn invites(&self) -> bool {
        self.invites
    }

    pub(crate) fn invite_request(request: &Request) -> bool {
        matches!(
            request,
            Request::Invites {} | Request::InviteCreate {} | Request::InviteRevoke { .. }
        )
    }

    /// Authenticated invite management, offered only when invites are required.
    pub(crate) async fn invite(
        &self,
        host: &HostedState,
        request: Request,
        scope: Arc<DeviceScope>,
    ) -> Result<Outcome, HostedError> {
        if !self.invites {
            return Err(HostedError::Unauthorized);
        }
        match request {
            Request::Invites {} => host
                .run(move |host| host.store().invites(&scope))
                .await
                .map(invite_list),
            Request::InviteCreate {} => {
                let created = host
                    .run(move |host| host.store().create_invite(&scope))
                    .await?;
                Ok(Outcome::InviteCreated {
                    code: created.code,
                    invite: invite(created.invite),
                })
            }
            Request::InviteRevoke { id } => {
                let id = uuid::Uuid::parse_str(&id)
                    .map_err(|_| HostedError::Invalid("Invalid invite"))?;
                host.run(move |host| host.store().revoke_invite(&scope, id))
                    .await
                    .map(invite_list)
            }
            _ => Err(HostedError::Unauthorized),
        }
    }

    pub(crate) fn guest_request(request: &Request) -> bool {
        matches!(
            request,
            Request::SignupBegin { .. }
                | Request::RecoveryBegin { .. }
                | Request::RecoveryResend { .. }
                | Request::RecoveryFinish { .. }
                | Request::SignupResend { .. }
                | Request::SignupVerify { .. }
                | Request::GithubBegin { .. }
                | Request::GithubExchange { .. }
                | Request::GithubEnroll { .. }
        )
    }

    pub(crate) fn binding_request(request: &Request) -> bool {
        matches!(
            request,
            Request::EmailBindBegin { .. }
                | Request::EmailBindResend { .. }
                | Request::EmailBindVerify { .. }
        )
    }

    pub(crate) async fn read_account(
        host: &HostedState,
        scope: Arc<DeviceScope>,
    ) -> Result<Outcome, HostedError> {
        host.run(move |host| host.store().account_email(&scope))
            .await
            .map(account_email)
    }

    pub(crate) async fn guest(
        &self,
        host: &HostedState,
        request: Request,
        pin: Key,
        binding: Key,
        browser: bool,
    ) -> Result<GuestOutcome, HostedError> {
        let outcome = match request {
            Request::SignupBegin {
                pin: requested,
                username,
                password,
                email,
                invite,
            } if requested == pin => {
                self.signup_begin(host, pin, username, password, email, invite)
                    .await?
            }
            Request::SignupResend {
                pin: requested,
                challenge,
            } if requested == pin => self.signup_resend(host, pin, challenge).await?,
            Request::SignupVerify {
                pin: requested,
                challenge,
                code,
            } if requested == pin => {
                let key = self.key.clone();
                let code = Zeroizing::new(code);
                let invites = self.invites;
                host.run(move |host| {
                    host.store()
                        .onboarding(&key, &pin)
                        .require_invites(invites)
                        .signup_verify(&challenge, &code)
                })
                .await?;
                Outcome::SignupVerified
            }
            Request::RecoveryBegin {
                pin: requested,
                email,
            } if requested == pin => {
                validate_email(&email)?;
                let key = self.key.clone();
                let challenge = host
                    .run(move |host| host.store().onboarding(&key, &pin).recovery_begin(&email))
                    .await?;
                self.recovery_reply(challenge)
            }
            Request::RecoveryResend {
                pin: requested,
                challenge,
            } if requested == pin => {
                let key = self.key.clone();
                let challenge = host
                    .run(move |host| {
                        host.store()
                            .onboarding(&key, &pin)
                            .recovery_resend(&challenge)
                    })
                    .await?;
                self.recovery_reply(challenge)
            }
            Request::RecoveryFinish {
                pin: requested,
                challenge,
                code,
                new_password,
            } if requested == pin => {
                let key = self.key.clone();
                let code = Zeroizing::new(code);
                host.run(move |host| {
                    host.store().onboarding(&key, &pin).recovery_finish(
                        &challenge,
                        &code,
                        new_password.as_str(),
                    )
                })
                .await?;
                Outcome::PasswordRecovered
            }
            Request::GithubBegin {
                pin: requested,
                client_nonce,
            } if requested == pin => self.github_begin(host, pin, client_nonce).await?,
            Request::GithubExchange {
                pin: requested,
                client_nonce,
                state,
                code,
            } if requested == pin => {
                self.github_exchange(host, pin, client_nonce, state, code)
                    .await?
            }
            Request::GithubEnroll {
                pin: requested,
                client_nonce,
                proof,
                username,
                invite,
                device,
            } if requested == pin && !self.email_only() => {
                let key = self.key.clone();
                let invites = self.invites;
                let nonce = Zeroizing::new(client_nonce);
                let proof = Zeroizing::new(proof);
                let result = host
                    .run(move |host| {
                        let enrollment = match &device {
                            OnboardingDevice::Native { name } if !browser => {
                                GithubEnrollment::Native { name }
                            }
                            OnboardingDevice::Browser {
                                name,
                                public_key,
                                signature,
                            } if browser => GithubEnrollment::Browser {
                                proof: BrowserProof {
                                    pin: &pin,
                                    binding: &binding,
                                    public_key,
                                    signature,
                                },
                                name,
                            },
                            _ => return Err(HostedError::Unauthorized),
                        };
                        host.store()
                            .onboarding(&key, &pin)
                            .require_invites(invites)
                            .github_enroll(
                                &nonce,
                                &proof,
                                username.as_deref(),
                                invite.as_deref(),
                                enrollment,
                            )
                    })
                    .await?;
                let (outcome, device_id, scope) = match result {
                    GithubDevice::Native(login) => {
                        let id = login.device.id.clone();
                        (
                            Outcome::NativeLogin {
                                pin,
                                credential: login.credential,
                                device: login.device,
                            },
                            id,
                            login.scope,
                        )
                    }
                    GithubDevice::Browser(device, scope) => {
                        let id = device.id.clone();
                        (Outcome::Device { device }, id, scope)
                    }
                };
                return Ok(GuestOutcome::Enrolled {
                    outcome,
                    device_id,
                    scope,
                });
            }
            _ => return Err(HostedError::Unauthorized),
        };
        Ok(GuestOutcome::Unauthenticated(outcome))
    }

    pub(crate) async fn account(
        &self,
        host: &HostedState,
        request: Request,
        pin: Key,
        scope: Arc<DeviceScope>,
    ) -> Result<Outcome, HostedError> {
        let key = self.key.clone();
        match request {
            Request::EmailBindBegin { email } => {
                validate_email(&email)?;
                let _slot = provider_slot(&self.mail_slots)?;
                let mail = host
                    .run(move |host| {
                        host.store()
                            .onboarding(&key, &pin)
                            .bind_begin(&scope, &email)
                    })
                    .await?;
                Ok(self.deliver(mail, true).await)
            }
            Request::EmailBindResend { challenge } => {
                let _slot = provider_slot(&self.mail_slots)?;
                let mail = host
                    .run(move |host| {
                        host.store()
                            .onboarding(&key, &pin)
                            .bind_resend(&scope, &challenge)
                    })
                    .await?;
                Ok(self.deliver(mail, true).await)
            }
            Request::EmailBindVerify { challenge, code } => {
                let code = Zeroizing::new(code);
                host.run(move |host| {
                    host.store()
                        .onboarding(&key, &pin)
                        .bind_verify(&scope, &challenge, &code)
                })
                .await
                .map(account_email)
            }
            _ => Err(HostedError::Unauthorized),
        }
    }

    async fn signup_begin(
        &self,
        host: &HostedState,
        pin: Key,
        username: String,
        password: rothcold_noise_protocol::v1::PasswordChangeSecret,
        email: String,
        invite: Option<String>,
    ) -> Result<Outcome, HostedError> {
        validate_email(&email)?;
        let _slot = provider_slot(&self.mail_slots)?;
        let key = self.key.clone();
        let invites = self.invites;
        let challenge = host
            .run(move |host| {
                host.store()
                    .onboarding(&key, &pin)
                    .require_invites(invites)
                    .signup_begin(&email, &username, password.as_str(), invite.as_deref())
            })
            .await?;
        Ok(self.deliver(challenge, false).await)
    }

    async fn signup_resend(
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

    fn recovery_reply(&self, mail: rothcold_host_store::onboarding::RecoveryChallenge) -> Outcome {
        // Do not wait for SMTP or expose mailbox eligibility, slot pressure or relay acceptance.
        // Operators still see dropped deliveries; the log names no address, code or account.
        if let Some((address, code)) = mail.delivery {
            match self.recovery_slots.clone().try_acquire_owned() {
                Ok(slot) => {
                    let smtp = self.providers.smtp.clone();
                    tokio::spawn(async move {
                        let _slot = slot;
                        if smtp
                            .send_code(&address, &code, "Reset your Rothcold Host password")
                            .await
                            .is_err()
                        {
                            eprintln!("Password recovery mail was not accepted by the relay");
                        }
                    });
                }
                Err(_) => eprintln!("Password recovery mail skipped: all delivery slots busy"),
            }
        }
        Outcome::RecoveryChallenge {
            challenge: mail.challenge,
            expires_at: mail.expires_at,
            resend_at: mail.resend_at,
        }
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

    async fn github_begin(
        &self,
        host: &HostedState,
        pin: Key,
        nonce: Key,
    ) -> Result<Outcome, HostedError> {
        let github = self
            .providers
            .github
            .as_ref()
            .ok_or(HostedError::Unauthorized)?;
        let nonce = Zeroizing::new(nonce);
        let key = self.key.clone();
        let callback_path = github.callback_path;
        let intent = host
            .run(move |host| {
                host.store()
                    .onboarding(&key, &pin)
                    .github_begin(&nonce, callback_path)
            })
            .await?;
        Ok(Outcome::GithubAuthorize {
            url: github.authorize_url(&intent.state, &intent.s256_challenge),
            expires_at: intent.expires_at,
        })
    }

    async fn github_exchange(
        &self,
        host: &HostedState,
        pin: Key,
        nonce: Key,
        state: String,
        code: String,
    ) -> Result<Outcome, HostedError> {
        let github = self
            .providers
            .github
            .as_ref()
            .ok_or(HostedError::Unauthorized)?;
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
        let id = github
            .identify(&code, &context.code_verifier, context.callback_path)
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

fn invite(value: Invite) -> v1::Invite {
    v1::Invite {
        id: value.id.to_string(),
        hint: value.hint,
        created_at: value.created_at,
        expires_at: value.expires_at,
        redeemed_at: value.redeemed_at,
    }
}

fn invite_list(value: InviteList) -> Outcome {
    Outcome::Invites {
        allowance: u32::try_from(value.allowance).unwrap_or(0),
        available: u32::try_from(value.available).unwrap_or(0),
        invites: value.invites.into_iter().map(invite).collect(),
    }
}

fn account_email(value: AccountEmail) -> Outcome {
    Outcome::AccountEmail {
        email: value.email,
        has_password: value.has_password,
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
