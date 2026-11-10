# Local API (`/api/app`)

The server listens on `127.0.0.1:<port>` only. Every request must carry `Host: 127.0.0.1:<port>`
or `localhost:<port>`; an `Origin`, if present, must be this server. Two per-launch secrets:

- the **launch key** (`?k=`): 64 hex characters, new at every launch. `index.html` is served only
  at `/?k=<key>` or `/index.html?k=<key>` (constant-time compare, `Cache-Control: no-store`); any
  other request for the page, with no key or a wrong one, gets a 403 in plain text, Arabic and
  English, without the token. Only the page needs the key: the other UI files are served without
  it and carry no secret. The window opens that URL; `--serve` prints
  `http://127.0.0.1:<port>/?k=<key> token=<token>`.
- the **API token**: every `/api/` request carries `X-IC-Token` (the UI reads it from
  `<meta name="ic-token">`, injected into the page served with the key).

Errors are JSON `{"error": "<code>"}`.

Each file in `crates/server/src/routes/` registers its router in `server::ROUTES`.

| Method | Path | Body / query | Answer |
|---|---|---|---|
| GET | `/info` | | `{name, version, schema, lang, settings, exporters:[{id,ext}], features:[…], support_url, releases_url, accuracy, engines:[{id,slot,available}]}` |
| GET | `/reasons` | | `{key: {ar, en}}` for every flag reason, Match bar line, column and exporter label |
| GET / PUT | `/settings` | `Settings` | `{lang: auto\|ar\|en, theme: auto\|light\|dark, mode: fast\|accurate, review: bool, history: bool, format, learn_layouts: bool, online_enabled: bool, azure_endpoint, gemini_model, improve_stats: bool, improve_prompted: bool}`. `learn_layouts` is on by default (owner, 2026-11-10); `online_enabled` and `improve_stats` are off by default. `improve_prompted`: the one-time "help improve" card was answered or dismissed. Switching `improve_stats` off deletes the statistics queue before answering. `azure_endpoint` keeps only `https://<resource>.cognitiveservices.azure.com` |
| GET | `/online/status` | | `{enabled, azure_endpoint, gemini_model, providers: [{id, label, privacy, needs_key, has_key, host, ready}]}`. Never a key |
| PUT / DELETE | `/online/key/{provider}` | `{key, endpoint?}` | saves under DPAPI and answers the status; DELETE works with the setting off. Off: PUT answers 409 `online_off` |
| GET | `/docs/{id}/online/state` | | `{held}`: nothing has read this document yet |
| POST | `/docs/{id}/online/plan` | `{provider}` | `{plan, provider, label, host, pages, bytes, privacy}`: what would be sent and where, for the user to confirm. Sends nothing |
| POST | `/docs/{id}/online/send` | `{plan, confirm: true, ack_not_private?}` | one JSON per line: `{ev:"start",job,pages}`, `{ev:"page",i}`, `{ev:"done",doc,provider_kept}` or `{ev:"error",error,message:{ar,en}}`. A plan works once, for its document, for 15 minutes. `POST /jobs/{job}/cancel` stops it |
| POST | `/docs/{id}/online/handoff/start` · `/docs/{id}/online/handoff/{page}` | `{confirm: true}` · `{answer}` | chat hand-off: the prompt to copy, then the pasted answer (the app sends nothing) |
| POST | `/convert?name=&mode=&stream=1&online=1` | raw file bytes; optional header `X-IC-Password`. `online=1` (with `online_enabled` on): a file nothing here can read is kept with its page images instead of refused, and cannot be exported (`no_text_read`) until a provider has read it | `{id, doc}`; with `stream=1` (or `Accept: application/x-ndjson`) one JSON per line: `{ev:"start",job,pages}`, `{ev:"page",i,columns,rows,flags}`, `{ev:"done",id,doc}` or `{ev:"error",error}`. Errors `password`, `unsupported`, `corrupt`, `too_big`, `no_pdfium`, `sandbox`, `timeout`, `cancelled`, `internal`. The parent re-checks the worker's answer (own sha256, all checks re-run) before storing it |
| POST | `/jobs/{id}/cancel` | | kills that conversion's worker (Job object); its stream ends with `{ev:"error",error:"cancelled"}` |
| GET | `/docs/{id}` | | the canonical document (`instaconvert/doc@1`) |
| GET | `/docs/{id}/page/{n}` | | page image (PNG, grayscale, as used for reading) |
| GET | `/docs/{id}/crop/{page}/{x}/{y}/{w}/{h}` | | PNG crop with 6 px context |
| POST | `/docs/{id}/decide` | `{flag, action: accept\|keep\|edit\|reopen, raw?}` | the updated document (all checks re-run); `unparsed` when an edit cannot be read |
| POST | `/docs/{id}/accept-all` | `{check, reason}` | `{accepted: [flag ids], skipped, doc}` (the UI confirms the count first) |
| POST | `/docs/{id}/user-edit` | `{target, raw}` (`t0/r3/amount`, `field/<key>`, `word/<page>/<i>`) | `{flag, doc}`: the `user` flag's id and the updated document. The edit is recorded as that flag (undo = reopen, which removes it) |
| GET | `/docs/{id}/export/{fmt}?review=&lang=` | | the file, `Content-Disposition: attachment` |
| POST | `/docs/{id}/save/{fmt}?review=&lang=` | | `{path, folder}`: saved under Documents\InstaConvert, never overwriting |
| POST | `/docs/{id}/learn-layout` | | learn this document's layout, only on the user's request: `{learned: [Template], refused: n}`. 409 `learn_off` while the setting is off; 409 `{error: "open_flags", open: n}` until every flag is decided. An empty `learned` means nothing to learn (fewer than two printed headers, or a header with a digit) |
| GET | `/docs/{id}/layout-hints` | | for showing only, nothing is applied: `{enabled, tables: [{table, template, source: learned\|bundled, dir, date_order, currency, roles: [{header, role}], confusables: [{role, pair, count}]}]}`. Off: `{enabled: false, tables: []}` |
| GET / DELETE | `/layouts` | | `{enabled, items: [Template]}`; DELETE forgets them all: `{forgot: n}`. Off: GET answers `{enabled: false, items: []}`, DELETE 409 `learn_off` |
| DELETE | `/layouts/{id}` | | forgets one layout: 204, or 404. Off: 409 `learn_off` |
| GET / DELETE | `/history` | | local list `{id, name, at, rows, open, state, pages}`; DELETE clears it |
| GET | `/inbox` · DELETE `/inbox/{id}` · POST `/inbox/{id}/convert?mode=` | | files handed over from Explorer, "Open with", the command line or a second launch (instance pipe) |
| GET | `/events` | | `text/event-stream` of `{type: inbox\|update\|model\|focus, …}`; read with `fetch()` (token header) |
| GET | `/models` · POST `/models/refresh` · POST `/models/{id}/download` · POST `/models/{id}/cancel` · DELETE `/models/{id}` | | optional model packs (pinned manifest, sha256-checked, resumable) |
| GET | `/update` · POST `/update/check` · POST `/update/install` | | portable build only (compiled out of the Store build); refuses without a signed manifest |
| GET | `/platform` · PUT `/startup` | | sandbox level, Store/portable mode, start-with-Windows (off by default) |
| GET | `/report` | | text of a problem report (no document content) for fastkiwi.app/support |
| GET | `/crashes` | | `{count, latest, support_url}` |
| POST | `/open-exports` | | opens the export folder in Explorer |
| GET | `/improve/preview` | | exactly what the next statistics upload would post: `{enabled, endpoint, bytes, payload, waiting}`, each payload `{schema: "instaconvert/improve@1", batch?, corrections: [{app, readers, script, kind, layout, cols, pages, n}], confusions: [{app, readers, script, kind, read, fixed, n}]}`. `batch` appears once the payload is sealed for sending; `waiting`: counts for the send after it. `endpoint`: a receiver is configured (none yet: nothing is ever sent). Off: `enabled: false`, `bytes: 0`, empty payloads |
| DELETE | `/improve/queue` | | deletes every kept count (setting on or off): 204 |

Learned layouts (`learn_layouts`) are stored as JSON in `<data folder>\templates` and nowhere else:
column roles and folded headers, direction, date order, currency and confused-character counts,
never a value. While the setting is off, no route reads or writes that folder and the checks do not
see it. A learned layout gives hints and may raise `tpl_*` flags; it never changes a value and never
clears a flag: a table is still checked against its bundled layout, and an open `tpl_*` flag stays
open until the user decides it, even if the layout that raised it is switched off or forgotten.

Online reading (`online_enabled`, off by default). Requests go from the parent process straight to the provider, with page images the worker already produced and nothing else: no file name and no local reading. There is no proxy. An answer is hostile input: capped in size, parsed strictly, refused whole on any doubt. It joins the document as one more `Read` (`online-azure`, `online-gemini`, `online-chat`) and never changes a value; `checks/online` flags every difference and keeps every number only an online reader read open. `provider` and `privacy` are set before the first request, `mode: online` and `readers` when the reading is merged. Errors are `online_*` codes whose ar and en texts are also in `/reasons`. Keys live in `<data folder>\keys\<provider>.key` under DPAPI (user scope) and are never logged, returned or written to a document.

Images are fetched with the token and shown through `blob:` URLs (the CSP allows `img-src 'self' blob: data:`).

"Help improve" statistics (`improve_stats`, off by default; `platform::improve`, parent process only).
While on, a decision that changes a value (`decide` accept or edit, `user-edit`, `accept-all`) is
counted, never kept as a record, into one aggregate in `<data folder>\improve\pending.json`: two
count maps sorted by key, `corrections` (`app` major.minor, `readers` known reader ids, `script`
`arabic-indic|western|latin|arabic`, `kind` `amount|date|serial|text-token`, `layout`
`statement|ledger|invoice|table|other`, `cols` `0|1-3|4-6|7-9|10+`, `pages` `1|2-5|6-20|21+`) and
`confusions` (`app`, `readers`, `script`, `kind`, `read` and `fixed`: single characters from digits,
Arabic/Latin letters, separators and signs). Each count is at most 20 and each map at most 1024 keys.
Pairs come only from a small misreading: at most 2 isolated single-character substitutions per value,
an edit distance of at most a quarter of the length (per word for text), never two substitutions side
by side. Never an amount, a whole string, a name, an account number, a file name, a path, a time or
any device or install id. Files read back from the folder are parsed strictly; a file that fails is
deleted. The sender seals the aggregate with a random batch id into `sending.json` and posts it (gzip,
at most 256 KiB, HTTPS through `platform::http`, no redirects) at most once a week, attempts at most
once a day, to a compiled-in receiver that ships empty, so nothing is sent yet. A send that fails on
the network or with a 5xx posts the same batch (same id) again; new counts wait in `pending.json`. A
4xx answer, or 7 days unsent, drops the sealed batch (its `sealed_at` stays on the PC, never posted). Switching the setting
off, or `DELETE /improve/queue`, deletes the folder, and nothing derived before the switch is kept
after it; with the setting off, the next start deletes it too.

Settings files saved before 2026-11-10 hold `learn_layouts: false` and keep it (there are no
released users yet, so there is no migration).
