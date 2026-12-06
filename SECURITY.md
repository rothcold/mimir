# Security policy

## Supported versions

This project is before v1.0.0. Only the latest commit on `main` and the `release/v1.0.0` branch get security fixes. Earlier tags do not get fixes.

## Report a vulnerability

Do not open a public issue, pull request or discussion for a vulnerability.

Report it privately with [GitHub private vulnerability reporting](https://github.com/rothcold/rothcold-agent/security/advisories/new). If you cannot use GitHub, send an email to rothcold@gmail.com.

Include:

- The affected component, version or commit.
- The steps to reproduce the problem, or a proof of concept.
- The effect that you saw, and the effect that you expected.

You will get a reply in 7 days. We will tell you when a fix is available and credit you in the advisory, if you agree.

## Scope

These components are in scope:

- The Rust server in `server/`, which includes the Noise transport, device sessions, Hosted accounts and the `/adapter/*` endpoints.
- The Hermes adapter and plugin in `hermes-adapter/`.
- The Web client and Node edge in `web/`.
- The iPhone app and shared core in `mobile/`.
- The build and packaging scripts in `script/`.

These items are out of scope:

- Vulnerabilities in Hermes or in third-party dependencies. Report them to the upstream project.
- Tests on deployments that you do not own. Use a local or self-hosted instance with synthetic data.
- Denial of service through high request volume.
