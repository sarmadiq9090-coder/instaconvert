//! Read boxes of a page with both recognisers: `probe PAGE.png < boxes` (lines "x y w h").
use std::io::BufRead;

fn main() {
    let path = std::env::args().nth(1).expect("usage: probe PAGE.png < boxes");
    let img = image::open(path).expect("image").to_luma8();
    let g = model::Gray { w: img.width(), h: img.height(), px: img.as_raw() };
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let v: Vec<u32> = line.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        if v.len() != 4 {
            continue;
        }
        let c = ocr_common::crop(&g, [v[0], v[1], v[2], v[3]]);
        let a = engine_ppocr::read_number(false, c.clone());
        let b = engine_ppocr::read_number(true, c);
        println!("{}\t{:.2}\t{}\t{:.2}", a.raw, a.p_min, b.raw, b.p_min);
    }
}
