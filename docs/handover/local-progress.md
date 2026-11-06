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
- High accuracy differs from fast now, but on the scanned quick corpus it is no better on any number. Its measured gain is on text-layer PDFs (corrupted digits: 9 silent numeric errors in fast, 1 in accurate). Online modes and chat hand-off are built on `claude/platform-online`, off by default, tested only against a mock server.
- `pdf::decode` renders every page into memory first, so long scans exceed the job limit.
- A page with ink and nothing read refuses the whole document: strict, and a decision is pending.
- MSIX limit, decision pending: the packaged worker's container is a child of the package's, and Windows lets it read and write the package's own data folder even with an explicit deny entry (CI msix job). The user's home is refused. A compromised worker could read or change that folder's history, settings and learned layouts. Moving the data outside the package would change the frozen data path and needs a restricted capability.

## Owner's hands
- `packaging/msix/test-install.ps1` on this PC: adds a throwaway certificate to the machine trust store, so only the owner runs it, when the msix job is green.
- Decisions listed by the qa review: Claude-typed training vocabulary, real licensed training data, python-bidi (LGPL, training only), Kaggle training.
- minisign key and `release` secret; Partner Center identity.

The owner's real files stay in a private folder outside this repository and are never committed.
