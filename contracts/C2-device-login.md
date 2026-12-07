# C2 — Device login for `finalclues login` (v1)

OAuth 2.0 Device Authorization Grant (RFC 8628), JSON instead of form bodies.

## 1. Start

`POST /api/device/code`

```json
{"client": "fox-app/0.1.0", "device_name": "Alex's MacBook Pro", "platform": "macos-arm64"}
```

`200`:
```json
{
  "device_code": "fdc_…",
  "user_code": "WDJB-MJHT",
  "verification_uri": "https://finalclues.com/device",
  "verification_uri_complete": "https://finalclues.com/device?code=WDJB-MJHT",
  "expires_in": 600,
  "interval": 5
}
```

- `user_code`: 8 characters from `BCDFGHJKLMNPQRSTVWXZ` (no vowels, no look-alikes), shown as `XXXX-XXXX`.
- `device_code`: 32 random bytes, base64url, prefixed `fdc_`; stored hashed.
- Rate limit: 10 starts per IP per 10 minutes → `429 rate_limited`.

## 2. User approves in the browser

fox-app prints the code and URL and opens `verification_uri_complete`.
On the site's `/device` page (C8 §3) the user signs in, sees the device name,
platform and code, and clicks **Approve** or **Deny**. If the user has not accepted the
current notice (C5) the page shows it first.

## 3. Poll

`POST /api/device/token` every `interval` seconds:

```json
{"device_code": "fdc_…"}
```

| Status | Body | fox-app does |
|---|---|---|
| `400` | `{"error": "authorization_pending"}` | keep polling |
| `400` | `{"error": "slow_down"}` | add 5 s to the interval |
| `400` | `{"error": "access_denied"}` | stop, "Login was denied" |
| `400` | `{"error": "expired_token"}` | stop, "Code expired, run finalclues login again" |
| `200` | see below | store tokens, done |

`200`:
```json
{
  "access_token": "eyJ…",
  "expires_in": 3600,
  "refresh_token": "frt_…",
  "device_id": "6f1c…",
  "user": {"id": "…", "email": "user@example.com", "plan": "credits"}
}
```

Approval creates a `Device` row (name, platform, client version, created_at,
last_seen_at). A device code can be exchanged once.

## Other device endpoints

All need `Authorization: Bearer <access token>`.

| Endpoint | Purpose |
|---|---|
| `GET /api/me` | `{"id","email","plan","mins_left","balance_cents","cents_per_minute","notice_version","devices":[…]}` |
| `POST /api/device/revoke` `{"device_id": "…"}` | revokes that device's refresh tokens; own device = logout |

`finalclues logout` calls revoke for its own device, then deletes the keychain entry.
