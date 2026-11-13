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
