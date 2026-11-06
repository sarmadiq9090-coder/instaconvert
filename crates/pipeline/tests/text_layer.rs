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

const REASON: &str = "pipe_text_not_in_layer";

/// Six digit-shaped glyphs of ink: what a number drawn as a picture looks like.
fn draw_number(p: &mut PageData, x0: u32, y0: u32) {
    for i in 0..6 {
        for y in y0..y0 + 30 {
            for x in x0 + i * 26..x0 + i * 26 + 18 {
                p.image.put_pixel(x, y, Luma([0]));
            }
        }
    }
}

/// `text` in the layer at (x0, y0), with ink under every glyph.
fn write_line(p: &mut PageData, x0: u32, y0: u32, text: &str) {
    for (i, ch) in text.chars().enumerate() {
        let x = x0 + i as u32 * 20;
        p.chars.push(TextChar { ch, bbox: [x as f32, y0 as f32, 18.0, 30.0] });
        if ch != ' ' {
            for y in y0..y0 + 30 {
                for xx in x + 2..x + 16 {
                    p.image.put_pixel(xx, y, Luma([0]));
                }
            }
        }
    }
}

fn balanced_page() -> PageData {
    page(&[("1", "ايداع", "1,000"), ("2", "سحب", "250.50"), ("3", "رسوم", "49.50")], "1,300.00")
}

fn hole_flags(d: &model::Document) -> Vec<&model::Flag> {
    d.flags.iter().filter(|f| f.reason == REASON && f.is_open()).collect()
}

/// A digital table and, under it, a total that exists only as a picture, with no reader installed
/// to read it (this test binary links none; `text_layer_ink.rs` has readers). It must not vanish
/// with no word, least of all from a page that reads as consistent.
#[test]
fn a_number_outside_the_layer_is_flagged_and_the_page_is_not_consistent() {
    let mut p = balanced_page();
    draw_number(&mut p, 300, 800);
    let (d, _) = convert(&[p], &opts());
    let f = hole_flags(&d);
    assert_eq!(f.len(), 1, "flags: {:#?}", d.flags);
    let c = f[0].crop_ref.as_ref().expect("the flag shows the line in the original");
    assert!(c.bbox[1] <= 800 && c.bbox[1] + c.bbox[3] >= 830 && c.bbox[0] <= 300, "{:?}", c.bbox);
    assert_ne!(d.summary.state, State::Consistent);
}

/// The same when only part of a line has text: the label is read, the number next to it is not.
#[test]
fn a_number_outside_the_layer_on_a_line_with_text_is_flagged() {
    let mut p = balanced_page();
    write_line(&mut p, 200, 800, "Total due");
    draw_number(&mut p, 420, 800);
    let (d, _) = convert(&[p], &opts());
    let f = hole_flags(&d);
    assert_eq!(f.len(), 1, "flags: {:#?}", d.flags);
    assert!(d.blocks.iter().any(|b| b.table.is_none() && b.text == "Total due"), "what was read stays");
    assert_ne!(d.summary.state, State::Consistent);
}

/// Ink nothing could read is counted on one flag for the page, showing the first of it.
#[test]
fn unread_ink_is_one_flag_per_page_with_a_count() {
    let mut p = balanced_page();
    draw_number(&mut p, 300, 800);
    draw_number(&mut p, 300, 900);
    let (d, _) = convert(&[p], &opts());
    let f = hole_flags(&d);
    assert_eq!(f.len(), 1, "flags: {:#?}", d.flags);
    assert_eq!(f[0].args.get("count").map(String::as_str), Some("2"));
    let c = f[0].crop_ref.as_ref().expect("a crop");
    assert!(c.bbox[1] <= 800 && c.bbox[1] + c.bbox[3] >= 830, "{:?}", c.bbox);
}

/// Text the layer does cover is no reason to look: a healthy digital page stays consistent.
#[test]
fn lines_the_layer_covers_are_not_flagged() {
    let mut p = balanced_page();
    write_line(&mut p, 200, 800, "Total due 1,300.00 IQD");
    write_line(&mut p, 200, 900, "1,300.00");
    let (d, _) = convert(&[p], &opts());
    assert!(hole_flags(&d).is_empty(), "flags: {:#?}", d.flags);
    assert_eq!(d.summary.state, State::Consistent, "{:#?}", d.flags);
    let lines: Vec<&str> = d.blocks.iter().filter(|b| b.table.is_none()).flat_map(|b| b.text.lines()).collect();
    assert_eq!(lines, ["Total due 1,300.00 IQD", "1,300.00"]);
}
