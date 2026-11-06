//! Azure Document Intelligence, REST version 2024-11-30, on the user's own resource.
//!
//! `POST …/prebuilt-layout:analyze` answers 202 with `Operation-Location`; `GET` polls it; `DELETE`
//! removes the input and the result (Microsoft otherwise keeps them for 24 hours).
//! The key goes with every call, so a URL from an answer is never called as it stands: only the
//! result id is taken from it, after checking it points back at the same resource.

use std::time::Duration;

use linkme::distributed_slice;
use model::Privacy;
use online::answer::{MAX_CELLS, MAX_COLUMNS, MAX_ROWS, MAX_TABLES, MAX_WORDS, ReadCell, ReadTable, ReadWord, clean_text};
use online::{Header, Method, OnlineError, OnlineReader, PageImage, PageReading, READERS, ReadCtx, UserCfg, base64, clean_azure_endpoint, status_error};
use serde::Deserialize;

pub struct Azure;

#[distributed_slice(READERS)]
static READER: &dyn OnlineReader = &Azure;

const VERSION: &str = "2024-11-30";
const RESULTS: &str = "/documentintelligence/documentModels/prebuilt-layout/analyzeResults/";
/// One page's result: words and tables with positions.
const MAX_RESULT: usize = 16 * 1024 * 1024;
/// Small answers: the 202, a "running" status.
const MAX_SMALL: usize = 64 * 1024;
/// At least a second between polls, so a page gives up after a minute and a half at the very least.
const MAX_POLLS: u32 = 90;

/// The result id in an `Operation-Location` that points back at `base`.
fn result_id(location: &str, base: &str) -> Option<String> {
    let rest = location.strip_prefix(base)?.strip_prefix(RESULTS)?;
    let id = rest.split('?').next()?;
    (!id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).then(|| id.to_string())
}

#[derive(Deserialize)]
struct Status {
    status: String,
    #[serde(default, rename = "analyzeResult")]
    result: Option<Analysis>,
}

#[derive(Deserialize)]
struct Analysis {
    pages: Vec<AzPage>,
    #[serde(default)]
    tables: Vec<AzTable>,
}

#[derive(Deserialize)]
struct AzPage {
    #[serde(rename = "pageNumber")]
    number: u32,
    width: f64,
    height: f64,
    unit: String,
    #[serde(default)]
    words: Vec<AzWord>,
}

#[derive(Deserialize)]
struct AzWord {
    content: String,
    polygon: Vec<f64>,
    confidence: f32,
}

#[derive(Deserialize)]
struct AzTable {
    #[serde(rename = "rowCount")]
    rows: usize,
    #[serde(rename = "columnCount")]
    columns: usize,
    cells: Vec<AzCell>,
}

#[derive(Deserialize)]
struct AzCell {
    #[serde(rename = "rowIndex")]
    row: usize,
    #[serde(rename = "columnIndex")]
    column: usize,
    content: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default, rename = "boundingRegions")]
    regions: Vec<AzRegion>,
}

#[derive(Deserialize)]
struct AzRegion {
    #[serde(rename = "pageNumber")]
    number: u32,
    polygon: Vec<f64>,
}

/// A polygon in the answer's units as a box in page pixels. Refused when it is not x,y pairs or
/// lies outside the page (a little tolerance at the edges).
fn to_box(p: &[f64], sx: f64, sy: f64, w: u32, h: u32) -> Result<[u32; 4], OnlineError> {
    if p.len() < 4 || p.len() > 64 || !p.len().is_multiple_of(2) {
        return Err(OnlineError::BadAnswer);
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for q in p.chunks(2) {
        let (x, y) = (q[0] * sx, q[1] * sy);
        if !x.is_finite() || !y.is_finite() || x < -(f64::from(w) * 0.02) || y < -(f64::from(h) * 0.02) || x > f64::from(w) * 1.02 || y > f64::from(h) * 1.02 {
            return Err(OnlineError::BadAnswer);
        }
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let (ax, ay) = (x0.max(0.0).round() as u32, y0.max(0.0).round() as u32);
    let (bx, by) = ((x1.round() as u32).min(w), (y1.round() as u32).min(h));
    Ok([ax.min(w), ay.min(h), bx.saturating_sub(ax), by.saturating_sub(ay)])
}

/// The analysis of one page image, checked field by field.
fn parse_result(body: &[u8], page: &PageImage<'_>) -> Result<(String, Option<PageReading>), OnlineError> {
    let s: Status = serde_json::from_slice(body).map_err(|_| OnlineError::BadAnswer)?;
    match s.status.as_str() {
        "notStarted" | "running" => return Ok((s.status, None)),
        "succeeded" => {}
        "failed" | "canceled" => return Err(OnlineError::Provider),
        _ => return Err(OnlineError::BadAnswer),
    }
    let a = s.result.ok_or(OnlineError::BadAnswer)?;
    // One image went: one page comes back.
    let [p] = a.pages.as_slice() else { return Err(OnlineError::BadAnswer) };
    if p.number != 1
        || !p.width.is_finite()
        || !p.height.is_finite()
        || p.width <= 0.0
        || p.height <= 0.0
        || !matches!(p.unit.as_str(), "pixel" | "inch")
        || p.words.len() > MAX_WORDS
    {
        return Err(OnlineError::BadAnswer);
    }
    let (sx, sy) = (f64::from(page.width) / p.width, f64::from(page.height) / p.height);
    let mut words = Vec::with_capacity(p.words.len());
    for w in &p.words {
        if !(0.0..=1.0).contains(&w.confidence) {
            return Err(OnlineError::BadAnswer);
        }
        let text = clean_text(&w.content)?;
        let bbox = to_box(&w.polygon, sx, sy, page.width, page.height)?;
        if !text.is_empty() {
            words.push(ReadWord { text, bbox, conf: w.confidence });
        }
    }
    if a.tables.len() > MAX_TABLES {
        return Err(OnlineError::BadAnswer);
    }
    let mut total = 0usize;
    let mut tables = Vec::with_capacity(a.tables.len());
    for t in &a.tables {
        total = total.saturating_add(t.rows.saturating_mul(t.columns));
        if t.rows == 0 || t.columns == 0 || t.rows > MAX_ROWS || t.columns > MAX_COLUMNS || total > MAX_CELLS || t.cells.len() > t.rows * t.columns {
            return Err(OnlineError::BadAnswer);
        }
        let mut rows = vec![vec![ReadCell::default(); t.columns]; t.rows];
        let mut seen = vec![false; t.rows * t.columns];
        let mut header_rows = 0usize;
        for c in &t.cells {
            if c.row >= t.rows || c.column >= t.columns || std::mem::replace(&mut seen[c.row * t.columns + c.column], true) {
                return Err(OnlineError::BadAnswer);
            }
            let bbox = match c.regions.first() {
                Some(r) if r.number == 1 => Some(to_box(&r.polygon, sx, sy, page.width, page.height)?),
                Some(_) => return Err(OnlineError::BadAnswer),
                None => None,
            };
            if c.kind.as_deref() == Some("columnHeader") {
                header_rows = header_rows.max(c.row + 1);
            }
            rows[c.row][c.column] = ReadCell { text: clean_text(&c.content)?, bbox, conf: None };
        }
        tables.push(ReadTable { rows, header_rows });
    }
    Ok((s.status, Some(PageReading { words, tables, provider_kept: true })))
}

impl OnlineReader for Azure {
    fn id(&self) -> &'static str {
        "azure"
    }
    fn reader_id(&self) -> &'static str {
        "online-azure"
    }
    fn label(&self) -> &'static str {
        "Azure Document Intelligence"
    }
    fn privacy(&self) -> Privacy {
        Privacy::Private
    }
    fn base_url(&self, cfg: &UserCfg) -> Result<String, OnlineError> {
        if cfg.azure_endpoint.is_empty() {
            return Err(OnlineError::NoEndpoint);
        }
        clean_azure_endpoint(&cfg.azure_endpoint).ok_or(OnlineError::BadEndpoint)
    }
    fn read_page(&self, ctx: &ReadCtx<'_>, page: &PageImage<'_>) -> Result<PageReading, OnlineError> {
        let key = || ("Ocp-Apim-Subscription-Key", Header::Secret(ctx.key));
        let url = format!("{}/documentintelligence/documentModels/prebuilt-layout:analyze?_overload=analyzeDocument&api-version={VERSION}", ctx.base);
        let body = serde_json::json!({ "base64Source": base64(page.png) }).to_string();
        let r = ctx.request(
            Method::Post,
            url,
            vec![key(), ("Content-Type", Header::Plain("application/json")), ("Accept", Header::Plain("application/json"))],
            body.as_bytes(),
            MAX_SMALL,
        )?;
        if r.status != 202 {
            return Err(if (200..300).contains(&r.status) { OnlineError::BadAnswer } else { status_error(r.status) });
        }
        let id = r.header("Operation-Location").and_then(|l| result_id(l, ctx.base)).ok_or(OnlineError::BadAnswer)?;
        let result_url = format!("{}{RESULTS}{id}?api-version={VERSION}", ctx.base);
        let mut wait = retry_after(&r);
        let outcome = (|| {
            for _ in 0..MAX_POLLS {
                (ctx.sleep)(wait);
                if (ctx.cancelled)() {
                    return Err(OnlineError::Cancelled);
                }
                let g = ctx.request(Method::Get, result_url.clone(), vec![key(), ("Accept", Header::Plain("application/json"))], &[], MAX_RESULT)?;
                if g.status != 200 {
                    return Err(status_error(g.status));
                }
                if let (_, Some(reading)) = parse_result(&g.body, page)? {
                    return Ok(reading);
                }
                wait = retry_after(&g);
            }
            Err(OnlineError::Timeout)
        })();
        // Whatever came of it, ask Microsoft to delete the input and the result now.
        let deleted = ctx.request(Method::Delete, result_url.clone(), vec![key()], &[], MAX_SMALL).is_ok_and(|d| d.status == 204);
        outcome.map(|mut reading| {
            reading.provider_kept = !deleted;
            reading
        })
    }
}

/// `Retry-After` in seconds, kept between 1 and 10 whatever the answer says.
fn retry_after(r: &online::Response) -> Duration {
    Duration::from_secs(r.header("Retry-After").and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(2).clamp(1, 10))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "https://res.cognitiveservices.azure.com";

    fn image() -> PageImage<'static> {
        PageImage { png: b"", width: 850, height: 1100 }
    }

    fn ok_doc(page: &str) -> Vec<u8> {
        format!(r#"{{"status":"succeeded","analyzeResult":{{"pages":[{page}],"tables":[]}}}}"#).into_bytes()
    }

    const GOOD_PAGE: &str = r#"{"pageNumber":1,"width":8.5,"height":11,"unit":"inch","words":[{"content":"10.00","polygon":[1,1,2,1,2,1.5,1,1.5],"confidence":0.9,"span":{"offset":0,"length":5}}]}"#;

    #[test]
    fn operation_location_must_point_back() {
        assert_eq!(
            result_id(&format!("{BASE}{RESULTS}3b31320d-8bab-4f88-b19c-2322a7f11034?api-version=2024-11-30"), BASE).as_deref(),
            Some("3b31320d-8bab-4f88-b19c-2322a7f11034")
        );
        for bad in [
            "https://evil.example/documentintelligence/documentModels/prebuilt-layout/analyzeResults/abc",
            "https://res.cognitiveservices.azure.com.evil.example/documentintelligence/documentModels/prebuilt-layout/analyzeResults/abc",
            "http://res.cognitiveservices.azure.com/documentintelligence/documentModels/prebuilt-layout/analyzeResults/abc",
            "https://res.cognitiveservices.azure.com/other/abc",
            "https://res.cognitiveservices.azure.com/documentintelligence/documentModels/prebuilt-layout/analyzeResults/",
            "https://res.cognitiveservices.azure.com/documentintelligence/documentModels/prebuilt-layout/analyzeResults/../../x",
            "https://res.cognitiveservices.azure.com/documentintelligence/documentModels/prebuilt-layout/analyzeResults/a b",
            "",
        ] {
            assert_eq!(result_id(bad, BASE), None, "{bad}");
        }
    }

    #[test]
    fn a_page_scales_to_pixels() {
        let (_, r) = parse_result(&ok_doc(GOOD_PAGE), &image()).unwrap();
        let r = r.unwrap();
        assert_eq!(r.words[0].text, "10.00");
        assert_eq!(r.words[0].bbox, [100, 100, 100, 50]);
    }

    #[test]
    fn hostile_results_are_refused() {
        let bad_pages = [
            r#"{"pageNumber":2,"width":8.5,"height":11,"unit":"inch"}"#,
            r#"{"pageNumber":1,"width":0,"height":11,"unit":"inch"}"#,
            r#"{"pageNumber":1,"width":-5,"height":11,"unit":"inch"}"#,
            r#"{"pageNumber":1,"width":8.5,"height":11,"unit":"furlong"}"#,
            r#"{"pageNumber":1,"width":"8.5","height":11,"unit":"inch"}"#,
            r#"{"pageNumber":1,"width":8.5,"height":11,"unit":"inch","words":[{"content":"1","polygon":[1,1,1],"confidence":0.9}]}"#,
            r#"{"pageNumber":1,"width":8.5,"height":11,"unit":"inch","words":[{"content":"1","polygon":[900,1,901,1,901,2,900,2],"confidence":0.9}]}"#,
            r#"{"pageNumber":1,"width":8.5,"height":11,"unit":"inch","words":[{"content":"1","polygon":[1,1,2,1,2,2,1,2],"confidence":7}]}"#,
            r#"{"pageNumber":1,"width":8.5,"height":11,"unit":"inch","words":[{"content":"\u202e1","polygon":[1,1,2,1,2,2,1,2],"confidence":0.5}]}"#,
            r#"{"pageNumber":1,"width":8.5,"height":11,"unit":"inch","words":[{"content":7,"polygon":[1,1,2,1,2,2,1,2],"confidence":0.5}]}"#,
        ];
        for p in bad_pages {
            assert!(matches!(parse_result(&ok_doc(p), &image()), Err(OnlineError::BadAnswer)), "{p}");
        }
        for body in [
            "",
            "{}",
            r#"{"status":"mystery"}"#,
            r#"{"status":"succeeded"}"#,
            r#"{"status":"succeeded","analyzeResult":{"pages":[]}}"#,
            r#"{"status":"succeeded","analyzeResult":{"pages":[1,2]}}"#,
            &format!(r#"{{"status":"succeeded","analyzeResult":{{"pages":[{GOOD_PAGE},{GOOD_PAGE}]}}}}"#),
            &format!(
                r#"{{"status":"succeeded","analyzeResult":{{"pages":[{GOOD_PAGE}],"tables":[{{"rowCount":99999999,"columnCount":99999999,"cells":[]}}]}}}}"#
            ),
            &format!(
                r#"{{"status":"succeeded","analyzeResult":{{"pages":[{GOOD_PAGE}],"tables":[{{"rowCount":1,"columnCount":1,"cells":[{{"rowIndex":0,"columnIndex":5,"content":"x"}}]}}]}}}}"#
            ),
            &format!(
                r#"{{"status":"succeeded","analyzeResult":{{"pages":[{GOOD_PAGE}],"tables":[{{"rowCount":1,"columnCount":1,"cells":[{{"rowIndex":0,"columnIndex":0,"content":"x"}},{{"rowIndex":0,"columnIndex":0,"content":"y"}}]}}]}}}}"#
            ),
            &format!(
                r#"{{"status":"succeeded","analyzeResult":{{"pages":[{GOOD_PAGE}],"tables":[{{"rowCount":1,"columnCount":1,"cells":[{{"rowIndex":0,"columnIndex":0,"content":"x","boundingRegions":[{{"pageNumber":3,"polygon":[1,1,2,1,2,2,1,2]}}]}}]}}]}}}}"#
            ),
        ] {
            assert!(matches!(parse_result(body.as_bytes(), &image()), Err(OnlineError::BadAnswer)), "{body}");
        }
        assert!(matches!(parse_result(br#"{"status":"failed"}"#, &image()), Err(OnlineError::Provider)));
    }

    #[test]
    fn the_poll_wait_is_bounded() {
        let r = |v: &str| online::Response { status: 200, headers: vec![("Retry-After".into(), v.into())], body: vec![] };
        assert_eq!(retry_after(&r("3")), Duration::from_secs(3));
        assert_eq!(retry_after(&r("0")), Duration::from_secs(1));
        assert_eq!(retry_after(&r("999999")), Duration::from_secs(10));
        assert_eq!(retry_after(&r("soon")), Duration::from_secs(2));
    }

    #[test]
    fn private_under_the_users_own_agreement() {
        assert_eq!(Azure.privacy(), Privacy::Private);
        assert_eq!(Azure.base_url(&UserCfg::default()), Err(OnlineError::NoEndpoint));
        assert_eq!(Azure.base_url(&UserCfg { azure_endpoint: "https://evil.example".into(), ..Default::default() }), Err(OnlineError::BadEndpoint));
    }
}
