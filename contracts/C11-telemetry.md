# C11 — Telemetry: error reports (Sentry) and usage analytics (PostHog) (v3)

Written 2026-12-14. v2 2026-12-15: `$ai_generation` from fox-api, `feature` on every
`$ai_generation`, `project_tree_opened`, kill-switch flags (§7), desktop crash
reporting (§8). v3 2026-12-15: launch additions (§9). Plans: `dev/plans/observability.md` and
`dev/plans/observability-launch.md` in the workspace root.

Every project sends **error reports to Sentry** and **usage events to PostHog**.
Both are off when their key is empty (tests, local dev, CI), and nothing is
sent from debug/dev builds unless `FOXAI_TELEMETRY_DEV=1`.

## 1. Hard rules (all projects)

- **No user content, ever.** Never send transcripts, audio, prompts, AI answers,
  agent questions or answers, screenshots, screen text, OCR text, résumé or
  profile text, project or workspace files or file names, meeting titles,
  folder names, notes, emails, names, IP addresses, or full file paths.
- Telemetry carries **counts, durations, enums, booleans, versions and IDs**.
- Every PostHog call goes through one helper per project that **checks the event
  name and every property key against the catalog in section 4** and drops
  anything else (log a warning in dev, silent in prod).
- Paths in error reports have the home folder replaced with `~`.
- Sentry: `send_default_pii = false`, no IP, `include_local_variables = false`
  (Python), request bodies never attached, breadcrumbs from HTTP bodies dropped.
- No PostHog autocapture anywhere. Session replay: website public pages only (§6).
- Telemetry must never block or fail a user action: send in the background,
  swallow and log its own errors, drop events when offline.

## 2. Identity

- PostHog `distinct_id` = the account's user id (UUID, the `sub` claim, C1).
  Never the email. Before sign-in: an anonymous id; on sign-in call `identify`
  with the UUID (website and app).
- Sentry `user = {"id": "<uuid>"}` only.
- Person properties (set on identify or by fox-api): `plan`, `signup_date`
  (YYYY-MM-DD), `app_version`, `os`. Nothing else.

## 3. Consent

### Account setting (fox-api, source of truth)
`User` gets `usage_analytics: bool`, default `true`.

- C6 addition: `GET /api/web/privacy` → `{"usage_analytics": true}`;
  `PATCH /api/web/privacy` with `{"usage_analytics": false}` → the same object.
  Session auth + CSRF like the other C6 endpoints. `/me` also returns
  `"usage_analytics": true`.
- C1 addition: the access token carries claim **`ua`** (bool). Absent = `true`
  (older tokens).
- When `false`: fox-api sends no PostHog events for that user; fox-realtime sends
  none for sessions whose token has `ua: false`; the website calls
  `posthog.opt_out_capturing()` while signed in; fox-app sends no analytics.
- Error reports (Sentry) are not covered by this setting on the servers (they
  hold no user content and are needed to run the service). The desktop app has
  its own crash-report switch (below).

### Desktop app switches (fox-app, local settings)
- `crash_reports` (default `true`) and `usage_analytics` (default `true`).
- Analytics is sent only if the local switch is on **and** the current token's
  `ua` is not `false`.
- Env `DO_NOT_TRACK=1` or `FOXAI_NO_TELEMETRY=1` turns both off.
- Changing a switch applies immediately, no restart.
- C3 addition: `hello` may carry `"analytics": false`; fox-realtime then sends no
  PostHog events for that session. Absent = `true`.

### Notice (C5)
Notice **v3** adds the telemetry paragraph (what is sent, what is never sent,
the switches). fox-site publishes `/notice/v3` and `/notice/v3.md`. fox-api's
`CURRENT_NOTICE_VERSION` default stays `2` until the site is live; it is raised
with the env var `CURRENT_NOTICE_VERSION=3` at deploy time.

## 4. Event catalog

Every event also carries: `app` (`site` | `dashboard` | `api` | `realtime` |
`desktop` | `cli`), `app_version`, `env` (`prod` | `dev`).
Buckets are strings: durations `"<1m" "1-5m" "5-15m" "15-30m" "30-60m" "60m+"`;
latency `"<1s" "1-2s" "2-4s" "4-8s" "8s+"`; counts `"0" "1" "2-5" "6-20" "21-100" "100+"`.

### fox-site (browser)
| Event | Properties |
|---|---|
| `$pageview` | `$current_url` with query string and hash removed, `path` |
| `download_clicked` | `os`, `arch` |
| `pricing_viewed` | — |
| `checkout_started` | `product` (plan or pack id) |
| `signin_started` | `method` |
| `dashboard_tab_opened` | `tab` |
| `agent_question_asked` | `scope` (`all` \| `meeting`) |
| `privacy_setting_changed` | `setting`, `enabled` |

### fox-api (server)
| Event | Properties |
|---|---|
| `account_created` | `method` |
| `device_linked` | `os` |
| `notice_accepted` | `version`, `surface` (`web` \| `device`) |
| `meeting_ingested` | `meeting_type` (`quick` \| `folder`), `duration_bucket`, `memory_enabled` |
| `agent_answered` | `scope`, `latency_ms`, `tool_calls`, `limited` |
| `daily_limit_hit` | `feature` |
| `subscription_started` | `plan` |
| `subscription_cancelled` | `plan` |
| `credits_pack_bought` | `pack` |
| `refund_issued` | `product` |
| `dispute_opened` | `product` |
| `account_deleted` | — (sent before the PostHog person is deleted) |
| `document_uploaded` | `kind`, `size_kb`, `scope` |
| `document_deleted` | `scope` |
| `$ai_generation` | as fox-realtime below, with `feature` (`agent` \| `digest` \| `folder_brief`) and `$ai_trace_id` = the agent request id or the meeting/folder id; no `answer_style` or `mode` |

### fox-realtime (server)
| Event | Properties |
|---|---|
| `$ai_generation` | `$ai_model`, `$ai_provider` (`openrouter`), `$ai_latency` (seconds), `$ai_input_tokens`, `$ai_output_tokens`, `$ai_total_cost_usd`, `$ai_is_error`, `$ai_trace_id` (session id), `time_to_first_token_ms`, `answer_style`, `mode`, `feature` (`answer` \| `judge` \| `coach` \| `board` \| `window` \| `router` \| `memory` \| `chat` \| `guard` \| `debug`) |
| `stt_session` | `model`, `language`, `duration_s`, `reconnects` |
| `ws_session_ended` | `duration_s`, `close_code`, `answers` |

`$ai_generation` never carries `$ai_input` or `$ai_output_choices` (privacy mode),
in any project. fox-realtime also sends `board_updated`, `coach_note`,
`coach_screen_capture` and `topic_judged` (see its catalog module).

### fox-app (desktop, sent from Rust)
| Event | Properties |
|---|---|
| `app_launched` | `os`, `arch`, `first_run` |
| `signed_in` | — |
| `meeting_started` | `meeting_type` (`quick` \| `folder`), `mode` (`notes` \| `assist`) |
| `meeting_ended` | `duration_bucket`, `answers_bucket`, `screenshots_bucket` |
| `answer_shown` | `latency_bucket`, `answer_style` |
| `shortcut_used` | `shortcut` |
| `project_shared` | `confirmed`, `files_bucket` |
| `update_installed` | `from_version`, `to_version` |
| `setting_changed` | `setting` (key only, never the value) |
| `telemetry_opted_out` | `kind` (`analytics` — sent once, just before stopping) |
| `project_tree_opened` | — |

## 5. Configuration names

| Project | Variables |
|---|---|
| fox-api | `SENTRY_DSN`, `SENTRY_TRACES_SAMPLE_RATE` (default `0`; prod `0.05`), `SENTRY_ENVIRONMENT`, `SENTRY_RELEASE`, `POSTHOG_API_KEY`, `POSTHOG_HOST` (default `https://us.i.posthog.com`), `POSTHOG_PERSONAL_API_KEY` + `POSTHOG_PROJECT_ID` (person deletion) |
| fox-realtime | `FOXAI_SENTRY_DSN`, `FOXAI_SENTRY_TRACES_SAMPLE_RATE` (default `0`; prod `0.1`), `FOXAI_SENTRY_ENVIRONMENT`, `FOXAI_SENTRY_RELEASE`, `FOXAI_POSTHOG_API_KEY`, `FOXAI_POSTHOG_HOST` |
| fox-app | build-time `FOXAI_SENTRY_DSN`, `FOXAI_POSTHOG_API_KEY`, `FOXAI_POSTHOG_HOST` (`option_env!`, empty = off); CI secret `SENTRY_AUTH_TOKEN`, `SENTRY_ORG`, `SENTRY_PROJECT` for symbol upload |
| fox-site | build-time `NEXT_PUBLIC_POSTHOG_KEY`, `NEXT_PUBLIC_POSTHOG_HOST`, `NEXT_PUBLIC_SENTRY_DSN`, `NEXT_PUBLIC_SENTRY_ENVIRONMENT`; `SENTRY_AUTH_TOKEN`, `SENTRY_ORG`, `SENTRY_PROJECT` for source maps |

Sentry release names: `fox-api@<git sha>`, `fox-realtime@<git sha>`,
`foxai-app@<version>`, `fox-site@<git sha>`.

## 6. Session replay (PostHog, website only)

On: `/`, `/pricing`, `/download`, `/signin`, `/docs`, `/changelog`, legal pages.
Off: `/dashboard`, `/settings`, `/account`, `/device`, `/notice` and everything
under them. All inputs and all text in inputs masked. Sample rate 50%.
Sentry replay is off everywhere.

## 7. Kill-switch feature flags (PostHog, servers only)

Flags are **off switches** for launch, evaluated only by fox-api and fox-realtime with
PostHog **local evaluation** (definitions polled every 30 s, evaluated in memory, never a
network call per request). The desktop app and the website never call PostHog for flags.

| Flag key | Evaluated in | When off |
|---|---|---|
| `live-agent` | fox-realtime | the C15 topic judge does not run; sessions behave as before C15 |
| `code-coach` | fox-realtime | the C14 coach does not start; no coach notes or captures |
| `design-board` | fox-realtime | no C13 board operations are generated |
| `memory-digests` | fox-api | digest and folder-brief tasks skip their LLM call (logged, retried by the next sweep) |
| `answer-model` | fox-realtime | (payload flag) its JSON payload `{"model": "<id>"}` replaces the answer model, but only if that id is already one of the configured answer/fallback models; anything else is ignored |

- Flags are evaluated globally (one fixed distinct id, `"fox-server"`), never with the
  user's id, and send no `$feature_flag_called` events.
- **Default on.** Unknown flag, PostHog unreachable, no key configured, or a flag not yet
  loaded: the feature stays on and `answer-model` keeps the configured model.
- Config: fox-api `POSTHOG_FEATURE_FLAGS_KEY`, fox-realtime
  `FOXAI_POSTHOG_FEATURE_FLAGS_KEY` (the PostHog project's "Feature flags secure API key",
  `phs_…`). Empty = flags off, everything on.

## 8. Desktop crash reporting (fox-app)

- The `sentry` crate is built with `debug-images` (so uploaded dSYM/PDB files match)
  and `release-health`; `auto_session_tracking` is on with application session mode,
  giving crash-free users per `foxai-app@<version>`.
- Native crashes (segfault, abort) are caught by an out-of-process minidump reporter and
  sent to the same `fox-app` project. Both follow the `crash_reports` switch.
- Release builds can be checked with `FOXAI_TEST_CRASH=panic` or `FOXAI_TEST_CRASH=native`
  at launch, honoured only when `crash_reports` is on.

## 9. Launch additions (v3)

Plan: `dev/plans/observability-launch.md` items 8–11. Everything below follows §1–§4:
catalogued keys only, enums instead of free text, no content, no ids other than the
account UUID.

### 9.1 Sign-up source
- `SOURCE` enum: `producthunt` `reddit` `x` `hn` `youtube` `newsletter` `other`.
- fox-site reads `utm_source` on any page, lower-cases it, maps it to the enum (unknown
  non-empty values → `other`; `twitter` → `x`; `hackernews`, `ycombinator` → `hn`) and
  keeps it in `sessionStorage` (`fc_source`) for the visit. Nothing is written before
  that tab is opened with a `utm_source`; no cookie.
- When sign-in starts (email code request and the social-login start), fox-site sends it
  as `source`: a JSON field on the email request, a `source` query parameter on the
  social-login start URL.
- fox-api accepts that optional `source`, keeps it only if it is in `SOURCE`, stores it in
  the Django session, and puts it on `account_created` as `source` (absent when unknown).
  It is never stored on the user.

### 9.2 New events
| Event | Sent by | Properties |
|---|---|---|
| `account_created` | fox-api | adds `source` (`SOURCE`, optional) |
| `credits_exhausted` | fox-realtime | `feature` (`meeting`) — a session or turn refused because no credits are left |
| `credits_exhausted` | fox-api | `feature` (`agent` \| `documents`) — only if fox-api refuses a request for lack of credits; otherwise not sent |
| `checkout_failed` | fox-api | `provider` (`creem` \| `dodo`), `reason` (`payment_failed` \| `expired` \| `cancelled` \| `other`) — from the webhook path |
| `upgrade_prompt_shown` | fox-app, fox-site | `surface` (app: `credits_card` \| `settings`; site: `dashboard_banner` \| `billing` \| `agent_quota` \| `pricing`) — once per surface per page load / app run |
| `upgrade_clicked` | fox-app, fox-site | `surface` (same values) |
| `onboarding_step` | fox-app | `step` (`signed_in` \| `permissions_granted` \| `first_meeting`) — each step at most once per install (remembered in config state) |
| `stt_session` | fox-realtime | adds `cost_usd` (number, 4 decimals) = `duration_s` / 60 × `FOXAI_STT_PRICE_PER_MIN` (default 0.0) |

### 9.3 Website analytics
- posthog-js runs in **cookieless mode** (`cookieless_mode: "always"`), still
  `persistence: "memory"`: the browser stores nothing, PostHog derives the daily anonymous
  id on its server. After sign-in, `identify` with the account UUID as before.
- Session replay sample rate 20 % and minimum duration 5 s for launch (pages as §6).
- Events go through **`https://finalclues.com/ingest`**, a same-origin proxy in the site's
  Cloudflare Worker that forwards `/ingest/static/*` to `us-assets.i.posthog.com` and the
  rest of `/ingest/*` to `us.i.posthog.com`, passing the body through, dropping the
  `cookie` header and adding no client IP header. posthog-js uses `api_host: "/ingest"`
  and `ui_host: "https://us.posthog.com"`.

### 9.4 Realtime traces per turn
- No session-long Sentry transaction. One transaction `ws.turn` per answered turn (op
  `ws.turn`), tagged with the session id, with child spans when the step happens:
  `stt.final`, `retrieval`, `judge`, `llm.first_token`, `llm.done`.
- Launch-week traces sample rate 0.05 (`FOXAI_SENTRY_TRACES_SAMPLE_RATE` default).
