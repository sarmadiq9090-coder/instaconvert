//! The COM objects: a class factory and the `IExplorerCommand`.

#![allow(non_snake_case)]

use std::ffi::c_void;
use std::path::PathBuf;

use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_NOTIMPL, E_POINTER, HMODULE, S_FALSE, S_OK};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx, IClassFactory, IClassFactory_Impl};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
};
use windows::Win32::UI::Shell::{
    ECF_DEFAULT, ECS_ENABLED, IEnumExplorerCommand, IExplorerCommand, IExplorerCommand_Impl, IShellItemArray, SHStrDupW, SIGDN_FILESYSPATH,
};
use windows::core::{BOOL, GUID, HRESULT, IUnknown, Interface, PCWSTR, PWSTR, Ref, Result, implement};

pub const CLSID: GUID = GUID::from_u128(0x44161e1d_bd2a_4125_92bc_4c063adc9ddb);
const CANONICAL: GUID = GUID::from_u128(0x2e3c0f94_c9e2_4963_8efa_9ed26143f3dd);

fn dup(s: &str) -> Result<PWSTR> {
    let w: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { SHStrDupW(PCWSTR(w.as_ptr())) }
}

/// This DLL's folder (the package folder, where instaconvert.exe is).
fn dll_dir() -> Option<PathBuf> {
    unsafe {
        let mut m = HMODULE::default();
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(dll_dir as *const () as *const u16),
            &mut m,
        )
        .ok()?;
        let mut buf = [0u16; 1024];
        let n = GetModuleFileNameW(Some(m), &mut buf) as usize;
        PathBuf::from(String::from_utf16_lossy(&buf[..n])).parent().map(PathBuf::from)
    }
}

fn exe() -> Option<PathBuf> {
    dll_dir().map(|d| d.join(model::ids::EXE))
}

/// The selection as file-system paths (items without one, e.g. Control Panel, are skipped).
pub fn selection_paths(items: &IShellItemArray) -> Result<Vec<String>> {
    let mut out = Vec::new();
    unsafe {
        for i in 0..items.GetCount()? {
            let item = items.GetItemAt(i)?;
            if let Ok(p) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                out.push(p.to_string().unwrap_or_default());
                CoTaskMemFree(Some(p.0 as *const c_void));
            }
        }
    }
    out.retain(|p| !p.is_empty());
    Ok(out)
}

#[cfg(test)]
pub(crate) static LAUNCHED: std::sync::Mutex<Vec<Vec<String>>> = std::sync::Mutex::new(Vec::new());

fn launch(paths: &[String]) -> Result<()> {
    for batch in crate::batches(paths) {
        #[cfg(test)]
        {
            LAUNCHED.lock().unwrap().push(batch);
            continue;
        }
        #[cfg(not(test))]
        {
            let exe = exe().ok_or_else(|| windows::core::Error::from(E_POINTER))?;
            std::process::Command::new(exe)
                .arg("--open")
                .args(&batch)
                .spawn()
                .map_err(|e| windows::core::Error::new(HRESULT::from_win32(e.raw_os_error().unwrap_or(0) as u32), e.to_string()))?;
        }
    }
    Ok(())
}

#[implement(IExplorerCommand)]
pub struct Command;

impl IExplorerCommand_Impl for Command_Impl {
    fn GetTitle(&self, _items: Ref<IShellItemArray>) -> Result<PWSTR> {
        let arabic = unsafe { GetUserDefaultUILanguage() } & 0x3ff == 0x01;
        dup(&crate::title(arabic))
    }

    fn GetIcon(&self, _items: Ref<IShellItemArray>) -> Result<PWSTR> {
        let exe = exe().ok_or_else(|| windows::core::Error::from(E_NOTIMPL))?;
        dup(&format!("{},0", exe.display()))
    }

    fn GetToolTip(&self, _items: Ref<IShellItemArray>) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }

    fn GetCanonicalName(&self) -> Result<GUID> {
        Ok(CANONICAL)
    }

    fn GetState(&self, _items: Ref<IShellItemArray>, _slow: BOOL) -> Result<u32> {
        // The manifest registers the verb only for supported types and folders.
        Ok(ECS_ENABLED.0 as u32)
    }

    fn Invoke(&self, items: Ref<IShellItemArray>, _ctx: Ref<IBindCtx>) -> Result<()> {
        let items = items.ok()?;
        let paths = selection_paths(items)?;
        if paths.is_empty() {
            return Ok(());
        }
        launch(&paths)
    }

    fn GetFlags(&self) -> Result<u32> {
        Ok(ECF_DEFAULT.0 as u32)
    }

    fn EnumSubCommands(&self) -> Result<IEnumExplorerCommand> {
        Err(E_NOTIMPL.into())
    }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, iid: *const GUID, object: *mut *mut c_void) -> Result<()> {
        if object.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *object = std::ptr::null_mut() };
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let cmd: IExplorerCommand = Command.into();
        unsafe { cmd.query(iid, object).ok() }
    }

    fn LockServer(&self, _lock: BOOL) -> Result<()> {
        Ok(())
    }
}

/// COM entry point.
///
/// # Safety
/// Called by COM with valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(clsid: *const GUID, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if clsid.is_null() || iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    unsafe { *out = std::ptr::null_mut() };
    if unsafe { *clsid } != CLSID {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let f: IClassFactory = Factory.into();
    unsafe { f.query(iid, out) }
}

/// COM entry point: stay loaded (the surrogate decides its own lifetime).
#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}

#[allow(dead_code)]
const _: HRESULT = S_OK;

#[cfg(test)]
mod tests {
    //! The harness: create the verb through DllGetClassObject like COM does,
    //! and call IExplorerCommand directly with a real IShellItemArray.
    use super::*;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SHCreateShellItemArrayFromShellItem};
    use windows::core::HSTRING;

    fn command() -> IExplorerCommand {
        let mut f: *mut c_void = std::ptr::null_mut();
        let hr = unsafe { DllGetClassObject(&CLSID, &IClassFactory::IID, &mut f) };
        assert_eq!(hr, S_OK);
        let factory = unsafe { IClassFactory::from_raw(f) };
        unsafe { factory.CreateInstance::<Option<&IUnknown>, IExplorerCommand>(None) }.unwrap()
    }

    #[test]
    fn invoke_hands_the_selection_to_the_exe() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        // Another CLSID is refused.
        let mut f: *mut c_void = std::ptr::null_mut();
        assert_eq!(unsafe { DllGetClassObject(&CANONICAL, &IClassFactory::IID, &mut f) }, CLASS_E_CLASSNOTAVAILABLE);

        let cmd = command();
        let dir = std::env::temp_dir().join(format!("ic-shell-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("كشف حساب.pdf");
        std::fs::write(&file, b"%PDF-1.7 synthetic").unwrap();
        let item: IShellItem = unsafe { SHCreateItemFromParsingName(&HSTRING::from(file.as_os_str()), None) }.unwrap();
        let arr: IShellItemArray = unsafe { SHCreateShellItemArrayFromShellItem(&item) }.unwrap();

        let title = unsafe { cmd.GetTitle(&arr) }.unwrap();
        let t = unsafe { title.to_string() }.unwrap();
        unsafe { CoTaskMemFree(Some(title.0 as *const c_void)) };
        assert!(t.contains(model::APP_NAME), "{t}");
        assert_eq!(unsafe { cmd.GetState(&arr, false) }.unwrap(), ECS_ENABLED.0 as u32);
        assert_eq!(unsafe { cmd.GetCanonicalName() }.unwrap(), CANONICAL);

        unsafe { cmd.Invoke(&arr, None) }.unwrap();
        let launched = LAUNCHED.lock().unwrap().clone();
        assert_eq!(launched.len(), 1);
        // Canonical: the runner's %TEMP% may be an 8.3 path, and the shell hands back the long one.
        let same = |a: &str, b: &std::path::Path| std::fs::canonicalize(a).unwrap() == std::fs::canonicalize(b).unwrap();
        assert!(same(&launched[0][0], &file), "{:?}", launched[0][0]);

        // A folder (batch) works the same way.
        let folder: IShellItem = unsafe { SHCreateItemFromParsingName(&HSTRING::from(dir.as_os_str()), None) }.unwrap();
        let arr: IShellItemArray = unsafe { SHCreateShellItemArrayFromShellItem(&folder) }.unwrap();
        unsafe { cmd.Invoke(&arr, None) }.unwrap();
        assert!(same(&LAUNCHED.lock().unwrap()[1][0], &dir));
    }
}
