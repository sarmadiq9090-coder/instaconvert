//! The Windows UI language, so the first paint is already in the right language.

/// "ar" or "en".
pub fn os_lang() -> &'static str {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
        // PRIMARYLANGID(LANG_ARABIC) = 0x01.
        let id = unsafe { GetUserDefaultUILanguage() };
        if id & 0x3ff == 0x01 { "ar" } else { "en" }
    }
    #[cfg(not(windows))]
    {
        match std::env::var("LANG") {
            Ok(l) if l.starts_with("ar") => "ar",
            Ok(l) if l.starts_with("en") => "en",
            _ => "ar",
        }
    }
}
