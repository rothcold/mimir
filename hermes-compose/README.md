# Test the Mimir knowledge base with Docker Compose

Run a separate Hermes Gateway and pair it with Mimir using `/mimir-connect`.
The [handtest configuration](compose.kb-handtest.yaml) stores the plugin, model
settings, conversations and Git keys in a project-specific Docker volume.
It does not mount your personal Hermes profile or require an integration token.

Use a dedicated Mimir test account. Each workspace supports one active Agent.
Approving a replacement can disconnect the existing Gateway, even if you use a
separate Docker volume.

## 1. Prepare the test environment

Use a non-root account with Docker Engine and Docker Compose v2 or later.
Start at the repository root. If you already have the reviewed
`dist/mimir-handtest.bundle` for this checkout, skip the build command.

```sh
script/build --handtest
cd hermes-compose
```

On the Linux machine that hosts the handtest site, the ingress rules block
Docker bridge traffic. The function below uses `compose.host.yaml` to share
the host network. Use it only on a trusted machine. On another LAN machine,
remove the `-f compose.host.yaml` line to use bridge networking.

```sh
kb() {
  docker compose -p mimir-kb-test --env-file /dev/null \
    -f compose.kb-handtest.yaml \
    -f compose.host.yaml \
    "$@"
}
```

Run the remaining commands from `hermes-compose/`. In a new shell, define
`kb` again. Use the same project name to resume a test, or choose a new name
and a different test workspace for another instance.

## 2. Install the plugin once

```sh
kb run --rm installer
```

The installer runs offline after Docker has the image. It checks the bundle's
Git commit, installs the plugin and enables `mimir_workspace` and
`mimir_knowledge` for Mimir. Look for `Mimir handtest installed:` followed by
the [reviewed handtest commit](../docs/hermes-native-plugin.md#private-handtest-install-the-plugin).
If the installer finds an existing profile, do not overwrite it.

## 3. Configure the model and start the Gateway

```sh
kb run --rm gateway hermes model
```

Choose a provider, authenticate at the prompt and select a model. Do not put
API keys in the Compose file or the command line. Then start the Gateway:

```sh
kb up -d gateway
kb ps
```

## 4. Pair with Mimir

Open the local Hermes chat inside the running container:

```sh
kb exec --user hermes gateway hermes chat --cli
```

Enter `/mimir-connect` in Hermes chat, not in the shell. Sign in to the
[Mimir pairing page](https://agent-dev.rothcold.me:8765/connect) with the test
account, enter the code and approve the request. For a fresh test, choose a
new Agent library. The running Gateway picks up approval without a restart.

## 5. Check knowledge access

Start a new thread in [Mimir Web](https://agent-dev.rothcold.me:8765/) and ask:

> List the knowledge libraries you can access and explain your permissions for each.

With knowledge access enabled, expect the global library and the bound Agent
library. If the tool is missing immediately after pairing, wait 30 seconds
for the tool cache to expire and try a new thread. This setup does not enable
the terminal tool for Git writes.

## Manage the test instance

| Command                        | Effect                                      |
| ------------------------------ | ------------------------------------------- |
| `kb ps`                        | Check the Gateway status.                   |
| `kb logs -f --tail=50 gateway` | Follow recent logs locally.                 |
| `kb restart gateway`           | Restart with the same profile.              |
| `kb stop`                      | Stop the container without removing it.     |
| `kb up -d gateway`             | Start or resume the Gateway.                |
| `kb down`                      | Remove the container and keep the profile.  |

Do not add `-v` to `kb down` unless you intend to delete the test profile,
including its pairing state and private keys.

## Manual token mode

The existing `./gateway` helper uses the generic `dist/mimir.bundle` from
`script/build`, not the handtest bundle. Use a different project name for
this mode. It does not support `/mimir-connect` while manual credentials are set.

```sh
./gateway gateway-a install
```

Confirm enablement when prompted, or use `./gateway gateway-a install --enable`
for a non-interactive install. Installation alone needs no `.env` file, CA or
credentials and does not start a Gateway. See the [manual setup guide](../docs/host-hermes-compose.md)
for startup and cleanup. From the repository root, `script/test-hermes-compose-install`
checks installation, repeat installation and local edit protection in a disposable project.
