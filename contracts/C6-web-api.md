# C6 — Website dashboard ↔ fox-api browser API (v2)

The fox-site `/account` dashboard is a static Next.js page that runs in the
browser on `https://<domain>` and calls fox-api on `https://api.<domain>` with
the user's **Django session cookie** (not the C1 JWT, which is for the app).

## Cookies, CORS, CSRF

- Session and CSRF cookies are set on `COOKIE_DOMAIN` (`.<domain>`),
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

Signed out, the site links to
`https://api.<domain>/accounts/login/?next=<SITE_URL>/account/`, which
redirects (query kept) to the passwordless email-code page
`/accounts/email-code/` with Google/GitHub buttons. There is no password
sign-in or sign-up. After
sign-in fox-api redirects only to same-origin paths or to hosts in
`ALLOWED_HOSTS` + `CSRF_TRUSTED_ORIGINS` (which include `SITE_URL`); anything
else goes to `SITE_URL/account/`.

## Endpoints (all under `https://api.<domain>/api/web`)

| Method | Path | Auth | Response |
|---|---|---|---|
| GET | `/csrf` | none | sets `csrftoken`; `{"ok": true, "csrf_token": "…"}` |
| GET | `/me` | session | see below |
| GET | `/devices` | session | `{"devices": [Device]}` |
| POST | `/devices/{id}/revoke` | session | `{"ok": true}`; `404 not_found` for another user's device |
| GET | `/packs` | none | `{"packs": [Pack]}` (C7), cacheable 5 min |
| POST | `/billing/checkout` | session | body `{"pack": "<id>"}` → `{"checkout_url": "…"}`; `400 unknown_pack`; `503 not_configured` |
| GET | `/purchases` | session | `{"purchases": [Purchase]}`, newest first, last 50 |
| GET | `/usage` | session | `{"sessions": [UsageSession]}`, newest first, last 50 |
| POST | `/notice/accept` | session | body `{"version": N}` → `{"version": N, "accepted_at": "…"}`; `400 wrong_version` |
| POST | `/logout` | session | `{"ok": true}` |

`GET /me`:
```json
{
  "email": "user@example.com",
  "plan": "credits",
  "mins_left": 47,
  "mins_used_total": 23,
  "packs": [{"id": "hour", "name": "1 hour", "minutes": 60, "price_display": "₹399"}],
  "notice_version": 1,
  "current_notice_version": 1,
  "billing_configured": true
}
```
- `plan`, `mins_left`: same rule as C1 (C7). `-1` = unlimited.
- After checkout, Dodo returns the user to `<SITE_URL>/account/?purchase=ok`;
  the dashboard refetches `/me` (the webhook may land a few seconds later).

`Pack`: `{"id", "name", "minutes", "price_display"}`.

`Purchase`: `{"id", "pack", "minutes", "price_display", "status": "pending|paid|refunded|failed", "created_at"}`.

`UsageSession`: `{"session_id", "started_at", "ended_at", "minutes"}`.

`Device`:
```json
{"id": "…", "name": "Alex's MacBook Pro", "platform": "macos-arm64",
 "client": "fox-app/0.1.0", "created_at": "…", "last_seen_at": "…",
 "revoked": false, "current": false}
```
`current` is always `false` on the web (no device context in a browser
session); the field is kept so the app's `/api/me` and this shape match.

Retired: fox-api's own `/account*` pages now redirect to `SITE_URL/account/`.
