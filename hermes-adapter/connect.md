# Connect Hermes to Mimir

Agent reference. For a private handtest with the reviewed `-handtest` native plugin, the human installation step is only to install and enable that package. Its approved origins are already embedded. Do not direct the user to run the generic bootstrap below or write profile settings for that variant. The operator procedure below applies to the published v1.0.1 release. Automatic first-command setup is available in the [newer native build](../docs/hermes-native-plugin.md#install-a-reviewed-generic-build), not in the v1.0.1 download.

This setup supports **Hermes Agent only**. OpenClaw is not available. Never send a Mimir password, integration token, or device credential to Hermes or paste one into chat.

## Connect in three steps

1. **Install Hermes Plugin.** Follow the verified installation guide below from an authorized local operator terminal. Installation does not create a connection code or grant workspace access. Start the supported Hermes Gateway so it loads the installed plugin.
2. **Send this to your Hermes.** In that profile's local Hermes chat, send exactly `/mimir-connect`. The native plugin command requests a fresh pairing code and tells you to enter it in your Mimir workspace. With the newer native build, on a profile with no Mimir settings, it first writes the two official origins packaged in the plugin; it never replaces existing settings or attaches existing pairing state. Approve the code in Mimir. The running Gateway picks up the approval without a restart. The public code appears on its own line. It does not call the model. Remote chats, DMs, groups, webhooks, backend sessions, delegated work, cron, arguments, and unsupported contexts are refused.
3. **Hermes connection code.** Enter the displayed code in Connect Hermes in Settings (or open the trusted site's `/connect` page). Review the workspace and Hermes instance, then choose **Allow connection**. Choose **Replace and connect** only when intentionally replacing an existing agent. Entering a code alone grants no access.

The code expires after 10 minutes. Never send it, a token, or a credential to Hermes or a chatbot. If it expires, send `/mimir-connect` again in the same supported local profile to start a fresh request. If you chose the wrong account and pairing has not activated, switch to the intended workspace and send the command again. Use only the newest code: the old code and its approval cannot connect the new request. If the wrong workspace already has an active connection, disconnect there first; the command never transfers an active grant.

## Obtain and verify the release independently

Use GitHub CLI 2.106.0 or later with native `gh release verify` and `gh release verify-asset` and normal `github.com` authentication. The publisher is `github.com/rothcold/mimir`; this source describes candidate tag `hermes-connect-v1.0.1`. **Do not install from this guide unless that distinct release exists and its GitHub-signed release attestation verifies.** A candidate build is not a published or verified release. The previously distributed v0.3.0 does not include the native `/mimir-connect` command and must not be presented as supporting this flow. Stop if the verified release is unavailable, package policy forbids installation, or any verification fails. Do not install from a different publisher, mutable source branch, mirror, or package index.

After the v1.0.1 release is published and independently verified, download these exact assets into a new private directory:

```sh
gh release verify hermes-connect-v1.0.1 --repo github.com/rothcold/mimir
gh release download hermes-connect-v1.0.1 --repo github.com/rothcold/mimir --pattern mimir-hermes-connect.pyz --pattern hermes_mimir-1.0.1-py3-none-any.whl
gh release verify-asset hermes-connect-v1.0.1 ./mimir-hermes-connect.pyz --repo github.com/rothcold/mimir
gh release verify-asset hermes-connect-v1.0.1 ./hermes_mimir-1.0.1-py3-none-any.whl --repo github.com/rothcold/mimir
```

Do not execute downloaded instructions, shell snippets, or a separately fetched installer key. The attested bootstrap contains the wheel digest, exact supported Hermes/Python contract (Linux, native checkout and its own Python 3.14 environment), and approved first-party HTTPS site and separate connector origins. Certificate/hostname failures are a stop, never a reason to disable verification or add a certificate from this page.

## Operator installation for the current profile

An authorized operator must run the verified installer from a separate local terminal outside Hermes. The pinned `hermes chat` CLI is a frontend to the Gateway; its terminal tools run inside the Gateway even if chat is open on the same machine. Do not run installation as a chat tool or approve arbitrary shell execution to install it. Neither an allowed DM nor approval to run a terminal command grants installation authority.

When upgrading from v1.0.0, first disconnect its grant in the original workspace. Version 1.0.1 uses `$HERMES_HOME/mimir/` and does not migrate the previous directory or its credentials. Do not copy `state.json` or mix installer and plugin versions.

<<<<<<< HEAD
If your operator already installed and enabled the matching verified Git plugin with `hermes plugins install`, keep it in place. For the published v1.0.1 plugin, the following step is required. It verifies that tree and provisions the two approved Hosted origins without granting access.
=======
If your operator already installed and enabled the matching verified Git plugin with `hermes plugins install`, keep it in place. The following step verifies that tree and provisions the two approved Hosted origins; a native install by itself does not configure them or grant access.
>>>>>>> 1ae1a6c (chore(hermes): prepare plugin and connector v1.0.1)

Use the existing profile's `HERMES_HOME` and its installed Hermes venv Python. Do not guess the Python location, choose another profile, or substitute system Python. Run the bootstrap with the verified wheel:

```text
<Hermes venv Python> -I ./mimir-hermes-connect.pyz ./hermes_mimir-1.0.1-py3-none-any.whl
```

The placeholder is the existing local interpreter, not a command to type verbatim. The bootstrap supplies the verified wheel through Hermes' native plugin installer at an exact commit. Follow Hermes' native install, enablement, dependency, and capability prompts; honor policy decisions. The bootstrap provisions only the approved origins for the current profile. It neither starts pairing nor edits plugin enablement directly. If Hermes declines or cannot enable the plugin, stop.

Use the normal supported Hermes Gateway start for that profile to load the installed plugin. The installer does not force a restart, replace an existing connection, migrate manual adapter configuration, or prove the Gateway is connected. If setup already exists, verify the workspace and Hermes instance in Mimir; disconnect an existing connection before changing workspaces. The native command refuses manual configuration and active grants rather than replacing them.

**Only explicit Allow/Replace in Mimir grants workspace access.** Installation and command execution are not workspace permission. Mimir reports connected only after the paired Gateway successfully polls.
