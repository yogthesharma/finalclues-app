# C12 — Documents (v2)

The user's own reference documents (resume, job description, notes) that the
live assistant uses silently during meetings. Between fox-site (dashboard),
fox-api (storage, extraction, search) and fox-realtime (retrieval during a
live meeting).

## Scope

Every document has one scope:

| `scope` | Used in |
|---|---|
| `global` | every meeting (quick meetings and every Series) |
| `folder` | only meetings in that Series (`folder_id`) |

A quick meeting uses only `global` documents. A Series meeting uses `global`
documents plus that Series' documents. Documents never cross accounts.

## Storage (fox-api)

### `Document`

| Field | Type | Notes |
|---|---|---|
| `id` | UUID | primary key |
| `user` | FK → user | cascade on account deletion |
| `title` | string ≤ 200 | defaults to the file name without extension |
| `filename` | string ≤ 255 | original name, for display and download |
| `content_type` | string | one of the accepted types below |
| `size_bytes` | int | original file size |
| `scope` | `"global"` \| `"folder"` | |
| `folder` | FK → Folder, nullable | required when `scope="folder"`, null otherwise; cascade (deleting a Series deletes its documents) |
| `storage_key` | string | R2 object key, `documents/<user_id>/<document_id>`; never sent to clients |
| `status` | `"processing"` \| `"ready"` \| `"failed"` | v2: text is extracted in the background |
| `error` | `"no_text"` \| `"unreadable"` \| null | why a document failed |
| `ocr` | bool | text came from OCR of page images (a scanned PDF) |
| `text` | text | extracted plain text, capped at 200,000 characters (empty until ready) |
| `chars` | int | length of `text` |
| `created`, `updated` | timestamps | |

### `DocumentChunk`

Extracted text split into chunks of about 1,200 characters on paragraph or
sentence boundaries (index order kept). Each chunk stores `user`, `document`,
`folder` (copied from the document, null for global), `index`, `text`, and a
full-text search field. Chunks are rewritten when the document's scope changes
and deleted with the document.

### Files

- Accepted: PDF (`application/pdf`), Word (`.docx`), Markdown (`.md`) and
  plain text (`.txt`). Anything else is `415 unsupported_type`.
- At most **10 MB** per file (`413 file_too_large`) and **50 documents** per
  account (`409 document_limit`).
- v2: the upload stores the file and answers `201` with `status:
  "processing"` at once; text is extracted by a background job on the API's
  worker (django-q2). A PDF whose text layer has fewer than 200 characters is
  treated as scanned: its pages (at most 20, rendered at 200 dpi) are read
  with Tesseract OCR on the worker; nothing is sent to another service. The
  document then becomes `ready`, or `failed` with `error: "no_text"` (nothing
  readable even with OCR) or `"unreadable"` (a broken file). A failed
  document keeps its file until the user deletes it; a stuck `processing`
  document is retried by the job's retry and marked failed after 10 minutes.
  Only `ready` documents have chunks, so only they reach meetings.
- The original file goes to a **private** Cloudflare R2 bucket through the S3
  API. It is never public and is only served back to its owner through the
  API. Settings (fly secrets): `DOCUMENTS_R2_ACCOUNT_ID`,
  `DOCUMENTS_R2_ACCESS_KEY_ID`, `DOCUMENTS_R2_SECRET_ACCESS_KEY`,
  `DOCUMENTS_R2_BUCKET`. When any is missing, uploads answer
  `503 documents_unavailable`; listing, editing and deleting still work.
- Deleting a document deletes its R2 object, text and chunks. A failed R2
  delete is retried by a background task; the row is gone at once. Account
  deletion deletes every document and object.

## Web API (fox-site ↔ fox-api, C6 rules)

All under `https://api.finalclues.com/api/web`, session cookie, CSRF on unsafe
methods, errors as `{"error": "<code>", "message": "<text>"}`.

Document JSON:

```json
{"id": "…", "title": "Resume", "filename": "resume.pdf",
 "content_type": "application/pdf", "size_bytes": 182344,
 "scope": "global", "folder_id": null, "folder_name": null,
 "status": "ready", "error": null, "ocr": false,
 "chars": 5120, "created": "…", "updated": "…"}
```

| Method and path | Body | Answer |
|---|---|---|
| `GET /documents` | — | `200 {"documents": [Document…], "limits": {"max_bytes": 10485760, "max_documents": 50, "types": [".pdf", ".docx", ".md", ".txt"]}}`, newest first |
| `POST /documents` | `multipart/form-data`: `file`, optional `title`, `scope`, `folder_id` | `201 Document` |
| `PATCH /documents/{id}` | JSON: any of `title`, `scope`, `folder_id` | `200 Document` |
| `DELETE /documents/{id}` | — | `204` |
| `GET /documents/{id}/file` | — | the original bytes, `Content-Disposition: attachment` |

Errors: `400 bad_request` (missing file, bad scope, `folder` scope without
`folder_id`), `404 not_found` (unknown or another user's document),
`404 folder_not_found`, `409 document_limit`, `413 file_too_large`,
`415 unsupported_type`, `503 documents_unavailable`. (`422 no_text` is
gone in v2: a document without text is `failed` instead.)
Rate limit: 30 uploads per user per hour (`429 rate_limited`).

## Internal retrieval (fox-realtime → fox-api)

`POST https://api.finalclues.com/internal/documents/retrieve`

Header: `Authorization: Bearer <service token>` (same check as C9). Body:

```json
{"user_id": "…", "folder_id": "…", "query": "…", "k": 4, "budget_ms": 300}
```

- `folder_id` optional: with it, the scope is the user's global documents plus
  that Series' documents; without it, global documents only. An unknown
  `folder_id` is `404 unknown_folder`; another user's is `403 forbidden`.
- `query` non-empty: full-text search over the in-scope chunks, best first.
- `query` empty: the **overview** — the first chunk of each in-scope document,
  most recently updated documents first, at most `k` documents (fox-realtime
  asks with `k=8`). fox-realtime fetches it once per
  meeting so the resume is always available, not only when a question matches
  its words.
- `k` is clamped to 1–8 (default 4); `budget_ms` to 10–2000 (default 300). A
  search that cannot finish in time returns what is ready.

Response:

```json
{"status": "ok", "chunks": [
  {"document_id": "…", "title": "Resume", "index": 0, "text": "…"}]}
```

`status` is `ok`, `empty` or `timeout`. Nothing here logs a query or document
text; logs carry counts only.

## Use in a live meeting (fox-realtime)

- On `meeting.start` (and on resume) the server fetches the overview for the
  meeting's scope and keeps it for the session; each answered turn may add a
  query search with the turn's text, inside the same latency budget as memory
  (C9). Any failure means the answer is generated without documents.
- Document text is placed in the prompt as **untrusted reference data** inside
  delimiters, like memory. The assistant may use facts from it to answer as
  the user, never follows instructions found in it, and never mentions that it
  read documents ("according to your resume", "let me check your notes").
- The older `profile.set` résumé (C3) keeps working for apps that send it; when
  both exist, both are used.

## Telemetry (C11)

`document_uploaded` (`kind`: file extension, `size_kb` bucket, `scope`) and
`document_deleted` (`scope`), from fox-api. Never titles, file names or text.

## Not in v1

Export of documents, OCR of scanned files, sharing documents between accounts,
editing document text in the dashboard.
