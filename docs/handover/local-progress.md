# Local progress (integrator on the owner's Windows PC)

Source of truth: `claude/train-2026-11-18`. Nothing is merged to `main`.

## On the train now
- Train 2026-11-18 (2026-11-10):
  - Text-layer pages: a line or cell with ink but no layer text is read by the line or number
    readers, or flagged (`pipe_text_unread`, `pipe_text_number`, `pipe_text_layer_ink`,
    `pipe_cell_no_layer`); nothing is dropped as blank. Full gate corpus, clean text layer:
    162 -> 0 silent numeric errors in fast and accurate mode; quick corpus 36 -> 0.
  - Tesseract 5 engine (`engines/tesseract`, D-053 first slice): built and tested (C API loaded
    at run time, traineddata checked by sha256 and handed over from memory, in the worker), NOT
    registered: the model has no slot for a third reader yet (`Slot::NumC`). Never used for
    Arabic-Indic numbers (tessdata_best `ara` lacks ٢-٩). tessdata_best 4.1.0 eng/ara pinned
    as a high-accuracy download; the Windows DLL is not built yet.
  - Help improve (D-054): opt-in card on Home, Settings row and "What we send" dialog; the parent
    keeps capped weekly counts only. `platform::improve::ENDPOINT` is empty, so nothing is ever
    sent; the receiver (`packaging/improve-worker`) is a draft, not deployed.
  - Online reading UI hidden in v1 (`ONLINE_UI = false` in `ui/features/online/online.js`); the
    code stays dormant and `online_enabled` stays off.
  - Learned layouts on by default (owner, 2026-11-10; D-053), on the PC only, with Forget.
  - Window layout: the shell fills the window instead of a fixed 1440x900 body; Review shrinks
    down to 1024x600 (fixes the 1366x768 laptop layout).
  - Beta blockers closed: see HANDOVER.md "Must fix before the private beta".
- Real Windows fixes: downloads (`set_len` on an append-only handle), worker start (`DETACHED_PROCESS`), LF checkout.
- Sandboxed worker reaches the models; `no_engine` and `no_text_read` are typed errors, never an empty success.
- Review findings on platform-worker-exe: checked PNG for exporters, random private desktop (a named or create-only window station is refused to non-admins), page bound from the input, 12 MiB per page, owners.
- Orientation: sideways and upside-down scans are detected. Upside-down pages gave 14 silent numeric errors on the quick corpus; the gate at 90, 180 and 270 degrees now equals upright (`OCR_GATE_TURN`).
- Worker memory capped (sessions per model, no arenas): a 3-page scan went from 3.15 GB to 0.55 GB.
- Flag identity includes the column key and page, so the same problem in two columns stays two flags.
- vision-r5 (speed, harvest, speed2, no Western shortcut), checks-r4 (outliers), platform-r3 (learned layouts off by default then, on since train 2026-11-18; API docs), qa-r2 (synthetic training tools; qa-data dropped because it fetches real PDFs).

## Known gaps
- Gate with default Windows fonts fails only on Indic flag rate (corpus font differs); 0 silent errors. With CI fonts it passes.
- High accuracy differs from fast now, but on the scanned quick corpus it is no better on any number. Its measured gain is on text-layer PDFs (corrupted digits: 9 silent numeric errors in fast, 1 in accurate). Online modes and chat hand-off are built, off by default and hidden in v1, tested only against a local mock server: no real provider call yet, and turning them on needs the owner.
- Long documents stream page by page: 500 synthetic pages peak at 2.2 GB in the sandbox. `MAX_PAGES` stays 500; about 1,000 is the estimated ceiling of this design.
- The synthetic gate's pages are clean. Real poor scans found what it could not (a sideways page losing its table). Real files have no truth to compare with, so their rows and flags are counts, not accuracy.
- About 63% of numbers in Arabic text lines sit on a flagged line. 19 Arabic lines are wrong with no flag (colons, joined words), with no number lost.
- Decided by the owner (2026-11-06): a page with writing and nothing read gets an open error (`pipe_page_unread`) and the document continues; a document with nothing read is refused.
- Decided by the owner (2026-11-06): the owner's files are never used for training, local or shipped. Kaggle first as far as its quota allows; the local GPU only while Kaggle is idle (`claude/qa-local-train`). r1 and r2 were rejected: far better overall, worse on held-out words.
- `Templates::build` once hung every fresh worker on Arabic-Indic text pages. Fixed; check other work inside a `OnceLock` called from the rayon pool before adding any.
- `cargo build -p app` does not rebuild the worker. A release run needs `-p app -p worker-bin`.
- MSIX limit, accepted for the first Store release on the specialist's ruling, with its conditions applied: the packaged worker's container is a child of the package's, and Windows lets it read and write the package's own data folder even with an explicit deny entry (CI msix job). The user's home is refused. A compromised worker could read or change that folder's history, settings and learned layouts. Moving the data outside the package would change the frozen data path and needs a restricted capability.
- No trained model is in the app. The training council rejected r1, r2 and the r1 blend. r4 and r5 finished on Kaggle with no verdict seen yet. A model enters only through the council's gate, then the tests and the app-level gate.
- A column of money that escapes the money role now gets one open warning (`num_column_unread`, `num_column_unchecked`). Still silent: a currency word outside the list, one pictured number in a column, a column mixing text with pictured numbers. Ungrouped whole amounts read as Serial, with per-cell flags, and do not count in totals. The quick gate cannot measure these table-level flags.
- Text-layer gate (`OCR_GATE_TEXT_LAYER`): clean is 0 silent numeric errors in both modes. Corrupted layer in fast mode still has 54 silent numeric errors in table money cells with no reconciliation target (accurate: 0); next step, fast mode re-reads those money cells. Neither run is in the quick gate's baseline.
- Static CRT in our binaries: decided by the integrator at the owner's request (2026-11-06), an engineering decision, not legal advice. Check `NOTICES.md` wording before a release. A truly clean PC (VM with no Redistributable or VCLibs) is still untested.

## Owner's hands
- `packaging/msix/test-install.ps1` adds a throwaway certificate to the machine trust store, so only the owner runs it. Run by the owner on 2026-11-06 at 0794f47: passed (models found, write denied, synthetic scan read, C++ runtime from the framework, upgrade, package and certificate removed). Still by hand: the right-click item in Explorer (the script warned 80040154 from an elevated shell; CI passed).
- Decisions listed by the qa review: Claude-typed training vocabulary, python-bidi (LGPL, training only), real institution names in the frozen training vocabulary.
- minisign key and `release` secret; Partner Center identity.

The owner's real files stay in a private folder outside this repository and are never committed.
