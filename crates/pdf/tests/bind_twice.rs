//! Two conversions in one process (the in-process worker path) must both work: pdfium is
//! bound once and reused. Needs pdfium in `PDFIUM_DIR` or next to the test binary; skips
//! (passes) when it is absent, like the other PDF tests on machines without it.

use std::path::PathBuf;

/// A one-page PDF with a Helvetica text line (xref offsets are rebuilt by pdfium).
fn tiny_pdf(text: &str) -> Vec<u8> {
    let content = format!("BT /F1 12 Tf 72 720 Td ({text}) Tj ET");
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offs = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

fn lib_dir() -> Option<PathBuf> {
    let name = if cfg!(windows) { "pdfium.dll" } else { "libpdfium.so" };
    let mut c: Vec<PathBuf> = std::env::var_os("PDFIUM_DIR").map(PathBuf::from).into_iter().collect();
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
        c.push(d.clone());
        c.extend(d.parent().map(|p| p.to_path_buf()));
    }
    c.into_iter().find(|d| d.join(name).is_file())
}

#[test]
fn converts_twice_in_one_process() {
    let Some(dir) = lib_dir() else {
        eprintln!("skip: pdfium not found (set PDFIUM_DIR)");
        return;
    };
    let pdf = tiny_pdf("Statement total 1,234.50 for synthetic tests only");
    for round in 0..3 {
        let d = pdf::decode(&pdf, None, &dir).unwrap_or_else(|e| panic!("round {round}: {e}"));
        assert_eq!(d.pages.len(), 1);
        assert!(d.pages[0].chars.iter().any(|c| c.ch == '1'), "round {round}: text layer read");
    }
    // Threads share the same binding too.
    let hs: Vec<_> = (0..2)
        .map(|_| {
            let (p, d) = (pdf.clone(), dir.clone());
            std::thread::spawn(move || pdf::decode(&p, None, &d).map(|x| x.pages.len()))
        })
        .collect();
    for h in hs {
        assert_eq!(h.join().unwrap().unwrap(), 1);
    }
}
