# H1-T text gate on gateB, app text path after O3b (2026-11-13)

App code for the gateB look: claude/o3b-text-path @ 965d8dd (on origin/main 20fa271), engine `engines/ppocr` only. Deployed harness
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
«صكي» read by both r6w and t2), and dev AR silent is 41 -> 42 overall (see below).

Dev, re-measured after the space fix ("letters move, spaces stay"; manager 2026-11-13: no new gateB look). Before =
main 20fa271, after = this branch. Model alone = r6w's whole-line decode in the same engine. devf (10,800, sha de160e10…aa37):

| lang | N | app exact | model alone | model right, app wrong | silent | flags |
|---|---|---|---|---|---|---|
| ar | 5378 | 63.31% -> 66.83% | 68.20% | 322 -> 166 | 41 -> 42 | 54.07% -> 52.99% |
| en | 5422 | 94.61% -> 95.91% | 97.44% | 207 -> 133 | 5 -> 5 | 13.81% -> 13.59% |

devf_vocab (1,200, sha 0dbb9226…436fd0d): AR 593 lines unchanged (49.24%, silent 10 -> 10, flags 64.42%); EN 607
91.76% -> 92.75%, silent 4 -> 4, flags 17.30% -> 17.13%. devf2 not run: the regenerated set's sha (a9dd7812…) differs
from sets_v3 (vocabulary drift).

Classes (model right, app wrong), devf: AR stray «ا»/«١» 82 -> 6, AR extra chars 87 -> 9, EN spaces only 81 -> 7.
Lines read right before and wrong after: 4 (English, v5-ar's space inside a word, "Offi ce", all flagged by the voter).

Silent lines after and not on main (dev, traced): one, devf-0001092, unmasked, not new. Truth «1. تأمين صحي …»; main
«1 1. تأمين صكي …» (p 0.916, flagged only because t2 disagreed with the doubled "1"); branch «1. تأمين صكي …» (p 0.916,
equal to r6w's own whole-line read); t2 «… يكص نيمأت .1» (also «صكي»). So devf AR silent is 41 -> 42, one above main.

Quick gate (`cargo xtask bench --quick`, INSTACONVERT_FONT_DIR=E:/FastKiwi/deps/fonts): exit 1 on main and on the branch
alike, with the same 8 Indic-digit/Arabic flag-rate failures (Windows template fonts). Tables and numbers identical
(0 silent numeric). Text-line silent counts equal to main (arabic 4, arabic_numbers 12, english 0, english_numbers 0,
mixed 0); English text lines 77 -> 80 right. «…حسب الاتفاق» (letter_ar_w_s1400_scan300b): 965d8dd read it «حسبا
لاتفاق», silently (the space was moved to the left word's last column, before that word's alef); now read right.

The gateB table above is 965d8dd's single look; the space fix after it has had no gateB look.

Root causes (engines/ppocr/src/lib.rs):
- Stray «ا»/«١» and doubled tails: CTC emits a character at or after the end of its glyph, up to two frames late, so a
  word's last letter (the alef of «ال», first in an Arabic line) came out past the ink or in the gap after it. The span
  re-read placed characters by strict containment, so a span read alone replaced its word and the late letters stayed too.
  Fix: `owner_x` gives such a letter to the word on its left before spans are chosen and spliced (`owned_chars`).
  Spaces are never moved: moved to a word's last column a space can land before that word's last letter.
- Marks only ("..." read alone as ".."): the reading with more marks is shown and the line is in doubt.
- English spaces: Latin lines are read by v6, which drops spaces v5-ar keeps. Fix: `latin_spaces` takes v5-ar's extra
  spaces when both read the same characters (not after "-" or "/", not before a closing mark); a space between digits is
  never guessed: v6's digits, in doubt.

Files: text_h1t_gateB_o3b.json (dev before/after, gate, set and model shas).
