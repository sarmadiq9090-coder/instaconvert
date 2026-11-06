//! Column roles from header text, and special-row keywords (total, opening, carried).

use model::Role;

pub struct Keywords;

impl Keywords {
    pub const TOTAL: &'static [&'static str] = &["المجموع", "الإجمالي", "الاجمالي", "المجموع الكلي", "total", "grand total"];
    pub const OPENING: &'static [&'static str] = &["رصيد سابق", "رصيد افتتاحي", "رصيد مدور", "الرصيد السابق", "opening balance", "brought forward", "b/f"];
    pub const CARRIED: &'static [&'static str] = &["منقول", "مجموع الصفحة", "carried forward", "c/f"];
}

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '\u{0640}' | '\u{064B}'..='\u{065F}'))
        .map(|c| match c {
            'أ' | 'إ' | 'آ' => 'ا',
            'ة' => 'ه',
            'ى' => 'ي',
            c => c.to_ascii_lowercase(),
        })
        .collect::<String>()
        .trim()
        .to_string()
}

pub fn has_keyword(text: &str, list: &[&str]) -> bool {
    let t = norm(text);
    !t.is_empty() && list.iter().any(|k| t.contains(&norm(k)))
}

/// Like [`has_keyword`], but a single word may also be one edit away from a keyword of
/// five or more letters (OCR can drop a final letter: «المجمو» for «المجموع»). Use only
/// where a wrong match is caught anyway (the last row of a table, cross-checked by sums).
pub fn near_keyword(text: &str, list: &[&str]) -> bool {
    if has_keyword(text, list) {
        return true;
    }
    let t = norm(text);
    let words: Vec<Vec<char>> = t.split_whitespace().map(|w| w.chars().collect()).collect();
    list.iter().map(|k| norm(k)).filter(|k| !k.contains(' ') && k.chars().count() >= 5).any(|k| {
        let k: Vec<char> = k.chars().collect();
        words.iter().any(|w| edit1(w, &k))
    })
}

/// True when `a` and `b` differ by at most one insertion, deletion or substitution.
fn edit1(a: &[char], b: &[char]) -> bool {
    let (s, l) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if l.len() - s.len() > 1 {
        return false;
    }
    let p = s.iter().zip(l).take_while(|(x, y)| x == y).count();
    if s.len() == l.len() { s[p.min(s.len())..].iter().skip(1).eq(l[p.min(l.len())..].iter().skip(1)) } else { s[p..] == l[p + 1..] }
}

/// Whether two printed headers are the same text. A text layer repeats it exactly (`exact`); OCR
/// may misread one letter in four between two pages.
pub fn same_header(a: &str, b: &str, exact: bool) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (norm(a).chars().filter(|c| !c.is_whitespace()).collect(), norm(b).chars().filter(|c| !c.is_whitespace()).collect());
    if exact {
        return a == b;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let cost = diagonal + usize::from(x != y);
            diagonal = row[j + 1];
            row[j + 1] = cost.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()] * 4 <= a.len().max(b.len())
}

/// Role for a printed header, or `None` when unknown.
pub fn role_from_header(h: &str) -> Option<Role> {
    let t = norm(h);
    if t.is_empty() {
        return None;
    }
    let words: Vec<&str> = t.split(|c: char| !c.is_alphanumeric() && c != '#' && c != '/' && c != '.').filter(|w| !w.is_empty()).collect();
    // Short keywords ("له", "dr", "م") must be a whole word; long ones may be contained.
    let any = |ks: &[&str]| {
        ks.iter().any(|k| {
            let k = norm(k);
            if k.chars().count() <= 3 { t == k || words.contains(&k.as_str()) } else { t.contains(&k) }
        })
    };
    // Order matters: "رصيد" before "مبلغ" etc.
    if any(&["الرصيد", "رصيد", "balance"]) {
        return Some(Role::Balance);
    }
    if any(&["مدين", "منه", "سحب", "debit", "withdrawal", "dr"]) {
        return Some(Role::Debit);
    }
    if any(&["دائن", "له", "ايداع", "credit", "deposit", "cr"]) {
        return Some(Role::Credit);
    }
    if any(&["المبلغ", "مبلغ", "القيمه", "amount", "value"]) {
        return Some(Role::Amount);
    }
    if any(&["التاريخ", "تاريخ", "date"]) {
        return Some(Role::Date);
    }
    if any(&["التفاصيل", "البيان", "الوصف", "details", "description", "particulars", "narration"]) {
        return Some(Role::Details);
    }
    if t == "ت" || t == "#" || (any(&["تسلسل", "التسلسل", "رقم", "م", "no", "no.", "serial", "s/n"]) && t.chars().count() <= 8) {
        return Some(Role::Serial);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers() {
        assert_eq!(role_from_header("التاريخ"), Some(Role::Date));
        assert_eq!(role_from_header("ت"), Some(Role::Serial));
        assert_eq!(role_from_header("المبلغ (د.ع)"), Some(Role::Amount));
        assert_eq!(role_from_header("الرصيد"), Some(Role::Balance));
        assert_eq!(role_from_header("Balance"), Some(Role::Balance));
        assert_eq!(role_from_header("البيان"), Some(Role::Details));
        assert_eq!(role_from_header("ملاحظات"), None);
        assert_eq!(role_from_header("Description"), Some(Role::Details));
        assert_eq!(role_from_header("الهيئة"), None);
        assert_eq!(role_from_header("Dr"), Some(Role::Debit));
        assert!(has_keyword("المجموع الكلي", Keywords::TOTAL));
        assert!(has_keyword("الإجمالي", Keywords::TOTAL));
        assert!(near_keyword("المجمو", Keywords::TOTAL));
        assert!(near_keyword("Tota1", Keywords::TOTAL));
        assert!(!near_keyword("المجم", Keywords::TOTAL));
        assert!(!near_keyword("سلفة نثرية", Keywords::TOTAL));
    }

    #[test]
    fn printed_headers_compared() {
        assert!(same_header("المبلغ (د.ع)", "المبلغ  (د.ع)", true), "spacing is not a difference");
        assert!(!same_header("Amount", "Amounts", true));
        assert!(same_header("Amount", "Amounl", false), "OCR may slip on a letter");
        assert!(!same_header("Rent", "Wages", false));
        assert!(!same_header("Amount", "Value", false));
    }
}
