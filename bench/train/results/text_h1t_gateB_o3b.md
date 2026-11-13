# H1-T text gate on gateB, app text path after O3b (2026-11-13)

App code: claude/o3b-text-path @ 965d8dd (on origin/main 20fa271), engine `engines/ppocr` only. Deployed harness
(bench/train/deployed-harness from qa-training-gpu 5fdac80, built against the branch), `--text`, main reader r6w
(dbfdeb3c…14a8f) in the Text slot, voter t2 single reads, flag = voter != app read or p_min < 0.90 (fixed on dev).
Rule (council 2026-11-09): per language, CP95 upper bound on silent/line <= 0.20% (gateB), <= 0.60% (gateB_vocab), flags <= 35%.
Sets: E:/fast kiwi pro neq/ic-data/sets, manifest shas equal to sets_v3.tsv (labels' CRLF read as LF). One gateB look.

| pair | set | lang | N | silent | UB95 | flags | verdict |
|---|---|---|---|---|---|---|---|
| r6w+t2 | gateB | ar | 6028 | 13 | 0.343% | 24.8% | fail |
| r6w+t2 | gateB | en | 5972 | 6 | 0.198% | 17.2% | pass |
| r6w+t2 | vocab | ar | 1205 | 7 | 1.088% | 23.1% | fail |
| r6w+t2 | vocab | en | 1195 | 3 | 0.648% | 16.5% | fail |

Verdict: no pair passes H1-T; text stays "needs review". App exact on gateB, O3 -> O3b: AR 83.15% -> 88.07%,
EN 91.49% -> 94.29%; flags AR 28.3% -> 24.8%, EN 17.8% -> 17.2%. Every silent line left is a misreading the recogniser
and the voter share (dots, ١/٢ digits, `,`/`.`/`،`); none is a stray letter, a doubled tail or a space. AR silent 10 -> 13
is not attributed line by line (no second gateB look; the O3 row was app code 6be7760 on another machine): most likely
lines whose shared misreading a stray letter used to hide, since the voter disagreed with the stray and flagged the line.
On dev that is what the one new silent line shows (devf-0001092: «1 1. تأمين صكي…» flagged -> «1. تأمين صكي…» silent,
«صكي» read by both r6w and t2), and dev silent stays 42 -> 42 overall.

Dev (devf, 10,800 lines, sha de160e10…aa37), before (main 20fa271) -> after (965d8dd). Model alone = r6w's whole-line
decode in the same engine.

| lang | N | app exact | model alone | model right, app wrong | silent | flags |
|---|---|---|---|---|---|---|
| ar | 5378 | 63.31% -> 66.83% | 68.20% | 322 -> 166 | 42 -> 42 | 54.05% -> 52.99% |
| en | 5422 | 94.61% -> 95.91% | 97.44% | 207 -> 133 | 5 -> 5 | 13.81% -> 13.59% |

Classes (model right, app wrong): AR stray «ا»/«١» 82 -> 6, AR extra chars 87 -> 9, EN spaces only 81 -> 7.
Lines read right before and wrong after: 4 (English, v5-ar's space inside a word, "Offi ce", all flagged by the voter).

Root causes (engines/ppocr/src/lib.rs):
- Stray «ا»/«١» and doubled tails: CTC emits a character at or after the end of its glyph, up to two frames late, so a
  word's last letter (the alef of «ال», first in an Arabic line) came out past the ink or in the gap after it. The span
  re-read placed characters by strict containment, so a span read alone replaced its word and the late letters stayed too.
  Fix: `owner_x` gives such a character to the word on its left before spans are chosen and spliced.
- Marks only ("..." read alone as ".."): the reading with more marks is shown and the line is in doubt.
- English spaces: Latin lines are read by v6, which drops spaces v5-ar keeps. Fix: `latin_spaces` takes v5-ar's extra
  spaces when both read the same characters (not after "-" or "/", not before a closing mark); a space between digits is
  never guessed: v6's digits, in doubt.

Files: text_h1t_gateB_o3b.json (dev before/after, gate, set and model shas).
