//! Google Gemini (`POST /v1beta/models/{model}:generateContent`, key in `x-goog-api-key`).
//!
//! Always labelled not private: under Google's terms a free key's content may be used to improve
//! its products and read by people, and those terms say not to send sensitive, confidential or
//! personal information. The app cannot tell a free key from a paid one, so it does not try.

use linkme::distributed_slice;
use model::Privacy;
use online::answer::{MAX_JSON_ANSWER, parse_tables_json};
use online::{Header, Method, OnlineError, OnlineReader, PROMPT, PageImage, PageReading, READERS, ReadCtx, UserCfg, base64, status_error, valid_model};
use serde::Deserialize;

pub struct Gemini;

#[distributed_slice(READERS)]
static READER: &dyn OnlineReader = &Gemini;

pub const HOST: &str = "https://generativelanguage.googleapis.com";

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    candidates: Vec<Candidate>,
    #[serde(default, rename = "promptFeedback")]
    prompt_feedback: Option<Feedback>,
}

#[derive(Deserialize)]
struct Feedback {
    #[serde(default, rename = "blockReason")]
    block_reason: Option<String>,
}

#[derive(Deserialize)]
struct Candidate {
    #[serde(default)]
    content: Option<Content>,
    #[serde(default, rename = "finishReason")]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct Content {
    #[serde(default)]
    parts: Vec<Part>,
}

#[derive(Deserialize)]
struct Part {
    #[serde(default)]
    text: Option<String>,
}

/// The JSON text inside Google's envelope, or why there is none.
fn envelope_text(body: &[u8]) -> Result<String, OnlineError> {
    let a: Answer = serde_json::from_slice(body).map_err(|_| OnlineError::BadAnswer)?;
    if a.prompt_feedback.is_some_and(|f| f.block_reason.is_some()) {
        return Err(OnlineError::Blocked);
    }
    let c = a.candidates.into_iter().next().ok_or(OnlineError::BadAnswer)?;
    match c.finish_reason.as_deref() {
        Some("STOP") => {}
        // Cut short (MAX_TOKENS): half a table is not a reading.
        Some("MAX_TOKENS") | None => return Err(OnlineError::BadAnswer),
        Some(_) => return Err(OnlineError::Blocked),
    }
    let parts = c.content.ok_or(OnlineError::BadAnswer)?.parts;
    let mut text = String::new();
    for p in parts {
        text.push_str(&p.text.ok_or(OnlineError::BadAnswer)?);
        if text.len() > MAX_JSON_ANSWER {
            return Err(OnlineError::TooBig);
        }
    }
    Ok(text)
}

impl OnlineReader for Gemini {
    fn id(&self) -> &'static str {
        "gemini"
    }
    fn reader_id(&self) -> &'static str {
        "online-gemini"
    }
    fn label(&self) -> &'static str {
        "Gemini"
    }
    fn privacy(&self) -> Privacy {
        Privacy::Public
    }
    fn base_url(&self, _cfg: &UserCfg) -> Result<String, OnlineError> {
        Ok(HOST.to_string())
    }
    fn read_page(&self, ctx: &ReadCtx<'_>, page: &PageImage<'_>) -> Result<PageReading, OnlineError> {
        if !valid_model(&ctx.cfg.gemini_model) {
            return Err(OnlineError::Provider);
        }
        let url = format!("{}/v1beta/models/{}:generateContent", ctx.base, ctx.cfg.gemini_model);
        let body = serde_json::json!({
            "contents": [{ "role": "user", "parts": [{ "text": PROMPT }, { "inlineData": { "mimeType": "image/png", "data": base64(page.png) } }] }],
            "generationConfig": { "responseMimeType": "application/json", "temperature": 0 },
        })
        .to_string();
        let r = ctx.request(
            Method::Post,
            url,
            vec![
                ("x-goog-api-key", Header::Secret(ctx.key)),
                ("Content-Type", Header::Plain("application/json")),
                ("Accept", Header::Plain("application/json")),
            ],
            body.as_bytes(),
            // The envelope around at most MAX_JSON_ANSWER of text, escaped.
            MAX_JSON_ANSWER * 2,
        )?;
        if r.status != 200 {
            return Err(status_error(r.status));
        }
        parse_tables_json(&envelope_text(&r.body)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrap(inner: &str, finish: &str) -> Vec<u8> {
        serde_json::json!({ "candidates": [{ "content": { "role": "model", "parts": [{ "text": inner }] }, "finishReason": finish }], "usageMetadata": {} })
            .to_string()
            .into_bytes()
    }

    #[test]
    fn the_envelope_opens() {
        assert_eq!(envelope_text(&wrap("{}", "STOP")).unwrap(), "{}");
    }

    #[test]
    fn hostile_envelopes_are_refused() {
        assert_eq!(envelope_text(&wrap("{}", "MAX_TOKENS")), Err(OnlineError::BadAnswer));
        assert_eq!(envelope_text(&wrap("{}", "SAFETY")), Err(OnlineError::Blocked));
        assert_eq!(envelope_text(br#"{"promptFeedback":{"blockReason":"SAFETY"}}"#), Err(OnlineError::Blocked));
        for bad in [
            &b"nope"[..],
            b"[]",
            b"{}",
            br#"{"candidates":[]}"#,
            br#"{"candidates":[{"finishReason":"STOP"}]}"#,
            br#"{"candidates":[{"content":{"parts":[{}]},"finishReason":"STOP"}]}"#,
            br#"{"candidates":[{"content":{"parts":[{"text":5}]},"finishReason":"STOP"}]}"#,
        ] {
            assert_eq!(envelope_text(bad), Err(OnlineError::BadAnswer), "{}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn always_not_private() {
        assert_eq!(Gemini.privacy(), Privacy::Public);
    }
}
