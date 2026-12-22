// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Programmatically generates `ferrite.ico`, a Per-Monitor-V2 High-DPI application manifest,
// and a `VS_VERSION_INFO` Win32 `.rc` resource file, compiling it with the Windows SDK `rc.exe`
// so `Ferrite.exe` ships with a native icon, crisp 4K High-DPI rendering, and file metadata
// on both `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let ico_path = out_dir.join("ferrite.ico");
    let manifest_path = out_dir.join("ferrite.exe.manifest");
    let rc_path = out_dir.join("ferrite.rc");
    let res_path = out_dir.join("ferrite.res");

    if fs::write(&ico_path, generate_ferrite_ico()).is_err() {
        return;
    }
    if fs::write(&manifest_path, WINDOWS_MANIFEST_XML).is_err() {
        return;
    }

    let ico_escaped = ico_path.to_string_lossy().replace('\\', "\\\\");
    let manifest_escaped = manifest_path.to_string_lossy().replace('\\', "\\\\");
    let rc_contents = format!(
        r#"1 ICON "{ico}"
1 24 "{manifest}"

1 VERSIONINFO
FILEVERSION 0,3,0,0
PRODUCTVERSION 0,3,0,0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "James Ng\0"
      VALUE "FileDescription", "Ferrite Universal Media & IPTV Player\0"
      VALUE "FileVersion", "0.3.0\0"
      VALUE "InternalName", "Ferrite\0"
      VALUE "LegalCopyright", "Copyright (c) 2026 James Ng (MITNC-1.0)\0"
      VALUE "OriginalFilename", "Ferrite.exe\0"
      VALUE "ProductName", "Ferrite\0"
      VALUE "ProductVersion", "0.3.0\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#,
        ico = ico_escaped,
        manifest = manifest_escaped
    );

    if fs::write(&rc_path, rc_contents).is_err() {
        return;
    }

    if let Some(rc_bin) = find_windows_rc_exe() {
        let status = Command::new(rc_bin)
            .args(["/nologo", "/fo"])
            .arg(&res_path)
            .arg(&rc_path)
            .status();

        if matches!(status, Ok(s) if s.success()) && res_path.exists() {
            println!("cargo:rustc-link-arg-bins={}", res_path.display());
        } else {
            println!("cargo:warning=rc.exe failed to compile ferrite.rc; continuing without Win32 resources");
        }
    } else {
        println!("cargo:warning=Windows SDK rc.exe not found; continuing without Win32 resources");
    }
}

fn find_windows_rc_exe() -> Option<PathBuf> {
    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = fs::read_dir(kits_bin) {
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("x64").join("rc.exe").exists())
            .collect();
        versions.sort();
        if let Some(best) = versions.pop() {
            return Some(best.join("x64").join("rc.exe"));
        }
    }
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }
    None
}

/// Renders a crisp 64x64 32-bit BGRA `.ico` matching `assets/icon/ferrite.svg`.
fn generate_ferrite_ico() -> Vec<u8> {
    const W: usize = 64;
    const H: usize = 64;
    let mut bgra = vec![0u8; W * H * 4];

    for y in 0..H {
        // DIB rows in ICO are stored bottom-up
        let src_y = H - 1 - y;
        for x in 0..W {
            let idx = (y * W + x) * 4;
            // Rounded square mask (radius 14 inside [3..61])
            if !inside_rounded_rect(x as i32, src_y as i32, 3, 3, 58, 58, 13) {
                continue;
            }
            // Dark slate background (#0B101D)
            let (mut r, mut g, mut b) = (11u8, 16u8, 29u8);

            // Ferrite 'F' glyph in electric blue (#2563EB)
            let in_f_spine = (16..24).contains(&x) && (15..49).contains(&src_y);
            let in_f_top = (16..38).contains(&x) && (15..23).contains(&src_y);
            let in_f_mid = (16..35).contains(&x) && (29..36).contains(&src_y);
            if in_f_spine || in_f_top || in_f_mid {
                r = 37;
                g = 99;
                b = 235;
            }

            // Broadcast play triangle in cyan (#38BDF8)
            if x >= 38 && x <= 51 && (23..=43).contains(&src_y) {
                let half_h = 10 - ((x as i32 - 38) * 10 / 13);
                if (src_y as i32 - 33).abs() <= half_h {
                    r = 56;
                    g = 189;
                    b = 248;
                }
            }

            bgra[idx] = b;
            bgra[idx + 1] = g;
            bgra[idx + 2] = r;
            bgra[idx + 3] = 255;
        }
    }

    let and_mask_row_bytes = ((W + 31) / 32) * 4;
    let and_mask_size = and_mask_row_bytes * H;
    let dib_size = 40 + bgra.len() + and_mask_size;

    let mut ico = Vec::with_capacity(22 + dib_size);
    // ICONDIR (1 image)
    ico.extend_from_slice(&0u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    // ICONDIRENTRY
    ico.push(W as u8);
    ico.push(H as u8);
    ico.push(0);
    ico.push(0);
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&32u16.to_le_bytes());
    ico.extend_from_slice(&(dib_size as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    // BITMAPINFOHEADER (height is doubled in ICO DIB headers for XOR + AND masks)
    ico.extend_from_slice(&40u32.to_le_bytes());
    ico.extend_from_slice(&(W as i32).to_le_bytes());
    ico.extend_from_slice(&((H * 2) as i32).to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&32u16.to_le_bytes());
    ico.extend_from_slice(&0u32.to_le_bytes());
    ico.extend_from_slice(&(bgra.len() as u32).to_le_bytes());
    ico.extend_from_slice(&0i32.to_le_bytes());
    ico.extend_from_slice(&0i32.to_le_bytes());
    ico.extend_from_slice(&0u32.to_le_bytes());
    ico.extend_from_slice(&0u32.to_le_bytes());
    ico.extend_from_slice(&bgra);
    ico.resize(ico.len() + and_mask_size, 0);
    ico
}

fn inside_rounded_rect(px: i32, py: i32, rx: i32, ry: i32, rw: i32, rh: i32, rad: i32) -> bool {
    if px < rx || py < ry || px >= rx + rw || py >= ry + rh {
        return false;
    }
    let cx = px.clamp(rx + rad, rx + rw - 1 - rad);
    let cy = py.clamp(ry + rad, ry + rh - 1 - rad);
    let dx = px - cx;
    let dy = py - cy;
    dx * dx + dy * dy <= rad * rad
}

const WINDOWS_MANIFEST_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <assemblyIdentity version="0.3.0.0" processorArchitecture="*" name="io.ngjames.ferrite" type="win32"/>
  <description>Ferrite IPTV Player</description>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <asmv3:application>
    <asmv3:windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </asmv3:windowsSettings>
  </asmv3:application>
</assembly>
"#;
