# C5 — Privacy and usage notice (v1)

The notice is versioned with an integer `N`, starting at `1`.

## Where it lives

| Project | Role |
|---|---|
| fox-site | Publishes the text at `https://finalclues.com/notice/v<N>` (HTML) and `https://finalclues.com/notice/v<N>.md` (plain markdown for the CLI). Older versions stay online. |
| fox-api | Setting `CURRENT_NOTICE_VERSION`. Stores acceptances. Puts the user's accepted version in the token (`ver`, C1). |
| fox-realtime | Setting `MIN_NOTICE_VERSION`. Refuses `hello` with code `notice` when `ver` is lower (C3). |
| fox-app | Shows the notice and records acceptance in `finalclues setup`, on `finalclues login`, and in the settings window. |

## Accepting

`GET /api/notice` (no auth) → `{"version": 1, "url": "https://finalclues.com/notice/v1", "markdown_url": "https://finalclues.com/notice/v1.md"}`

`POST /api/notice/accept` (Bearer access token)
```json
{"version": 1}
```
`200 {"version": 1, "accepted_at": "…", "access_token": "eyJ…", "expires_in": 3600}`
(the new access token carries the new `ver`).
`400 wrong_version` if `version` is not the current one.

fox-api stores one `NoticeAcceptance` row per acceptance: user, version,
accepted_at, device_id or `web`, IP, user agent. Rows are never deleted while
the account exists.

## Flow in fox-app

1. `finalclues setup` / `finalclues login` fetch `GET /api/notice`, download the
   markdown, show it in the terminal, and ask "Accept? (y/N)". Declining stops
   setup; nothing is sent to the server except the decline being logged locally.
2. On `hello.error` code `notice` the app opens the settings window on the
   notice page, which shows the same text and an Accept button.
3. When the version changes, existing users see the new text on their next
   start and must accept before a session opens.

## What the text must cover (fox-site writes it, legal review before launch)

- What is captured: screen (screenshots on request or when the other side
  refers to the screen), system audio, microphone, files in a chosen project
  folder, an uploaded résumé or profile.
- Where it goes: FinalClues's servers, the speech-to-text provider and the AI model
  providers, only to produce answers; nothing is stored after the session
  except usage counts.
- The user's duty to follow recording-consent laws and to tell or get consent
  from others on a call where the law requires it.
- Not to be used where it is prohibited: exams, assessments or interviews whose
  rules forbid assistance, or where an employer's or platform's policy forbids it.
- Account data kept (email, devices, usage, billing via Dodo Payments) and how
  to delete the account.
