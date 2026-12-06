# C4 — Usage reports, fox-realtime → fox-api (v2)

## Endpoint

`POST https://api.<domain>/internal/usage`

Header: `Authorization: Bearer <service token>`. The service token is a shared
random secret (`FOX_SERVICE_TOKEN`) set in both apps' Fly secrets; fox-api
compares it in constant time. The endpoint accepts nothing else.

```json
{
  "session_id": "s_…",
  "user_id": "…",
  "device_id": "…",
  "started_at": "2026-12-06T10:00:00Z",
  "ended_at": "2026-12-06T10:42:13Z",
  "voice_seconds": 2533,
  "stt_seconds": 1410,
  "llm": [
    {"model": "…", "input_tokens": 182000, "cached_input_tokens": 120000,
     "output_tokens": 9100, "requests": 74}
  ],
  "screenshots": 6,
  "server_region": "iad",
  "client": "fox-app/0.1.0"
}
```

- `voice_seconds`: wall time between `voice.start` and `voice.stop` (summed);
  this is what credit minutes are counted in (rounded up to whole minutes per
  session, C7).
- `stt_seconds`: audio seconds actually sent to the speech-to-text provider.
- `llm`: one entry per model used.

## Behaviour

- **Idempotent on `session_id`**: a second report for the same session
  returns `200` and changes nothing.
- `200 {"mins_left": 470}` on success.
- fox-realtime sends the report when the session ends (C3), retries on network
  errors and `5xx` with backoff (1 s, 2 s, 4 s … capped at 5 min) for up to
  24 h, keeping pending reports in memory and in a local file on the machine
  so a restart does not lose them.
- `4xx` other than `429`: log and drop.
- fox-api records a `UsageRecord`, deducts the session's minutes from the
  user's credit balance (C7), and the next access token carries the new
  `mins_left` (C1).

## Mid-session limit

fox-realtime counts voice minutes during a session starting from the token's
`mins_left`. When it reaches `0` it sends
`{"type": "status", "component": "plan", "state": "limit", "message": "Out of credits. Buy more minutes at <SITE_URL>/account/"}`,
stops voice, and refuses `voice.start` with `job.error` code `limit`. Typed
chat and screenshots are not limited in v1. `-1` means unlimited.
