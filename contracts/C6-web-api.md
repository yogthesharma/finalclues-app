# C6 — Website dashboard ↔ fox-api browser API (v3)

The fox-site `/account` dashboard is a static Next.js page that runs in the
browser on `https://finalclues.com` and calls fox-api on `https://api.finalclues.com` with
the user's **Django session cookie** (not the C1 JWT, which is for the app).

## Cookies, CORS, CSRF

- Session and CSRF cookies are set on `COOKIE_DOMAIN` (`.finalclues.com`),
  `SameSite=Lax`, `Secure` in production. `csrftoken` is readable by JS.
- CORS on `/api/web/*` only: allowed origins = `SITE_URL` plus
  `CORS_ALLOWED_ORIGINS`; credentials allowed.
- The site calls every endpoint with `credentials: "include"`. Before the first
  unsafe request it calls `GET /api/web/csrf`, then sends
  `X-CSRFToken: <csrf_token>` on every POST (the body value; the cookie value
  is the same and may be used where it is readable).
- Errors: `{"error": "<code>", "message": "<text>"}`. `401 unauthenticated`
  when signed out; `403` on a missing/invalid CSRF token.

## Sign-in

Superseded by C8: the sign-in screens are on fox-site (`/signin`). The flow
below still works as a fallback.

Signed out, the site links to
`https://api.finalclues.com/accounts/login/?next=<SITE_URL>/account/`, which
redirects (query kept) to the passwordless email-code page
`/accounts/email-code/` with Google/GitHub buttons. There is no password
sign-in or sign-up. After
sign-in fox-api redirects only to same-origin paths or to hosts in
`ALLOWED_HOSTS` + `CSRF_TRUSTED_ORIGINS` (which include `SITE_URL`); anything
else goes to `SITE_URL/account/`.

## Endpoints (all under `https://api.finalclues.com/api/web`)

| Method | Path | Auth | Response |
|---|---|---|---|
| GET | `/csrf` | none | sets `csrftoken`; `{"ok": true, "csrf_token": "…"}` |
| GET | `/me` | session | see below |
| GET | `/devices` | session | `{"devices": [Device]}` |
| POST | `/devices/{id}/revoke` | session | `{"ok": true}`; `404 not_found` for another user's device |
| GET | `/pricing` | none | C7 pricing object, cacheable 5 min |
| POST | `/billing/checkout` | session | body `{"amount_cents": 1000}` → `{"checkout_url": "…"}`; `400 amount_too_low` / `400 amount_too_high`; `503 not_configured` |
| GET | `/purchases` | session | `{"purchases": [TopUp]}`, newest first, last 50 |
| GET | `/usage` | session | `{"sessions": [UsageSession]}`, newest first, last 50 |
| POST | `/notice/accept` | session | body `{"version": N}` → `{"version": N, "accepted_at": "…"}`; `400 wrong_version` |
| POST | `/logout` | session | `{"ok": true}` |

`GET /me`:
```json
{
  "email": "user@example.com",
  "plan": "credits",
  "balance_cents": 420,
  "mins_left": 52,
  "spent_cents_total": 130,
  "mins_used_total": 17,
  "pricing": {"currency": "USD", "cents_per_minute": 8, "min_topup_cents": 500,
              "max_topup_cents": 50000, "presets_cents": [500, 1000, 2500, 5000],
              "signup_free_cents": 50},
  "notice_version": 1,
  "current_notice_version": 1,
  "billing_configured": true
}
```
- `balance_cents` may be negative after an overrun; `mins_left`, `plan`: C7.
  Unlimited accounts have `mins_left: -1`.
- After checkout, Dodo returns the user to `<SITE_URL>/account/?purchase=ok`;
  the dashboard refetches `/me` (the webhook may land a few seconds later).

`TopUp`: `{"id", "amount_cents", "status": "pending|paid|refunded|failed", "created_at"}`.

`UsageSession`: `{"session_id", "started_at", "ended_at", "minutes", "cost_cents"}`.

`Device`:
```json
{"id": "…", "name": "Alex's MacBook Pro", "platform": "macos-arm64",
 "client": "fox-app/0.1.0", "created_at": "…", "last_seen_at": "…",
 "revoked": false, "current": false}
```
`current` is always `false` on the web (no device context in a browser
session); the field is kept so the app's `/api/me` and this shape match.

Retired: fox-api's own `/account*` pages now redirect to `SITE_URL/account/`.
