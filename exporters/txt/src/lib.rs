//! Plain text: UTF-8, logical order, tab-separated, CRLF. Tabs and newlines inside
//! cells become spaces so columns never shift.

use std::io::Write;

use linkme::distributed_slice;
use model::walk::{display_text, header, t};
use model::{Document, EXPORTERS, ExportOpts, Exporter, RowKind, reason_text, status_key};

pub struct Txt;

#[distributed_slice(EXPORTERS)]
static TXT: &dyn Exporter = &Txt;

fn clean(s: &str) -> String {
    s.chars().map(|c| if matches!(c, '\t' | '\r' | '\n') { ' ' } else { c }).collect()
}

pub fn render(doc: &Document, opts: &ExportOpts<'_>) -> String {
    let mut o = String::new();
    let l = opts.lang;
    for (ti, tb) in doc.tables.iter().enumerate() {
        if doc.tables.len() > 1 {
            o.push_str(&reason_text("exp_table", &[("n".to_string(), (ti + 1).to_string())].into(), l));
            o.push_str("\r\n");
        }
        let hs: Vec<String> = tb.columns.iter().map(|c| clean(&header(c, l))).collect();
        o.push_str(&hs.join("\t"));
        o.push_str("\r\n");
        for r in tb.rows.iter().filter(|r| r.kind == RowKind::Data) {
            let cells: Vec<String> = tb.columns.iter().map(|c| r.cell(&c.key).map(|x| clean(display_text(x))).unwrap_or_default()).collect();
            o.push_str(&cells.join("\t"));
            o.push_str("\r\n");
        }
        if let Some(p) = &tb.printed_total {
            o.push_str(&format!("{}\t{}\r\n", t("exp_printed_total", l), clean(&p.raw)));
        }
        o.push_str("\r\n");
    }
    o.push_str(&clean(&reason_text(
        &doc.summary.match_bar,
        &[("n".to_string(), doc.summary.open.to_string()), ("diff".to_string(), doc.summary.diff.clone().unwrap_or_default())].into(),
        l,
    )));
    o.push_str("\r\n");
    if opts.review && !doc.flags.is_empty() {
        o.push_str("\r\n");
        o.push_str(&t("exp_review", l));
        o.push_str("\r\n");
        o.push_str(&[t("exp_cell", l), t("exp_original", l), t("exp_value", l), t("exp_reason", l), t("exp_status", l)].join("\t"));
        o.push_str("\r\n");
        for f in &doc.flags {
            let cell = f.cell_ref().and_then(|r| doc.cell(&r));
            let orig = cell.map(|c| c.raw.clone()).unwrap_or_default();
            let val = cell.map(|c| display_text(c).to_string()).unwrap_or_default();
            o.push_str(
                &[f.cell.clone().unwrap_or_default(), clean(&orig), clean(&val), clean(&reason_text(&f.reason, &f.args, l)), t(status_key(&f.status), l)]
                    .join("\t"),
            );
            o.push_str("\r\n");
        }
    }
    o
}

impl Exporter for Txt {
    fn id(&self) -> &'static str {
        "txt"
    }
    fn ext(&self) -> &'static str {
        "txt"
    }
    fn mime(&self) -> &'static str {
        "text/plain; charset=utf-8"
    }
    fn order(&self) -> u32 {
        50
    }
    fn export(&self, doc: &Document, opts: &ExportOpts<'_>, out: &mut dyn Write) -> Result<(), String> {
        out.write_all(render(doc, opts).as_bytes()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::{doc, table, total};
    use model::{Lang, Role, Shape};

    #[test]
    fn tab_separated_crlf_logical_order() {
        let mut tb = table("t0", Shape::TotalsOnly, &[("d", Role::Details), ("a", Role::Amount)], &[&["إيداع\tنقدي", "1,000"], &["سحب", "٢٥٠"]]);
        tb.printed_total = Some(total("1250", "a"));
        let d = doc(vec![tb]);
        let s = render(&d, &ExportOpts { lang: Lang::Ar, review: true, images: None });
        let lines: Vec<&str> = s.split("\r\n").collect();
        assert_eq!(lines[0], "التفاصيل\tالمبلغ");
        assert_eq!(lines[1], "إيداع نقدي\t1,000");
        assert_eq!(lines[2], "سحب\t٢٥٠", "original digits are kept");
        assert!(!s.contains('\n') || s.matches('\n').count() == s.matches("\r\n").count());
    }
}
