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
    }
}
