//! The Tesseract 5 C API (`tesseract/capi.h`), loaded at run time like ONNX Runtime: no
//! build-time native dependency, so the default build and CI need no C++ toolchain, headers or
//! vcpkg. Only the functions the reader uses are looked up; a library missing one is refused.

use std::ffi::{CStr, CString, c_char, c_float, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use libloading::Library;

/// `TessOcrEngineMode::OEM_LSTM_ONLY`.
pub const OEM_LSTM_ONLY: c_int = 1;
/// `TessPageSegMode::PSM_SINGLE_LINE`: a cell or line crop is one line of text.
pub const PSM_SINGLE_LINE: c_int = 7;
/// `TessPageIteratorLevel`.
pub const RIL_WORD: c_int = 3;
pub const RIL_SYMBOL: c_int = 4;

type Api = *mut c_void;
type Iter = *mut c_void;

/// The functions, resolved once. The library stays loaded for the life of the process.
pub struct CApi {
    _lib: Library,
    pub version: unsafe extern "C" fn() -> *const c_char,
    pub create: unsafe extern "C" fn() -> Api,
    pub delete: unsafe extern "C" fn(Api),
    pub end: unsafe extern "C" fn(Api),
    /// Init from memory: (api, data, size, language, oem, configs, n, var names, var values, n vars, only non-debug).
    #[allow(clippy::type_complexity)]
    pub init5: unsafe extern "C" fn(
        Api,
        *const c_char,
        c_int,
        *const c_char,
        c_int,
        *mut *mut c_char,
        c_int,
        *mut *mut c_char,
        *mut *mut c_char,
        usize,
        c_int,
    ) -> c_int,
    pub set_variable: unsafe extern "C" fn(Api, *const c_char, *const c_char) -> c_int,
    pub set_page_seg_mode: unsafe extern "C" fn(Api, c_int),
    pub set_image: unsafe extern "C" fn(Api, *const u8, c_int, c_int, c_int, c_int),
    pub set_source_resolution: unsafe extern "C" fn(Api, c_int),
    pub recognize: unsafe extern "C" fn(Api, *mut c_void) -> c_int,
    pub clear: unsafe extern "C" fn(Api),
    pub get_iterator: unsafe extern "C" fn(Api) -> Iter,
    pub delete_text: unsafe extern "C" fn(*mut c_char),
    pub ri_delete: unsafe extern "C" fn(Iter),
    pub ri_next: unsafe extern "C" fn(Iter, c_int) -> c_int,
    pub ri_text: unsafe extern "C" fn(Iter, c_int) -> *mut c_char,
    pub ri_confidence: unsafe extern "C" fn(Iter, c_int) -> c_float,
    /// The same object seen as a page iterator (not a new one: never deleted on its own).
    pub ri_page_iterator: unsafe extern "C" fn(Iter) -> *mut c_void,
    pub ri_choices: unsafe extern "C" fn(Iter) -> *mut c_void,
    pub pi_is_at_beginning_of: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    pub ci_delete: unsafe extern "C" fn(*mut c_void),
    pub ci_next: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub ci_text: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    pub ci_confidence: unsafe extern "C" fn(*mut c_void) -> c_float,
    pub monitor_create: unsafe extern "C" fn() -> *mut c_void,
    pub monitor_delete: unsafe extern "C" fn(*mut c_void),
    pub monitor_set_deadline_msecs: unsafe extern "C" fn(*mut c_void, c_int),
    /// The library uses OpenMP (Linux distribution builds). Its LSTM regions name their thread
    /// count, so neither `omp_set_num_threads` nor `omp_set_max_active_levels` limits them (both
    /// tried): without `OMP_THREAD_LIMIT=1` in the environment *before* the library loads, every
    /// crop starts a team of threads that spin against rayon's (measured: 15-90 ms instead of
    /// 5 ms of CPU per cell; the CLI under load: 11 s instead of 0.08 s per line). Development
    /// and CI on Linux set it; our Windows build has no OpenMP (`false`).
    pub openmp: bool,
}

// SAFETY: plain function pointers into a library that is never unloaded.
unsafe impl Send for CApi {}
unsafe impl Sync for CApi {}

/// Environment override for the library (development and CI only, like `ORT_DYLIB_PATH`).
pub const LIB_ENV: &str = "INSTACONVERT_TESSERACT_LIB";

/// File name of the library next to the executable: a Tesseract 5.5 CMake shared build on
/// Windows (`tesseract55.dll`, leptonica linked in statically), the soname elsewhere.
pub const LIB_NAME: &str = if cfg!(windows) { "tesseract55.dll" } else { "libtesseract.so.5" };

/// Candidate paths of the library, in search order: [`LIB_ENV`]; next to the executable (the
/// package and the portable zip, whose files are signed or checked as a whole, as
/// `onnxruntime.dll`; the sandbox grants read + execute there only); the pinned build in the
/// model folders (`models::TESSERACT_RUNTIME`); on Linux, the distribution's library
/// (development and CI only: Linux is not shipped). Always by full path, never a bare name.
pub fn candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(p) = std::env::var_os(LIB_ENV) {
        v.push(PathBuf::from(p));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(d) = exe.parent()
    {
        v.push(d.join(LIB_NAME));
    }
    if let Some(p) = models::present(models::TESSERACT_RUNTIME) {
        v.push(p);
    }
    if cfg!(target_os = "linux") {
        for d in ["/usr/lib/x86_64-linux-gnu", "/usr/lib/aarch64-linux-gnu", "/usr/lib64", "/usr/lib", "/usr/local/lib"] {
            v.push(Path::new(d).join(LIB_NAME));
        }
    }
    v
}

static API: OnceLock<Result<CApi, String>> = OnceLock::new();

/// Load the library once (cached, also on failure).
pub fn api() -> Result<&'static CApi, String> {
    API.get_or_init(|| {
        let p = candidates().into_iter().find(|p| p.is_file()).ok_or("Tesseract library not found")?;
        // As for ONNX Runtime: in the AppContainer worker the package's VC++ runtime may not be on
        // the DLL search path, so it is loaded first by full path, and Windows is asked why not.
        ocr_common::preload_vc_runtime();
        ocr_common::check_native_load(&p)?;
        load(&p).map_err(|e| format!("{}: {e}", p.display()))
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Whether this process has loaded (or tried to load) the library.
pub fn loaded() -> bool {
    API.get().is_some()
}

fn open(p: &Path) -> Result<Library, libloading::Error> {
    #[cfg(windows)]
    {
        use libloading::os::windows::{LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR};
        // SAFETY: loading runs the DLL's initialisers; it is our pinned, sha256-checked build.
        // Its own imports resolve next to it and in System32 only.
        unsafe { libloading::os::windows::Library::load_with_flags(p, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS).map(Into::into) }
    }
    #[cfg(not(windows))]
    {
        // SAFETY: as above; on Linux the distribution's library (development only).
        unsafe { Library::new(p) }
    }
}

fn load(p: &Path) -> Result<CApi, String> {
    let lib = open(p).map_err(|e| e.to_string())?;
    macro_rules! sym {
        ($name:literal) => {
            // SAFETY: the type matches the declaration in tesseract/capi.h (5.x).
            *unsafe { lib.get($name) }.map_err(|e| format!("{}: {e}", String::from_utf8_lossy(&$name[..$name.len() - 1])))?
        };
    }
    let api = CApi {
        version: sym!(b"TessVersion\0"),
        create: sym!(b"TessBaseAPICreate\0"),
        delete: sym!(b"TessBaseAPIDelete\0"),
        end: sym!(b"TessBaseAPIEnd\0"),
        init5: sym!(b"TessBaseAPIInit5\0"),
        set_variable: sym!(b"TessBaseAPISetVariable\0"),
        set_page_seg_mode: sym!(b"TessBaseAPISetPageSegMode\0"),
        set_image: sym!(b"TessBaseAPISetImage\0"),
        set_source_resolution: sym!(b"TessBaseAPISetSourceResolution\0"),
        recognize: sym!(b"TessBaseAPIRecognize\0"),
        clear: sym!(b"TessBaseAPIClear\0"),
        get_iterator: sym!(b"TessBaseAPIGetIterator\0"),
        delete_text: sym!(b"TessDeleteText\0"),
        ri_delete: sym!(b"TessResultIteratorDelete\0"),
        ri_next: sym!(b"TessResultIteratorNext\0"),
        ri_text: sym!(b"TessResultIteratorGetUTF8Text\0"),
        ri_confidence: sym!(b"TessResultIteratorConfidence\0"),
        ri_page_iterator: sym!(b"TessResultIteratorGetPageIterator\0"),
        ri_choices: sym!(b"TessResultIteratorGetChoiceIterator\0"),
        pi_is_at_beginning_of: sym!(b"TessPageIteratorIsAtBeginningOf\0"),
        ci_delete: sym!(b"TessChoiceIteratorDelete\0"),
        ci_next: sym!(b"TessChoiceIteratorNext\0"),
        ci_text: sym!(b"TessChoiceIteratorGetUTF8Text\0"),
        ci_confidence: sym!(b"TessChoiceIteratorConfidence\0"),
        monitor_create: sym!(b"TessMonitorCreate\0"),
        monitor_delete: sym!(b"TessMonitorDelete\0"),
        monitor_set_deadline_msecs: sym!(b"TessMonitorSetDeadlineMSecs\0"),
        // SAFETY: only looks the symbol up (found through the library's own imports).
        openmp: unsafe { lib.get::<unsafe extern "C" fn() -> c_int>(b"omp_get_max_threads\0") }.is_ok(),
        _lib: lib,
    };
    // SAFETY: TessVersion returns a static NUL-terminated string.
    let v = unsafe { CStr::from_ptr((api.version)()) }.to_string_lossy().into_owned();
    if !v.starts_with('5') {
        return Err(format!("Tesseract {v}: version 5 is needed"));
    }
    Ok(api)
}

impl CApi {
    pub fn version(&self) -> String {
        // SAFETY: static NUL-terminated string.
        unsafe { CStr::from_ptr((self.version)()) }.to_string_lossy().into_owned()
    }
}

/// A C string for the API (interior NULs cannot occur in our constant names and values).
pub fn cstr(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}
