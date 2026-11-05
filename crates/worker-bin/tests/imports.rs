//! instaconvert-worker.exe imports no GUI library. USER32/GDI32 (and what pulls
//! them in) fail to initialise inside the AppContainer on a non-interactive
//! window station, killing the worker with STATUS_DLL_INIT_FAILED (0xC0000142).
//! A minimal PE reader lists the import and delay-import tables.

/// DLL names in the import (1) and delay-import (13) directories of a PE32+ file.
pub fn imported_dlls(pe: &[u8]) -> Result<Vec<String>, String> {
    let u16_at = |o: usize| pe.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or("truncated");
    let u32_at = |o: usize| pe.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or("truncated");
    if pe.get(0..2) != Some(b"MZ") {
        return Err("not a PE file".into());
    }
    let nt = u32_at(0x3c)? as usize;
    if pe.get(nt..nt + 4) != Some(b"PE\0\0") {
        return Err("no PE header".into());
    }
    let coff = nt + 4;
    let sections = u16_at(coff + 2)? as usize;
    let opt_size = u16_at(coff + 16)? as usize;
    let opt = coff + 20;
    if u16_at(opt)? != 0x20b {
        return Err("not PE32+".into());
    }
    let dirs = opt + 112;
    let sect = opt + opt_size;
    let rva_to_off = |rva: u32| -> Result<usize, String> {
        for i in 0..sections {
            let s = sect + i * 40;
            let (vsize, va, raw_size, raw) = (u32_at(s + 8)?, u32_at(s + 12)?, u32_at(s + 16)?, u32_at(s + 20)?);
            if rva >= va && rva < va + vsize.max(raw_size) {
                return Ok((rva - va + raw) as usize);
            }
        }
        Err(format!("rva {rva:#x} outside the sections"))
    };
    let cstr = |o: usize| -> Result<String, String> {
        let end = pe[o..].iter().position(|b| *b == 0).ok_or("unterminated name")?;
        Ok(String::from_utf8_lossy(&pe[o..o + end]).into_owned())
    };
    let mut out = Vec::new();
    // (directory index, descriptor size, offset of the name RVA in a descriptor)
    for (dir, size, name_at) in [(1usize, 20usize, 12usize), (13, 32, 4)] {
        let rva = u32_at(dirs + dir * 8)?;
        if rva == 0 {
            continue;
        }
        let mut d = rva_to_off(rva)?;
        loop {
            let name = u32_at(d + name_at)?;
            if name == 0 {
                break;
            }
            out.push(cstr(rva_to_off(name)?)?);
            d += size;
        }
    }
    Ok(out)
}

#[cfg(windows)]
#[test]
fn the_worker_imports_no_gui_library() {
    let pe = std::fs::read(env!("CARGO_BIN_EXE_instaconvert-worker")).unwrap();
    let dlls = imported_dlls(&pe).unwrap();
    assert!(dlls.iter().any(|d| d.eq_ignore_ascii_case("kernel32.dll")), "{dlls:?}");
    for gui in ["user32.dll", "gdi32.dll", "comctl32.dll", "uxtheme.dll", "dwmapi.dll", "shell32.dll", "ole32.dll", "webview2loader.dll"] {
        assert!(!dlls.iter().any(|d| d.eq_ignore_ascii_case(gui)), "the worker imports {gui}: {dlls:?}");
    }
}

/// The reader itself, on a tiny synthetic PE32+ image with one import (runs everywhere).
#[test]
fn the_pe_reader_finds_imports() {
    let mut pe = vec![0u8; 0x400];
    pe[0..2].copy_from_slice(b"MZ");
    pe[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    pe[0x80..0x84].copy_from_slice(b"PE\0\0");
    let coff = 0x84;
    pe[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes()); // one section
    pe[coff + 16..coff + 18].copy_from_slice(&240u16.to_le_bytes()); // optional header size
    let opt = coff + 20;
    pe[opt..opt + 2].copy_from_slice(&0x20bu16.to_le_bytes());
    let dirs = opt + 112;
    pe[dirs + 8..dirs + 12].copy_from_slice(&0x1000u32.to_le_bytes()); // import dir RVA
    let sect = opt + 240;
    pe[sect + 8..sect + 12].copy_from_slice(&0x200u32.to_le_bytes()); // virtual size
    pe[sect + 12..sect + 16].copy_from_slice(&0x1000u32.to_le_bytes()); // VA
    pe[sect + 16..sect + 20].copy_from_slice(&0x200u32.to_le_bytes()); // raw size
    pe[sect + 20..sect + 24].copy_from_slice(&0x200u32.to_le_bytes()); // raw offset
    // descriptor at file 0x200 (RVA 0x1000): name RVA 0x1100 -> file 0x300
    pe[0x200 + 12..0x200 + 16].copy_from_slice(&0x1100u32.to_le_bytes());
    pe[0x300..0x30d].copy_from_slice(b"KERNEL32.dll\0");
    assert_eq!(imported_dlls(&pe).unwrap(), ["KERNEL32.dll"]);
    assert!(imported_dlls(b"not a pe").is_err());
}
