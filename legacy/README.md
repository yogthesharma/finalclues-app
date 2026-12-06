# legacy/ — reference only

Copied from the Electron app (fox-ai repo) so jobs can port behaviour. Nothing
here is built or shipped; delete the folder once fox-app reaches parity.

| Path | Port to |
|---|---|
| `renderer/llm-response.html`, `renderer/llm-response/` | Tauri answer/overlay window (markdown, Mermaid, math, focus targets) |
| `renderer/diagram.html`, `renderer/diagram/` | Tauri diagram window |
| `renderer/common/dom-helpers.js`, `lib/markdown.js`, `lib/mathrender.js` | shared web assets |
| `managers/` (window.manager.js, windows/, panel-layout) | Rust window placement, always-on-top, click-through, content protection |
| `preload.js` | the IPC surface the windows used; becomes Tauri commands/events |
| `native/macos-audio-tap/` | Rust audio capture (system audio + mic), see contracts/C3-realtime.md |

Third-party versions used: marked ^15.0.12, mermaid ^11.4.1.
`lib/markdown.js` is MIT (Dominic Baggott, Ash Berlin); keep its notice.
