//! Serial numbers: a gap means a dropped row, a repeat means a duplicated row.

use linkme::distributed_slice;
use model::walk::cells_with;
use model::{CHECKS, Check, Document, Flag, Reason, Role};
use numparse::parse_int;

pub struct Serials;

#[distributed_slice(CHECKS)]
static SERIALS: &dyn Check = &Serials;

static REASONS: &[Reason] = &[
    Reason { key: "ser_unparsed", ar: "تعذّرت قراءة التسلسل «{raw}»", en: "Could not read the serial number “{raw}”" },
    Reason {
        key: "ser_gap", ar: "قفزة في التسلسل من {prev} إلى {cur}: قد يكون صف مفقود", en: "Serial jumps from {prev} to {cur}: a row may be missing"
    },
    Reason { key: "ser_dup", ar: "التسلسل {cur} مكرر: قد يكون صف مكرر", en: "Serial {cur} appears twice: a row may be duplicated" },
    Reason { key: "ser_back", ar: "التسلسل يعود من {prev} إلى {cur}", en: "Serial goes back from {prev} to {cur}" },
];

impl Check for Serials {
    fn id(&self) -> &'static str {
        "serials"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for t in &doc.tables {
            let mut prev: Option<u64> = None;
            let mut seen = std::collections::HashSet::new();
            for v in cells_with(std::slice::from_ref(t), &[Role::Serial]) {
                let f = |k: &str| Flag::new("serials", k).at(&v.cref()).crop(v.cell.crop_ref.as_ref()).arg("raw", &v.cell.raw);
                let raw = v.cell.fix.as_ref().map_or(v.cell.raw.as_str(), |x| x.raw.as_str());
                let Some((n, _)) = parse_int(raw) else {
                    out.push(f("ser_unparsed"));
                    prev = None;
                    continue;
                };
                if !seen.insert(n) {
                    out.push(f("ser_dup").arg("cur", n));
                } else if let Some(p) = prev {
                    if n > p + 1 {
                        out.push(f("ser_gap").arg("prev", p).arg("cur", n));
                    } else if n <= p {
                        out.push(f("ser_back").arg("prev", p).arg("cur", n));
                    }
                }
                prev = Some(n);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::Shape;
    use model::build::{doc, table};

    #[test]
    fn gaps_and_dups() {
        let d = doc(vec![table("t0", Shape::NoTotal, &[("s", Role::Serial)], &[&["1"], &["2"], &["4"], &["4"], &["x"], &["6"]])]);
        let r: Vec<_> = Serials.run(&d).into_iter().map(|f| f.reason).collect();
        assert_eq!(r, vec!["ser_gap", "ser_dup", "ser_unparsed"]);
    }
}
