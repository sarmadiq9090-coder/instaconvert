//! A photographed page (keystone, tilt, a dark surround) is cut out and straightened so its grid is
//! found again; a scan, a screenshot or a page with a dark band of its own is left as it is.
//! Synthetic pixels only.

use image::{GrayImage, Luma};
use layout::{deskew_angle, detect, page_quad, rectify_page, rotate};

const ROWS: u32 = 18;

/// A flat ruled page: four columns, `ROWS` rows, a few glyph blobs in each cell.
fn page() -> GrayImage {
    let (w, h) = (1200u32, 1600u32);
    let mut g = GrayImage::from_pixel(w, h, Luma([235]));
    let (x0, x1, y0, rh) = (80u32, 1120u32, 120u32, 70u32);
    let mut rect = |x: u32, y: u32, ww: u32, hh: u32| {
        for yy in y..y + hh {
            for xx in x..x + ww {
                g.put_pixel(xx, yy, Luma([20]));
            }
        }
    };
    for r in 0..=ROWS {
        rect(x0, y0 + r * rh, x1 - x0 + 4, 4);
    }
    for c in 0..=4 {
        rect(x0 + c * 260, y0, 4, ROWS * rh + 4);
    }
    for r in 0..ROWS {
        for c in 0..4 {
            for k in 0..5 {
                rect(x0 + c * 260 + 40 + k * 32, y0 + r * rh + 22, 18, 26);
            }
        }
    }
    g
}

/// The page as a phone sees it on a desk: narrower at the top (keystone), tilted, on a dark
/// surround, in a larger frame.
fn photo(src: &GrayImage, dark: u8) -> GrayImage {
    let (w, h) = (1500u32, 2000u32);
    let mut out = GrayImage::from_pixel(w, h, Luma([dark]));
    let (sw, sh) = (src.width() as f32, src.height() as f32);
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let (s, c) = (4f32.to_radians().sin(), 4f32.to_radians().cos());
    for y in 0..h {
        for x in 0..w {
            // Undo the tilt, then the keystone (top 85 % as wide as the bottom).
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let (rx, ry) = (c * dx + s * dy, -s * dx + c * dy);
            let v = (ry + sh / 2.0) / sh;
            let scale = 0.85 + 0.15 * v;
            let (u, vv) = (rx / scale + sw / 2.0, ry + sh / 2.0);
            if u >= 0.0 && vv >= 0.0 && u < sw - 1.0 && vv < sh - 1.0 {
                out.put_pixel(x, y, *src.get_pixel(u as u32, vv as u32));
            }
        }
    }
    out
}

fn grid_rows(g: &GrayImage) -> usize {
    let a = deskew_angle(g);
    let g = if a.abs() > 0.05 { rotate(g, a) } else { g.clone() };
    detect(&g).iter().map(|t| t.rows()).max().unwrap_or(0)
}

#[test]
fn a_photographed_page_is_straightened_and_its_grid_found() {
    for dark in [25u8, 100] {
        let p = photo(&page(), dark);
        assert!(grid_rows(&p) < ROWS as usize, "the photo alone must defeat the grid (surround {dark})");
        let q = page_quad(&p).unwrap_or_else(|| panic!("no page found on surround {dark}"));
        // Narrower at the top than at the bottom.
        assert!(q[1][0] - q[0][0] < q[2][0] - q[3][0], "{q:?}");
        let r = rectify_page(&p).unwrap();
        assert_eq!(grid_rows(&r), ROWS as usize, "surround {dark}");
    }
}

#[test]
fn scans_screenshots_and_dark_bands_are_left_alone() {
    // The page fills the frame.
    assert!(page_quad(&page()).is_none());
    // A dark band across the top of a scanned page (a header bar): the bright rest touches three
    // sides of the frame and is not cut out.
    let mut g = page();
    for y in 0..300 {
        for x in 0..g.width() {
            g.put_pixel(x, y, Luma([30]));
        }
    }
    assert!(page_quad(&g).is_none());
    // A blank frame, and a dark one.
    assert!(page_quad(&GrayImage::from_pixel(800, 1000, Luma([250]))).is_none());
    assert!(page_quad(&GrayImage::from_pixel(800, 1000, Luma([20]))).is_none());
}

// ------------------------------------------------------------------ council HOLD (PR #15)
// Each of these was cut down by the first guard (a dark surround on two sides), and what was cut
// off held figures or text: they must all stay as they are.

fn fill(g: &mut GrayImage, x: u32, y: u32, w: u32, h: u32, v: u8) {
    for yy in y..(y + h).min(g.height()) {
        for xx in x..(x + w).min(g.width()) {
            g.put_pixel(xx, yy, Luma([v]));
        }
    }
}

/// A line of glyph-like blobs: `n` glyphs `gw`×`gh` from (`x`, `y`), in shade `v`.
fn glyphs(g: &mut GrayImage, x: u32, y: u32, n: u32, (gw, gh): (u32, u32), v: u8) {
    for k in 0..n {
        let x0 = x + k * (gw + gw / 2);
        // A glyph is strokes, not a box: an outline and a bar.
        fill(g, x0, y, gw, 4, v);
        fill(g, x0, y + gh - 4, gw, 4, v);
        fill(g, x0, y, 4, gh, v);
        fill(g, x0 + gw - 4, y, 4, gh, v);
        fill(g, x0, y + gh / 2, gw, 3, v);
    }
}

/// `src` turned by `deg` about its top-left corner and set at (`dx`, `dy`) in a `w`×`h` frame
/// of shade `dark` (a scanner bed): whatever falls outside the frame is lost.
fn placed(src: &GrayImage, (w, h): (u32, u32), dark: u8, deg: f32, (dx, dy): (f32, f32)) -> GrayImage {
    let mut out = GrayImage::from_pixel(w, h, Luma([dark]));
    let (s, c) = (deg.to_radians().sin(), deg.to_radians().cos());
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f32 - dx, y as f32 - dy);
            let (u, v) = (c * px + s * py, -s * px + c * py);
            if u >= 0.0 && v >= 0.0 && u < src.width() as f32 && v < src.height() as f32 {
                out.put_pixel(x, y, *src.get_pixel(u as u32, v as u32));
            }
        }
    }
    out
}

/// A light banking app on a phone: a dark header with the available balance and the account
/// number in white, a list of transactions, and a dark navigation bar.
fn two_bar_screenshot() -> GrayImage {
    let (w, h) = (1080u32, 2340u32);
    let mut g = GrayImage::from_pixel(w, h, Luma([246]));
    fill(&mut g, 0, 0, w, 420, 32);
    glyphs(&mut g, 80, 110, 12, (34, 52), 250); // available balance
    glyphs(&mut g, 80, 250, 10, (30, 44), 240); // account no
    for r in 0..16 {
        let y = 470 + r * 104;
        glyphs(&mut g, 60, y, 9, (22, 34), 40);
        glyphs(&mut g, 760, y, 6, (24, 34), 30);
        fill(&mut g, 40, y + 70, w - 80, 2, 215);
    }
    fill(&mut g, 0, 2180, w, 160, 18);
    for k in 0..3 {
        fill(&mut g, 200 + k * 300, 2230, 60, 60, 235);
    }
    g
}

/// A white page in a dark-mode viewer: a toolbar with its text on top, dark gutters, the page
/// square on in the middle.
fn page_in_dark_viewer() -> GrayImage {
    let (w, h) = (1920u32, 1080u32);
    let mut g = GrayImage::from_pixel(w, h, Luma([44]));
    fill(&mut g, 0, 0, w, 64, 28);
    glyphs(&mut g, 30, 18, 14, (18, 28), 235); // file name
    glyphs(&mut g, 1500, 18, 8, (18, 28), 235); // page 1 of 3, zoom
    let p = image::imageops::resize(&page(), 760, 1000, image::imageops::FilterType::Triangle);
    image::imageops::replace(&mut g, &p, 580, 76);
    g
}

#[test]
fn a_screenshot_with_a_dark_header_and_a_dark_nav_bar_is_not_cut() {
    let g = two_bar_screenshot();
    assert_eq!(page_quad(&g), None);
    assert!(rectify_page(&g).is_none());
}

#[test]
fn a_skewed_scan_with_a_dark_bed_on_two_sides_is_not_cut() {
    // Bed showing on the left and the top, the page running off the right and the bottom.
    let g = placed(&page(), (1240, 1640), 30, 1.5, (60.0, 60.0));
    assert_eq!(page_quad(&g), None, "left and top");
    // Bed showing on the left and the right, the page running off the top and the bottom.
    let g = placed(&page(), (1320, 1600), 30, 1.5, (80.0, -10.0));
    assert_eq!(page_quad(&g), None, "left and right");
    // The same, square on.
    let g = placed(&page(), (1240, 1640), 30, 0.0, (60.0, 60.0));
    assert_eq!(page_quad(&g), None, "left and top, square on");
    let g = placed(&page(), (1320, 1600), 30, 0.0, (60.0, 0.0));
    assert_eq!(page_quad(&g), None, "left and right, square on");
}

#[test]
fn a_white_page_in_a_dark_viewer_keeps_its_toolbar() {
    let g = page_in_dark_viewer();
    assert_eq!(page_quad(&g), None);
    assert!(rectify_page(&g).is_none());
}

/// Each guard on its own: a photographed page with writing on the desk beside it (another
/// paper's text), and a page square on in its surround (a plain crop would gain nothing).
#[test]
fn writing_beside_the_page_or_a_square_page_is_not_cut() {
    let mut p = photo(&page(), 25);
    glyphs(&mut p, 20, 20, 8, (24, 36), 240);
    assert_eq!(page_quad(&p), None, "writing beside the page");
    let g = placed(&page(), (1500, 2000), 25, 0.0, (150.0, 200.0));
    assert_eq!(page_quad(&g), None, "square on");
    // Specks of dust on the desk are no writing: the photo is still straightened.
    let mut p = photo(&page(), 25);
    for (x, y) in [(30, 30), (1400, 60), (60, 1900), (1450, 1950)] {
        fill(&mut p, x, y, 3, 3, 250);
    }
    assert!(page_quad(&p).is_some(), "dust");
}

/// A tilted page whose corner just reaches the frame's edge still has its surround on that side.
#[test]
fn a_photo_whose_corner_reaches_the_frame_is_still_straightened() {
    let p = photo(&page(), 25);
    let p = image::imageops::crop_imm(&p, 110, 0, p.width() - 110, p.height()).to_image();
    let q = page_quad(&p).expect("a corner at the edge");
    assert!(q.iter().any(|c| c[0] < 20.0), "{q:?}");
    assert_eq!(grid_rows(&rectify_page(&p).unwrap()), ROWS as usize);
}
