//! What a `.traineddata` file can print, read from its LSTM unicharset without starting
//! Tesseract. The container (tesseract `TessdataManager`): a little-endian `i32` entry count,
//! that many `i64` offsets (-1 = absent), then the sections. Bounds are checked everywhere:
//! a malformed file gives `None`, never a panic.

/// `TessdataType::TESSDATA_LSTM_UNICHARSET`.
const LSTM_UNICHARSET: usize = 21;

/// The bytes of section `idx`: from its offset to the next present offset (or the end).
fn section(data: &[u8], idx: usize) -> Option<&[u8]> {
    let n = i32::from_le_bytes(data.get(..4)?.try_into().ok()?);
    if !(1..=64).contains(&n) || idx >= n as usize {
        return None;
    }
    let offsets: Vec<i64> =
        (0..n as usize).map(|i| data.get(4 + 8 * i..12 + 8 * i).and_then(|b| b.try_into().ok()).map(i64::from_le_bytes)).collect::<Option<_>>()?;
    let start = usize::try_from(offsets[idx]).ok()?;
    let end = offsets[idx + 1..].iter().filter_map(|&o| usize::try_from(o).ok()).find(|&o| o > start).unwrap_or(data.len());
    data.get(start..end.min(data.len()))
}

/// The characters (unichars) of the LSTM unicharset, in id order. Unichar 0 is written "NULL".
pub fn lstm_unichars(data: &[u8]) -> Option<Vec<String>> {
    let text = std::str::from_utf8(section(data, LSTM_UNICHARSET)?).ok()?;
    let mut lines = text.lines();
    let count: usize = lines.next()?.trim().parse().ok()?;
    let v: Vec<String> = lines.take(count).filter_map(|l| l.split(' ').next().map(str::to_string)).collect();
    (v.len() == count).then_some(v)
}

/// The file can print every Arabic-Indic digit ٠-٩. tessdata_fast 4.1.0 `ara` cannot (its
/// unicharset has ٠ and ١ only; `script/Arabic` and `fas` have Western digits only): such a model
/// reads ١٢٣ as Western-looking guesses ("17"), so it must not be asked for Arabic-Indic numbers.
pub fn has_indic_digits(data: &[u8]) -> bool {
    lstm_unichars(data).is_some_and(|u| ('\u{0660}'..='\u{0669}').all(|d| u.iter().any(|s| s.chars().eq([d]))))
}

#[cfg(test)]
pub(crate) fn container(sections: &[(usize, &[u8])]) -> Vec<u8> {
    const N: usize = 24;
    let mut offsets = [-1i64; N];
    let mut body = Vec::new();
    let head = 4 + 8 * N;
    for (i, b) in sections {
        offsets[*i] = (head + body.len()) as i64;
        body.extend_from_slice(b);
    }
    let mut out = (N as i32).to_le_bytes().to_vec();
    for o in offsets {
        out.extend_from_slice(&o.to_le_bytes());
    }
    out.extend(body);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unicharset(chars: &[&str]) -> Vec<u8> {
        let mut s = format!("{}\nNULL 0 Common 0\n", chars.len() + 1);
        for c in chars {
            s.push_str(&format!("{c} 0 0,255,0,255 Arabic 1 13 1 {c}\n"));
        }
        s.into_bytes()
    }

    #[test]
    fn reads_the_lstm_unicharset_section() {
        let all: Vec<String> = ('\u{0660}'..='\u{0669}').map(String::from).collect();
        let refs: Vec<&str> = all.iter().map(String::as_str).collect();
        let full = container(&[(17, b"lstm weights"), (LSTM_UNICHARSET, &unicharset(&refs)), (23, b"4.1.0")]);
        assert_eq!(lstm_unichars(&full).unwrap().len(), 11);
        assert!(has_indic_digits(&full));
        // As in tessdata_fast 4.1.0 ara: only ٠ and ١.
        let partial = container(&[(LSTM_UNICHARSET, &unicharset(&["\u{0660}", "\u{0661}", "1", "2"]))]);
        assert!(!has_indic_digits(&partial));
    }

    #[test]
    fn malformed_files_give_none() {
        assert!(lstm_unichars(b"").is_none());
        assert!(lstm_unichars(&[0xff; 16]).is_none());
        let mut c = container(&[(LSTM_UNICHARSET, b"5\nNULL\n")]);
        assert!(lstm_unichars(&c).is_none(), "count larger than the lines");
        c.truncate(40);
        assert!(lstm_unichars(&c).is_none());
        assert!(!has_indic_digits(&c));
    }
}
