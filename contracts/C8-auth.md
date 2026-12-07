# C8 — Sign-in, device approval and revocation (v2)

v2 (2026-12-06): sign-in moves to **django-allauth headless** (allauth's own
JSON API for single-page frontends). The hand-written `/api/web/auth/email/*`
and `/providers` endpoints are removed. §3–§6 are unchanged.

All user-facing sign-in screens live on **fox-site**. fox-api serves allauth
headless with the **browser** client only, under
`<API>/_allauth/browser/v1/` (spec: allauth headless OpenAPI, served at
`<API>/_allauth/openapi.html` when `HEADLESS_SERVE_SPECIFICATION` is on in dev).
Browser calls follow C6: session cookie, `credentials: "include"`, CSRF token
from `GET /api/web/csrf` sent as `X-CSRFToken` on every non-GET request.
Headless responses use allauth's own shape (`{"status", "data", "meta",
"errors": [{"code","param","message"}]}`), not the C6 error shape.

Sign-in methods: **email code**, **Google**, **GitHub**. No passwords anywhere.

## 1. Email code (allauth headless)

| Purpose | Request | Result |
|---|---|---|
| Config | `GET config` | `data.account.login_by_code_enabled`, `data.socialaccount.providers[]` (only configured providers; the site shows a button only for these) |
| Session | `GET auth/session` | `200` signed in (`data.user`), `401` not signed in (pending `flows`) |
| Sign in: ask code | `POST auth/code/request` `{"email"}` | `401` with pending flow `login_by_code`. Never reveals whether the account exists: for an unknown email allauth mails an "unknown account" message linking to `<SITE_URL>/signin/?mode=signup` |
| Sign in: confirm | `POST auth/code/confirm` `{"code"}` | `200` signed in; `400` wrong/expired code |
| Create account | `POST auth/signup` `{"email"}` | `401` with pending flow `verify_email` (code mailed) |
| Create account: confirm | `POST auth/email/verify` `{"key": "<code>"}` | `200` signed in (C7 signup grant) |
| Sign out (this browser) | `DELETE auth/session` | `401` (signed out) |

- Codes: allauth's code login / email verification by code; 6 digits,
  10 min (`ACCOUNT_LOGIN_BY_CODE_TIMEOUT`, `ACCOUNT_EMAIL_VERIFICATION_BY_CODE_TIMEOUT`),
  5 tries. Rate limits: `ACCOUNT_RATE_LIMITS`.
- **Disposable email domains** are refused at signup (adapter `clean_email`,
  bundled blocklist + `DISPOSABLE_DOMAINS_EXTRA`) with error code
  `disposable_email`. Google/GitHub sign-ins are never blocked.
- The C7 signup grant is given from allauth's `user_signed_up` signal
  (email signup and first social sign-in alike), still idempotent on
  `email:<sha256>`.
- Mail is sent by the background worker (django-q). Backend: Resend API via
  django-anymail when `RESEND_API_KEY` is set; else SMTP from `EMAIL_HOST*`
  env (e.g. Gmail app password); else console (dev).
- `POST /api/web/auth/logout-everywhere` stays (custom): ends every web session
  of the user **and** revokes every device (§4).

## 2. Google / GitHub

The site renders a plain HTML form that POSTs to
`<API>/_allauth/browser/v1/auth/provider/redirect` with fields `provider`
(`google`|`github`), `callback_url` (`<SITE_URL>/<path>`, absolute),
`process=login`, `csrfmiddlewaretoken`. allauth redirects to the provider and
back to `callback_url`; on error it appends `?error=<code>` and the site shows
it. The provider's verified email is the account email; an existing account
with the same email is joined, not duplicated (`SOCIALACCOUNT_EMAIL_AUTHENTICATION`).
`callback_url` must be on `SITE_URL` (checked by the adapter).

## 3. Device approval (`finalclues login`, C2 §2)

`verification_uri` becomes `<SITE_URL>/device` and
`verification_uri_complete` `<SITE_URL>/device?code=WDJB-MJHT`. The site page
signs the user in (§1/§2, coming back to the same URL), then calls:

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/api/web/device?code=WDJB-MJHT` | — | `{"user_code", "device_name", "platform", "client", "status": "pending|approved|denied|expired", "notice_required": bool, "notice_version": N}`; `404 not_found` |
| POST | `/api/web/device/approve` | `{"user_code"}` | `{"ok": true}`; `409 notice_required`; `410 expired`; `409 already_decided` |
| POST | `/api/web/device/deny` | `{"user_code"}` | `{"ok": true}`; `410 expired`; `409 already_decided` |

The user code is matched without the dash and case-insensitively. fox-api's
old `/device` page redirects to `<SITE_URL>/device` keeping `?code=`.

## 4. Revocation reaches live sessions

When a device is revoked (dashboard, `finalclues logout`, refresh-token reuse,
logout-everywhere, account deletion), fox-api sends, from the background
worker with retries for 1 h:

`POST https://rt.finalclues.com/internal/revoke` with
`Authorization: Bearer <FOX_SERVICE_TOKEN>` (C4's shared secret) and
`{"device_ids": ["…"], "user_id": "…" | null, "revoked_at": "…"}`
(`user_id` set = every device of that user).

fox-realtime closes matching live and resumable sessions at once with `4401`
(`auth`, message `"This device was signed out."`), and remembers the ids until
the longest token lifetime passes (1 h + 60 s) so a `hello` or `auth.refresh`
with an older token for them is refused the same way. `200 {"closed": n}`;
`401` on a bad service token. With several fox-realtime machines, fox-api
sends to each region's internal address (`FOXAI_REALTIME_INTERNAL_URLS`,
comma-separated); on Fly that is `http://<region>.<app>.internal:8080`.

## 5. Account deletion

`POST /api/web/account/delete` body `{"confirm": "<the account email>"}` →
`{"ok": true}`; `400 confirm_mismatch`. Revokes all devices (§4), ends web
sessions, deletes the user's personal data (email, devices, sessions, notice
acceptances' IP/user agent), keeps anonymised ledger and usage rows (needed for
accounting) with the user reference nulled, and notes the deletion in the
admin log. The balance is forfeited; the confirmation screen says so.

## 6. fox-app

The settings window has an **Account** section: signed out → "Sign in" runs
the C2 flow (opens the browser at `verification_uri_complete`, polls in the
background, shows the code); signed in → email, balance (C7) and "Sign out"
(= `finalclues logout`). Signed-out start shows "Sign in to start" instead of an
error. A `4401` with the revoked message clears stored tokens and shows the
signed-out state.
