//! `instaconvert-shell.dll`: Explorer's "Convert with InstaConvert" verb.
//!
//! Packaged COM (MSIX `com:SurrogateServer`) loads this DLL into a surrogate
//! process when the user right-clicks a PDF, an image or a folder.
//! [`Command::Invoke`] receives the whole selection at once and only starts
//! `instaconvert.exe --open <paths…>` from the same package folder: no file
//! is opened or parsed here. A running app gets the paths over its instance
//! pipe (`platform::pipe`), which re-checks every one.
//!
//! The CLSID is fixed (committed) and must equal the manifest's; a test checks.

/// The verb's COM class (AppxManifest: desktop4 Verb Clsid / com:Class Id).
pub const CLSID_STR: &str = "44161E1D-BD2A-4125-92BC-4C063ADC9DDB";
/// `IExplorerCommand::GetCanonicalName`.
pub const CANONICAL_STR: &str = "2E3C0F94-C9E2-4963-8EFA-9ED26143F3DD";
/// Keep each launch's command line well below Windows' 32 767 characters.
pub const MAX_CMDLINE: usize = 30_000;

/// The verb's title in the user's UI language.
pub fn title(arabic: bool) -> String {
    if arabic { format!("حوّل بـ {}", model::APP_NAME) } else { format!("Convert with {}", model::APP_NAME) }
}

/// Split `paths` into launches whose command lines stay under [`MAX_CMDLINE`].
pub fn batches(paths: &[String]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut len = 0;
    for p in paths {
        let n = p.len() + 3;
        if out.is_empty() || len + n > MAX_CMDLINE {
            out.push(Vec::new());
            len = 0;
        }
        out.last_mut().unwrap().push(p.clone());
        len += n;
    }
    out
}

#[cfg(windows)]
mod com;
#[cfg(windows)]
pub use com::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_and_batches() {
        assert!(title(true).contains(model::APP_NAME) && title(true).starts_with("حوّل"));
        assert_eq!(title(false), format!("Convert with {}", model::APP_NAME));
        let many: Vec<String> = (0..2000).map(|i| format!("C:\\Users\\x\\Documents\\statement-{i:05}.pdf")).collect();
        let b = batches(&many);
        assert!(b.len() > 1);
        assert_eq!(b.iter().map(Vec::len).sum::<usize>(), 2000);
        assert!(b.iter().all(|x| x.iter().map(|p| p.len() + 3).sum::<usize>() <= MAX_CMDLINE));
        assert!(batches(&[]).is_empty());
    }

    #[test]
    fn clsid_matches_the_msix_manifest() {
        let m = include_str!("../../msix/AppxManifest.xml");
        assert_eq!(m.matches(&format!("Clsid=\"{CLSID_STR}\"")).count(), 5, "one verb per item type");
        assert!(m.contains(&format!("<com:Class Id=\"{CLSID_STR}\" Path=\"{}\"", model::ids::SHELL_DLL)));
        assert_eq!(model::ids::SHELL_CLSID, format!("{{{CLSID_STR}}}"), "model::ids agrees");
    }
}
