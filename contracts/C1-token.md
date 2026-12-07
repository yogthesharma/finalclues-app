# C1 — Access and refresh tokens (v3)

## Access token

A JWT signed by fox-api with **ES256** (P-256). Lifetime **1 hour**.

Header: `{"alg": "ES256", "typ": "JWT", "kid": "<key id>"}`

| Claim | Type | Meaning |
|---|---|---|
| `iss` | string | `https://api.finalclues.com` |
| `aud` | string | `fox-realtime` |
| `sub` | string | user id (UUID) |
| `dev` | string | device id (UUID), the device this token was issued to |
| `plan` | string | `credits` (minutes left > 0 or unlimited), `none` (no minutes left) — see C7 |
| `mins_left` | int | voice minutes the prepaid USD balance buys at issue time (C7, never negative); `-1` = unlimited (staff grant) |
| `ver` | int | privacy and usage notice version the user accepted, `0` = none (C5) |
| `iat` | int | issued at, Unix seconds |
| `exp` | int | `iat + 3600` |
| `jti` | string | random id |

Verification by fox-realtime (no network call per session):
1. Fetch `GET https://api.finalclues.com/.well-known/jwks.json` at start and cache it;
   refetch at most once a minute when a token carries an unknown `kid`.
2. Check signature, `alg == ES256`, `iss`, `aud`, `exp` (60 s leeway), `iat`.
3. Then apply the session rules in C3 (`plan`, `mins_left`, `ver`).

JWKS response (standard RFC 7517):

```json
{"keys": [{"kty": "EC", "crv": "P-256", "kid": "2026-12-a", "use": "sig",
           "alg": "ES256", "x": "…", "y": "…"}]}
```

Key rotation: fox-api publishes the new key in JWKS at least 2 hours before it
starts signing with it, and keeps the old key published for 2 hours after.

## Refresh token

- Opaque random string, 32 bytes, base64url, prefixed `frt_`.
- fox-api stores only its SHA-256 hash, with the device id.
- Lifetime **60 days**, sliding. **Rotated on every use**: a refresh returns a
  new refresh token and invalidates the old one.
- Reuse of an already-rotated refresh token revokes the device (all its
  tokens) and returns `401 token_reused`.
- fox-app stores it in the OS keychain (service `finalclues`, account `refresh_token`),
  never in `config.toml` or logs. The access token is kept in memory only.

## Refresh

`POST /api/token/refresh`

```json
{"refresh_token": "frt_…"}
```

`200`:
```json
{"access_token": "eyJ…", "expires_in": 3600, "refresh_token": "frt_…"}
```

Errors: `401 invalid_token`, `401 token_reused`, `401 device_revoked`.
On any 401 fox-app deletes the stored refresh token and asks the user to run
`finalclues login`.

fox-app refreshes when the access token has less than 5 minutes left, and on
`hello.error` with code `auth` (C3) once before giving up.
