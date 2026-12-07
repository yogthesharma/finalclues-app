# C7 — Prepaid credits (v2)

FinalClues has no subscription. Like OpenRouter, users keep a **USD balance**, top
it up with any amount from **$5**, and live sessions spend it.

## Pricing (fox-api settings, never hard-coded in clients)

| Setting | Launch value | Meaning |
|---|---|---|
| `USAGE_CENTS_PER_MINUTE` | `8` | price of one voice minute ($4.80/hour) |
| `TOPUP_MIN_CENTS` | `500` | smallest top-up ($5) |
| `TOPUP_MAX_CENTS` | `50000` | largest single top-up ($500) |
| `TOPUP_PRESETS_CENTS` | `[500, 1000, 2500, 5000]` | buttons the clients show |
| `SIGNUP_FREE_CENTS` | `50` | one-off balance for a new account ($0.50) |
| `DODO_TOPUP_PRODUCT_ID` | `pdt_…` | one Dodo one-time product with **Pay What You Want** on, USD, minimum $5 |

All money is **integer US cents**. Clients format it (`$4.20`).

`GET /api/web/pricing` (no auth, cacheable 5 min):
```json
{"currency": "USD", "cents_per_minute": 8, "min_topup_cents": 500,
 "max_topup_cents": 50000, "presets_cents": [500, 1000, 2500, 5000],
 "signup_free_cents": 50}
```

## Balance

- fox-api keeps an append-only **ledger** per user (`grant`, `topup`, `usage`,
  `refund`, `adjustment`, signed cents) and a stored `balance_cents` updated
  in the same transaction as each ledger row. Credits never expire.
- `mins_left` (C1, C6) = `max(balance_cents, 0) // USAGE_CENTS_PER_MINUTE`;
  `-1` = unlimited (staff grant). So fox-realtime keeps counting minutes.
- `plan` (C1) = `credits` when `mins_left != 0`, else `none`.

## Earning and spending

| Event | Ledger |
|---|---|
| First sign-in | `+SIGNUP_FREE_CENTS` `grant` (once per user) |
| Top-up checkout | user picks an amount (min/max above); fox-api creates a Dodo checkout for the PWYW product with that `amount` and stores a pending top-up |
| Dodo `payment.succeeded` for that checkout | `+amount_cents` of the stored top-up (the pre-tax amount the user chose; tax is Dodo's), `topup`, idempotent on the Dodo payment id |
| C4 usage report | `-ceil(voice_seconds / 60) × USAGE_CENTS_PER_MINUTE` `usage`, idempotent on `session_id`; the balance may go below 0 by the last session's overrun |
| Dodo `refund.succeeded` | `-min(refund amount, top-up amount)` `refund`, idempotent on the refund id |
| Admin | `adjustment` with a note |

## Running out

fox-realtime stops voice when the token's `mins_left` is used up (C4
mid-session limit) and refuses `hello` with `plan` when `plan` is `none`. The
message points to `<SITE_URL>/account/` to top up. Typed chat and screenshots
are not charged in v1.
