# C6 — Website dashboard ↔ fox-api browser API (v1)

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
| POST | `/billing/checkout` | session | `{"checkout_url": "…"}`; `503 not_configured` |
| POST | `/billing/portal` | session | `{"portal_url": "…"}`; `503 not_configured`; `404 no_customer` before a first purchase |
| POST | `/notice/accept` | session | body `{"version": N}` → `{"version": N, "accepted_at": "…"}`; `400 wrong_version` |
| POST | `/logout` | session | `{"ok": true}` |

`GET /me`:
```json
{
  "email": "user@example.com",
  "plan": "trial",
  "trial_ends_at": "2026-12-13T00:00:00Z",
  "renews_at": null,
  "mins_used": 42,
  "mins_left": 78,
  "period_start": "2026-12-06T00:00:00Z",
  "period_end": "2026-12-13T00:00:00Z",
  "notice_version": 1,
  "current_notice_version": 1,
  "billing_configured": true
}
```
- `plan`: `trial` | `pro` | `none` (same rule as the C1 `plan` claim).
- `mins_left`: same number as the C1 `mins_left` claim; `-1` = unlimited.

`Device`:
```json
{"id": "…", "name": "Alex's MacBook Pro", "platform": "macos-arm64",
 "client": "fox-app/0.1.0", "created_at": "…", "last_seen_at": "…",
 "revoked": false, "current": false}
```
`current` is always `false` on the web (no device context in a browser
session); the field is kept so the app's `/api/me` and this shape match.

Retired: fox-api's own `/account*` pages now redirect to `SITE_URL/account/`.
