# Joined Hosted M3 Chromium test

Run from the integrated Server and Web checkout on Linux with unprivileged user/mount/network namespaces, a local Docker daemon on `/var/run/docker.sock` with a cached `postgres:17` image, Chromium, Playwright, OpenSSL, `certutil`, the pinned Node 26.14.0 and pnpm 10.33.0 caches, and cached Rust/WASM dependencies:

```sh
SCREENSHOTS=1 PLAYWRIGHT_DIR=/absolute/path/to/playwright CHROMIUM=/usr/bin/chromium \
  script/test-host-onboarding-web
```

The script builds the Web distribution and starts the normal Node edge. Chromium trusts the ephemeral CA via a fresh NSS database; the edge likewise verifies its configured HTTPS `/noise` upstream. The trusted Web deployment config carries the temporary Host's actual responder pin. All application operations use the real Noise client and Hosted PostgreSQL handlers; the network namespace has only loopback. The PostgreSQL container has no network and shares only a Unix socket in a private temporary parent. No production credentials, account rows, provider requests, or deployment are involved.

**Normal and test-trust executables.** The script builds an unmodified Host first, then builds the same disposable Rust source copy with exactly two checked trust-store substitutions in `host_onboarding/providers.rs`: trust only a generated CA for GitHub and trust only the same CA for SMTP. Both builds use Cargo's development profile; the fixed URLs, TLS hostname verification, proxy and redirect prohibitions, provider payloads, pin verification, and migrations are unchanged. The mount namespace resolves `github.com` and `api.github.com` to loopback from fixture-only hosts files. There are no runtime trust overrides or alternate provider URLs in the released Host. Never ship the test-trust executable or its root; both builds and the CA are deleted at exit.

The TLS-authenticated SMTP relay captures the actual delivered RFC822 letters; Chromium reads the one-time code only from the letter. The isolated GitHub server handles consent, returns the exact `iss` on success and error callbacks, and verifies PKCE and the exact redirect URI per authorization code. Chromium begins one legacy root intent, restarts Host with `/auth/callback`, and completes the legacy exchange before using the dedicated path for new attempts. It verifies manual reachability without a query, URL scrubbing, and rejection of a mismatched callback path or state and empty state or code. The provider returns a stable numeric user ID with no email, including after the simulated provider rename. Against the test-trust Host, the browser drives normal enrollment, an independent pre-verification password-login attempt, a verified email change, consent denial and username cancellation/conflict, account restoration after provider rename, and the shared same-origin account-switch scenario. It then repeats authentication/metadata checks on the unmodified Host with providers and guest onboarding off, using the existing PostgreSQL database and Noise key. `SCREENSHOTS=1` writes desktop and mobile layouts under `.screenshots/host-onboarding` using only synthetic accounts; no code, password, OAuth token, or proof is intentionally captured.

The GitHub first-login username screen must show both legal links before the workspace is created, including after a legacy root callback and when a name must be corrected. Check each link's destination as well as visibility. Reject a new name containing `@` without consuming the valid first-login proof.

In email-only mode the recovery leg waits out the real address cooldown, uses the code from a recovery letter, signs in with the new password and checks that the old browser device cannot restore. The off-mode guest must not see Forgot password. Recovery screenshots are taken before the form contains a code or password.

This fixture does not replace the Hosted upgrade/legacy scenarios, manual Chromium/Safari or iPhone acceptance, or the isolated, real Gateway tests.
