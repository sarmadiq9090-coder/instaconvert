# Proposed CLAUDE.md section: "Owner-eval exception"

Council ruling 2026-11-13. To be added to `CLAUDE.md` under "Rules" by the integrator.

```markdown
## Owner-eval exception

- `instaconvert.exe --cli owner-eval` is the ONLY path where the owner's real documents are read.
  Everything else (tests, bench, training, screenshots) stays synthetic-only.
- Local-only: it reads `%LOCALAPPDATA%\InstaConvert\owner-eval\in\` (non-recursive, read-only) on the
  owner's PC. No network, no upload, no telemetry; nothing from it is committed, logged or sent.
- Bytes are parsed only in the `--worker` process (sandbox unchanged); the worker returns fixed-category
  counters (`model::owner_eval::OwnerEvalCounters`), never strings, values or identifiers.
- The one output is `owner-eval\out\owner-eval-metrics.json`, schema `owner-eval-metrics@1`
  (`model::owner_eval`): ≤ 4 KB, 3-decimal rates, buckets, fixed keys only, `too_small` below 5 docs or
  1,000 cells. `--cli verify-metrics` must pass before anyone reads it.
- Scratch goes to `owner-eval\work\run-*` and is deleted on success, error and panic (`OE-PANIC` only).
- `owner-eval\LOCK` blocks every screenshot/UI-capture script while present.
- The owner's documents and anything derived from them are never trained on and never leave the PC.
```
