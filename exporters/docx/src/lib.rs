//! Word: hand-written OOXML (no fields, no external links). RTL tables use
//! `w:bidiVisual`; paragraph direction follows its first strong character and only
//! Arabic runs get `w:rtl`. A Review section lists every flag with original,
//! value used, reason, status and (when available) the cell crop.

use std::fmt::Write as _;
use std::io::Write;

use linkme::distributed_slice;
use model::walk::{display_text, header, t};
use model::{Dir, Document, EXPORTERS, ExportOpts, Exporter, RowKind, reason_text, status_key};
use ooxml::{Package, esc, first_strong_rtl, runs};

pub struct Docx;

#[distributed_slice(EXPORTERS)]
static DOCX: &dyn Exporter = &Docx;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// One paragraph. `bold` for headers. `rtl_default` is used when the text has no strong character.
fn p(text: &str, bold: bool, rtl_default: bool) -> String {
    let rtl = first_strong_rtl(text).unwrap_or(rtl_default);
    let ppr = if rtl {
        "<w:bidi/>".to_string()
    } else if rtl_default {
        r#"<w:bidi w:val="0"/><w:jc w:val="end"/>"#.to_string()
    } else {
        r#"<w:bidi w:val="0"/>"#.to_string()
    };
    let mut s = format!("<w:p><w:pPr>{ppr}</w:pPr>");
    for (ar, txt) in runs(text) {
        let b = if bold { "<w:b/><w:bCs/>" } else { "" };
        let r = if ar { "<w:rtl/>" } else { "" };
        let _ = write!(
            s,
            r#"<w:r><w:rPr>{b}{r}<w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:cs="Arial"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#,
            esc(&txt)
        );
    }
    s.push_str("</w:p>");
    s
}

fn tbl_start(rtl: bool) -> String {
    let bv = if rtl { "<w:bidiVisual/>" } else { "" };
    format!(
        r#"<w:tbl><w:tblPr>{bv}<w:tblW w:w="5000" w:type="pct"/><w:tblBorders><w:top w:val="single" w:sz="4" w:color="A0A0A0"/><w:bottom w:val="single" w:sz="4" w:color="A0A0A0"/><w:start w:val="single" w:sz="4" w:color="A0A0A0"/><w:end w:val="single" w:sz="4" w:color="A0A0A0"/><w:insideH w:val="single" w:sz="4" w:color="A0A0A0"/><w:insideV w:val="single" w:sz="4" w:color="A0A0A0"/></w:tblBorders></w:tblPr>"#
    )
}

fn tc(inner: &str, fill: Option<&str>) -> String {
    let shd = fill.map(|f| format!(r#"<w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="{f}"/></w:tcPr>"#)).unwrap_or_default();
    format!("<w:tc>{shd}{inner}</w:tc>")
}

fn image_xml(rid: &str, id: usize, w_px: u32, h_px: u32) -> String {
    // Fit into 2.5 cm wide max, keep aspect.
    let max_w: u64 = 900_000;
    let (w, h) = (u64::from(w_px.max(1)) * 9525, u64::from(h_px.max(1)) * 9525);
    let (w, h) = if w > max_w { (max_w, h * max_w / w) } else { (w, h) };
    format!(
        r#"<w:p><w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><wp:extent cx="{w}" cy="{h}"/><wp:docPr id="{id}" name="crop{id}"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:nvPicPr><pic:cNvPr id="{id}" name="crop{id}.png"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    )
}

fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    (png.len() > 24 && &png[1..4] == b"PNG")
        .then(|| (u32::from_be_bytes([png[16], png[17], png[18], png[19]]), u32::from_be_bytes([png[20], png[21], png[22], png[23]])))
}

pub fn build(doc: &Document, opts: &ExportOpts<'_>) -> Result<Vec<u8>, String> {
    let l = opts.lang;
    let rtl_doc = l == model::Lang::Ar;
    let mut body = String::new();
    let mut media: Vec<(String, Vec<u8>)> = Vec::new();
    if let Some(name) = &doc.source.name {
        body.push_str(&p(name, true, rtl_doc));
    }
    let args = [("n".to_string(), doc.summary.open.to_string()), ("diff".to_string(), doc.summary.diff.clone().unwrap_or_default())].into();
    body.push_str(&p(&reason_text(&doc.summary.match_bar, &args, l), false, rtl_doc));
    for (ti, tb) in doc.tables.iter().enumerate() {
        let rtl = tb.dir == Dir::Rtl;
        if doc.tables.len() > 1 {
            body.push_str(&p(&reason_text("exp_table", &[("n".to_string(), (ti + 1).to_string())].into(), l), true, rtl));
        }
        body.push_str(&tbl_start(rtl));
        body.push_str("<w:tr><w:trPr><w:tblHeader/></w:trPr>");
        for c in &tb.columns {
            body.push_str(&tc(&p(&header(c, l), true, rtl), Some("DDEFEC")));
        }
        body.push_str("</w:tr>");
        for r in tb.rows.iter().filter(|r| r.kind == RowKind::Data) {
            body.push_str("<w:tr>");
            for c in &tb.columns {
                let cell = r.cell(&c.key);
                let cref = format!("{}/{}/{}", tb.id, r.id, c.key);
                let open = doc.flags.iter().any(|f| f.is_open() && f.cell.as_deref() == Some(&cref));
                let fill = if open {
                    Some("FFE8B3")
                } else if cell.is_some_and(|c| c.fix.is_some()) {
                    Some("D9F2EF")
                } else {
                    None
                };
                body.push_str(&tc(&p(cell.map(display_text).unwrap_or(""), false, rtl), fill));
            }
            body.push_str("</w:tr>");
        }
        body.push_str("</w:tbl>");
        if let Some(pt) = &tb.printed_total {
            body.push_str(&p(&format!("{}: {}", t("exp_printed_total", l), pt.raw), true, rtl));
        }
    }
    if opts.review {
        body.push_str(&p(&t("exp_review", l), true, rtl_doc));
        if doc.flags.is_empty() {
            body.push_str(&p(&t("exp_no_flags", l), false, rtl_doc));
        } else {
            body.push_str(&tbl_start(rtl_doc));
            body.push_str("<w:tr><w:trPr><w:tblHeader/></w:trPr>");
            for h in ["exp_cell", "exp_original", "exp_value", "exp_reason", "exp_status", "exp_crop"] {
                body.push_str(&tc(&p(&t(h, l), true, rtl_doc), Some("DDEFEC")));
            }
            body.push_str("</w:tr>");
            for fl in &doc.flags {
                let cell = fl.cell_ref().and_then(|x| doc.cell(&x));
                body.push_str("<w:tr>");
                for txt in [
                    fl.cell.clone().unwrap_or_default(),
                    cell.map(|c| c.raw.clone()).unwrap_or_default(),
                    cell.map(|c| display_text(c).to_string()).unwrap_or_default(),
                    reason_text(&fl.reason, &fl.args, l),
                    t(status_key(&fl.status), l),
                ] {
                    body.push_str(&tc(&p(&txt, false, rtl_doc), None));
                }
                let mut crop = p("", false, rtl_doc);
                if let (Some(img), Some(cr)) = (opts.images, fl.crop_ref.as_ref())
                    && let Some(png) = img.crop_png(cr)
                    && let Some((w, h)) = png_size(&png)
                {
                    let n = media.len() + 1;
                    let rid = format!("rIdImg{n}");
                    crop = image_xml(&rid, n, w, h);
                    media.push((rid, png));
                }
                body.push_str(&tc(&crop, None));
                body.push_str("</w:tr>");
            }
            body.push_str("</w:tbl>");
        }
    }
    let sect_bidi = if rtl_doc { "<w:bidi/>" } else { "" };
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1134" w:right="1134" w:bottom="1134" w:left="1134" w:header="567" w:footer="567" w:gutter="0"/>{sect_bidi}</w:sectPr></w:body></w:document>"#
    );
    let mut ct = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
    );
    ct.shrink_to_fit();
    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let mut doc_rels = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for (i, (rid, _)) in media.iter().enumerate() {
        let _ = write!(
            doc_rels,
            r#"<Relationship Id="{rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/crop{}.png"/>"#,
            i + 1
        );
    }
    doc_rels.push_str("</Relationships>");
    let mut pkg = Package::new();
    pkg.add("[Content_Types].xml", ct.as_bytes())?;
    pkg.add("_rels/.rels", rels.as_bytes())?;
    pkg.add("word/document.xml", document.as_bytes())?;
    pkg.add("word/_rels/document.xml.rels", doc_rels.as_bytes())?;
    for (i, (_, png)) in media.iter().enumerate() {
        pkg.add(&format!("word/media/crop{}.png", i + 1), png)?;
    }
    let mut out = Vec::new();
    pkg.finish_into(&mut out)?;
    Ok(out)
}

impl Exporter for Docx {
    fn id(&self) -> &'static str {
        "docx"
    }
    fn ext(&self) -> &'static str {
        "docx"
    }
    fn mime(&self) -> &'static str {
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
    }
    fn order(&self) -> u32 {
        20
    }
    fn export(&self, doc: &Document, opts: &ExportOpts<'_>, out: &mut dyn Write) -> Result<(), String> {
        let b = build(doc, opts)?;
        out.write_all(&b).map_err(|e| e.to_string())
    }
}
