# Local progress (integrator on the owner's Windows PC)

Source of truth: `origin/claude/train-2026-11-06`. Nothing is merged to `main`.

## On the train now
- Real Windows fixes: downloads (`set_len` on an append-only handle), worker start (`DETACHED_PROCESS`), LF checkout.
- Sandboxed worker reaches the models; `no_engine` and `no_text_read` are typed errors, never an empty success.
- Review findings on platform-worker-exe: checked PNG for exporters, random private desktop (a named or create-only window station is refused to non-admins), page bound from the input, 12 MiB per page, owners.
- Orientation: sideways and upside-down scans are detected. Upside-down pages gave 14 silent numeric errors on the quick corpus; the gate at 90, 180 and 270 degrees now equals upright (`OCR_GATE_TURN`).
- Worker memory capped (sessions per model, no arenas): a 3-page scan went from 3.15 GB to 0.55 GB.
- Flag identity includes the column key and page, so the same problem in two columns stays two flags.
- vision-r5 (speed, harvest, speed2, no Western shortcut), checks-r4 (outliers), platform-r3 (learned layouts off by default, API docs), qa-r2 (synthetic training tools; qa-data dropped because it fetches real PDFs).

## Known gaps
- Gate with default Windows fonts fails only on Indic flag rate (corpus font differs); 0 silent errors. With CI fonts it passes.
- High accuracy differs from fast now, but on the scanned quick corpus it is no better on any number. Its measured gain is on text-layer PDFs (corrupted digits: 9 silent numeric errors in fast, 1 in accurate). Online modes and chat hand-off are built and off by default, tested only against a local mock server: no real provider call yet, and turning them on needs the owner.
- Long documents stream page by page: 500 synthetic pages peak at 2.2 GB in the sandbox. `MAX_PAGES` stays 500; about 1,000 is the estimated ceiling of this design.
- The synthetic gate's pages are clean. Real poor scans found what it could not (a sideways page losing its table). Real files have no truth to compare with, so their rows and flags are counts, not accuracy.
- About 63% of numbers in Arabic text lines sit on a flagged line. 19 Arabic lines are wrong with no flag (colons, joined words), with no number lost.
- Decided by the owner (2026-11-06): a page with writing and nothing read gets an open error (`pipe_page_unread`) and the document continues; a document with nothing read is refused.
- Decided by the owner (2026-11-06): the owner's files are never used for training, local or shipped. Kaggle first as far as its quota allows; the local GPU only while Kaggle is idle (`claude/qa-local-train`). r1 and r2 were rejected: far better overall, worse on held-out words.
- `Templates::build` once hung every fresh worker on Arabic-Indic text pages. Fixed; check other work inside a `OnceLock` called from the rayon pool before adding any.
- `cargo build -p app` does not rebuild the worker. A release run needs `-p app -p worker-bin`.
- High accuracy differs from fast now, but on the scanned quick corpus it is no better on any number. Its measured gain is on text-layer PDFs (corrupted digits: 9 silent numeric errors in fast, 1 in accurate). Online modes and chat hand-off are built on `claude/platform-online`, off by default, tested only against a mock server.
- `pdf::decode` renders every page into memory first, so long scans exceed the job limit.
- A page with ink and nothing read refuses the whole document: strict, and a decision is pending.
- MSIX limit, decision pending: the packaged worker's container is a child of the package's, and Windows lets it read and write the package's own data folder even with an explicit deny entry (CI msix job). The user's home is refused. A compromised worker could read or change that folder's history, settings and learned layouts. Moving the data outside the package would change the frozen data path and needs a restricted capability.

- Static CRT in our binaries: decided by the integrator at the owner's request (2026-11-06), an engineering decision, not legal advice. Check `NOTICES.md` wording before a release. A truly clean PC (VM with no Redistributable or VCLibs) is still untested.

## Owner's hands
- `packaging/msix/test-install.ps1` on this PC: adds a throwaway certificate to the machine trust store, so only the owner runs it, when the msix job is green.
- Decisions listed by the qa review: Claude-typed training vocabulary, python-bidi (LGPL, training only), real institution names in the frozen training vocabulary.
- minisign key and `release` secret; Partner Center identity.

The owner's real files stay in a private folder outside this repository and are never committed.
