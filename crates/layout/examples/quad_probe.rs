//! Grids found on photographed pages with and without the page rectification:
//! `cargo run --release -p layout --example quad_probe -- <image>...` (PNG or JPEG, synthetic).

fn main() {
    for path in std::env::args().skip(1) {
        let Ok(img) = image::open(&path) else {
            eprintln!("{path}: unreadable");
            continue;
        };
        let g = img.to_luma8();
        let rows = |g: &image::GrayImage| {
            let a = layout::deskew_angle(g);
            let g = if a.abs() > 0.05 { layout::rotate(g, a) } else { g.clone() };
            layout::detect(&g).iter().map(|t| t.rows()).max().unwrap_or(0)
        };
        let before = rows(&g);
        let quad = layout::page_quad(&g);
        let after = layout::rectify_page(&g).map(|r| rows(&r));
        println!("{path}\tgrid rows before {before}\tafter {after:?}\tquad {quad:?}");
    }
}
