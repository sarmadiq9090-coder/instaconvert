# Local API (`/api/app`)

The server listens on `127.0.0.1:<port>` only. Every request must carry `Host: 127.0.0.1:<port>`
or `localhost:<port>`; an `Origin`, if present, must be this server. Every `/api/` request must
also carry the per-launch token in `X-IC-Token` (the UI reads it from
`<meta name="ic-token">`, injected into `index.html`; `--serve` prints it). Errors are JSON
`{"error": "<code>"}`.

Each file in `crates/server/src/routes/` registers its router in `server::ROUTES`.

| Method | Path | Body / query | Answer |
|---|---|---|---|
| GET | `/info` | | `{name, version, schema, lang, settings, exporters:[{id,ext}], features:[…], support_url, releases_url, accuracy, engines:[{id,slot,available}]}` |
| GET | `/reasons` | | `{key: {ar, en}}` for every flag reason, Match bar line, column and exporter label |
| GET / PUT | `/settings` | `Settings` | `{lang: auto\|ar\|en, theme: auto\|light\|dark, mode: fast\|accurate, review: bool, history: bool, format}` |
| POST | `/convert?name=&mode=` | raw file bytes; optional header `X-IC-Password` | `{id, doc}`; errors `password`, `unsupported`, `corrupt`, `too_big`, `no_pdfium`, `internal` (422) |
| GET | `/docs/{id}` | | the canonical document (`instaconvert/doc@1`) |
| GET | `/docs/{id}/page/{n}` | | page image (PNG, grayscale, as used for reading) |
| GET | `/docs/{id}/crop/{page}/{x}/{y}/{w}/{h}` | | PNG crop with 6 px context |
| POST | `/docs/{id}/decide` | `{flag, action: accept\|keep\|edit\|reopen, raw?}` | the updated document (all checks re-run); `unparsed` when an edit cannot be read |
| POST | `/docs/{id}/accept-all` | `{check, reason}` | `{accepted, doc}` (the UI confirms the count first) |
| GET | `/docs/{id}/export/{fmt}?review=&lang=` | | the file, `Content-Disposition: attachment` |
| POST | `/docs/{id}/save/{fmt}?review=&lang=` | | `{path, folder}`: saved under Documents\InstaConvert, never overwriting |
| GET / DELETE | `/history` | | local list `{id, name, at, rows, open, state, pages}`; DELETE clears it |
| GET | `/crashes` | | `{count, latest, support_url}` |
| POST | `/open-exports` | | opens the export folder in Explorer |

Images are fetched with the token and shown through `blob:` URLs (the CSP allows `img-src 'self' blob: data:`).
