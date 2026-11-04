"""Integer amount in words (Arabic and English) for rendered 'amount in words' lines.

Only used to draw text on synthetic pages; the label is whatever is drawn, so a style
difference from InstaWords' tafqit cannot make a label wrong.
"""
ONES = ["", "واحد", "اثنان", "ثلاثة", "أربعة", "خمسة", "ستة", "سبعة", "ثمانية", "تسعة"]
TEENS = ["عشرة", "أحد عشر", "اثنا عشر", "ثلاثة عشر", "أربعة عشر", "خمسة عشر", "ستة عشر", "سبعة عشر",
         "ثمانية عشر", "تسعة عشر"]
TENS = ["", "", "عشرون", "ثلاثون", "أربعون", "خمسون", "ستون", "سبعون", "ثمانون", "تسعون"]
HUNDREDS = ["", "مائة", "مئتان", "ثلاثمائة", "أربعمائة", "خمسمائة", "ستمائة", "سبعمائة", "ثمانمائة", "تسعمائة"]
GROUPS = [None, ("ألف", "ألفان", "آلاف"), ("مليون", "مليونان", "ملايين"), ("مليار", "ملياران", "مليارات")]


def _ar999(n):
    h, r = divmod(n, 100)
    parts = [HUNDREDS[h]] if h else []
    if r:
        if r < 10:
            parts.append(ONES[r])
        elif r < 20:
            parts.append(TEENS[r - 10])
        else:
            t, o = divmod(r, 10)
            parts.append(f"{ONES[o]} و{TENS[t]}" if o else TENS[t])
    return " و".join(parts)


def ar(n):
    if n == 0:
        return "صفر"
    out, g = [], 0
    while n:
        n, chunk = divmod(n, 1000)
        if chunk:
            if g == 0:
                out.append(_ar999(chunk))
            else:
                one, two, plural = GROUPS[g]
                if chunk == 1:
                    out.append(one)
                elif chunk == 2:
                    out.append(two)
                elif 3 <= chunk <= 10:
                    out.append(f"{_ar999(chunk)} {plural}")
                else:
                    out.append(f"{_ar999(chunk)} {one}")
        g += 1
    return " و".join(reversed(out))


EN1 = "zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen".split()
EN10 = "_ _ twenty thirty forty fifty sixty seventy eighty ninety".split()


def _en999(n):
    h, r = divmod(n, 100)
    s = [f"{EN1[h]} hundred"] if h else []
    if r:
        s.append(EN1[r] if r < 20 else EN10[r // 10] + (f"-{EN1[r % 10]}" if r % 10 else ""))
    return " ".join(s)


def en(n):
    if n == 0:
        return "zero"
    out, g = [], 0
    names = ["", " thousand", " million", " billion"]
    while n:
        n, c = divmod(n, 1000)
        if c:
            out.append(_en999(c) + names[g])
        g += 1
    return " ".join(reversed(out))
