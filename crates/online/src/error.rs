//! Typed errors. Each has a key with an Arabic and an English text in `model::REASONS`, so the
//! UI and the API say the same thing in both languages. No provider text ever reaches them.

use linkme::distributed_slice;
use model::Reason;
use platform::http::NetError;
use platform::keys::KeyError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnlineError {
    /// The setting is off.
    Off,
    NoKey,
    NoEndpoint,
    BadKey,
    BadEndpoint,
    KeyStore,
    /// No confirmation, or a confirmation that does not match.
    Consent,
    /// A provider that is not private needs its own acknowledgement.
    AckNeeded,
    OtherProvider,
    Already,
    UnknownProvider,
    Network,
    Timeout,
    Tls,
    Auth,
    Quota,
    Provider,
    Blocked,
    Redirect,
    TooBig,
    BadAnswer,
    PageTooBig,
    Cancelled,
}

impl OnlineError {
    pub fn code(self) -> &'static str {
        match self {
            OnlineError::Off => "online_off",
            OnlineError::NoKey => "online_no_key",
            OnlineError::NoEndpoint => "online_no_endpoint",
            OnlineError::BadKey => "online_bad_key",
            OnlineError::BadEndpoint => "online_bad_endpoint",
            OnlineError::KeyStore => "online_key_store",
            OnlineError::Consent => "online_consent",
            OnlineError::AckNeeded => "online_ack_needed",
            OnlineError::OtherProvider => "online_other_provider",
            OnlineError::Already => "online_already",
            OnlineError::UnknownProvider => "online_unknown",
            OnlineError::Network => "online_network",
            OnlineError::Timeout => "online_timeout",
            OnlineError::Tls => "online_tls",
            OnlineError::Auth => "online_auth",
            OnlineError::Quota => "online_quota",
            OnlineError::Provider => "online_provider",
            OnlineError::Blocked => "online_blocked",
            OnlineError::Redirect => "online_redirect",
            OnlineError::TooBig => "online_too_big",
            OnlineError::BadAnswer => "online_bad_answer",
            OnlineError::PageTooBig => "online_page_too_big",
            OnlineError::Cancelled => "online_cancelled",
        }
    }

    /// `(ar, en)` for this error.
    pub fn texts(self) -> (&'static str, &'static str) {
        let r = TEXTS.iter().find(|r| r.key == self.code()).expect("every error has a text");
        (r.ar, r.en)
    }
}

impl From<NetError> for OnlineError {
    fn from(e: NetError) -> Self {
        match e {
            NetError::Timeout => OnlineError::Timeout,
            NetError::Tls => OnlineError::Tls,
            NetError::TooBig => OnlineError::TooBig,
            NetError::Cancelled => OnlineError::Cancelled,
            NetError::Refused | NetError::Connect | NetError::Unsupported => OnlineError::Network,
        }
    }
}

impl From<KeyError> for OnlineError {
    fn from(_: KeyError) -> Self {
        OnlineError::KeyStore
    }
}

pub static TEXTS: &[Reason] = &[
    Reason {
        key: "online_off", ar: "القراءة عبر الإنترنت متوقفة من الإعدادات، فلم يُرسَل شيء.", en: "Online reading is off in Settings, so nothing was sent."
    },
    Reason {
        key: "online_no_key", ar: "لم يُحفظ مفتاح لهذه الخدمة بعد. أضفه من الإعدادات.", en: "No key is saved for this service yet. Add it in Settings."
    },
    Reason {
        key: "online_no_endpoint",
        ar: "لم يُحفظ عنوان مورد Azure بعد. أضفه من الإعدادات.",
        en: "No Azure resource address is saved yet. Add it in Settings.",
    },
    Reason {
        key: "online_bad_key",
        ar: "هذا لا يبدو مفتاحًا: حروف وأرقام بلا مسافات، من ١٦ إلى ٢٥٦ حرفًا.",
        en: "This does not look like a key: letters and digits with no spaces, 16 to 256 characters.",
    },
    Reason {
        key: "online_bad_endpoint",
        ar: "عنوان المورد يجب أن يكون بالشكل https://<اسم-المورد>.cognitiveservices.azure.com",
        en: "The resource address must look like https://<resource-name>.cognitiveservices.azure.com",
    },
    Reason {
        key: "online_key_store",
        ar: "تعذّر فتح المفتاح المحفوظ بحماية Windows. احذفه وأدخله من جديد.",
        en: "The saved key could not be opened with Windows protection. Delete it and enter it again.",
    },
    Reason {
        key: "online_consent", ar: "لم تُؤكَّد هذه العملية، فلم يُرسَل شيء. ابدأ من جديد.", en: "This was not confirmed, so nothing was sent. Start again."
    },
    Reason {
        key: "online_ack_needed",
        ar: "هذه الخدمة غير خاصة: أكِّد أنك قرأت ذلك قبل الإرسال.",
        en: "This service is not private: confirm you have read that before sending.",
    },
    Reason {
        key: "online_other_provider",
        ar: "صور هذا المستند ذهبت إلى خدمة أخرى. حوّل الملف من جديد لاستخدام غيرها.",
        en: "This document's images went to another service. Convert the file again to use a different one.",
    },
    Reason { key: "online_already", ar: "قُرئ هذا المستند عبر الإنترنت من قبل.", en: "This document was already read online." },
    Reason {
        key: "online_unknown", ar: "هذه الخدمة غير متاحة في هذا الإصدار.", en: "This service is not available in this version."
    },
    Reason {
        key: "online_network",
        ar: "تعذّر الوصول إلى الخدمة: تحقق من الإنترنت. مستندك باقٍ كما قُرئ على جهازك.",
        en: "The service could not be reached: check your internet. Your document stays as it was read on your PC.",
    },
    Reason {
        key: "online_timeout",
        ar: "لم تُجب الخدمة في الوقت المحدد. مستندك باقٍ كما قُرئ على جهازك.",
        en: "The service did not answer in time. Your document stays as it was read on your PC.",
    },
    Reason {
        key: "online_tls",
        ar: "تعذّر إنشاء اتصال آمن بالخدمة، فلم تُستخدم الإجابة.",
        en: "A secure connection to the service could not be made, so no answer was used.",
    },
    Reason {
        key: "online_auth", ar: "رفضت الخدمة المفتاح. تحقق منه في الإعدادات.", en: "The service refused the key. Check it in Settings."
    },
    Reason {
        key: "online_quota",
        ar: "تجاوزت حد الاستخدام في حسابك لدى الخدمة. حاول لاحقًا.",
        en: "You are over the usage limit of your account with the service. Try again later.",
    },
    Reason {
        key: "online_provider", ar: "أجابت الخدمة بخطأ، فلم تُستخدم الإجابة.", en: "The service answered with an error, so no answer was used."
    },
    Reason { key: "online_blocked", ar: "رفضت الخدمة قراءة هذه الصفحة.", en: "The service refused to read this page." },
    Reason {
        key: "online_redirect",
        ar: "حاولت الخدمة توجيه الطلب إلى عنوان آخر، فأوقفناه كي لا يذهب مفتاحك إليه.",
        en: "The service tried to send the request to another address, so it was stopped: your key does not go there.",
    },
    Reason {
        key: "online_too_big",
        ar: "إجابة الخدمة أكبر من الحد المسموح، فلم تُستخدم.",
        en: "The service's answer is over the allowed size, so it was not used.",
    },
    Reason {
        key: "online_bad_answer",
        ar: "إجابة الخدمة ليست بالصيغة المطلوبة، فلم يُؤخذ منها شيء.",
        en: "The service's answer is not in the required form, so nothing was taken from it.",
    },
    Reason {
        key: "online_page_too_big", ar: "صورة الصفحة أكبر مما تقبله الخدمة.", en: "The page image is larger than the service accepts."
    },
    Reason {
        key: "online_cancelled",
        ar: "أُلغيت القراءة عبر الإنترنت. مستندك باقٍ كما قُرئ على جهازك.",
        en: "Online reading was cancelled. Your document stays as it was read on your PC.",
    },
];

#[distributed_slice(model::REASONS)]
static R: &[Reason] = TEXTS;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_error_has_arabic_and_english() {
        use OnlineError::*;
        for e in [
            Off,
            NoKey,
            NoEndpoint,
            BadKey,
            BadEndpoint,
            KeyStore,
            Consent,
            AckNeeded,
            OtherProvider,
            Already,
            UnknownProvider,
            Network,
            Timeout,
            Tls,
            Auth,
            Quota,
            Provider,
            Blocked,
            Redirect,
            TooBig,
            BadAnswer,
            PageTooBig,
            Cancelled,
        ] {
            let (ar, en) = e.texts();
            assert!(!en.is_empty() && en.is_ascii(), "{}", e.code());
            assert!(ar.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c)), "{}", e.code());
        }
    }

    #[test]
    fn a_network_error_never_carries_text() {
        assert_eq!(OnlineError::from(NetError::Connect), OnlineError::Network);
        assert_eq!(OnlineError::from(NetError::TooBig), OnlineError::TooBig);
        assert_eq!(OnlineError::from(KeyError::Unreadable), OnlineError::KeyStore);
    }
}
