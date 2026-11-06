//! Microsoft Store (MSIX) mode. From InstaFind's `store.rs`.
//!
//! The Store build (`--features store`, no updater compiled in) runs inside
//! the `packaging/msix/` package. Packaged, Windows gives the process a
//! package identity (`GetCurrentPackageFullName` succeeds), and:
//!
//! - **Updates** come from the Store. The self-updater is not compiled into
//!   that build, and [`crate::update`] also refuses whenever [`is_packaged`].
//! - **Data** lives in the package's `LocalCache`:
//!   `%LOCALAPPDATA%\Packages\<family>\LocalCache\Local\InstaConvert`
//!   ([`data_dir`]); Windows deletes it on uninstall and keeps it on upgrade.
//!   We use that real path (not the redirected `%LOCALAPPDATA%\InstaConvert`)
//!   so the worker's ACL grants land on real files.
//! - **Starting with Windows** is the package's StartupTask
//!   ([`STARTUP_TASK_ID`], `Enabled="false"` in the manifest): OFF until the
//!   user turns it on; never turned on behind the user's back.
//! - **Explorer menu**: `desktop4:FileExplorerContextMenus` → the packaged COM
//!   server `instaconvert-shell.dll` (`packaging/shell-ext`).

/// `TaskId` of the `windows.startupTask` extension (a test checks the manifest agrees).
pub const STARTUP_TASK_ID: &str = model::ids::STARTUP_TASK;
/// The command the package adds to `PATH` (`windows.appExecutionAlias`).
pub const EXECUTION_ALIAS: &str = "instaconvert.exe";
/// `ActivationKind.StartupTask`.
pub const ACTIVATION_KIND_STARTUP_TASK: i32 = 1020;

const ERROR_SUCCESS: i32 = 0;
const ERROR_INSUFFICIENT_BUFFER: i32 = 122;

pub fn packaged_from_status(status: i32) -> bool {
    status == ERROR_SUCCESS || status == ERROR_INSUFFICIENT_BUFFER
}

/// `Name_Version_Arch_ResourceId_PublisherId` → `Name_PublisherId`.
pub fn family_from_full_name(full: &str) -> Option<String> {
    let parts: Vec<&str> = full.split('_').collect();
    match parts.as_slice() {
        [name, _v, _arch, _res, publisher] if !name.is_empty() && !publisher.is_empty() => Some(format!("{name}_{publisher}")),
        _ => None,
    }
}

/// The package family of Microsoft's C++ runtime for packaged desktop apps
/// (`PackageDependency` in `packaging/msix/AppxManifest.xml`).
pub const VC_FRAMEWORK_FAMILY: &str = "Microsoft.VCLibs.140.00.UWPDesktop_8wekyb3d8bbwe";

/// The newest of `full_names` (`Name_Version_Arch_ResourceId_PublisherId`) for CPU `arch`.
pub fn newest_package<'a>(full_names: &[&'a str], arch: &str) -> Option<&'a str> {
    let version = |full: &str| -> Option<Vec<u32>> {
        let parts: Vec<&str> = full.split('_').collect();
        let [_, v, a, _, _] = parts.as_slice() else { return None };
        if !a.eq_ignore_ascii_case(arch) {
            return None;
        }
        v.split('.').map(|n| n.parse().ok()).collect()
    };
    full_names.iter().filter_map(|f| Some((version(f)?, *f))).max_by(|a, b| a.0.cmp(&b.0)).map(|(_, f)| f)
}

/// The folder of the newest C++ runtime framework package installed for this user, for this CPU.
pub fn vc_framework_dir() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily};
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else if cfg!(target_arch = "x86") {
            "x86"
        } else {
            "x64"
        };
        let family: Vec<u16> = VC_FRAMEWORK_FAMILY.encode_utf16().chain(std::iter::once(0)).collect();
        let (mut count, mut len) = (0u32, 0u32);
        // SAFETY: the lengths are asked for first, and the buffers then have what was asked for.
        unsafe {
            let first = GetPackagesByPackageFamily(family.as_ptr(), &mut count, std::ptr::null_mut(), &mut len, std::ptr::null_mut()) as i32;
            if !packaged_from_status(first) || count == 0 {
                return None;
            }
            let mut names = vec![std::ptr::null_mut::<u16>(); count as usize];
            let mut buf = vec![0u16; len as usize];
            if GetPackagesByPackageFamily(family.as_ptr(), &mut count, names.as_mut_ptr(), &mut len, buf.as_mut_ptr()) as i32 != ERROR_SUCCESS {
                return None;
            }
            let owned: Vec<String> = buf.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect();
            let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
            let full: Vec<u16> = newest_package(&refs, arch)?.encode_utf16().chain(std::iter::once(0)).collect();
            let mut n = 0u32;
            if !packaged_from_status(GetPackagePathByFullName(full.as_ptr(), &mut n, std::ptr::null_mut()) as i32) {
                return None;
            }
            let mut path = vec![0u16; n as usize];
            if GetPackagePathByFullName(full.as_ptr(), &mut n, path.as_mut_ptr()) as i32 != ERROR_SUCCESS {
                return None;
            }
            path.truncate(path.iter().position(|c| *c == 0).unwrap_or(path.len()));
            Some(String::from_utf16_lossy(&path).into())
        }
    }
    #[cfg(not(windows))]
    None
}

/// The package's private data folder for `family`.
pub fn virtualized_data_dir(local_app_data: &str, family: &str) -> String {
    format!("{}\\Packages\\{family}\\LocalCache\\Local\\{}", local_app_data.trim_end_matches(['\\', '/']), model::ids::DATA_DIR)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum StartupState {
    Disabled,
    DisabledByUser,
    Enabled,
    DisabledByPolicy,
    EnabledByPolicy,
}

impl StartupState {
    pub fn from_raw(v: i32) -> Option<Self> {
        Some(match v {
            0 => Self::Disabled,
            1 => Self::DisabledByUser,
            2 => Self::Enabled,
            3 => Self::DisabledByPolicy,
            4 => Self::EnabledByPolicy,
            _ => return None,
        })
    }
    pub fn is_on(self) -> bool {
        matches!(self, Self::Enabled | Self::EnabledByPolicy)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupAction {
    Nothing,
    RequestEnable,
    Disable,
    /// The user (Settings / Task Manager) or a policy decides.
    Refused,
}

pub fn startup_action(state: StartupState, on: bool) -> StartupAction {
    use StartupState::*;
    match (state, on) {
        (Enabled | EnabledByPolicy, true) | (Disabled | DisabledByUser | DisabledByPolicy, false) => StartupAction::Nothing,
        (Disabled, true) => StartupAction::RequestEnable,
        (Enabled, false) => StartupAction::Disable,
        (DisabledByUser | DisabledByPolicy, true) | (EnabledByPolicy, false) => StartupAction::Refused,
    }
}

/// The package full name, `None` for the portable program. Asked once.
pub fn package_full_name() -> Option<&'static str> {
    #[cfg(windows)]
    {
        use std::sync::OnceLock;
        static NAME: OnceLock<Option<String>> = OnceLock::new();
        NAME.get_or_init(|| unsafe {
            use windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
            let mut len = 0u32;
            if !packaged_from_status(GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) as i32) {
                return None;
            }
            let mut buf = vec![0u16; len.max(1) as usize];
            if GetCurrentPackageFullName(&mut len, buf.as_mut_ptr()) as i32 != ERROR_SUCCESS {
                return Some(String::new());
            }
            buf.truncate(buf.iter().position(|&c| c == 0).unwrap_or(buf.len()));
            Some(String::from_utf16_lossy(&buf))
        })
        .as_deref()
    }
    #[cfg(not(windows))]
    None
}

pub fn is_packaged() -> bool {
    package_full_name().is_some()
}

/// The package data folder when packaged.
pub fn data_dir() -> Option<std::path::PathBuf> {
    let family = family_from_full_name(package_full_name()?)?;
    let local = std::env::var("LOCALAPPDATA").ok()?;
    Some(virtualized_data_dir(&local, &family).into())
}

/// Whether this binary was built for the Store (no updater compiled in).
pub const STORE_BUILD: bool = !cfg!(feature = "updater");

#[cfg(windows)]
mod win {
    use super::*;
    use std::sync::OnceLock;
    use windows::ApplicationModel::{AppInstance, StartupTask};
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
    use windows::core::HSTRING;

    /// Run a WinRT call on a fresh MTA thread. The MTA is kept alive for the
    /// whole process (`CoIncrementMTAUsage`, once): otherwise it is torn down
    /// when such a thread exits and the next call uses a dead apartment's
    /// cached factory (an access violation in combase.dll, seen in InstaFind CI).
    fn on_mta<T: Send + 'static>(f: impl FnOnce() -> windows::core::Result<T> + Send + 'static) -> Result<T, String> {
        static MTA: OnceLock<()> = OnceLock::new();
        MTA.get_or_init(|| {
            // SAFETY: an out-parameter; the cookie is never released.
            let _ = unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() };
        });
        std::thread::spawn(move || {
            let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
            f().map_err(|e| e.message().to_string())
        })
        .join()
        .unwrap_or_else(|_| Err("the startup task call panicked".into()))
    }

    fn task() -> windows::core::Result<StartupTask> {
        StartupTask::GetAsync(&HSTRING::from(STARTUP_TASK_ID))?.join()
    }

    pub fn startup_state() -> Option<StartupState> {
        if !is_packaged() {
            return None;
        }
        on_mta(|| task()?.State()).ok().and_then(|s| StartupState::from_raw(s.0))
    }

    pub fn set_startup(on: bool) -> Result<StartupState, String> {
        let state = startup_state().ok_or("the startup task is not available")?;
        match startup_action(state, on) {
            StartupAction::Nothing => Ok(state),
            StartupAction::Refused => Err("refused".into()),
            StartupAction::RequestEnable => {
                let raw = on_mta(|| task()?.RequestEnableAsync()?.join())?.0;
                StartupState::from_raw(raw).ok_or_else(|| "unknown startup task state".into())
            }
            StartupAction::Disable => {
                on_mta(|| task()?.Disable())?;
                startup_state().ok_or_else(|| "the startup task is not available".into())
            }
        }
    }

    pub fn launched_by_startup_task() -> bool {
        static AT: OnceLock<bool> = OnceLock::new();
        *AT.get_or_init(|| is_packaged() && on_mta(|| AppInstance::GetActivatedEventArgs()?.Kind()).is_ok_and(|k| k.0 == ACTIVATION_KIND_STARTUP_TASK))
    }
}

#[cfg(windows)]
pub use win::{launched_by_startup_task, set_startup, startup_state};

#[cfg(not(windows))]
pub fn startup_state() -> Option<StartupState> {
    None
}
#[cfg(not(windows))]
pub fn set_startup(_on: bool) -> Result<StartupState, String> {
    Err("the startup task is not available".into())
}
#[cfg(not(windows))]
pub fn launched_by_startup_task() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_framework_for_this_cpu() {
        let names = [
            "Microsoft.VCLibs.140.00.UWPDesktop_14.0.33728.0_x86__8wekyb3d8bbwe",
            "Microsoft.VCLibs.140.00.UWPDesktop_14.0.9000.0_x64__8wekyb3d8bbwe",
            "Microsoft.VCLibs.140.00.UWPDesktop_14.0.33728.0_x64__8wekyb3d8bbwe",
            "not a package name",
        ];
        // By number: 33728 is newer than 9000, as text it would not be.
        assert_eq!(newest_package(&names, "x64"), Some(names[2]));
        assert_eq!(newest_package(&names, "x86"), Some(names[0]));
        assert_eq!(newest_package(&names, "arm64"), None);
    }

    #[test]
    fn package_names_and_data_folder() {
        assert!(packaged_from_status(122) && packaged_from_status(0) && !packaged_from_status(15700) && !packaged_from_status(87));
        let full = "FastKiwi.InstaConvert_0.1.0.0_x64__8wekyb3d8bbwe";
        assert_eq!(family_from_full_name(full).as_deref(), Some("FastKiwi.InstaConvert_8wekyb3d8bbwe"));
        for bad in ["", "a_b_c_d", "a_b_c_d_e_f", "_1_x64__p", "n_1_x64__"] {
            assert_eq!(family_from_full_name(bad), None, "{bad}");
        }
        assert_eq!(virtualized_data_dir(r"C:\Users\س\AppData\Local\", "F_p"), r"C:\Users\س\AppData\Local\Packages\F_p\LocalCache\Local\InstaConvert");
        assert!(!is_packaged() || cfg!(windows));
    }

    #[test]
    fn startup_respects_the_user() {
        use StartupAction::*;
        use StartupState::*;
        assert_eq!(startup_action(Disabled, true), RequestEnable);
        assert_eq!(startup_action(Enabled, false), Disable);
        assert_eq!(startup_action(DisabledByUser, true), Refused);
        assert_eq!(startup_action(DisabledByPolicy, true), Refused);
        assert_eq!(startup_action(EnabledByPolicy, false), Refused);
        assert_eq!(startup_action(Disabled, false), Nothing);
        for i in 0..5 {
            assert!(StartupState::from_raw(i).is_some());
        }
        assert!(StartupState::from_raw(5).is_none());
    }
}
