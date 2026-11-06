# Move to the cloud, 2026-11-06

The owner asked to move all work from the Windows PC to the cloud. Source of truth is GitHub. `main` is at 23a26bc: the owner merged the weekly train (PR 1, PR 4) and the upscale clamp (PR 3). The version is still 0.1.0, so no release was published.

## Unfinished branches

All are pushed and none is merged. Four agents were stopped when the PC session ended, so their results were never reviewed. Treat every branch as unreviewed and re-run its checks.

| Branch | State | What is left |
|---|---|---|
| `claude/vision-clean-text-layer` | 78c1c08 and d982d1f passed 471 tests and the quick gate, then were held back. 70b3da0 is WIP with no full checks. | See "Text pages". Do not merge 78c1c08 alone: its per-line flag was too noisy on real files. |
| `claude/checks-silent-cells` | Built on d982d1f. ae14cad is WIP. The 57 tests in the affected binaries pass. | Full checks, quick gate, `OCR_GATE_TEXT_LAYER=clean`, a direct count of new flags. Covers pictured date and details cells, blank Amount in a Balance table on a scan, Debit and Credit blanks with no running balance, blank Tax, a lost total in a later Amount column. |
| `claude/checks-flag-noise` | Built on d982d1f. 04c6a92 committed; its gate result was never read. | Re-run the gate, then review. Covers repeating serials, `pipe_second_missing` once per document, empty ruled tables. |
| `claude/vision-table-across-pages` | Built on d982d1f. 9296f0e committed. The agent was still adding an ink control and a small guard. | Finish those, re-run all checks. A headerless table over pages becomes one table so a printed total is checked against all its rows. Merging two different tables is worse than not merging: test both sides, and that a wrong number still gives a mismatch. |
| `claude/ui-small-gaps` | Built on 4964317. b9cfe95 committed, 20481a8 is WIP. | Finish, run checks. Covers the false Match bar message, ROADMAP, third-party notices, page progress. Never write a licence text from memory; unclear licences go to the owner. |
| `claude/qa-local-train` | Council rules v3 merged. Local round `local_1` stopped at step 7500; its log is in `bench/train/results/`, its checkpoint stays on the PC. | Not a candidate model. Its `devf` evaluation failed with rc=4. |
| `claude/qa-training-gpu` | The training council's branch. r4 and r5 ran on Kaggle; no verdict seen. | Council decides. No trained model is in the app. |

`silent-cells`, `flag-noise` and `across-pages` all include d982d1f. Merge the text-page work first or rebase them. `silent-cells` and `across-pages` both touch `crates/pipeline/src/assemble.rs`.

## Text pages

`pdf::render_page` treats a page with at least 20 visible characters as a text page, so no reader looks at the rest of its ink. In the synthetic `clean` gate mode this lost 36 numbers on invoice pages with no flag and a green state. Next steps in 70b3da0:

1. Run the line readers on the ink the layer does not cover, and load readers only when a page has such ink.
2. Where a reader returns nothing usable, at most one open flag per page with a count. A span where a reader sees digits never goes without a flag.
3. Layer text stays the authority. Only fill the gaps.
4. `crates/pipeline/examples/ink_diag.rs` prints totals only. It is for the owner's PC, because how much of the uncovered ink is real writing can only be measured on the private files.

## What the cloud cannot do

- **The owner's private files stay on the PC and are never uploaded or committed.** Private re-tests wait until a session runs on that PC. Until then, say plainly that a fix is untested on real files.
- **Real Windows runs.** CI covers Windows tests and the MSIX job. `packaging/msix/test-install.ps1`, the Explorer right-click test and a clean PC stay manual.
- **Local GPU training.** Kaggle only.
- **InstaFind watch tasks** run from the PC's scheduler. They run only while it is on.

## Rules, unchanged

- Reply to the owner in Arabic, ask decisions as multiple choice, never ask them to do a technical step you can do.
- PRs only, `claude/*` branches, fast-forward pushes. Never push to main, force-push, tag, bump the version or change repo settings. Only the owner merges to main.
- The repository is public: no private counts, names or values in commits or PRs.
- Synthetic data in tests. Never invent accuracy figures. Do not edit `bench/gate/baseline*.json` or `bench/accuracy.json` without the owner.
- The owner's files never train any model. Training data is synthetic or clearly licensed: see `bench/train/PHASES.md`. Google Images is refused.
- The training council decides on using training results. That does not cover merging to main, releases or the owner's files.
