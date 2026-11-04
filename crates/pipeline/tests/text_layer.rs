//! End to end on a synthetic text-layer page: grid from pixels, text from the layer.

// Link the checks so their registrations are present.
extern crate check_agreement;
extern crate check_balance;
extern crate check_completeness;
extern crate check_dates;
extern crate check_numbers;
extern crate check_serials;
extern crate check_totals;

use image::{GrayImage, Luma};
use model::{Mode, Role, Shape, Source, SourceKind, State, TextChar};
use pipeline::{Options, PageData, convert};

/// A ruled RTL table: columns (visual left→right) amount | details | serial.
fn page(rows: &[(&str, &str, &str)], total: &str) -> PageData {
    let (w, h) = (1240u32, 1754u32);
    let mut img = GrayImage::from_pixel(w, h, Luma([255]));
    let xs = [100u32, 400, 900, 1100];
    let rh = 50u32;
    let y0 = 100u32;
    let n = rows.len() as u32 + 2; // header + rows + total
    for r in 0..=n {
        for x in xs[0]..=xs[3] {
            for t in 0..2 {
                img.put_pixel(x, y0 + r * rh + t, Luma([0]));
            }
        }
    }
    for &x in &xs {
        for y in y0..=y0 + n * rh + 1 {
            for t in 0..2 {
                img.put_pixel(x + t, y, Luma([0]));
            }
        }
    }
    let mut chars = Vec::new();
    // Put `logical` text into column `c` of row `r`, in visual order.
    let mut put = |r: u32, c: usize, logical: &str| {
        let rtl = logical.chars().any(|ch| ('\u{0621}'..='\u{064A}').contains(&ch));
        let visual: String = if rtl { logical.chars().rev().collect() } else { logical.to_string() };
        let mut x = xs[c] as f32 + 20.0;
        for ch in visual.chars() {
            chars.push(TextChar { ch, bbox: [x, (y0 + r * rh + 15) as f32, 9.0, 18.0] });
            x += 10.0;
        }
    };
    put(0, 0, "المبلغ");
    put(0, 1, "التفاصيل");
    put(0, 2, "ت");
    for (i, (s, d, a)) in rows.iter().enumerate() {
        let r = i as u32 + 1;
        put(r, 0, a);
        put(r, 1, d);
        put(r, 2, s);
    }
    put(n - 1, 1, "المجموع");
    put(n - 1, 0, total);
    PageData { i: 0, dpi: 150, image: img, chars }
}

fn opts() -> Options {
    Options { mode: Mode::Fast, source: Source { sha256: "0".repeat(64), kind: SourceKind::Text, pages: 1, locked: false, name: Some("t.pdf".into()) } }
}

#[test]
fn owner_shape_consistent() {
    let p = page(&[("1", "ايداع", "1,000"), ("2", "سحب", "250.50"), ("3", "رسوم", "49.50")], "1,300.00");
    let (d, imgs) = convert(&[p], &opts());
    assert_eq!(imgs.len(), 1);
    assert_eq!(d.tables.len(), 1, "{d:#?}");
    let t = &d.tables[0];
    let roles: Vec<Role> = t.columns.iter().map(|c| c.role).collect();
    assert_eq!(roles, vec![Role::Serial, Role::Details, Role::Amount], "RTL logical order");
    assert_eq!(t.shape, Shape::TotalsOnly);
    assert_eq!(t.rows.iter().filter(|r| r.kind == model::RowKind::Data).count(), 3);
    assert_eq!(t.rows[0].cells[1].raw, "ايداع");
    assert_eq!(d.summary.state, State::Consistent, "{:#?}", d.flags);
}

#[test]
fn wrong_amount_is_never_green() {
    let p = page(&[("1", "ايداع", "1,000"), ("2", "سحب", "280.50"), ("4", "رسوم", "49.50")], "1,300.00");
    let (d, _) = convert(&[p], &opts());
    assert_eq!(d.summary.state, State::Mismatch);
    let reasons: Vec<&str> = d.flags.iter().map(|f| f.reason.as_str()).collect();
    assert!(reasons.contains(&"tot_mismatch") && reasons.contains(&"ser_gap"), "{reasons:?}");
}
