# C8 — Sign-in, device approval and revocation (v1)

All user-facing sign-in screens live on **fox-site** (Next.js). fox-api keeps
only JSON endpoints plus the OAuth redirect hops, which a browser cannot avoid.
Browser calls follow C6 (session cookie, `credentials: "include"`, CSRF token
from `GET /api/web/csrf` in `X-CSRFToken` on every POST, C6 error shape).

Sign-in methods: **email code**, **Google**, **GitHub**. No passwords. A
provider button is shown only when `GET /api/web/auth/providers` lists it.

## 1. Email code (JSON, under `/api/web/auth`)

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/providers` | — | `{"email": true, "google": bool, "github": bool}` (cacheable 5 min) |
| POST | `/email/start` | `{"email"}` | `{"ok": true, "expires_in": 600}`; `400 invalid_email`; `400 disposable_email`; `429 rate_limited` |
| POST | `/email/verify` | `{"email", "code"}` | `{"ok": true, "new_account": bool}` + session cookie set; `400 invalid_code` (body has `attempts_left`); `400 expired_code`; `403 account_disabled` |
| POST | `/logout` | — | `{"ok": true}` (this browser) |
| POST | `/logout-everywhere` | — | `{"ok": true}`: ends every web session of the user **and** revokes every device (§4) |

- Codes: 6 digits, 10 min, 5 wrong tries then the code is void; rate limit per
  IP+email as today. Email is sent by the background worker.
- **Disposable email domains** are refused at `/email/start` (bundled
  blocklist, updatable without a deploy via `DISPOSABLE_DOMAINS_EXTRA`).
  Google/GitHub sign-ins are never blocked.
- The first successful verify creates the account (C7 signup grant).
- `POST /api/web/auth/email/start` must not reveal whether an account exists.

## 2. Google / GitHub

The site renders a form that POSTs (with the CSRF token as `csrfmiddlewaretoken`)
to `https://api.<domain>/accounts/<provider>/login/?next=<SITE_URL>/<path>`.
fox-api (django-allauth) redirects to the provider and back, signs the user
in, and redirects to `next` (same trusted-origin rule as C6). The provider's
verified email is the account email; an existing email-code account with the
same email is joined, not duplicated. Errors redirect to
`<SITE_URL>/signin/?error=<code>` (`cancelled`, `failed`, `no_email`).

## 3. Device approval (`foxai login`, C2 §2)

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

When a device is revoked (dashboard, `foxai logout`, refresh-token reuse,
logout-everywhere, account deletion), fox-api sends, from the background
worker with retries for 1 h:

`POST https://rt.<domain>/internal/revoke` with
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
(= `foxai logout`). Signed-out start shows "Sign in to start" instead of an
error. A `4401` with the revoked message clears stored tokens and shows the
signed-out state.
