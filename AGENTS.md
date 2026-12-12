# fox-app — agent notes

The only thing FinalClues users download: a Rust binary `finalclues` (CLI) plus a
Tauri v2 app it launches (overlay answer window, diagram window, settings
window). It captures audio and screenshots and talks to fox-realtime over
`wss://` and to fox-api over HTTPS.

- Interfaces with other projects are fixed in `contracts/` (C1–C5,
  `protocol-types.json` lists every realtime frame type). Follow them exactly;
  if one looks wrong, stop and say so instead of changing it.
- `legacy/` holds the Electron code being ported. Reference only, never built.
- Config: `~/.config/finalclues/config.toml` (Windows: `%APPDATA%\finalclues\config.toml`).
  Secrets (refresh token) only in a `credentials` file (mode 0600) in the app
  data directory (`~/Library/Application Support/finalclues/` on macOS), never
  in `config.toml` or logs. A file is used instead of the OS keychain because
  ad-hoc signed builds (no Developer ID) make the keychain ask for the login
  password again after every update. The old keychain entry (service
  `finalclues`, account `refresh_token`) is read once and migrated.
- Verify: `cargo fmt --all --check && cargo clippy --all-targets -- -D warnings && cargo test`.
- No network calls in tests: use traits with fakes / local mock servers.

## The desktop UI (React + Tailwind v4)

The overlay window is a React + TypeScript + Tailwind v4 app. The source lives
in `crates/foxai-app/ui-src/`; the build output is committed to
`crates/foxai-app/ui/`, which is the Tauri `frontendDist`. **`cargo build` never
needs Node** — it serves the committed output.

Rebuild the UI after changing anything under `ui-src/`:

```sh
cd crates/foxai-app/ui-src
npm install        # first time, or after a dependency change
npm run build      # tsc --noEmit && vite build  -> ../ui
npm run check      # tsc --noEmit && eslint .
```

- `npm run build` writes `crates/foxai-app/ui/{overlay.html,assets/,vendor/,logo.svg}`.
  Commit that output; it is what ships.
- The entry stays `overlay.html` because `src/windows.rs` opens
  `WebviewUrl::App("overlay.html")`.
- Design tokens come from `fox-site/app/globals.css` (copied into
  `ui-src/src/styles/globals.css`); fonts are bundled locally via
  `@fontsource` (Funnel Sans, Funnel Display, DM Mono) — no runtime webfont
  fetches.
- Mermaid stays a vendored static asset (`ui-src/public/vendor/mermaid.min.js`)
  loaded lazily the first time a diagram appears, so it is not in the main
  bundle.
- `ui-src/PARITY.md` lists every Tauri command, event and DOM behaviour ported
  from the old hand-written UI and where it lives now.

The old hand-written UI (`overlay.{html,js,css}`, `settings-view.{js,css}`,
`theme.css`, `icons.js`, `bridge.js`, `dom-helpers.js`, `focus-targets.js`,
`mathrender.js`, `markdown.js`) was removed; `ui/` now holds only the build
output.

