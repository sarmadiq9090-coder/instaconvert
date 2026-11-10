//! Dropped spaces in English spans: "Totalamount", "USD1,250.00", "Date:12/03/2025".
//!
//! A token is split only into words of a small dictionary of the words statements, invoices and
//! letters print (plus the function words between them), never on a guess: a word not in it, a
//! name or a brand, is left as read. Closed compounds the dictionary's words make ("onboard",
//! "letterhead") are listed so they are never split.

/// Words a statement, an invoice or a business letter prints (lowercase, three letters or more).
const WORDS: &[&str] = &[
    "about",
    "account",
    "accountant",
    "accounts",
    "accrual",
    "additional",
    "address",
    "adjustment",
    "advance",
    "advice",
    "affairs",
    "after",
    "against",
    "agreed",
    "agreement",
    "air",
    "all",
    "amount",
    "amounts",
    "and",
    "annual",
    "any",
    "anything",
    "applies",
    "approval",
    "approved",
    "april",
    "are",
    "assorted",
    "atm",
    "attached",
    "attachments",
    "attention",
    "audit",
    "audited",
    "auditor",
    "august",
    "authorised",
    "authorized",
    "available",
    "balance",
    "bank",
    "battery",
    "been",
    "below",
    "benefit",
    "best",
    "bill",
    "billing",
    "board",
    "bottled",
    "branch",
    "brought",
    "budget",
    "business",
    "buyer",
    "cabinet",
    "cable",
    "call",
    "car",
    "carried",
    "carton",
    "cartridge",
    "cash",
    "cashier",
    "chair",
    "changed",
    "charge",
    "charged",
    "charges",
    "cheque",
    "chief",
    "circulated",
    "city",
    "cleaning",
    "client",
    "closing",
    "code",
    "commercial",
    "commission",
    "committee",
    "company",
    "complete",
    "compliance",
    "computer",
    "concern",
    "conditioner",
    "conditions",
    "confirm",
    "contact",
    "continued",
    "contract",
    "contracting",
    "contractor",
    "cooperation",
    "copy",
    "cost",
    "costs",
    "country",
    "courier",
    "credit",
    "currency",
    "current",
    "customer",
    "daily",
    "date",
    "dated",
    "day",
    "days",
    "dear",
    "debit",
    "december",
    "decided",
    "delivery",
    "department",
    "deposit",
    "depreciation",
    "description",
    "details",
    "device",
    "difference",
    "direct",
    "director",
    "discount",
    "document",
    "documents",
    "due",
    "during",
    "earned",
    "effect",
    "effective",
    "electricity",
    "email",
    "employee",
    "employs",
    "enclose",
    "end",
    "entries",
    "entry",
    "exchange",
    "expense",
    "expenses",
    "expiry",
    "faithfully",
    "fax",
    "february",
    "federal",
    "fee",
    "fees",
    "filing",
    "final",
    "finance",
    "financial",
    "find",
    "first",
    "fixed",
    "follows",
    "for",
    "forward",
    "freight",
    "friday",
    "from",
    "fuel",
    "full",
    "further",
    "general",
    "generator",
    "goods",
    "grand",
    "gross",
    "has",
    "have",
    "head",
    "health",
    "help",
    "hereof",
    "hospitality",
    "hours",
    "inch",
    "income",
    "inform",
    "information",
    "installation",
    "instalment",
    "insurance",
    "interest",
    "internal",
    "internet",
    "invoice",
    "invoiced",
    "invoices",
    "issue",
    "issued",
    "item",
    "items",
    "january",
    "journal",
    "july",
    "june",
    "kind",
    "kindly",
    "know",
    "labour",
    "laptop",
    "last",
    "late",
    "ledger",
    "legal",
    "let",
    "letter",
    "licence",
    "limit",
    "listed",
    "loan",
    "made",
    "main",
    "maintenance",
    "manager",
    "march",
    "may",
    "meeting",
    "memo",
    "memorandum",
    "method",
    "ministry",
    "minus",
    "monday",
    "monitor",
    "month",
    "monthly",
    "months",
    "name",
    "necessary",
    "needs",
    "net",
    "network",
    "new",
    "next",
    "not",
    "note",
    "notes",
    "november",
    "number",
    "objection",
    "october",
    "office",
    "officer",
    "only",
    "opening",
    "order",
    "orders",
    "original",
    "other",
    "our",
    "outstanding",
    "overdue",
    "owing",
    "page",
    "paid",
    "paper",
    "payable",
    "payee",
    "payer",
    "payment",
    "payments",
    "penalty",
    "people",
    "per",
    "percent",
    "period",
    "petty",
    "phone",
    "planning",
    "please",
    "pleased",
    "policy",
    "postage",
    "posting",
    "previous",
    "price",
    "prices",
    "printer",
    "procedure",
    "procedures",
    "procurement",
    "product",
    "provide",
    "purchase",
    "purchases",
    "qty",
    "quantity",
    "quarter",
    "quotation",
    "rate",
    "reams",
    "receipt",
    "receivable",
    "received",
    "reconciled",
    "reconciliation",
    "records",
    "ref",
    "reference",
    "refund",
    "regarding",
    "regards",
    "regulations",
    "release",
    "remittance",
    "renewal",
    "rent",
    "repair",
    "reply",
    "report",
    "request",
    "resources",
    "returned",
    "reversal",
    "review",
    "reviewed",
    "runs",
    "salaries",
    "salary",
    "sales",
    "saturday",
    "schedule",
    "section",
    "sections",
    "september",
    "service",
    "services",
    "settlement",
    "shall",
    "ship",
    "shipping",
    "signature",
    "sincerely",
    "site",
    "small",
    "soon",
    "split",
    "staff",
    "stamp",
    "standing",
    "starting",
    "statement",
    "stationery",
    "steel",
    "street",
    "subject",
    "subscription",
    "subtotal",
    "sum",
    "sunday",
    "supervision",
    "supplier",
    "suppliers",
    "supplies",
    "supreme",
    "swivel",
    "tax",
    "taxes",
    "telephone",
    "terms",
    "thank",
    "thanks",
    "that",
    "the",
    "this",
    "thursday",
    "time",
    "today",
    "toner",
    "total",
    "trading",
    "transaction",
    "transactions",
    "transfer",
    "transport",
    "trial",
    "tuesday",
    "type",
    "unit",
    "units",
    "unpaid",
    "usual",
    "value",
    "vat",
    "vendor",
    "voucher",
    "warehouse",
    "was",
    "water",
    "way",
    "wednesday",
    "whom",
    "wire",
    "with",
    "withdrawal",
    "within",
    "words",
    "working",
    "year",
    "yearly",
    "you",
    "your",
    "yours",
];

/// Two-letter words that may be one part of a split ("Invoiceno", "Dueto", "Asfollows").
const SHORT: &[&str] = &["of", "to", "in", "on", "at", "by", "no", "is", "as", "or"];

/// Real words the dictionary's words make: never split.
const COMPOUNDS: &[&str] = &[
    "onboard",
    "letterhead",
    "banknote",
    "notebook",
    "indirect",
    "incomplete",
    "inform",
    "income",
    "into",
    "onto",
    "online",
    "byname",
    "noone",
    "within",
    "thereof",
    "hereof",
    "timetable",
    "itemised",
    "itemized",
    "inside",
    "intake",
    "inbound",
    "outbound",
    "cannot",
    "billboard",
    "datestamp",
    "timestamp",
    "postdated",
    "unpaid",
    "payee",
    "inlet",
    "byway",
    "anyway",
    "anytime",
    "daytime",
    "mayday",
    "endnote",
    "taxpayer",
    "taxpayers",
    "airway",
    "headphone",
    "headway",
    "ahead",
    "anew",
    "today",
];

/// Currency codes printed next to an amount.
const CODES: &[&str] = &["IQD", "USD", "EUR", "GBP", "SAR", "AED", "KWD", "BHD", "OMR", "QAR", "JOD", "EGP", "TRY"];

fn word(s: &str) -> bool {
    WORDS.binary_search(&s).is_ok()
}

fn part(s: &str) -> bool {
    (s.len() >= 3 && word(s)) || SHORT.contains(&s)
}

/// A word an amount or a code may be joined to.
fn joinable(s: &str) -> bool {
    part(&s.to_ascii_lowercase())
}

/// A number as printed: starts and ends with a digit, digits and separators between.
fn number(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_digit())
        && s.ends_with(|c: char| c.is_ascii_digit())
        && s.chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | '.' | '/' | '-'))
        && s.chars().filter(char::is_ascii_digit).count() >= 2
}

/// The fewest dictionary words that make `lower` (each part a dictionary word, one of three
/// letters or more among them; "a" only first, before a word: "Atransfer"). Returns the cuts.
fn segment(lower: &str) -> Option<Vec<usize>> {
    let n = lower.len();
    // best[i] = cuts for lower[..i]
    let mut best: Vec<Option<Vec<usize>>> = vec![None; n + 1];
    best[0] = Some(vec![]);
    for i in 0..n {
        let Some(cuts) = best[i].clone() else { continue };
        for j in i + 1..=n {
            let p = &lower[i..j];
            let article = i == 0 && p == "a" && n >= 5 && word(&lower[1..]);
            if part(p) || article {
                let mut c = cuts.clone();
                c.push(j);
                if best[j].as_ref().is_none_or(|b| c.len() < b.len()) {
                    best[j] = Some(c);
                }
            }
        }
    }
    let cuts = best[n].take()?;
    let mut prev = 0;
    let long = cuts.iter().any(|&c| {
        let l = c - prev;
        prev = c;
        l >= 3
    });
    (cuts.len() >= 2 && long).then(|| cuts[..cuts.len() - 1].to_vec())
}

/// Digits and number separators at the start of `s`, then the rest.
fn leading_number(s: &str) -> (&str, &str) {
    let i = s.find(|c: char| !(c.is_ascii_digit() || matches!(c, ',' | '.' | '/' | '-'))).unwrap_or(s.len());
    s.split_at(i)
}

/// `core` (letters, digits, separators and colons) with the spaces a reader dropped put back.
fn split_core(core: &str) -> Option<String> {
    // "Date:12/03/2025", "Subject:Payment": a label and its value.
    if let Some((l, r)) = core.split_once(':')
        && l.len() >= 2
        && l.chars().all(|c| c.is_ascii_alphabetic())
        && (part(&l.to_ascii_lowercase()) || matches!(l.to_ascii_lowercase().as_str(), "re" | "cc"))
        && r.starts_with(|c: char| c.is_ascii_alphanumeric())
    {
        let right = split_core(r).unwrap_or_else(|| r.to_string());
        return Some(format!("{l}: {right}"));
    }
    if !core.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ',' | '.' | '/' | '-')) {
        return None;
    }
    // "USD1,250.00", "1,250.00USD", "USDwas".
    for code in CODES {
        let word_after = |n: &str| n.len() >= 2 && n.chars().all(|c| c.is_ascii_lowercase()) && joinable(n);
        if let Some(n) = core.strip_prefix(code).filter(|n| number(n) || word_after(n)) {
            return Some(format!("{code} {n}"));
        }
        if let Some(n) = core.strip_suffix(code).filter(|n| number(n)) {
            return Some(format!("{n} {code}"));
        }
    }
    // "Total1,250.00", "by12/03/2025": a word, then an amount or a date.
    let letters = core.chars().take_while(char::is_ascii_alphabetic).count();
    if letters >= 2 && letters < core.len() {
        let (w, n) = core.split_at(letters);
        return (number(n) && joinable(w)).then(|| format!("{w} {n}"));
    }
    // "12/03/2025as", "12months": an amount or a date, then a word.
    let (n, w) = leading_number(core);
    if !n.is_empty() {
        return (number(n) && w.chars().all(|c| c.is_ascii_alphabetic()) && joinable(w)).then(|| format!("{n} {w}"));
    }
    // "Totalamount", "TotalAmountDue", "Thankyou", "isdue".
    if letters != core.len() || core.len() < 5 {
        return None;
    }
    let lower = core.to_ascii_lowercase();
    if word(&lower) || COMPOUNDS.contains(&lower.as_str()) {
        return None;
    }
    let cuts = segment(&lower)?;
    let mut out = String::new();
    let mut prev = 0;
    for c in cuts {
        out.push_str(&core[prev..c]);
        out.push(' ');
        prev = c;
    }
    out.push_str(&core[prev..]);
    Some(out)
}

/// One whitespace-free token with its dropped spaces put back, if it is English text that lost
/// them. Punctuation around it stays where it was ("(Totalamount)" → "(Total amount)").
pub fn split_joined(token: &str) -> Option<String> {
    if !token.is_ascii() {
        return None;
    }
    let lead = token.len() - token.trim_start_matches(['(', '[', '"', '\'']).len();
    let trail = token.len() - token.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '"', '\'']).len();
    if lead + trail >= token.len() {
        return None;
    }
    let core = &token[lead..token.len() - trail];
    Some(format!("{}{}{}", &token[..lead], split_core(core)?, &token[token.len() - trail..]))
}

/// `text` with every joined token split (`None` when none was).
pub fn split_text(text: &str) -> Option<String> {
    let mut any = false;
    let words: Vec<String> = text
        .split_whitespace()
        .map(|t| match split_joined(t) {
            Some(s) => {
                any = true;
                s
            }
            None => t.to_string(),
        })
        .collect();
    any.then(|| words.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dictionary_is_sorted_and_lowercase() {
        assert!(WORDS.windows(2).all(|w| w[0] < w[1]), "binary search needs it sorted");
        assert!(WORDS.iter().chain(SHORT).chain(COMPOUNDS).all(|w| w.chars().all(|c| c.is_ascii_lowercase())));
    }

    #[test]
    fn joined_words_are_split_with_their_case() {
        assert_eq!(split_joined("Totalamount").as_deref(), Some("Total amount"));
        assert_eq!(split_joined("TotalAmountDue:").as_deref(), Some("Total Amount Due:"));
        assert_eq!(split_joined("Thankyou").as_deref(), Some("Thank you"));
        assert_eq!(split_joined("Invoiceno.").as_deref(), Some("Invoice no."));
        assert_eq!(split_joined("(Openingbalance)").as_deref(), Some("(Opening balance)"));
        assert_eq!(split_joined("Asfollows").as_deref(), Some("As follows"));
        assert_eq!(split_joined("youfor").as_deref(), Some("you for"));
        assert_eq!(split_joined("isdue").as_deref(), Some("is due"));
        assert_eq!(split_joined("Endof").as_deref(), Some("End of"));
        assert_eq!(split_joined("Atransfer").as_deref(), Some("A transfer"));
    }

    #[test]
    fn currency_and_labels_joined_to_numbers() {
        assert_eq!(split_joined("USD1,250.00").as_deref(), Some("USD 1,250.00"));
        assert_eq!(split_joined("250,000IQD.").as_deref(), Some("250,000 IQD."));
        assert_eq!(split_joined("Total1,250.00").as_deref(), Some("Total 1,250.00"));
        assert_eq!(split_joined("Date:12/03/2025").as_deref(), Some("Date: 12/03/2025"));
        assert_eq!(split_joined("Subject:Paymentdue").as_deref(), Some("Subject: Payment due"));
        assert_eq!(split_text("Amount USD1,250.00 paid").as_deref(), Some("Amount USD 1,250.00 paid"));
        assert_eq!(split_joined("by12/03/2025").as_deref(), Some("by 12/03/2025"));
        assert_eq!(split_joined("12/03/2025as").as_deref(), Some("12/03/2025 as"));
        assert_eq!(split_joined("USDwas").as_deref(), Some("USD was"));
        assert_eq!(split_joined("12months").as_deref(), Some("12 months"));
    }

    #[test]
    fn words_names_codes_and_numbers_stay() {
        for t in [
            "Total",
            "Subtotal",
            "Microsoft",
            "Euphrates",
            "Tigris",
            "Northern",
            "within",
            "Onboard",
            "Letterhead",
            "A4",
            "Cat6",
            "INV-117",
            "COVID19",
            "$1,250.00",
            "10:30",
            "https://example.com",
            "finance@example.com",
            "Al-Noor",
            "Self-inking",
            "24-inch",
            "VAT15%",
            "Qty",
            "ATM",
            "POS",
            "USD",
            "IQD",
            "1,250.00",
            "Reconciliation",
            "Depreciation",
            "Overdue",
            "Remittance",
            "Indirect",
            "Incomplete",
            "payee",
            "Mr.",
            "today",
            "Ahead",
            "Anyway",
            "inlet",
            "1st",
            "2nd",
            "10th",
            "3rd",
            "Q3",
            "No.117",
            "about",
            "Away",
            "often",
            "Asset",
            "Inform",
            "Invoice",
            "Account",
            "Amount",
            "Atone",
            "Again",
        ] {
            assert_eq!(split_joined(t), None, "{t}");
        }
        assert_eq!(split_text("Please review the attached documents and reply soon."), None);
    }
}
