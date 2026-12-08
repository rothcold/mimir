# Web

Read the [repository rules](../AGENTS.md) first. Run the commands below from the repository root.

## Structure and libraries

- Keep React and TypeScript browser code in `src/`. Route composition belongs in `src/pages/`, bootstrap and routing in `src/app/`, and domain UI and behavior in `src/features/`. Import a feature through its `index.ts` from outside the feature. Shared components, hooks and `src/lib/` must not import features or pages.
- Reuse the themed shadcn controls in `src/components/ui/`: Base UI for interactive primitives, Radix Slot for button composition, `cmdk` for command lists, and `lucide-react` for icons. Use TipTap for the Markdown composer and keep its styles in `src/assets/app.css`. Follow the [theme mapping](../COLORS.md) for visual changes.
- Vite bundles the browser app. Keep assets with stable public URLs in `public/`, the Node edge in `server.mjs`, and the Rust/Wasm Noise codec in `noise-codec/`. Application requests and file bytes go through Noise, not new HTTP endpoints on the edge.

## Dependencies and checks

- Use the Node and pnpm versions pinned in [package.json](package.json) through `script/pnpm`. For a checkout, run `script/pnpm install --frozen-lockfile --ignore-scripts`. To add a package, run `script/pnpm add --save-exact --ignore-scripts <package>@latest`; add `--save-dev` for build or test tools. Keep `package.json` and `pnpm-lock.yaml` together. Do not introduce npm or Yarn lockfiles.
- The codec is a separate Cargo crate. Use `cargo add --manifest-path web/noise-codec/Cargo.toml <crate>` for its dependencies and keep its own `Cargo.lock` current.
- Run `script/test-web` for Biome, TypeScript, unit tests, the codec and the built browser flow. For UI changes use `SCREENSHOTS=1 script/test-web` and inspect desktop and mobile views. See the [Web runbook](../docs/noise-web.md) for prerequisites.
- Update this guide when the Web layout, library choices or dependency workflow changes.
