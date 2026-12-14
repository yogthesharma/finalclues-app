# FinalClues contracts (v1)

Interfaces between the four FinalClues projects. Every project keeps an identical
copy of this folder in `contracts/`. A change is made here first, the version
in the changed file is bumped, and the copy is updated in every project that
uses it in the same release.

| File | Between | Used by |
|---|---|---|
| [C1-token.md](C1-token.md) | fox-api issues, fox-realtime and fox-app consume | all |
| [C2-device-login.md](C2-device-login.md) | fox-app ↔ fox-api | fox-app, fox-api |
| [C3-realtime.md](C3-realtime.md) | fox-app ↔ fox-realtime | fox-app, fox-realtime |
| [C4-usage.md](C4-usage.md) | fox-realtime → fox-api | fox-realtime, fox-api |
| [C5-notice.md](C5-notice.md) | fox-site, fox-api, fox-app, fox-realtime | all |
| [C6-web-api.md](C6-web-api.md) | fox-site dashboard ↔ fox-api (browser session) | fox-site, fox-api |
| [C8-auth.md](C8-auth.md) | sign-in screens on fox-site, device approval, revocation to fox-realtime, account deletion | all |
| [C7-credits.md](C7-credits.md) | pricing: prepaid USD balance, top-ups from $5, per-minute usage | all |
| [C11-telemetry.md](C11-telemetry.md) | Sentry error reports and PostHog usage analytics, consent, event catalog | all |
| [C12-documents.md](C12-documents.md) | documents: dashboard upload, R2 storage, retrieval in live meetings | fox-site, fox-api, fox-realtime |
| [C13-design-board.md](C13-design-board.md) | design board: blocks, links and operations instead of a replaced diagram | fox-realtime, fox-app |
| [C14-code-coach.md](C14-code-coach.md) | read-only code coach: project detection, git state, proactive notes, screen change detection | fox-app, fox-realtime |
| [C15-topic-judge-and-workspace.md](C15-topic-judge-and-workspace.md) | topic judge and panel history, camera button, project tree, overlay polish | fox-realtime, fox-app |

Brand: [brand/theme.css](brand/theme.css) (colour tokens, light `:root` and `.dark`)
and [brand/logo.svg](brand/logo.svg) (`fill="currentColor"`; always drawn in
`--primary`). Every frontend uses these, never its own palette.

Hostnames use `finalclues.com` until the domain is chosen. Every service reads its
own base URLs from configuration, never from code.

| Name | Value |
|---|---|
| fox-api base | `https://api.finalclues.com` |
| fox-realtime | `wss://rt.finalclues.com/ws` |
| fox-site | `https://finalclues.com` |
| Downloads | `https://dl.finalclues.com` (R2) |

General rules
- All HTTP bodies are JSON, UTF-8, `snake_case` keys. Times are RFC 3339 UTC
  strings in JSON and Unix seconds in JWT claims.
- Errors from fox-api: HTTP status plus `{"error": "<code>", "message": "<text>"}`.
- No secret (provider key, refresh token, signing key) is ever logged.
