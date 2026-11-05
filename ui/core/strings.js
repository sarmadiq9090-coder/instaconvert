// Shared strings (shell, nav, common words). The product name is NOT here: it comes
// from the server (model::APP_NAME) so it lives in one place.
export default {
  ar: {
    nav_home: "الرئيسية", nav_history: "السجل", nav_settings: "الإعدادات", nav_report: "الإبلاغ عن مشكلة",
    nav_whats_new: "ما الجديد", nav_more: "المزيد من FastKiwi",
    privacy_local_t: "الوضع الحالي: على جهازك", privacy_local_d: "ملفاتك لا تغادر جهازك في هذا الوضع. مجاني بالكامل · بلا حساب",
    privacy_private_t: "الوضع الحالي: عبر الإنترنت ({provider})", privacy_private_d: "تُرسَل صور الصفحات بعد موافقتك، وتبقى خاصة وفق شروط المزوّد.",
    privacy_public_t: "الوضع الحالي: عبر الإنترنت ({provider})", privacy_public_d: "مفتاح مجاني: قد يستخدم المزوّد الصور للتدريب وقد يطّلع عليها بشر.",
    privacy_depends_t: "الوضع الحالي: محادثة خارجية", privacy_depends_d: "الخصوصية تتبع إعدادات حسابك في خدمة المحادثة.",
    common_cancel: "إلغاء", common_ok: "حسنًا", common_close: "إغلاق", common_open_folder: "فتح المجلد",
    err_generic: "حدث خطأ: {e}", err_password: "الملف محمي بكلمة مرور", err_unsupported: "نوع الملف غير مدعوم (PDF أو JPG أو PNG فقط)",
    err_corrupt: "تعذّر فتح الملف: قد يكون تالفًا", err_too_big: "الملف كبير جدًا", err_no_pdfium: "مكوّن قراءة PDF مفقود من مجلد البرنامج", err_no_engine: "مكوّن القراءة الآلية غير متاح: أعد تثبيت البرنامج أو نزّل حزمة القراءة", err_no_text_read: "صفحة فيها محتوى لم يُقرأ منها شيء، فلم يُنشأ ملف ناقص", err_timeout: "استغرق التحويل وقتًا أطول من المسموح", err_sandbox: "تعذّر تشغيل بيئة القراءة المعزولة",
    err_internal: "خطأ داخلي في التحويل", beta: "تجريبي",
  },
  en: {
    nav_home: "Home", nav_history: "History", nav_settings: "Settings", nav_report: "Report a problem",
    nav_whats_new: "What's new", nav_more: "More from FastKiwi",
    privacy_local_t: "Current mode: on your PC", privacy_local_d: "Your files never leave your PC in this mode. Completely free · no account",
    privacy_private_t: "Current mode: online ({provider})", privacy_private_d: "Page images are sent after you agree, and stay private under the provider's terms.",
    privacy_public_t: "Current mode: online ({provider})", privacy_public_d: "Free key: the provider may train on the images and people may read them.",
    privacy_depends_t: "Current mode: chat hand-off", privacy_depends_d: "Privacy follows your own chat account settings.",
    common_cancel: "Cancel", common_ok: "OK", common_close: "Close", common_open_folder: "Open folder",
    err_generic: "Something went wrong: {e}", err_password: "The file is password-protected", err_unsupported: "Unsupported file type (PDF, JPG or PNG only)",
    err_corrupt: "Could not open the file: it may be damaged", err_too_big: "The file is too large", err_no_pdfium: "The PDF reader component is missing from the app folder", err_no_engine: "The reading component is not available: reinstall the app or download the reading pack", err_no_text_read: "Nothing could be read from a page that has content, so no incomplete file was made", err_timeout: "The conversion took longer than allowed", err_sandbox: "The isolated reading environment could not start",
    err_internal: "Internal conversion error", beta: "Beta",
  },
};
