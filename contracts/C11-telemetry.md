# C11 — Telemetry: error reports (Sentry) and usage analytics (PostHog) (v1)

Written 2026-12-14. Plan: `dev/plans/observability.md` in the workspace root.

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

### fox-realtime (server)
| Event | Properties |
|---|---|
| `$ai_generation` | `$ai_model`, `$ai_provider` (`openrouter`), `$ai_latency` (seconds), `$ai_input_tokens`, `$ai_output_tokens`, `$ai_total_cost_usd`, `$ai_is_error`, `$ai_trace_id` (session id), `time_to_first_token_ms`, `answer_style`, `mode` |
| `stt_session` | `model`, `language`, `duration_s`, `reconnects` |
| `ws_session_ended` | `duration_s`, `close_code`, `answers` |
| `board_updated` | `ops`, `blocks`, `boards` (counts only, never titles) |

`$ai_generation` never carries `$ai_input` or `$ai_output_choices` (privacy mode).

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
| `project_connected` | `source` (`editor` \| `series` \| `screen` \| `manual`) |
| `coach_note` | `severity`, `has_location` |
| `coach_screen_capture` | `trigger` |
| `manual_capture` | `source` (`camera_button`) |
| `project_tree_opened` | — |
| `update_installed` | `from_version`, `to_version` |
| `setting_changed` | `setting` (key only, never the value) |
| `telemetry_opted_out` | `kind` (`analytics` — sent once, just before stopping) |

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
