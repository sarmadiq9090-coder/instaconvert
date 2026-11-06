//! packaging/msix/AppxManifest.xml agrees with the program.

const M: &str = include_str!("../../../packaging/msix/AppxManifest.xml");

fn attr(tag: &str, name: &str) -> Vec<String> {
    let flat = M.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = Vec::new();
    let mut rest = flat.as_str();
    while let Some(i) = rest.find(&format!("<{tag} ")) {
        let el = &rest[i..];
        let el = &el[..el.find('>').unwrap()];
        if let Some(j) = el.find(&format!(" {name}=\"")) {
            let v = &el[j + name.len() + 3..];
            out.push(v[..v.find('"').unwrap()].to_string());
        }
        rest = &rest[i + 1..];
    }
    out
}

#[test]
fn manifest_agrees_with_the_program() {
    assert_eq!(attr("desktop:StartupTask", "TaskId"), [platform::store::STARTUP_TASK_ID]);
    assert_eq!(attr("desktop:StartupTask", "Enabled"), ["false"], "starting with Windows is off by default");
    assert_eq!(attr("desktop:ExecutionAlias", "Alias"), [platform::store::EXECUTION_ALIAS]);
    assert_eq!(attr("Application", "Executable"), [model::ids::EXE]);
    assert_eq!(attr("com:Class", "Path"), [model::ids::SHELL_DLL]);
    assert_eq!(attr("rescap:Capability", "Name"), ["runFullTrust"], "no other capability");
    assert!(!M.contains("Name=\"internetClient"), "the worker sandbox and the app declare no network capability");
    assert_eq!(attr("TargetDeviceFamily", "MinVersion"), ["10.0.17763.0"]);
    assert_eq!(attr("Identity", "Name"), ["{{IDENTITY_NAME}}"]);
    // Every Explorer verb and "Open with" type is one the converter reads, and vice versa.
    let mut menu: Vec<String> = attr("desktop4:ItemType", "Type").into_iter().map(|t| t.trim_start_matches('.').to_string()).collect();
    menu.sort();
    let mut want: Vec<String> = platform::queue::EXTENSIONS.iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(menu, want);
    assert_eq!(attr("desktop5:ItemType", "Type"), ["Directory"]);
    for e in platform::queue::EXTENSIONS {
        assert!(M.contains(&format!("<uap:FileType>.{e}</uap:FileType>")), "{e}");
    }
    let clsids = attr("desktop4:Verb", "Clsid").into_iter().chain(attr("desktop5:Verb", "Clsid")).chain(attr("com:Class", "Id")).collect::<Vec<_>>();
    assert!(clsids.iter().all(|c| c == &clsids[0]) && clsids.len() == 6, "{clsids:?}");
}

/// `onnxruntime.dll` imports Microsoft's C++ runtime. The package depends on the framework that
/// holds it, the import list names the same DLLs, and the install test requires each of them
/// from that framework inside the sandboxed worker.
#[test]
fn the_package_depends_on_the_vc_runtime_framework() {
    assert_eq!(attr("PackageDependency", "Name"), ["Microsoft.VCLibs.140.00.UWPDesktop"]);
    assert_eq!(attr("PackageDependency", "Publisher"), ["CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US"]);
    assert_eq!(attr("PackageDependency", "MinVersion"), ["14.0.33728.0"], "raise it with max_linker in imports-allowed.json");
    assert!(platform::store::VC_FRAMEWORK_FAMILY.starts_with("Microsoft.VCLibs.140.00.UWPDesktop_"));
    let allowed = include_str!("../../../packaging/msix/imports-allowed.json");
    let install = include_str!("../../../packaging/msix/test-install.ps1");
    for dll in worker::VC_RUNTIME_DLLS {
        assert!(allowed.contains(&format!("\"{dll}\":")), "imports-allowed.json does not name {dll}");
        assert!(install.contains(&format!("ok   worker VC runtime {dll} {}", worker::VcSource::Framework.label())), "test-install.ps1 does not require {dll}");
    }
}

/// Both packages carry the licence texts NOTICES.md names, and those texts are in the repository.
#[test]
fn both_packages_carry_the_licence_texts() {
    let layout = include_str!("../../../packaging/msix/make_layout.py");
    let portable = include_str!("../../../packaging/portable/make.ps1");
    let notices = include_str!("../../../NOTICES.md");
    for name in ["onnxruntime-LICENSE.txt", "ThirdPartyNotices-crates.txt", "OFL-fonts.txt", "OFL-pdf-fonts.txt"] {
        assert!(layout.contains(name), "make_layout.py leaves out {name}");
        assert!(portable.contains(name), "make.ps1 leaves out {name}");
        assert!(notices.contains(&format!("licenses/{name}")), "NOTICES.md does not name {name}");
    }
    for text in [include_str!("../../../packaging/msix/licenses/onnxruntime-LICENSE.txt"), include_str!("../../../packaging/msix/licenses/ThirdPartyNotices-crates.txt")] {
        assert!(!text.trim().is_empty());
    }
    // What is waiting for the owner stays marked so: nothing may describe it as settled.
    assert!(notices.contains("PP-OCR recognition models") && notices.lines().any(|l| l.contains("PP-OCR recognition models") && l.contains("Not settled")));
    assert!(!notices.contains("PP-OCR models (detection"), "NOTICES.md lists a model the package does not carry");
}

/// The files `make_layout.py` puts in `<layout>\\models` are the Windows core pack the program
/// looks for, no more and no less, and test-install.ps1 looks for them in the package.
#[test]
fn the_package_ships_the_core_pack() {
    let layout = include_str!("../../../packaging/msix/make_layout.py");
    let line = layout.lines().find(|l| l.starts_with("MODEL_FILES = (")).unwrap();
    let mut shipped: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
    shipped.sort();
    let mut core: Vec<&str> = models::MANIFEST.iter().filter(|s| s.core && s.os != Some("linux")).map(|s| s.file).collect();
    core.sort();
    assert_eq!(shipped, core);
    let install = include_str!("../../../packaging/msix/test-install.ps1");
    for f in core {
        assert!(install.contains(&format!("models\\{f}")), "test-install.ps1 does not check {f}");
    }
}
