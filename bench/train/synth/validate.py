"""Gate-side validation: a faithful Python port of crates/numparse parse_amount / parse_date
(same rules, same issues), plus month-name dates. A read is FLAGGED when the strict parser
refuses it or reports an issue that the app turns into a review flag; otherwise it is
ACCEPTED, and an accepted wrong read is a SILENT error.

Keep in sync with crates/numparse/src/{amount,date}.rs (test_validate.py pins vectors).
Known drift: crates/numparse now has its own month-name parser (date.rs parse_named), which differs
from parse_date() below. Re-sync it together with a new measurement of results/gate_base.json,
because a validator change alters which reads count as silent.
"""
import re

SPACES = {" ", " ", " ", " ", "\t", "\r", "\n"}
BIDI = {"‎", "‏", "؜", "‪", "‫", "‬", "‭", "‮", "⁦", "⁧", "⁨", "⁩"}
CURRENCY_TOKENS = ["IQD", "USD", "SAR", "AED", "KWD", "EUR", "د.ع", "دينار", "$", "€", "ر.س"]
# issues that raise a review flag in the app (UnusualSign / BidiMarks are informational)
FLAG_ISSUES = {"MixedScripts", "BadGrouping", "AmbiguousSeparator", "TooManyDecimals",
               "DayMonthAmbiguous", "TwoDigitYear", "ExcelSerial"}


def digit(c):
    if "0" <= c <= "9":
        return ord(c) - 48, "w"
    if "٠" <= c <= "٩":
        return ord(c) - 0x660, "a"
    if "۰" <= c <= "۹":
        return ord(c) - 0x6F0, "p"
    return None


def parse_amount(raw, decimals=6):
    """-> (ok, issues). decimals=6 ('ANY') because the gate does not know the column currency."""
    issues = set()
    s = ""
    for c in raw:
        if c in SPACES:
            continue
        if c in BIDI:
            issues.add("BidiMarks"); continue
        s += c
    if not s:
        return False, issues
    for t in CURRENCY_TOKENS:
        if s.endswith(t):
            s = s[: -len(t)]
        elif s.startswith(t):
            s = s[len(t):]
    neg = False
    up = s.upper()
    if up.endswith("DR") or up.endswith("CR"):
        s = s[:-2]; issues.add("UnusualSign")
    if s.startswith("(") and s.endswith(")") and len(s) >= 2:
        s = s[1:-1]; issues.add("UnusualSign")
    if s[:1] in ("-", "−"):
        s = s[1:]
    elif s[-1:] in ("-", "−"):
        s = s[:-1]; issues.add("UnusualSign")
    elif s[:1] == "+":
        s = s[1:]
    if not s:
        return False, issues
    digits, seps, script = [], [], None
    for c in s:
        d = digit(c)
        if d:
            if script is None:
                script = d[1]
            elif script != d[1]:
                issues.add("MixedScripts")
            digits.append(d[0]); continue
        sep = {",": "C", ".": "D", "٬": "G", "’": "G", "'": "G", "٫": "X"}.get(c)
        if sep is None:
            return False, issues
        if seps and seps[-1][0] == len(digits):
            return False, issues
        seps.append((len(digits), sep))
    if script is None:
        return False, issues
    if (seps and seps[0][0] == 0) or (seps and seps[-1][0] == len(digits)):
        return False, issues
    n = len(digits)
    decs = [i for i, (_, k) in enumerate(seps) if k == "X"]
    if len(decs) > 1:
        return False, issues
    if decs:
        if decs[0] != len(seps) - 1:
            return False, issues
        dec_idx = decs[0]
    else:
        commas = sum(k == "C" for _, k in seps); dots = sum(k == "D" for _, k in seps)
        last = len(seps) - 1 if seps else None
        if commas == 0 and dots == 0:
            dec_idx = None
        elif dots == 0:
            p, _ = seps[-1]
            if commas == 1 and n - p != 3:
                issues.add("AmbiguousSeparator")
            dec_idx = None
        elif commas == 0 and dots == 1:
            dec_idx = last
        elif commas == 0:
            issues.add("AmbiguousSeparator"); dec_idx = None
        else:
            k = seps[-1][1]
            if sum(x == k for _, x in seps) != 1:
                return False, issues
            if k == "C":
                issues.add("AmbiguousSeparator")
            dec_idx = last
    int_end = seps[dec_idx][0] if dec_idx is not None else n
    groups = [p for p, _ in seps[: dec_idx if dec_idx is not None else len(seps)]]
    if groups:
        ok = 1 <= groups[0] <= 3
        prev = 0
        for j, g in enumerate(groups):
            if j > 0 and g - prev != 3:
                ok = False
            prev = g
        if int_end - prev != 3:
            ok = False
        if not ok:
            issues.add("BadGrouping")
    sig = len("".join(map(str, digits[:int_end])).lstrip("0"))
    if sig > 15:
        return False, issues
    frac = digits[int_end:]
    if len(frac) > decimals and any(d != 0 for d in frac[decimals:]):
        issues.add("TooManyDecimals")
    if len(frac) > 6:
        return False, issues
    return True, issues


def parse_date_numeric(raw, dmy=True):
    issues = set()
    parts, script = [""], None
    for c in raw.strip():
        if c in BIDI:
            issues.add("BidiMarks"); continue
        d = digit(c)
        if d:
            if script is not None and script != d[1]:
                issues.add("MixedScripts")
            script = d[1]; parts[-1] += str(d[0])
        elif c in "/-.\\؍":
            if not parts[-1]:
                return False, issues
            parts.append("")
        elif c == " ":
            continue
        else:
            return False, issues
    if len(parts) == 1 and not parts[0]:
        return False, issues
    if len(parts) == 1:
        n = int(parts[0])
        if 32874 <= n <= 73415 and len(parts[0]) == 5:
            issues.add("ExcelSerial"); return True, issues
        return False, issues
    if len(parts) != 3 or any(not p or len(p) > 4 for p in parts):
        return False, issues
    lens = [len(p) for p in parts]; nums = [int(p) for p in parts]
    if lens[0] >= 3:
        y, a, b, ylen = nums[0], nums[1], nums[2], lens[0]
    else:
        y, a, b, ylen = nums[2], nums[0], nums[1], lens[2]
    if lens[0] >= 3 and lens[2] >= 3:
        return False, issues
    if ylen == 3:
        return False, issues
    if lens[0] >= 3:
        m, d = a, b
    elif dmy:
        m, d = b, a
    else:
        m, d = a, b
    if lens[0] < 3 and a <= 12 and b <= 12 and a != b:
        issues.add("DayMonthAmbiguous")
    hijri = 1300 <= y <= 1600
    if ylen <= 2:
        issues.add("TwoDigitYear"); y += 2000; hijri = False
    if not hijri and not (1900 <= y <= 2100):
        return False, issues
    if not (1 <= m <= 12):
        return False, issues
    mdays = 30 if hijri else [31, 29 if (y % 4 == 0 and (y % 100 != 0 or y % 400 == 0)) else 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][m - 1]
    if not (1 <= d <= mdays):
        return False, issues
    return True, issues


def _months():
    from .content import EN_MONTHS, AR_MONTHS_LEVANT, AR_MONTHS_GULF, HIJRI_MONTHS
    names = {}
    for i, n in enumerate(EN_MONTHS):
        names[n.lower()] = i + 1; names[n[:3].lower()] = i + 1
    for lst in (AR_MONTHS_LEVANT, AR_MONTHS_GULF, HIJRI_MONTHS):
        for i, n in enumerate(lst):
            names[n] = i + 1
    return names


_MONTHS = None
_DIG = "[0-9٠-٩]"


def parse_date(raw):
    global _MONTHS
    s = raw.strip()
    for suf in (" هـ", "هـ", " ه"):
        if s.endswith(suf):
            s = s[: -len(suf)].strip(); break
    if not re.search("[A-Za-zء-ي]", s):
        return parse_date_numeric(s)
    _MONTHS = _MONTHS or _months()
    m = re.fullmatch(rf"({_DIG}{{1,2}})[ -]([^\d٠-٩,]+?)[ -]({_DIG}{{2,4}})", s) or None
    if m:
        d, mn, y = m.group(1), m.group(2).strip(), m.group(3)
    else:
        m = re.fullmatch(rf"([A-Za-z]+) ({_DIG}{{1,2}}), ({_DIG}{{4}})", s)
        if not m:
            return False, set()
        mn, d, y = m.group(1), m.group(2), m.group(3)
    if mn.lower() not in _MONTHS and mn not in _MONTHS:
        return False, set()
    tr = str.maketrans("٠١٢٣٤٥٦٧٨٩", "0123456789")
    di, yi = int(d.translate(tr)), int(y.translate(tr))
    issues = set()
    if len(y) == 2:
        issues.add("TwoDigitYear"); yi += 2000
    if len(y) == 3 or not (1 <= di <= 31) or not (1300 <= yi <= 1600 or 1900 <= yi <= 2100):
        return False, issues
    return True, issues


def check(kind, text):
    """-> 'accept' | 'flag'. Kinds without a strict parser (text, mixed, field, ref, serial digits
    are checked as integers) are accepted here and then rely on the confidence threshold."""
    if kind == "amount":
        if text == "":
            return "accept"
        ok, iss = parse_amount(text)
    elif kind == "date":
        ok, iss = parse_date(text)
    elif kind == "serial":
        ok = bool(text) and all(digit(c) for c in text) and len({digit(c)[1] for c in text}) == 1
        iss = set()
    else:
        return "accept"
    return "accept" if ok and not (iss & FLAG_ISSUES) else "flag"
