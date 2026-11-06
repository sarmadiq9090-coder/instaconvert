"""Text sources for synthetic training/gate data. Arabic and English get equal depth.

Everything here is a fixed list of common vocabulary and formulaic phrases, combined at random by
a seeded RNG. No real documents and no user files are used. The Claude session that wrote this
generator typed these lists, so they await the owner's ruling (see PHASES.md). People, companies,
banks and numbers are invented. Countries, ministries and audit bodies are real institution names,
used only as letterhead text next to random numbers. Changing a list changes the gate data, so
re-measure results/ afterwards.
"""
import random

AR_DIGITS = "٠١٢٣٤٥٦٧٨٩"
TO_INDIC = str.maketrans("0123456789", AR_DIGITS)

# ---------------------------------------------------------------- Arabic vocabulary
AR_ACCOUNTING = [
    "دائن", "مدين", "رصيد", "قيد", "سند صرف", "سند قبض", "فاتورة", "كشف حساب", "رصيد افتتاحي",
    "رصيد ختامي", "رصيد مدور", "المجموع", "الإجمالي", "المبلغ", "البيان", "التفاصيل", "التاريخ",
    "رقم القيد", "رقم السند", "صافي المبلغ", "ضريبة القيمة المضافة", "خصم", "عمولة مصرفية",
    "حوالة واردة", "حوالة صادرة", "صك", "شيك مصدق", "إيداع نقدي", "سحب نقدي", "تحويل داخلي",
    "مصاريف إدارية", "إيرادات أخرى", "ذمم مدينة", "ذمم دائنة", "سلفة نثرية", "مستحقات", "رواتب",
    "أجور", "مخصصات", "استقطاعات", "تسوية", "قيد عكسي", "قيد تسوية", "دفتر الأستاذ", "اليومية العامة",
    "ميزان المراجعة", "الميزانية العمومية", "حساب جاري", "حساب توفير", "فوائد دائنة", "فوائد مدينة",
    "أمانات", "تأمينات", "إهلاك", "مشتريات", "مبيعات", "مردودات", "بضاعة أول المدة", "رأس المال",
    "منقول من صفحة", "منقول إلى صفحة", "ما قبله", "ما بعده", "د.ع", "دينار عراقي", "ريال سعودي",
    "درهم إماراتي", "دينار كويتي", "ريال قطري", "ريال عماني", "دينار بحريني", "فلس", "هللة",
]
AR_DETAILS = [
    "تسديد فاتورة كهرباء", "رواتب الموظفين لشهر", "مشتريات قرطاسية", "أجور نقل بضاعة",
    "صيانة مولدة المكتب", "إيجار المخزن", "عمولة مصرفية", "اشتراك إنترنت", "شراء طابعة",
    "تسديد قسط سيارة", "وقود مولدة", "ضيافة اجتماع", "أجور تنظيف", "تصليح مكيف", "سلفة على الراتب",
    "مكافأة نهاية الخدمة", "تأمين صحي", "رسوم تجديد إجازة", "إيداع من الفرع الرئيسي",
    "تحويل إلى حساب المورد", "دفعة مقدمة للمقاول", "استرداد تأمينات", "غرامة تأخير", "مياه الشرب",
    "هاتف وبريد", "طباعة واستنساخ", "نقل وإيفاد", "مخصصات خطورة", "أجور عمال يومية",
]
AR_WORDS = [  # coverage: hamza forms, ة/ه, ى/ي, لا, dotted/undotted pairs
    "أمر", "إدارة", "آلية", "مسؤول", "شؤون", "رئيس", "هيئة", "جزئي", "مؤسسة", "سؤال", "قراءة", "إنشاء",
    "بناء", "جزء", "شيء", "أسئلة", "مبادئ", "طوارئ", "ملء", "تأمين", "مأمور", "آخر", "أولى", "إلى",
    "على", "مستشفى", "مبنى", "معنى", "مستوى", "حتى", "في", "الذي", "ثاني", "قاضي", "نادي", "له", "عليه",
    "وجه", "مياه", "الله", "لله", "شبه", "نزيه", "اللجنة", "المديرية", "الشركة", "الوزارة", "مدة", "قيمة",
    "لا", "لائحة", "إلا", "الأعلى", "خلال", "استلام", "ثلاثة", "ثمانية", "ضمان", "ظرف", "طلب", "غير",
    "عقد", "فرع", "قسم", "نسخة", "ذات", "زيارة", "رأي", "بحث", "تخصيص", "حجز", "خدمة", "جهة", "شهادة",
    "صادر", "وارد", "ضريبة", "نظام", "تعليمات", "قرار", "موافقة", "صلاحية", "توقيع", "ختم", "مرفقات",
    "الموضوع", "المحترم", "المحترمين", "السادة", "تحية", "وبعد", "يرجى", "التفضل", "بالاطلاع", "إجراء",
    "اللازم", "مع", "التقدير", "والاحترام", "بناء", "استنادا", "إشارة", "كتابكم", "المرقم", "المؤرخ",
]
AR_ORGS_1 = ["جمهورية العراق", "المملكة العربية السعودية", "دولة الكويت", "الإمارات العربية المتحدة",
             "سلطنة عمان", "دولة قطر", "مملكة البحرين"]
AR_ORGS_2 = ["وزارة المالية", "وزارة التخطيط", "وزارة الصحة", "وزارة التربية", "وزارة النقل",
             "ديوان الرقابة المالية", "الهيئة العامة للضرائب", "شركة النور للتجارة العامة",
             "مؤسسة الأفق للمقاولات", "مصرف الواحة التجاري", "شركة الرافد للخدمات النفطية"]
AR_ORGS_3 = ["المديرية العامة للحسابات", "قسم الشؤون المالية", "شعبة التدقيق", "قسم الموارد البشرية",
             "الدائرة القانونية", "قسم المشتريات", "شعبة الصادرة والواردة", "مكتب المدير العام"]
AR_PEOPLE = ["أحمد", "محمد", "علي", "حسين", "فاطمة", "زينب", "عبد الله", "عبد الرحمن", "سارة", "مريم",
             "يوسف", "إبراهيم", "خالد", "نور", "هدى", "سجاد", "مصطفى", "رؤى", "آية", "ضياء", "ظافر", "غيث"]
AR_FAMILY = ["الجبوري", "العبيدي", "الربيعي", "الخفاجي", "الدليمي", "الشمري", "العنزي", "القحطاني",
             "الزهراني", "البغدادي", "الحسيني", "الموسوي", "التميمي", "السعدي"]
AR_TITLES = ["المدير العام", "مدير الحسابات", "رئيس القسم", "المدقق المالي", "معاون المدير", "أمين الصندوق"]
AR_LETTER_OPEN = ["تحية طيبة وبعد", "السلام عليكم ورحمة الله وبركاته", "بعد التحية", "تحية طيبة"]
AR_LETTER_CLOSE = ["مع التقدير", "مع فائق الاحترام والتقدير", "والسلام عليكم ورحمة الله وبركاته",
                   "شاكرين تعاونكم", "للتفضل بالاطلاع وإجراء ما يلزم"]
AR_PHRASES = [
    "نود إعلامكم بأنه", "يرجى التفضل بالاطلاع", "استنادا إلى كتابكم المرقم", "إشارة إلى كتابنا المرقم",
    "تقرر صرف مستحقات", "للسادة المذكورة أسماؤهم في أدناه", "وذلك لانتهاء مدة العقد", "على أن يتم التسديد خلال",
    "حسب الصلاحيات المخولة لنا", "بموجب التعليمات النافذة", "لغرض إكمال الإجراءات اللازمة",
    "نرفق لكم طيا نسخة من", "يرجى تزويدنا بكشف", "المصادق عليه من قبل", "وقد تمت المطابقة مع السجلات",
    "تم تدقيق القيود المحاسبية", "ولا مانع لدينا من", "وتعاد النسخة الأصلية إلينا", "اعتبارا من تاريخه",
    "يعمم على جميع الأقسام", "لوجود فرق في الرصيد", "وفق الضوابط المعمول بها", "تحت إشرافكم المباشر",
]
AR_MEMO = ["مذكرة داخلية", "مذكرة تفاهم", "من:", "إلى:", "الموضوع:", "التاريخ:", "نسخة إلى:", "المرفقات:"]
AR_INVOICE_ITEMS = [
    "ورق طباعة A4", "حبر طابعة HP", "كرسي مكتب دوار", "خدمة صيانة شهرية", "اشتراك سنوي", "حاسوب محمول",
    "شاشة 24 بوصة", "أسلاك شبكة Cat6", "مولدة 50 KVA", "بطارية UPS", "مكيف سبليت", "خزانة حديدية",
    "ماء معدني (كارتون)", "أجور تركيب", "رسوم شحن", "قرطاسية متنوعة", "دفتر سندات", "ختم آلي",
]
AR_INVOICE_LABELS = ["فاتورة ضريبية", "فاتورة مبسطة", "رقم الفاتورة", "الرقم الضريبي", "الكمية", "الوحدة",
                     "سعر الوحدة", "المجموع الفرعي", "ضريبة القيمة المضافة ١٥٪", "الإجمالي المستحق",
                     "طريقة الدفع", "نقدا", "آجل", "اسم العميل", "العنوان", "المورد", "تاريخ الاستحقاق"]
AR_MONTHS_LEVANT = ["كانون الثاني", "شباط", "آذار", "نيسان", "أيار", "حزيران", "تموز", "آب", "أيلول",
                    "تشرين الأول", "تشرين الثاني", "كانون الأول"]
AR_MONTHS_GULF = ["يناير", "فبراير", "مارس", "أبريل", "مايو", "يونيو", "يوليو", "أغسطس", "سبتمبر",
                  "أكتوبر", "نوفمبر", "ديسمبر"]
HIJRI_MONTHS = ["محرم", "صفر", "ربيع الأول", "ربيع الآخر", "جمادى الأولى", "جمادى الآخرة", "رجب", "شعبان",
                "رمضان", "شوال", "ذو القعدة", "ذو الحجة"]
AR_LATIN_TOKENS = ["Microsoft 365", "HP", "INV-117", "A4", "PDF", "VAT", "IBAN", "SWIFT", "USB", "Wi-Fi",
                   "Excel", "Dell", "ISO 9001", "LED", "GPS", "No."]

# ---------------------------------------------------------------- English vocabulary
EN_ACCOUNTING = [
    "Debit", "Credit", "Balance", "Opening balance", "Closing balance", "Brought forward",
    "Carried forward", "Statement of account", "Account number", "Value date", "Posting date",
    "Reference", "Description", "Amount", "Total", "Subtotal", "Net amount", "VAT", "Discount",
    "Service charge", "Interest earned", "Interest charged", "Wire transfer", "Cheque deposit",
    "Cash withdrawal", "ATM withdrawal", "POS purchase", "Standing order", "Direct debit",
    "Salary credit", "Loan instalment", "Accounts payable", "Accounts receivable", "General ledger",
    "Trial balance", "Journal entry", "Reversal", "Adjustment", "Accrual", "Depreciation", "Petty cash",
    "Payment voucher", "Receipt voucher", "Remittance advice", "Credit note", "Debit note",
]
EN_DETAILS = [
    "Electricity bill payment", "Staff salaries for", "Office stationery", "Freight charges",
    "Generator maintenance", "Warehouse rent", "Bank commission", "Internet subscription",
    "Printer purchase", "Car loan instalment", "Fuel for generator", "Meeting hospitality",
    "Cleaning services", "Air conditioner repair", "Salary advance", "End of service benefit",
    "Health insurance", "Licence renewal fee", "Transfer from head office", "Payment to supplier",
    "Advance to contractor", "Refund of deposit", "Late payment penalty", "Courier and postage",
]
EN_WORDS = [
    "the", "of", "and", "to", "in", "for", "on", "with", "as", "by", "this", "that", "from", "your",
    "our", "please", "find", "attached", "regarding", "request", "approval", "payment", "invoice",
    "account", "contract", "period", "department", "committee", "meeting", "schedule", "review",
    "confirm", "receipt", "delivery", "quarter", "annual", "report", "budget", "audit", "policy",
    "procedure", "compliance", "reconciliation", "outstanding", "overdue", "settlement", "supplier",
    "customer", "vendor", "purchase", "order", "quotation", "terms", "conditions", "effective",
    "immediately", "accordingly", "kindly", "sincerely", "faithfully", "regards", "office", "branch",
]
EN_ORGS = ["Ministry of Finance", "Ministry of Planning", "Federal Board of Supreme Audit",
           "Oasis Commercial Bank", "Al-Noor General Trading Co.", "Horizon Contracting LLC",
           "Rafid Oilfield Services", "Finance Department", "Internal Audit Unit", "Procurement Section",
           "Human Resources", "Legal Affairs", "Office of the Director General"]
EN_PEOPLE = ["John", "Sarah", "Ahmed", "Fatima", "David", "Maria", "Omar", "Laila", "Peter", "Hassan",
             "Emily", "Yusuf", "Grace", "Karim", "Nadia", "Michael"]
EN_FAMILY = ["Smith", "Al-Jubouri", "Johnson", "Haddad", "Brown", "Khalil", "Taylor", "Mansour",
             "Wilson", "Rahman", "Clarke", "Nasser"]
EN_TITLES = ["Director General", "Finance Manager", "Head of Section", "Chief Accountant", "Auditor",
             "Procurement Officer", "Cashier"]
EN_LETTER_OPEN = ["Dear Sir/Madam,", "Dear Mr.", "Dear Ms.", "To whom it may concern,"]
EN_LETTER_CLOSE = ["Yours sincerely,", "Yours faithfully,", "Kind regards,", "Best regards,",
                   "Thank you for your cooperation."]
EN_PHRASES = [
    "We are pleased to inform you that", "Please find attached a copy of", "With reference to your letter No.",
    "Further to our letter dated", "It has been decided to release", "the amounts listed below",
    "due to the expiry of the contract", "payment shall be made within", "in accordance with the regulations",
    "to complete the necessary procedures", "please provide us with a statement of", "as approved by",
    "the records have been reconciled", "the journal entries have been audited", "we have no objection to",
    "the original copy shall be returned", "with effect from the date hereof", "to be circulated to all sections",
    "owing to a difference in the balance", "under your direct supervision",
]
EN_MEMO = ["MEMORANDUM", "INTERNAL MEMO", "To:", "From:", "CC:", "Date:", "Subject:", "Re:", "Attachments:"]
EN_INVOICE_ITEMS = [
    "A4 copy paper (5 reams)", "HP toner cartridge", "Office swivel chair", "Monthly maintenance service",
    "Annual subscription", "Laptop computer", "24-inch monitor", "Cat6 network cable", "50 KVA generator",
    "UPS battery", "Split air conditioner", "Steel filing cabinet", "Bottled water (carton)",
    "Installation labour", "Shipping charges", "Assorted stationery", "Receipt book", "Self-inking stamp",
]
EN_INVOICE_LABELS = ["TAX INVOICE", "Invoice No.", "Invoice date", "Due date", "Tax ID", "Qty", "Unit",
                     "Unit price", "Subtotal", "VAT 15%", "Total due", "Payment terms", "Net 30", "Bill to",
                     "Ship to", "Supplier", "PO number", "Amount in words"]
EN_MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September",
             "October", "November", "December"]

CURRENCIES = {  # code -> (decimals, Arabic token, prefix symbol)
    "IQD": (0, "د.ع", None), "SAR": (2, "ر.س", None), "AED": (2, None, None), "KWD": (3, None, None),
    "USD": (2, None, "$"), "EUR": (2, None, "€"),
}


def group(intpart: str, sep: str) -> str:
    out = []
    while len(intpart) > 3:
        out.insert(0, intpart[-3:]); intpart = intpart[:-3]
    out.insert(0, intpart)
    return sep.join(out)


def amount(rng: random.Random, lang: str, indic: bool = False) -> str:
    """One amount string, as printed. Styles: 1,234.56 | 1.234,56 | 1234.56 | Indic ١٬٢٣٤٫٥٦ |
    negatives (-, (), trailing -, Cr/Dr) | currency prefix/suffix."""
    code = rng.choice(list(CURRENCIES))
    dec = CURRENCIES[code][0] if rng.random() < 0.85 else rng.choice([0, 2])
    mag = rng.choice([1, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 8, 9])
    ip = str(rng.randint(10 ** (mag - 1) if mag > 1 else 0, 10 ** mag - 1))
    fp = "".join(rng.choice("0123456789") for _ in range(dec))
    if indic:
        style = rng.choices(["indic", "indic_nogroup", "indic_west_seps"], [6, 2, 2])[0]
    else:
        style = rng.choices(["us", "eu", "plain", "space"], [10, 2, 2, 1])[0]
    if style in ("us", "indic_west_seps"):
        s = group(ip, ",") + ("." + fp if fp else "")
    elif style == "eu":
        s = group(ip, ".") + ("," + fp if fp else "")
    elif style == "space":
        s = group(ip, " ") + ("." + fp if fp else "")
    elif style == "indic":
        s = group(ip, "٬") + ("٫" + fp if fp else "")
    else:  # plain / indic_nogroup
        s = ip + (("٫" if indic else ".") + fp if fp else "")
    if indic:
        s = s.translate(TO_INDIC)
    r = rng.random()
    if r < 0.08:
        s = "-" + s
    elif r < 0.14:
        s = "(" + s + ")"
    elif r < 0.17:
        s = s + "-"
    elif r < 0.21 and not indic:
        s = s + rng.choice([" Cr", " Dr", " CR", " DR"])
    r = rng.random()
    if r < 0.10:
        sym = CURRENCIES[code][2]
        s = (sym + s) if sym else (code + " " + s)
    elif r < 0.18:
        tok = CURRENCIES[code][1] if (lang == "ar" and CURRENCIES[code][1]) else code
        s = s + " " + tok
    return s


def date(rng: random.Random, lang: str, indic: bool = False) -> str:
    """Numeric dates (dd/mm/yyyy, mm/dd/yyyy, ISO, 2-digit years, Hijri) or month-name dates."""
    hijri = rng.random() < (0.2 if lang == "ar" else 0.03)
    y = rng.randint(1440, 1450) if hijri else rng.randint(2015, 2027)
    m, d = rng.randint(1, 12), rng.randint(1, 28 if not hijri else 29)
    style = rng.choices(["dmy", "mdy", "iso", "dmy2", "dash", "dot", "named"], [10, 3, 3, 1, 2, 1, 3])[0]
    sep = "/"
    if style == "named":
        if lang == "en":
            mn = EN_MONTHS[m - 1]
            s = rng.choice([f"{d} {mn} {y}", f"{mn} {d}, {y}", f"{d} {mn[:3]} {y}", f"{d:02d}-{mn[:3]}-{y}"])
        else:
            mn = (HIJRI_MONTHS if hijri else rng.choice([AR_MONTHS_LEVANT, AR_MONTHS_GULF]))[m - 1]
            s = f"{d} {mn} {y}"
    elif style == "iso":
        s = f"{y}-{m:02d}-{d:02d}" if rng.random() < 0.7 else f"{y}/{m:02d}/{d:02d}"
    else:
        sep = {"dash": "-", "dot": "."}.get(style, "/")
        yy = f"{y % 100:02d}" if style == "dmy2" else str(y)
        a, b = (m, d) if style == "mdy" else (d, m)
        pad = rng.random() < 0.8
        s = (f"{a:02d}{sep}{b:02d}{sep}{yy}" if pad else f"{a}{sep}{b}{sep}{yy}")
    if indic:
        s = s.translate(TO_INDIC)
    if hijri and lang == "ar" and rng.random() < 0.6:
        s += rng.choice([" هـ", "هـ", " ه"])
    return s


def serial(rng: random.Random, indic: bool = False) -> str:
    s = str(rng.randint(1, 9999) if rng.random() < 0.7 else rng.randint(1, 300))
    return s.translate(TO_INDIC) if indic else s


def ref_no(rng: random.Random, lang: str, indic: bool = False) -> str:
    y = rng.randint(2018, 2027)
    if lang == "ar":
        s = rng.choice([f"{rng.randint(1, 9999)}/{rng.choice('قمحت')}/{y}", f"{rng.randint(1, 999)}/{y}",
                        f"م ح/{rng.randint(1, 999)}", f"{rng.randint(100, 99999)}"])
        return s.translate(TO_INDIC) if indic else s
    return rng.choice([f"INV-{y}-{rng.randint(1, 9999):04d}", f"REF/{rng.randint(1, 999)}/{y}",
                       f"PO-{rng.randint(10000, 99999)}", f"No. {rng.randint(1, 9999)}", f"TRX{rng.randint(10**7, 10**8)}"])


def person(rng, lang):
    if lang == "ar":
        return f"{rng.choice(AR_PEOPLE)} {rng.choice(AR_PEOPLE)} {rng.choice(AR_FAMILY)}"
    return f"{rng.choice(EN_PEOPLE)} {rng.choice(EN_FAMILY)}"


def words(rng, lang, lo, hi):
    pool = (AR_WORDS + AR_DETAILS + AR_ACCOUNTING) if lang == "ar" else (EN_WORDS + EN_DETAILS + EN_ACCOUNTING)
    return " ".join(rng.choice(pool) for _ in range(rng.randint(lo, hi)))


def paragraph_line(rng, lang, max_chars):
    """A long body line: formulaic phrases + random words, sometimes with an inline number,
    date or Latin token (mixed-direction runs)."""
    phr = AR_PHRASES if lang == "ar" else EN_PHRASES
    parts = []
    while len(" ".join(parts)) < max_chars * rng.uniform(0.5, 1.0):
        r = rng.random()
        if r < 0.45:
            parts.append(rng.choice(phr))
        elif r < 0.75:
            parts.append(words(rng, lang, 1, 4))
        elif r < 0.85:
            parts.append(amount(rng, lang, indic=lang == "ar" and rng.random() < 0.4))
        elif r < 0.92:
            parts.append(date(rng, lang, indic=lang == "ar" and rng.random() < 0.4))
        elif lang == "ar":
            parts.append(rng.choice(AR_LATIN_TOKENS))
        else:
            parts.append(words(rng, lang, 1, 2))
    s = " ".join(parts)[:max_chars].rsplit(" ", 1)[0] if len(" ".join(parts)) > max_chars else " ".join(parts)
    if lang == "ar" and rng.random() < 0.3:
        s += rng.choice(["،", ".", ":"])
    elif lang == "en" and rng.random() < 0.3:
        s += rng.choice([",", ".", ";"])
    return s.strip()


# ---------------------------------------------------------------- GATE-ONLY vocabulary
# Never used by any template (make_rec_data.py asserts it): measures recognition of words the
# fine-tuned model has never seen, so text gains cannot come from memorised vocabulary.
HELDOUT_AR = [
    "حديقة", "نافذة", "مطبخ", "سحابة", "جسر", "قطار", "مكتبة", "صحراء", "بحيرة", "غابة", "عصفور", "زيتون",
    "برتقال", "رمان", "ثلج", "مطر", "ضباب", "شمس", "قمر", "نجمة", "ظل", "ضوء", "صوت", "لون", "ذهب", "فضة",
    "نحاس", "خشب", "زجاج", "قماش", "حذاء", "قميص", "معطف", "قبعة", "مظلة", "مفتاح", "باب", "جدار", "سقف",
    "درج", "مصعد", "ساعة", "دقيقة", "أسبوع", "خريف", "شتاء", "صيف", "طبيب", "مهندس", "معلم", "فلاح",
    "صياد", "خباز", "نجار", "حداد", "رسام", "شاعر", "كاتب", "قارئ", "مسافر", "ضيف", "جار", "صديق", "أخ",
    "أخت", "جد", "جدة", "طفل", "شاب", "عجوز", "ذئب", "أسد", "غزال", "حصان", "جمل", "بقرة", "دجاجة", "سمكة",
    "نملة", "نحلة", "فراشة", "وردة", "ياسمين", "نخلة", "عنب", "تفاح", "موز", "خبز", "حليب", "عسل", "ملح",
    "سكر", "قهوة", "شاي", "نهر", "جبل", "وادي", "شاطئ", "جزيرة", "قرية", "شارع", "ميدان",
]
HELDOUT_EN = [
    "garden", "window", "kitchen", "cloud", "bridge", "train", "library", "desert", "lake", "forest", "sparrow",
    "olive", "orange", "pomegranate", "snow", "rain", "fog", "sun", "moon", "star", "shadow", "light", "voice",
    "colour", "gold", "silver", "copper", "wood", "glass", "fabric", "shoe", "shirt", "coat", "hat", "umbrella",
    "key", "door", "wall", "roof", "stairs", "elevator", "clock", "minute", "week", "autumn", "spring", "winter",
    "summer", "doctor", "engineer", "teacher", "farmer", "fisher", "baker", "carpenter", "painter", "poet",
    "writer", "traveller", "guest", "neighbour", "friend", "brother", "sister", "grandfather", "child", "wolf",
    "lion", "gazelle", "horse", "camel", "cow", "chicken", "fish", "ant", "bee", "butterfly", "rose", "jasmine",
    "palm", "grape", "apple", "banana", "bread", "milk", "honey", "salt", "sugar", "coffee", "tea", 
    "river", "mountain", "valley", "beach", "island", "city", "village", "street", "square",
]
AR_LETTERS_PSEUDO = "ابتثجحخدذرزسشصضطظعغفقكلمنهوي" + "ءأإآؤئةى"


def pseudo_word(rng, lang):
    """Random letter strings: no language prior can help."""
    n = rng.randint(3, 8)
    if lang == "ar":
        w = "".join(rng.choice("ابتثجحخدذرزسشصضطظعغفقكلمنهوي") for _ in range(n))
        if rng.random() < 0.4:
            w = rng.choice("أإآ") + w[1:]
        if rng.random() < 0.3:
            w = w[:-1] + rng.choice("ةىءئؤ")
        return w
    w = "".join(rng.choice("abcdefghijklmnopqrstuvwxyz") for _ in range(n))
    return w.capitalize() if rng.random() < 0.3 else w
