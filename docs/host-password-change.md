# Hosted password change: frozen Noise v1 contract

This is a hosted account operation for a live owner device, not an account recovery endpoint. Expose it only after the independently pinned responder has been verified and its encrypted `status` advertises `change_password_v1`. Older Hosted servers and self-hosted servers do not advertise it. There is no HTTP fallback, token-based alternative or protocol version bump. Existing clients that do not know the capability can still sign in.

After native device sign-in/resume or browser device registration/resume on the same verified transport, send one Noise control request:

```json
{"type":"change_password","current_password":"<current>","new_password":"<new>"}
```

Only those two password fields are accepted. The authenticated device identifies the account; do not send a username, pin, device ID, credential, owner token or Hermes token in this request. Client-side confirmation is never sent. The new password uses the account policy: at least 12 Unicode scalar values and at most 512 UTF-8 bytes; the current password must be nonempty and at most 512 UTF-8 bytes. Do not trim or normalize either field. Use masked password fields, clear the transient values after submission, and never write either password to preferences, Keychain/device credentials, logs, screenshots or other network paths.

| Result | Client behavior |
| --- | --- |
| `{"type":"password_changed"}` in the normal bounded Noise result sequence | Commit succeeded. Discard the device credential and cached workspace data; return to normal sign-in. Re-enroll with the new password. |
| `invalid` | Current password did not match, or input violated policy. Show the error without signing out the live device. |
| `rate_limited` | Sign-in and current-password verification share an account-wide limit of eight attempts per 60-second window. Wait before attempting again. The current device is still valid. |
| `unauthorized` | No live authenticated device (including revocation, expiry or a concurrent reset/change). End the local session and require sign-in; do not retry the mutation. |
| Receipt lost/undecodable, or `storage` after submission | Outcome unconfirmed; never automatically retry. Tell the owner to try normal sign-in with the new password first, and use the previous password if sign-in denies the new one. |

On commit, the new Argon2id salt/verifier and account epoch are installed in the same PostgreSQL transaction that revokes **all** device sessions, including the requester and devices on other pins. Other connections fail their next authenticated operation. Existing Hermes grants and connections, workspace data, stable identifiers, and the responder pin are unchanged. Forgotten passwords use the [separate guest recovery contract](host-onboarding.md#forgotten-password) when the verified Host advertises it. The local administrative CLI remains available without mail onboarding.

Mac handoff: the shared Rust `v1::{Capability, Request, Outcome}` types carry this optional contract over native Noise. The Linux tests cover the normal hosted binary and wire shapes; no Swift/UniFFI UI or native device acceptance is part of this change. Use the existing device-only Keychain scope and delete the stored device credential on password-change sign-out; never write passwords to it.
