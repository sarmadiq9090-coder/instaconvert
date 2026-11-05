# Local API (`/api/app`)

The server listens on `127.0.0.1:<port>` only. Every request must carry `Host: 127.0.0.1:<port>`
or `localhost:<port>`; an `Origin`, if present, must be this server. Two per-launch secrets:

- the **launch key**: `index.html` is served only at `/?k=<key>` (constant-time compare,
  `Cache-Control: no-store`); any other request for the page gets a localized 403. The window
  opens that URL; `--serve` prints `http://127.0.0.1:<port>/?k=<key> token=<token>`.
- the **API token**: every `/api/` request carries `X-IC-Token` (the UI reads it from
  `<meta name="ic-token">`, injected into the page served with the key).

Errors are JSON `{"error": "<code>"}`.

Each file in `crates/server/src/routes/` registers its router in `server::ROUTES`.

| Method | Path | Body / query | Answer |
|---|---|---|---|
| GET | `/info` | | `{name, version, schema, lang, settings, exporters:[{id,ext}], features:[…], support_url, releases_url, accuracy, engines:[{id,slot,available}]}` |
| GET | `/reasons` | | `{key: {ar, en}}` for every flag reason, Match bar line, column and exporter label |
| GET / PUT | `/settings` | `Settings` | `{lang: auto\|ar\|en, theme: auto\|light\|dark, mode: fast\|accurate, review: bool, history: bool, format}` |
| POST | `/convert?name=&mode=&stream=1` | raw file bytes; optional header `X-IC-Password` | `{id, doc}`; with `stream=1` (or `Accept: application/x-ndjson`) one JSON per line: `{ev:"start",job,pages}`, `{ev:"page",i,columns,rows,flags}`, `{ev:"done",id,doc}` or `{ev:"error",error}`. Errors `password`, `unsupported`, `corrupt`, `too_big`, `no_pdfium`, `sandbox`, `timeout`, `cancelled`, `internal`. The parent re-checks the worker's answer (own sha256, all checks re-run) before storing it |
| POST | `/jobs/{id}/cancel` | | kills that conversion's worker (Job object); its stream ends with `{ev:"error",error:"cancelled"}` |
| GET | `/docs/{id}` | | the canonical document (`instaconvert/doc@1`) |
| GET | `/docs/{id}/page/{n}` | | page image (PNG, grayscale, as used for reading) |
| GET | `/docs/{id}/crop/{page}/{x}/{y}/{w}/{h}` | | PNG crop with 6 px context |
| POST | `/docs/{id}/decide` | `{flag, action: accept\|keep\|edit\|reopen, raw?}` | the updated document (all checks re-run); `unparsed` when an edit cannot be read |
| POST | `/docs/{id}/accept-all` | `{check, reason}` | `{accepted: [flag ids], skipped, doc}` (the UI confirms the count first) |
| POST | `/docs/{id}/user-edit` | `{target, raw}` (`t0/r3/amount`, `field/<key>`, `word/<page>/<i>`) | the updated document; the edit is recorded as a `user` flag (undo = reopen, which removes it) |
| GET | `/docs/{id}/export/{fmt}?review=&lang=` | | the file, `Content-Disposition: attachment` |
| POST | `/docs/{id}/save/{fmt}?review=&lang=` | | `{path, folder}`: saved under Documents\InstaConvert, never overwriting |
| GET / DELETE | `/history` | | local list `{id, name, at, rows, open, state, pages}`; DELETE clears it |
| GET | `/inbox` · DELETE `/inbox/{id}` · POST `/inbox/{id}/convert?mode=` | | files handed over from Explorer, "Open with", the command line or a second launch (instance pipe) |
| GET | `/events` | | `text/event-stream` of `{type: inbox\|update\|model\|focus, …}`; read with `fetch()` (token header) |
| GET | `/models` · POST `/models/refresh` · POST `/models/{id}/download` · POST `/models/{id}/cancel` · DELETE `/models/{id}` | | optional model packs (pinned manifest, sha256-checked, resumable) |
| GET | `/update` · POST `/update/check` · POST `/update/install` | | portable build only (compiled out of the Store build); refuses without a signed manifest |
| GET | `/platform` · PUT `/startup` | | sandbox level, Store/portable mode, start-with-Windows (off by default) |
| GET | `/report` | | text of a problem report (no document content) for fastkiwi.app/support |
| GET | `/crashes` | | `{count, latest, support_url}` |
| POST | `/open-exports` | | opens the export folder in Explorer |

Images are fetched with the token and shown through `blob:` URLs (the CSP allows `img-src 'self' blob: data:`).
