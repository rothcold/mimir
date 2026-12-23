# Mimir Hosted on one VPS with rootless Podman

This guide installs the official Hosted service on one Debian 13 server. Caddy runs on the host and terminates HTTPS. PostgreSQL, the server and the Web edge run as rootless Podman containers under a dedicated user, started by systemd through Quadlet. Backups go to Google Drive through restic and rclone.

`script/test-host-podman` runs these steps in a disposable Debian 13 system container. Run it after you change a file in this directory.

| Part                     | Runs as                         | Network                        | Data                                |
| ------------------------ | ------------------------------- | ------------------------------ | ----------------------------------- |
| Caddy                    | `caddy` (Debian service)        | Public 80 and 443              | Certificates in `/var/lib/caddy`    |
| `rothcold-postgres`      | `rothcold-host`, rootless       | None (Unix socket only)        | Volume `rothcold-pgdata`            |
| `rothcold-host`          | `rothcold-host`, rootless       | Host: loopback and public 8768 | Volume `rothcold-host-state`        |
| `rothcold-web`           | `rothcold-host`, rootless       | Host: `127.0.0.1:8765`         | Release files, read-only            |
| Backup and ledger timers | `rothcold-host`, systemd timers | Outbound to Google Drive       | restic repository and ledger copy   |

The server and the Web edge use host networking because the browser Noise and connector listeners must be loopback addresses that Caddy can reach. Nothing is published through Podman, so ufw controls every open port.

The files use these names and addresses. Replace `ops@example.com` with your email address for Let's Encrypt notices.

| Value                               | Use                                       |
| ----------------------------------- | ----------------------------------------- |
| `https://mimir.rothcold.me`         | Web origin: browser app and browser Noise |
| `mimir.rothcold.me:8768`            | iPhone native Noise endpoint              |
| `https://mimir-connect.rothcold.me` | Hermes connector origin                   |
| `207.148.79.53`                     | Public IPv4 address of `ginnungagap`      |

## 1. Build a release

On your build machine, from the repository root, with the toolchain in [AGENTS.md](../AGENTS.md):

```sh
script/host-release
scp -r host-podman dist/host-release/mimir-host-$(git rev-parse --short=12 HEAD).tar.gz ginnungagap:
```

`script/host-release` stops if the binary needs a newer glibc than Debian 13 has. The archive contains `SHA256SUMS` for its files and the Hermes connector guide `web/connect.md` (section 10).

## 2. Prepare the server

Do these steps as your login user with sudo.

1. Allow SSH keys only. Keep your current session open until a new login works.

   ```sh
   chmod 600 ~/.ssh/authorized_keys
   printf 'PasswordAuthentication no\nKbdInteractiveAuthentication no\nPermitRootLogin no\n' |
       sudo tee /etc/ssh/sshd_config.d/10-keys-only.conf
   sudo sshd -t && sudo systemctl reload ssh
   ```

2. Open only SSH, HTTP, HTTPS and native Noise:

   ```sh
   sudo ufw allow 22/tcp && sudo ufw allow 80/tcp && sudo ufw allow 443/tcp && sudo ufw allow 8768/tcp
   sudo ufw enable && sudo ufw status verbose
   ```

3. Update the system and install the packages from Debian:

   ```sh
   sudo apt update && sudo apt full-upgrade
   sudo apt install podman uidmap passt catatonit systemd-container restic
   ```

4. Install Caddy from its official repository. Debian's Caddy is too old for this configuration.

   ```sh
   sudo apt install --yes debian-keyring debian-archive-keyring apt-transport-https curl
   curl -1sLf 'https://dl.cloudsmith.io/public/caddy/stable/gpg.key' | sudo gpg --dearmor -o /usr/share/keyrings/caddy-stable-archive-keyring.gpg
   curl -1sLf 'https://dl.cloudsmith.io/public/caddy/stable/debian.deb.txt' | sudo tee /etc/apt/sources.list.d/caddy-stable.list
   sudo chmod o+r /usr/share/keyrings/caddy-stable-archive-keyring.gpg /etc/apt/sources.list.d/caddy-stable.list
   sudo apt update && sudo apt install caddy
   sudo systemctl stop caddy
   ```

   Automatic updates do not include this repository. Run `sudo apt upgrade` monthly, or add the `o=` value from `apt-cache policy caddy` to `Unattended-Upgrade::Origins-Pattern`.

5. Install rclone from a signed release. Debian's rclone is from 2022. Get the current version from <https://rclone.org/downloads/>.

   ```sh
   cd "$(mktemp -d)"
   V=v1.xx.x
   curl -fsSLO "https://downloads.rclone.org/$V/rclone-$V-linux-amd64.deb"
   curl -fsSLO "https://downloads.rclone.org/$V/SHA256SUMS"
   curl -fsSL https://rclone.org/KEYS | gpg --import
   gpg --verify SHA256SUMS        # the key must be FBF737ECE9F8AB18604BD2AC93935E02FF3B54FA
   gpg --output SHA256SUMS.signed --decrypt SHA256SUMS
   sha256sum -c --ignore-missing SHA256SUMS.signed
   sudo apt install "./rclone-$V-linux-amd64.deb"
   ```

6. Point the DNS records (A `207.148.79.53`, and AAAA for the server's IPv6 address) for `mimir.rothcold.me` and `mimir-connect.rothcold.me` to the server. In Cloudflare, set both records to DNS only, not Proxied. The proxy does not forward port 8768, so the iPhone cannot connect through it. HTTPS must also end at Caddy on this server. Check from the server: `getent ahosts mimir.rothcold.me` must show only the server's addresses.

## 3. Service user

The service user has no password, no SSH key and no sudo. Its containers cannot get root on the host.

```sh
sudo useradd --create-home --shell /bin/bash rothcold-host
grep rothcold-host /etc/subuid /etc/subgid
sudo loginctl enable-linger rothcold-host
sudo cp -R ~/host-podman ~/mimir-host-*.tar.gz /home/rothcold-host/
sudo chown -R rothcold-host:rothcold-host /home/rothcold-host
sudo machinectl shell rothcold-host@
```

If `grep` shows no range, run `sudo usermod --add-subuids 200000-265535 --add-subgids 200000-265535 rothcold-host` with a range that no other line uses. Do sections 4 to 6 and 8 in the `machinectl` shell. `podman info --format '{{.Host.Security.Rootless}}'` must print `true` there.

## 4. Install the files

As `rothcold-host`, replace `0123456789ab` with the 12-character commit in the archive name. `mimir-host-<commit>.tar.gz` extracts to `rothcold-host-<commit>/` to preserve existing deployment paths.

```sh
revision=0123456789ab
R=rothcold-host-$revision
mkdir -p ~/rothcold/releases ~/rothcold/secrets ~/.config/containers/systemd ~/.config/systemd/user
chmod 700 ~/rothcold ~/rothcold/secrets
tar -C ~/rothcold/releases -xzf ~/mimir-host-"$revision".tar.gz
(cd ~/rothcold/releases/$R && sha256sum --quiet -c SHA256SUMS)
ln -sfn $R ~/rothcold/releases/current
ln -sfn $R ~/rothcold/releases/previous
cp -R ~/host-podman/bin ~/host-podman/postgres-init ~/rothcold/
cp ~/host-podman/quadlet/* ~/.config/containers/systemd/
cp ~/host-podman/systemd/* ~/.config/systemd/user/
install -m 0600 ~/host-podman/config/host.env.example ~/rothcold/host.env
install -m 0600 ~/host-podman/config/web.env.example ~/rothcold/web.env
install -m 0600 ~/host-podman/config/backup.env.example ~/rothcold/backup.env
cp ~/host-podman/config/web.json.example ~/rothcold/web.json
```

The files already contain the names and the address from the table at the top. If you change one, `ROTHCOLD_WEB_ORIGIN` and `ROTHCOLD_NOISE_WS_ORIGIN` must stay the same origin. Podman reads the env files literally: do not add quotes, or a comment or space after a value. `ROTHCOLD_NOISE_NATIVE_BIND` and `ROTHCOLD_NOISE_WS_BIND` must be literal `IP:port` addresses, not host names. To see the exact values, run `grep -E '^ROTHCOLD_NOISE_(NATIVE|WS)_BIND' ~/rothcold/host.env | cat -A`: each line must end with the port and `$`.

## 5. Secrets

Podman stores the secrets for the service user. Configuration files and command lines never contain them.

```sh
random() { head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n'; }
random | podman secret create rothcold-pg-superuser -
app=$(random)
printf %s "$app" | podman secret create rothcold-pg-app -
printf 'host=/var/run/postgresql user=rothcold_host dbname=rothcold password=%s' "$app" |
    podman secret create rothcold-host-database-url -
unset app
random >~/rothcold/secrets/restic-password
cat ~/rothcold/secrets/restic-password
```

Save the restic password in your password manager now. Without it, a backup cannot be restored on a new server. The database passwords do not need a copy: a restore creates a new database.

## 6. First start

```sh
R=$(basename "$(readlink -f ~/rothcold/releases/current)")
cd ~/rothcold/releases/current
podman build --tag localhost/rothcold-host:$R .
podman tag localhost/rothcold-host:$R localhost/rothcold-host:current
podman run --rm --network=none --env-file ~/rothcold/host.env \
    --volume rothcold-host-state:/var/lib/rothcold localhost/rothcold-host:current noise-pin
```

`noise-pin` creates the Noise identity once and prints the public pin. Replace `REPLACE_WITH_NOISE_PIN` in `~/rothcold/web.json` with it, and keep a copy for the iPhone app configuration. The server does not create a missing identity at startup, and a new identity changes the pin for every client.

```sh
systemctl --user daemon-reload
systemctl --user start rothcold-postgres rothcold-host rothcold-web
systemctl --user enable --now podman-auto-update.timer
podman exec -it rothcold-host rothcold-agent create-account rothcold
podman healthcheck run rothcold-host && echo healthy
```

The first start pulls the PostgreSQL and Node images and creates the database. The units start again after a reboot because they are installed for `default.target`.

## 7. Caddy

As your login user:

```sh
sudo install -m 0644 /home/rothcold-host/host-podman/config/Caddyfile.example /etc/caddy/Caddyfile
sudoedit /etc/caddy/Caddyfile        # email address
sudo caddy validate --config /etc/caddy/Caddyfile
sudo systemctl enable --now caddy
curl -sSI https://mimir.rothcold.me/ | head -1
```

The admin API is off. After each Caddyfile change, run `caddy validate` and `sudo systemctl restart caddy`; `reload` does not work.

Open `https://mimir.rothcold.me/` and sign in with the account from section 6.

## 8. Backups

The nightly job dumps PostgreSQL, then backs up the dump, the server data directory (attachments and the Noise identity) and the settings to restic. For a dump with the knowledge schema, the running Host also creates a Git bundle per nonempty library under its write lock. The backup includes the bundles and a manifest, never the live repositories. Install both `bin/rothcold-backup` and `bin/backup-excludes` before enabling knowledge. If the knowledge schema exists but the service or feature is off, the backup fails rather than silently omitting repositories. It keeps 30 daily snapshots and removes older data from the repository at once (`--max-unused 0`), which keeps the promise that deleted accounts leave the backups within 30 days. A second timer copies the deletion ledger every 5 minutes. The ledger is never part of a snapshot, so a restore always gets the newest one.

1. In Google Cloud Console, create an OAuth client of type Desktop app for the Google Drive API. Publish the app (Audience, Publish app). An app in Testing gets tokens that expire after 7 days, and backups then stop.
2. As `rothcold-host`, run `rclone config` and create a remote named `gdrive`: type `drive`, your client ID and secret, scope `drive.file`, and in the advanced settings `use_trash = false`. Answer `n` to the browser question and run the printed `rclone authorize` command on a computer with a browser. `drive.file` lets the server see only the files that rclone creates, not the rest of your Drive. Without `use_trash = false`, removed backup data stays in the Drive trash for 30 more days.
3. Start the repository and the timers:

   ```sh
   set -a; . ~/rothcold/backup.env; set +a
   RESTIC_PASSWORD_FILE=~/rothcold/secrets/restic-password restic init
   systemctl --user daemon-reload
   systemctl --user enable --now rothcold-backup.timer rothcold-ledger-sync.timer
   systemctl --user start rothcold-backup
   RESTIC_PASSWORD_FILE=~/rothcold/secrets/restic-password restic snapshots
   ```

Do a restore test (section "Restore") before you invite users.

## 9. Registration and invites

Registration needs authenticated SMTP with TLS. See [Hosted onboarding](../docs/host-onboarding.md) for each setting.

1. In `~/rothcold/host.env`, set `ROTHCOLD_HOST_REGISTRATION=email`, `ROTHCOLD_HOST_INVITES=1` and the `ROTHCOLD_HOST_SMTP_*` values.
2. Create the two secrets as `rothcold-host`. Podman secrets belong to one user: a secret that your login user creates is not visible to the service.

   ```sh
   head -c 32 /dev/urandom | base64 | tr '+/' '-_' | tr -d '=\n' | podman secret create rothcold-host-onboarding-key -
   read -rsp 'SMTP password: ' smtp; echo
   printf %s "$smtp" | podman secret create rothcold-host-smtp-password - && unset smtp
   podman secret ls
   ```

   The list must show `rothcold-host-onboarding-key` and `rothcold-host-smtp-password`. If one is missing, the server does not start: Podman reports `no secret with name or id`.
3. In `~/.config/containers/systemd/rothcold-host.container`, remove the `#` from the two matching `Secret=` lines.
4. Run `systemctl --user daemon-reload && systemctl --user restart rothcold-host`.
5. Create an invite: `podman exec rothcold-host rothcold-agent invite create`. Share it as `https://mimir.rothcold.me/#invite=CODE`. Signed-in users can also create invites in Settings.

For GitHub sign-in as well, do the steps above, then:

1. On GitHub, open Settings, Developer settings, OAuth Apps, New OAuth App. Use an OAuth App only for Mimir, not a GitHub App. Set the homepage URL to `https://mimir.rothcold.me` and the authorization callback URL to `https://mimir.rothcold.me/auth/callback`. Copy the client ID, generate a client secret and copy it; GitHub shows it only once.
2. Store the secret as `rothcold-host`:

   ```sh
   read -rsp 'GitHub client secret: ' gh; echo
   printf %s "$gh" | podman secret create rothcold-host-github-secret - && unset gh
   podman secret ls
   ```

3. In `~/rothcold/host.env`, set `ROTHCOLD_HOST_REGISTRATION=1`, `ROTHCOLD_HOST_GITHUB_CLIENT_ID` and `ROTHCOLD_HOST_GITHUB_CALLBACK=https://mimir.rothcold.me/auth/callback`. The callback must be the same as on GitHub, with no trailing slash.
4. Remove the `#` from the `rothcold-host-github-secret` line in `rothcold-host.container`, then run `systemctl --user daemon-reload && systemctl --user restart rothcold-host`. Check `journalctl --user -u rothcold-host -e`: an invalid setting stops the server before it opens the database.

To change a secret later, create it again with `podman secret create --replace` and restart `rothcold-host`. The container reads secrets only when it starts.

## 10. Agent pairing (Connect Hermes)

Pairing lets each user connect a Hermes agent from Settings, section 04 (Connect agent). It needs the published connector release [`hermes-connect-v1.0.1`](https://github.com/rothcold/mimir/releases/tag/hermes-connect-v1.0.1). That release is built for `https://mimir.rothcold.me` and `https://mimir-connect.rothcold.me`. If you change one of these names, publish a new connector release first.

1. As `rothcold-host`, add the pairing entry to `~/rothcold/web.json`. The checksum is from the guide in the current release:

   ```sh
   guide=$(sha256sum ~/rothcold/releases/current/web/connect.md | cut -d' ' -f1)
   sed -i "s|^\(\s*\"pin\": \"[0-9a-f]\{64\}\"\)$|\1,\n\t\t\"pairing\": { \"version\": 1, \"origin\": \"https://mimir.rothcold.me\", \"guideSha256\": \"$guide\" }|" ~/rothcold/web.json
   grep -c guideSha256 ~/rothcold/web.json
   ```

   `grep` must print `1`. The command adds a line after the `pin` line of the file from section 4. If `grep` prints `0`, edit the file by hand: add `"pairing": { "version": 1, "origin": "https://mimir.rothcold.me", "guideSha256": "<checksum>" }` as the last member of the `official` object. The origin must be the same as `ROTHCOLD_WEB_ORIGIN`.
2. Turn on pairing in the server and restart both units:

   ```sh
   echo ROTHCOLD_HOST_AGENT_PAIRING=1 >> ~/rothcold/host.env
   systemctl --user restart rothcold-host rothcold-web
   ```

   If `rothcold-web` does not start, read `journalctl --user -u rothcold-web -e`. A missing guide or an incorrect checksum stops it.
3. As your login user, open the Caddyfile with `sudoedit /etc/caddy/Caddyfile`. Under `mimir-connect.rothcold.me`, remove the `#` from each line of the `@pairing` matcher and of the `handle @pairing` block. Then:

   ```sh
   sudo caddy validate --config /etc/caddy/Caddyfile
   sudo systemctl restart caddy
   curl -s https://mimir.rothcold.me/connect.md | sha256sum
   ```

   The last command must print the checksum from step 1.
4. Sign in at `https://mimir.rothcold.me`. Settings shows section 04 with Connect Hermes.

To connect an agent, the user follows `https://mimir.rothcold.me/connect.md`. The Hermes operator verifies and installs the connector release outside Hermes chat and starts the Gateway. Then the user sends `/mimir-connect` in Hermes chat, enters the code in Mimir and selects Allow connection.

To turn pairing off, remove the `ROTHCOLD_HOST_AGENT_PAIRING` line and the `pairing` entry, put the `#` back in the Caddyfile and restart the three services. Settings then hides section 04, including Disconnect for agents that are already connected.

## 11. Knowledge base (optional)

The knowledge base is off by default. Section 4 does not install its Git entry: the unit files are in `host-podman/knowledge/`, not in `quadlet/`, so systemd never starts the Git container until you do these steps. The knowledge base requires Agent pairing (section 10). See the [knowledge base contract](../docs/knowledge-base-contract.md) and [ADR 0003](../docs/adr/0003-knowledge-git-entry.md).

1. Allow the Git port: `sudo ufw allow 2222/tcp`.
2. As `rothcold-host`, install the units, build the Git image from the current release and create the SSH host key:

   ```sh
   cp ~/host-podman/knowledge/* ~/.config/containers/systemd/
   systemctl --user daemon-reload
   ctx=$(mktemp -d)
   cp ~/rothcold/releases/current/rothcold-agent ~/rothcold/releases/current/LICENSE ~/host-podman/git/sshd_config "$ctx"/
   podman build --tag localhost/rothcold-git:current --file ~/host-podman/git/Containerfile "$ctx"
   rm -rf "$ctx"
   podman volume create --ignore rothcold-git-hostkey
   podman run --rm --user 0 --entrypoint sh --volume rothcold-git-hostkey:/etc/mimir-git localhost/rothcold-git:current \
       -c 'ssh-keygen -q -t ed25519 -N "" -f /etc/mimir-git/ssh_host_ed25519_key && chown 10001:10001 /etc/mimir-git/ssh_host_ed25519_key'
   podman run --rm --entrypoint cat --volume rothcold-git-hostkey:/etc/mimir-git:ro localhost/rothcold-git:current \
       /etc/mimir-git/ssh_host_ed25519_key.pub >~/rothcold/git_host_keys.pub
   ```

3. In `~/rothcold/host.env`, remove the `#` from the four knowledge lines. Set `ROTHCOLD_HOST_GIT_URL` to the public SSH base URL, not a repository path. With port 2222, users copy addresses such as `ssh://git@mimir.rothcold.me:2222/rothcold/hermes.git`. Only if public port 22 routes to the Git entry, use `ssh://git@mimir.rothcold.me` for addresses such as `git@mimir.rothcold.me:rothcold/hermes.git`. This setting does not change the listening port.
4. In `~/.config/containers/systemd/rothcold-host.container`, remove the `#` from the two knowledge `Volume=` lines.
5. Run `systemctl --user daemon-reload && systemctl --user restart rothcold-host && systemctl --user start rothcold-git`. The server log must show `Mimir hosted Git entry listening on`.

When you deploy a new release, also rebuild `localhost/rothcold-git:current` with the commands in step 2 (without the host key steps) and restart `rothcold-git`. To turn the knowledge base off, comment the lines again, restart `rothcold-host`, then run `systemctl --user stop rothcold-git` and remove the three knowledge files from `~/.config/containers/systemd/`.

## Daily operation

All commands as `rothcold-host`.

| Task                    | Command                                                                 |
| ----------------------- | ----------------------------------------------------------------------- |
| Status                  | `systemctl --user status rothcold-postgres rothcold-host rothcold-web`  |
| Server log              | `journalctl --user -u rothcold-host -e`                                 |
| Health                  | `podman healthcheck run rothcold-host`                                   |
| Operator commands       | `podman exec -it rothcold-host rothcold-agent invite list`              |
| Last backup             | `journalctl --user -u rothcold-backup -e`                               |

Updates:

- Debian packages update automatically through unattended-upgrades. Caddy and rclone need a manual `apt upgrade`.
- `podman-auto-update.timer` pulls new `postgres:17` and `node:26-trixie-slim` images every night and restarts the changed units. It returns to the previous image when the new container does not start. A PostgreSQL restart also restarts the server.
- The server image uses `debian:trixie-slim`. Rebuild it monthly to get its security fixes: `podman build --pull=always` with the commands in "Deploy a new release".

## Automatic Mimir updates

This optional user timer is separate from Podman's base image updates. Use it only on an existing Debian 13 x86-64 installation with working backup and ledger services. It follows the highest stable `vX.Y.Z` [product release](../README.md#release-a-version) from `rothcold/mimir`, not GitHub's latest-release pointer. It skips drafts, pre-releases and separate Hermes tags. The adapter runs on the user's Gateway. This timer never installs it or restarts a Gateway.

Install Python 3.13 and GitHub CLI 2.106.0 or later with `gh release verify-asset` and `gh attestation verify`. Use the [GitHub CLI Debian repository](https://github.com/cli/cli/blob/trunk/docs/install_linux.md). As `rothcold-host`, copy the following files from a reviewed checkout of this version. Do not replace existing Quadlet, origin, pin, backup or secret settings.

```sh
install -m 0755 ~/host-podman/bin/rothcold-update ~/rothcold/bin/
install -m 0644 ~/host-podman/systemd/rothcold-update.{timer,service} ~/host-podman/systemd/rothcold-backup.service \
    ~/.config/systemd/user/
for unit in rothcold-host rothcold-web rothcold-git; do
    install -Dm 0644 ~/host-podman/update-guard.conf \
        ~/.config/systemd/user/$unit.service.d/update-guard.conf
done
systemctl --user daemon-reload
```

Create a read-only GitHub token for `rothcold/mimir` with Contents and Attestations read permissions. Store only its value in `~/rothcold/secrets/github-token` (owner `rothcold-host`, mode `0600`). Do not put the value in a unit, environment file or command line. The service passes the systemd credential only to `gh`. Check the backup and preview the update before enabling it:

```sh
systemctl --user start rothcold-backup.service
CREDENTIALS_DIRECTORY="$HOME/rothcold/secrets" ~/rothcold/bin/rothcold-update --check
systemctl --user enable --now rothcold-update.timer
systemctl --user list-timers rothcold-update.timer
journalctl --user -u rothcold-update.service -e
```

The first check is five minutes after the user manager starts, then every 30 minutes with up to two minutes of jitter. For an immediate check and installation, use `systemctl --user start rothcold-update.service`. Stop the timer before manual maintenance. Ensure that no update is running. Never run the installer as root.

Before extraction, the updater checks the installed commit's ancestry, the candidate's membership in `main`, GitHub's immutable release and asset attestations, and the build provenance for the exact repository, workflow, tag and commit. It checks the extracted files against `SHA256SUMS`. A dirty or unrecognized current directory and private handtest downloads are not supported. The first installation must have a `current` link as in section 4.

It builds the new images before taking a blocking backup. A verification, build or backup failure leaves the running version in place. During cutover expect a short outage. The updater keeps `previous`, rotates `current`, and changes only the verified guide digest if pairing is on. It starts the server, which can migrate PostgreSQL, checks readiness, starts Web and the previously active Git entry if present, and checks the Web asset digest on loopback. Old releases and images are not pruned automatically.

A failed cutover stops the application units and emits a critical journal message. Monitor the journal and failed units. `~/rothcold/update-failed` prevents application restarts and further automatic installations. `~/rothcold/update-pending` without a live updater indicates an interrupted cutover. The application units cannot start with that marker unless the updater holds the startup lock after switching both files and images. A reboot or process death releases the lock. Nightly backups skip while either marker exists, so the snapshot from before the cutover stays in the repository. In either case, stop the update and backup timers, check the journal, database schema, release links, image tags and guide digest. Prefer fixing forward. If the schema changed, follow [Restore](#restore) before running an older binary. Replace `latest` in the restore command with the ID of the last snapshot before the cutover. `restic snapshots` shows the times. The updater never restores a database or the deletion ledger. Only after selecting compatible files and data, remove the failure or interruption marker, start the units, verify health and re-enable both timers.

## Deploy a new release

Build and copy the release as in section 1. As `rothcold-host`, replace `0123456789ab` with the new 12-character commit:

```sh
revision=0123456789ab
systemctl --user start rothcold-backup      # a schema upgrade cannot be undone without it
R=rothcold-host-$revision
tar -C ~/rothcold/releases -xzf ~/mimir-host-"$revision".tar.gz
(cd ~/rothcold/releases/$R && sha256sum --quiet -c SHA256SUMS)
# With pairing on (section 10): use the guide of the new release.
guide=$(sha256sum ~/rothcold/releases/$R/web/connect.md | cut -d' ' -f1)
sed -i "s/\"guideSha256\": *\"[0-9a-f]*\"/\"guideSha256\": \"$guide\"/" ~/rothcold/web.json
ln -sfn "$(readlink ~/rothcold/releases/current)" ~/rothcold/releases/previous
ln -sfn $R ~/rothcold/releases/current
cd ~/rothcold/releases/current
podman build --tag localhost/rothcold-host:$R .
podman tag localhost/rothcold-host:$R localhost/rothcold-host:current
systemctl --user restart rothcold-host rothcold-web
```

The Web edge also serves the assets of `previous`, so pages that are already open keep working.

To roll back a release that did not change the database schema, point `current` back, tag the old image as `current` and restart both units. If the new release migrated the schema, the old server cannot start on it: restore the backup from before the update.

## Restore

On a new server, do sections 2 to 5 first (new database passwords are correct), then configure the `gdrive` remote as in section 8, and copy the saved restic password to `~/rothcold/secrets/restic-password`. Keep ingress and the Git service stopped. Stop the backup and ledger timers before replacing any data. Use the latest independent deletion ledger, not an empty replacement. Run the commands as `rothcold-host` in one shell. Stop on any error.

```sh
set -eu
systemctl --user stop rothcold-backup.timer rothcold-ledger-sync.timer
systemctl --user stop rothcold-backup.service rothcold-ledger-sync.service
systemctl --user stop rothcold-web rothcold-host rothcold-postgres
podman volume rm rothcold-host-state rothcold-pgdata rothcold-pgsocket
set -a; . ~/rothcold/backup.env; set +a
export RESTIC_PASSWORD_FILE=~/rothcold/secrets/restic-password
test ! -e ~/rothcold/restore
podman unshare restic restore latest --tag rothcold --target ~/rothcold/restore
staging=$HOME/rothcold/restore/home/rothcold-host/rothcold/backup-staging
# On a new machine, restore host.env, web.env and web.json from the parent of $staging now.
systemctl --user start rothcold-postgres
podman exec -i rothcold-postgres sh -c 'PGPASSWORD=$(cat /run/secrets/rothcold-pg-app) exec pg_restore --host=/var/run/postgresql --username=rothcold_host --dbname=rothcold --no-owner --no-privileges --exit-on-error' \
    <"$staging/rothcold.pgdump"
podman run --rm --entrypoint /bin/true --volume rothcold-host-state:/var/lib/rothcold localhost/rothcold-host:current
state=$(podman volume inspect --format '{{.Mountpoint}}' rothcold-host-state)
podman unshare cp -a ~/rothcold/restore$state/data/. "$state/data/"
podman unshare rclone copyto "$ROTHCOLD_LEDGER_REMOTE/deleted-accounts" "$state/ledger/deleted-accounts"
podman unshare sh -c 'chown 10001:10001 "$1" && chmod 0600 "$1"' sh "$state/ledger/deleted-accounts"
podman exec -i rothcold-postgres pg_restore --list <"$staging/rothcold.pgdump" >"$staging/toc"
if grep -q ' TABLE rothcold_host knowledge_keys ' "$staging/toc"; then
    podman unshare install -o 10001 -g 10001 -m 0600 /dev/null "$state/data/.knowledge-restore-required"
    podman unshare cp -a "$staging/knowledge" "$state/knowledge-snapshot"
    podman run --rm --network=none --env-file ~/rothcold/host.env \
        --secret rothcold-host-database-url,type=env,target=ROTHCOLD_HOST_DATABASE_URL \
        --volume rothcold-host-state:/var/lib/rothcold --volume rothcold-pgsocket:/var/run/postgresql \
        localhost/rothcold-host:current knowledge restore /var/lib/rothcold/knowledge-snapshot
    podman unshare rm -rf -- "$state/knowledge-snapshot"
else
    [ "$?" -eq 1 ] || exit 1
fi
podman unshare rm -rf ~/rothcold/restore
systemctl --user start rothcold-host rothcold-web
systemctl --user start rothcold-backup.timer rothcold-ledger-sync.timer
```

The restored data directory keeps the Noise identity, so the pin and all client configurations stay the same. Devices signed in after the backup must sign in again. The offline `knowledge restore` command replays the ledger, verifies the manifest and bundles, removes stale pending items and orphan refs, and rebuilds attachment links from Git `main`. A missing bundle is not an empty library. If restore fails, do not remove `.knowledge-restore-required` or start the services. Fix the cause and repeat the restore with a fresh database and volume. For a knowledge deployment, verify the Git host keys and configuration from section 11 before starting the Git service. Users must upload their Git public keys again and regenerate Agent keys. A normal backup never changes keys.

## Not in this guide

- The iPhone app configuration. In `ios-official.json` (see [iPhone wiring](../docs/noise-ios.md)), use `"endpoint": "mimir.rothcold.me:8768"` and the pin from section 6. The native listener is IPv4 only; the app falls back to IPv4 when the AAAA address refuses the connection.
- Monitoring and alerts for health, disk space and backup age.
