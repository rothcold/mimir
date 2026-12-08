# Hermes adapter

Read the [repository rules](../AGENTS.md) and the [pinned Hermes contract](../README.md) before changing Gateway behavior. Run the commands below from the repository root.

## Package boundaries

- Ship only the Python plugin in `rothcold_agent/`. Keep registration in `__init__.py` and `plugin.yaml`, Gateway event handling in `adapter.py`, and outbound Hosted transport in `integration.py`. Use the pinned Hermes platform APIs and `aiohttp`. Keep self-hosted loopback and Hosted HTTPS separate; neither mode opens the workspace database or starts the server listener.
- Build the wheel with `script/build` using `uv_build`. The native Git plugin is derived from the verified wheel, not the source tree. If you add a shipped module, update the [wheel allowlist](../script/stage_wheel.py) and check the [native package contract](../docs/hermes-native-plugin.md). Keep hand-test templates outside the runtime package.

## Dependencies and checks

- Use `script/uv` with `HERMES_SOURCE` set to a disposable checkout of the pinned Hermes revision and its qualified CPython 3.14 `venv/`. The wrapper selects that interpreter. Do not install or sync into the Hermes venv, or rely on the owner's profile for tests.
- Add a package with `script/uv add --no-sync --no-build <package>`; add `--dev` for development-only tools. Keep [pyproject.toml](pyproject.toml) and `uv.lock` together. A runtime dependency must also be available in the qualified Gateway environment: staging the plugin does not install its Python dependencies.
- Verify the lock with `script/uv lock --check --no-build`. If adapter dependencies need to be installed for local work, use `script/uv sync --locked --no-build --no-install-project` into the adapter's disposable `.venv/`, not `pip install` into Hermes. This environment does not replace the pinned Gateway fixture.
- Run `SCREENSHOTS=1 script/test` and `script/test-gateway` for packaged adapter behavior. For Hosted transport changes also run `script/test-host-hermes`; for native Git package changes run `script/test-hermes-connect --native-package`.
- Update this guide when the plugin layout, Hermes contract or dependency workflow changes.
