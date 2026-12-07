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
  Secrets (refresh token) only in the OS keychain, service `finalclues`.
- Verify: `cargo fmt --all --check && cargo clippy --all-targets -- -D warnings && cargo test`.
- No network calls in tests: use traits with fakes / local mock servers.
