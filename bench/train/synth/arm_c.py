"""Arm C (ARM_C.md): field generators for many professions, and vocabulary from the approved corpora.

Vocabulary comes from corpora_build.py's vocab.json (path in env IC_VOCAB). Without it, the small built-in
lists below are used, so the templates always work. Every entry is checked against the held-out words at
load time (gate disjointness). Numbers, dates, units and codes are always synthetic.
"""
import functools, json, os, random

from . import content as C

AR_UNITS = ["كغم", "غم", "طن", "لتر", "مل", "م", "سم", "مم", "م²", "م³", "قطعة", "علبة", "كرتونة", "متر طولي",
            "ملغم/دسل", "ملمول/لتر", "وحدة/لتر", "يوم", "شهر"]
EN_UNITS = ["kg", "g", "t", "L", "mL", "m", "cm", "mm", "m²", "m³", "pcs", "box", "carton", "lm",
            "mg/dL", "mmol/L", "U/L", "day", "month"]
LAB_TESTS_AR = ["الهيموغلوبين", "كريات الدم البيضاء", "الصفائح الدموية", "غلوكوز الصيام", "الكرياتينين", "اليوريا",
                "الكوليسترول الكلي", "الدهون الثلاثية", "إنزيم الكبد ALT", "إنزيم الكبد AST", "فيتامين D", "الحديد",
                "الصوديوم", "البوتاسيوم", "الكالسيوم", "هرمون TSH", "HbA1c", "CRP"]
LAB_TESTS_EN = ["Haemoglobin", "White blood cells", "Platelets", "Fasting glucose", "Creatinine", "Urea",
                "Total cholesterol", "Triglycerides", "ALT", "AST", "Vitamin D", "Serum iron", "Sodium",
                "Potassium", "Calcium", "TSH", "HbA1c", "CRP"]
SUBJECTS_AR = ["الرياضيات", "الفيزياء", "الكيمياء", "الأحياء", "اللغة العربية", "اللغة الإنكليزية", "التاريخ",
               "الجغرافية", "التربية الإسلامية", "الحاسوب", "التربية الفنية", "التربية البدنية"]
SUBJECTS_EN = ["Mathematics", "Physics", "Chemistry", "Biology", "Arabic", "English", "History", "Geography",
               "Computer science", "Art", "Physical education", "Economics"]
GRADES_AR = ["ممتاز", "جيد جدا", "جيد", "متوسط", "مقبول", "ضعيف", "ناجح", "راسب", "مكمل"]
GRADES_EN = ["A+", "A", "A-", "B+", "B", "B-", "C+", "C", "D", "F", "Pass", "Fail", "Excellent", "Very good"]
DAYS_AR = ["الأحد", "الاثنين", "الثلاثاء", "الأربعاء", "الخميس", "السبت"]
DAYS_EN = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Saturday"]
BOQ_AR = ["أعمال الحفريات", "خرسانة مسلحة للأسس", "حديد تسليح", "بناء جدران بالطابوق", "لبخ داخلي", "تبليط أرضيات",
          "أعمال العزل المائي", "تمديدات كهربائية", "تمديدات صحية", "أبواب خشبية", "شبابيك ألمنيوم", "صبغ بالأملشن"]
BOQ_EN = ["Excavation works", "Reinforced concrete footings", "Reinforcement steel", "Blockwork walls", "Internal plaster",
          "Floor tiling", "Waterproofing", "Electrical installation", "Plumbing works", "Timber doors",
          "Aluminium windows", "Emulsion painting"]
SHOP_AR = ["أرز بسمتي", "زيت دوار الشمس", "معجون طماطم", "عدس أحمر", "طحين", "صابون سائل", "مناديل ورقية",
           "شاحن USB", "مصباح LED", "بطارية AA", "منظف أرضيات", "أكياس نفايات"]
SHOP_EN = ["Basmati rice", "Sunflower oil", "Tomato paste", "Red lentils", "Flour", "Liquid soap", "Tissues",
           "USB charger", "LED bulb", "AA battery", "Floor cleaner", "Bin bags"]
HR_AR = ["الراتب الأساسي", "مخصصات الزوجية", "مخصصات الأطفال", "مخصصات النقل", "مخصصات السكن", "الاستقطاع الضريبي",
         "التقاعد", "الضمان الاجتماعي", "ساعات إضافية", "صافي الراتب", "الدرجة الوظيفية", "المرحلة", "تاريخ التعيين"]
HR_EN = ["Basic salary", "Marital allowance", "Dependant allowance", "Transport allowance", "Housing allowance",
         "Income tax", "Pension", "Social security", "Overtime", "Net pay", "Grade", "Step", "Hire date"]
FORM_AR = ["الاسم الثلاثي", "اسم الأم", "محل الولادة", "الحالة الزوجية", "رقم الهوية", "جهة الإصدار", "العنوان الحالي",
           "رقم الهاتف", "البريد الإلكتروني", "المؤهل العلمي", "سنة التخرج", "توقيع مقدم الطلب", "ختم الدائرة"]
FORM_EN = ["Full name", "Mother's name", "Place of birth", "Marital status", "ID number", "Issued by", "Current address",
           "Phone", "E-mail", "Qualification", "Year of graduation", "Applicant's signature", "Office stamp"]


@functools.lru_cache(maxsize=1)
def vocab():
    p = os.environ.get("IC_VOCAB")
    v = json.load(open(p, encoding="utf-8")) if p and os.path.exists(p) else {}
    held = set(C.HELDOUT_AR) | set(C.HELDOUT_EN)
    for k, lst in v.items():  # gate disjointness, re-checked at load
        assert not any(w in held for s in lst for w in s.split()), f"held-out word in corpus list {k}"
    return v


def term(rng, lang, cat, fallback):
    lst = vocab().get(f"{lang}_{cat}")
    return rng.choice(lst) if lst and rng.random() < 0.8 else rng.choice(fallback)


def sentence(rng, lang):
    lst = vocab().get(f"{lang}_sentence")
    return rng.choice(lst) if lst else C.words(rng, lang, 3, 8)


def person(rng, lang):
    """Given and family names drawn independently (never a real person's pairing)."""
    v = vocab()
    g = v.get(f"{lang}_{rng.choice(['male', 'female'])}_given_name"); f = v.get(f"{lang}_family_name")
    if g and f and rng.random() < 0.6:
        return f"{rng.choice(g)} {rng.choice(f)}"
    return C.person(rng, lang)


def _d(s, indic):
    return s.translate(C.TO_INDIC) if indic else s


def num(rng, lo, hi, dec, indic):
    x = rng.uniform(lo, hi)
    s = f"{x:.{dec}f}"
    if indic:
        s = s.replace(".", "٫")
    return _d(s, indic)


def quantity(rng, lang, indic):
    u = rng.choice(AR_UNITS if lang == "ar" and rng.random() < 0.7 else EN_UNITS)
    q = num(rng, 0.1, 5000, rng.choice([0, 0, 1, 2, 3]), indic)
    return f"{q} {u}" if rng.random() < 0.85 else f"{q}{u}"


def percent(rng, lang, indic):
    p = num(rng, 0, 100, rng.choice([0, 1, 2]), indic)
    sign = "٪" if (lang == "ar" and rng.random() < 0.6) else "%"
    return (sign + p) if rng.random() < 0.1 else (p + sign)


def range_(rng, lang, indic):
    a = rng.uniform(0, 500); b = a + rng.uniform(0.5, 200); dec = rng.choice([0, 1, 2])
    fa, fb = f"{a:.{dec}f}", f"{b:.{dec}f}"
    if indic:
        fa, fb = fa.replace(".", "٫"), fb.replace(".", "٫")
    sep = rng.choice(["-", "–", " - ", " – "] + ([" إلى ", " الى "] if lang == "ar" else [" to "]))
    return _d(fa, indic) + sep + _d(fb, indic)


def fraction(rng, indic):
    if rng.random() < 0.3:
        return rng.choice(["½", "¼", "¾", "⅓"])
    a = rng.randint(1, 9); b = rng.randint(a + 1, 16)
    return _d(f"{a}/{b}", indic) if rng.random() < 0.7 else _d(f"{rng.randint(1, 20)} {a}/{b}", indic)


def time_(rng, lang, indic):
    h, m = rng.randint(0, 23), rng.choice([0, 15, 30, 45, rng.randint(0, 59)])
    if rng.random() < 0.5:
        s = f"{h:02d}:{m:02d}"
    else:
        h12 = h % 12 or 12
        suf = (" ص" if h < 12 else " م") if lang == "ar" else (" AM" if h < 12 else " PM")
        s = f"{h12}:{m:02d}" + suf
    return _d(s, indic)


def code_id(rng, lang, indic):
    r = rng.random()
    if r < 0.3:
        s = "".join(rng.choice("0123456789") for _ in range(rng.choice([9, 10, 12, 13])))
    elif r < 0.6:
        s = rng.choice(["LAB", "EMP", "STU", "BOQ", "SKU", "PRJ", "MRN"]) + "-" + str(rng.randint(100, 999999))
    else:
        s = f"{rng.choice('ABCDEFGHJKLMNPRSTUVWXYZ')}{rng.randint(10, 99)}-{rng.randint(1000, 9999)}"
    return _d(s, indic and s.isdigit())


def label(rng, lang, ar_list, en_list):
    return rng.choice(ar_list if lang == "ar" else en_list)


def field(lbl, val):
    return f"{lbl}: {val}"


__all__ = ["quantity", "percent", "range_", "fraction", "time_", "code_id", "term", "sentence", "person", "num"]
_ = random  # imported for type hints in templates
