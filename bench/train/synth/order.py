"""Reading order. PP-OCR recognisers emit characters strictly left-to-right as they appear on the
image (visual order). Labels are stored in logical order; training targets and gate comparisons
use visual(), which matches what FriBidi/raqm draws (checked against rendered samples).
logical() is the inverse used before strict parsing; it can differ from the typed text when the
image itself is ambiguous (e.g. "07-03-2024" inside an RTL line), so exact-match metrics are
computed in visual order and never through this lossy round trip."""
from bidi.algorithm import get_display
from .render import has_arabic


def visual(s):
    return get_display(s, base_dir="R") if has_arabic(s) else s


def logical(s):
    return get_display(s, base_dir="R") if has_arabic(s) else s
