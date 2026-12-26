use super::{PASSWORD, PIN, TestResult, USER, database};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rothcold_host_store::{
    Error, Store,
    onboarding::{GithubCallbackPath, GithubDevice, GithubEnrollment, OnboardingKey},
    postgres::NoTls,
};

const INVITEE: &str = "fixture-invitee";

fn assert_active_workspace(
    config: &rothcold_host_store::postgres::Config,
    scope: &rothcold_host_store::DeviceScope,
) -> TestResult {
    let schema = format!("rothcold_ws_{}", scope.account().as_uuid().simple());
    let active = config.connect(NoTls)?.query_one(&format!(
        "SELECT enabled=1 AND NOT EXISTS(SELECT FROM {schema}.ma_agents) FROM {schema}.ma_state"
    ), &[])?.get::<_,bool>(0);
    assert!(active);
    Ok(())
}

fn key() -> TestResult<OnboardingKey> {
    Ok(OnboardingKey::parse(&URL_SAFE_NO_PAD.encode([31; 32])).ok_or("invalid fixture key")?)
}

fn signup(
    store: &mut Store,
    key: &OnboardingKey,
    email: &str,
    username: &str,
    invite: Option<&str>,
) -> Result<(String, String), Error> {
    let mail = store
        .onboarding(key, &PIN)
        .require_invites(true)
        .signup_begin(email, username, PASSWORD, invite)?;
    Ok((mail.challenge, mail.code.to_string()))
}

fn verify(
    store: &mut Store,
    key: &OnboardingKey,
    (challenge, code): &(String, String),
) -> Result<(), Error> {
    store
        .onboarding(key, &PIN)
        .require_invites(true)
        .signup_verify(challenge, code)
}

#[test]
fn invites_gate_email_signup_and_are_single_use() -> TestResult {
    let (config, mut store) = database()?;
    store.install_onboarding_schema()?;
    let key = key()?;
    store.create_account(USER, PASSWORD)?;
    let owner = store.login_native(&PIN, USER, PASSWORD, "owner")?;

    for (invite, error) in [
        (None, "An invite is required"),
        (Some("not an invite"), "Invalid or expired invite"),
        (Some("0000-0000-0000"), "Invalid or expired invite"),
    ] {
        assert_eq!(
            signup(&mut store, &key, "a@example.test", INVITEE, invite).err(),
            Some(Error::Invalid(error))
        );
    }

    let list = store.invites(&owner.scope)?;
    assert_eq!(
        (list.allowance, list.available, list.invites.len()),
        (3, 3, 0)
    );
    let first = store.create_invite(&owner.scope)?;
    let second = store.create_invite(&owner.scope)?;
    let third = store.create_invite(&owner.scope)?;
    assert_eq!(first.code.len(), 14);
    assert_eq!(&first.code[10..], first.invite.hint);
    assert!(matches!(
        store.create_invite(&owner.scope),
        Err(Error::Conflict("No invites left"))
    ));
    // Revoking an unused invite returns its slot.
    let list = store.revoke_invite(&owner.scope, third.invite.id)?;
    assert_eq!((list.available, list.invites.len()), (1, 2));
    assert!(matches!(
        store.revoke_invite(&owner.scope, third.invite.id),
        Err(Error::Missing)
    ));

    // Codes are case-insensitive and may omit the dashes.
    let typed = first.code.replace('-', "").to_ascii_lowercase();
    let race = signup(
        &mut store,
        &key,
        "b@example.test",
        "fixture-race",
        Some(&first.code),
    )?;
    let mail = signup(&mut store, &key, "c@example.test", INVITEE, Some(&typed))?;
    store.prepare_multi_agent(true)?;
    verify(&mut store, &key, &mail)?;
    assert_eq!(
        verify(&mut store, &key, &race),
        Err(Error::Conflict("Invite is no longer valid; start again"))
    );
    assert_eq!(
        signup(
            &mut store,
            &key,
            "d@example.test",
            "fixture-late",
            Some(&first.code)
        )
        .err(),
        Some(Error::Invalid("Invalid or expired invite"))
    );
    let list = store.invites(&owner.scope)?;
    assert_eq!(list.available, 1);
    let redeemed = list
        .invites
        .iter()
        .find(|invite| invite.id == first.invite.id)
        .ok_or("redeemed invite missing")?;
    assert!(redeemed.redeemed_at.is_some());
    assert!(matches!(
        store.revoke_invite(&owner.scope, first.invite.id),
        Err(Error::Missing)
    ));

    // A challenge started before invites were required cannot create an account.
    let open = store.onboarding(&key, &PIN).signup_begin(
        "e@example.test",
        "fixture-open",
        PASSWORD,
        None,
    )?;
    assert_eq!(
        store
            .onboarding(&key, &PIN)
            .require_invites(true)
            .signup_verify(&open.challenge, &open.code),
        Err(Error::Conflict("An invite is required; start again"))
    );

    // Deleting the invited account keeps the slot used; deleting the issuer removes its invites.
    let invitee = store.login_native(&PIN, INVITEE, PASSWORD, "invitee")?;
    assert_active_workspace(&config, &invitee.scope)?;
    store.delete_account(&invitee.scope, PASSWORD, |_| Ok(()))?;
    assert_eq!(store.invites(&owner.scope)?.available, 1);
    store.set_invite_allowance(USER, 5)?;
    assert_eq!(store.invites(&owner.scope)?.available, 3);
    assert!(matches!(
        store.set_invite_allowance(USER, 1001),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        store.set_invite_allowance("fixture-missing", 1),
        Err(Error::Missing)
    ));

    let operator = store.operator_create_invite(7)?;
    let listed = store.operator_invites()?;
    assert_eq!(listed.len(), 3);
    assert!(
        listed
            .iter()
            .any(|entry| entry.invite.id == operator.invite.id && entry.issuer.is_none())
    );
    assert!(
        listed
            .iter()
            .any(|entry| entry.invite.id == second.invite.id
                && entry.issuer.as_deref() == Some(USER))
    );
    store.operator_revoke_invite(second.invite.id)?;
    assert!(matches!(
        store.operator_create_invite(91),
        Err(Error::Invalid(_))
    ));

    store.delete_account(&owner.scope, PASSWORD, |_| Ok(()))?;
    let mut db = config.connect(NoTls)?;
    let remaining: i64 = db
        .query_one(
            "SELECT count(*) FROM rothcold_onboarding.invites WHERE issuer IS NOT NULL",
            &[],
        )?
        .get(0);
    assert_eq!(remaining, 0);
    Ok(())
}

#[test]
fn github_first_sign_in_redeems_an_invite_and_returning_sign_in_needs_none() -> TestResult {
    let (config, mut store) = database()?;
    store.install_onboarding_schema()?;
    store.prepare_multi_agent(true)?;
    let key = key()?;
    let invite = store.operator_create_invite(1)?;
    let proof = |store: &mut Store, nonce: [u8; 32]| -> TestResult<String> {
        let mut onboarding = store.onboarding(&key, &PIN);
        let intent = onboarding.github_begin(&nonce, GithubCallbackPath::AuthCallback)?;
        let context = onboarding.github_claim(&nonce, &intent.state)?;
        Ok(onboarding.github_verified(context, 4242)?.proof)
    };
    let enroll = |store: &mut Store,
                  nonce: [u8; 32],
                  proof: &str,
                  username: Option<&str>,
                  invite: Option<&str>| {
        store
            .onboarding(&key, &PIN)
            .require_invites(true)
            .github_enroll(
                &nonce,
                proof,
                username,
                invite,
                GithubEnrollment::Native { name: "fixture" },
            )
    };

    let first = proof(&mut store, [41; 32])?;
    assert!(matches!(
        enroll(&mut store, [41; 32], &first, Some(INVITEE), None),
        Err(Error::Invalid("An invite is required"))
    ));
    assert!(matches!(
        enroll(
            &mut store,
            [41; 32],
            &first,
            Some(INVITEE),
            Some("0000-0000-0000")
        ),
        Err(Error::Invalid("Invalid or expired invite"))
    ));
    let device = enroll(
        &mut store,
        [41; 32],
        &first,
        Some(INVITEE),
        Some(&invite.code),
    )?;
    let GithubDevice::Native(device) = device else {
        return Err("expected native device".into());
    };
    assert_active_workspace(&config, &device.scope)?;
    let listed = store.operator_invites()?;
    assert!(listed[0].invite.redeemed_at.is_some());

    let returning = proof(&mut store, [42; 32])?;
    assert!(matches!(
        enroll(&mut store, [42; 32], &returning, None, None)?,
        GithubDevice::Native(_)
    ));
    Ok(())
}
