"""Pins synth/validate.py to crates/numparse (vectors copied from crates/numparse/tests/parse.rs).
usage: python bench/train/test_validate.py"""
import pathlib, sys
sys.path.insert(0, str(pathlib.Path(__file__).parent))
from synth.validate import parse_amount, parse_date_numeric, parse_date, check

def iss(s, dec=2):
    ok, i = parse_amount(s, dec); assert ok, s; return i

for s, d in [("1,234,567", 0), ("35.13", 2), ("٥٨٩٬٠٠٠", 0), ("١٢٣٫٥٠", 2), ("-125,000", 0), ("−7", 0), ("1,000 IQD", 0), ("1 000 000", 0), ("0", 0)]:
    assert iss(s, d) == set(), (s, iss(s, d))
assert iss("1,2345", 0) == {"AmbiguousSeparator", "BadGrouping"}
assert iss("12,34,567", 0) == {"BadGrouping"}
assert iss("1٢3", 0) == {"MixedScripts"}
assert iss("‏1,000", 0) == {"BidiMarks"}
assert iss("125-", 0) == {"UnusualSign"} and iss("(125)", 0) == {"UnusualSign"}
assert iss("1.234.567", 0) == {"AmbiguousSeparator"}
assert iss("1.234,56", 2) == {"AmbiguousSeparator"}
assert iss("1,5", 2) == {"AmbiguousSeparator", "BadGrouping"}
assert iss("100.50", 0) == {"TooManyDecimals"} and iss("100.00", 0) == set()
for s in ["", " ", "35.13.", ".5", "abc", "12a", "1..2", "1,,000", "--5", "1.2.3,4.5", "١٢٫٣٫٤", "$", "1234567890123456"]:
    assert not parse_amount(s, 2)[0], s
assert parse_date_numeric("03/01/2026") == (True, {"DayMonthAmbiguous"})
assert parse_date_numeric("2026-01-15")[0] and parse_date_numeric("15/01/2026") == (True, set())
assert parse_date_numeric("١٥/٠١/٢٠٢٦")[0] and parse_date_numeric("12/03/1446")[0]
for s in ["03/01/024", "31/02/2026", "1/13/2026", "2026/01", "hello"]:
    assert not parse_date_numeric(s)[0], s
assert parse_date_numeric("29/02/2024")[0] and "TwoDigitYear" in parse_date_numeric("3/1/26")[1]
assert parse_date_numeric("45678") == (True, {"ExcelSerial"})
# month names and Hijri suffix (gate-only extensions)
assert parse_date("12 March 2025")[0] and parse_date("March 12, 2025")[0] and parse_date("١٢ آذار ٢٠٢٥")[0]
assert parse_date("١٤٤٧/٠٥/١٢ هـ")[0] and not parse_date("12 Marsh 2025")[0]
assert check("amount", "1,234.56") == "accept" and check("amount", "1,23.456") == "flag" and check("amount", "35.13.") == "flag"
print("validate: all vectors pass")
