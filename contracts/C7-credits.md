# C7 — Prepaid credits (v1)

Fox AI has no subscription. Users buy **credit packs** of voice minutes with a
one-time Dodo Payments checkout and spend them in sessions.

## Packs

Configured in fox-api (`CREDIT_PACKS`, JSON), never hard-coded in clients:

```json
[{"id": "hour", "name": "1 hour", "minutes": 60, "price_display": "₹399",
  "dodo_product_id": "pdt_…"}]
```

- Launch pack: `hour`, 60 minutes, ₹399. The charged amount and currency live
  on the Dodo product; `price_display` is only the label clients show.
- `dodo_product_id` is server-only; clients get `id`, `name`, `minutes`,
  `price_display`.
- New accounts get `SIGNUP_FREE_MINUTES` (default 10) once, on first sign-in.

## Balance

- fox-api keeps an append-only **ledger** per user (`grant`, `purchase`,
  `usage`, `refund`, `adjustment`, signed minutes) and a stored balance updated
  in the same transaction as each ledger row.
- Credits never expire.
- `mins_left` (C1, C6) = `max(balance, 0)`; `-1` = unlimited (staff grant).
- `plan` (C1) = `credits` when `mins_left != 0`, else `none`.

## Earning and spending

| Event | Ledger |
|---|---|
| First sign-in | `+SIGNUP_FREE_MINUTES` `grant` (once per user) |
| Dodo `payment.succeeded` for a pack product | `+minutes` `purchase`, idempotent on the Dodo payment id |
| C4 usage report | `-ceil(voice_seconds / 60)` `usage`, idempotent on `session_id`; the balance may go below 0 by the last session's overrun |
| Dodo `refund.succeeded` | `-minutes` of that purchase `refund`, idempotent on the refund id |
| Admin | `adjustment` with a note |

## Running out

fox-realtime stops voice when the token's `mins_left` is used up (C4
mid-session limit) and refuses `hello` with `plan` when `plan` is `none`. The
message points to `<SITE_URL>/account/` to buy more. Typed chat and
screenshots are not limited in v1.
