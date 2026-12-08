// SPDX-License-Identifier: GPL-3.0-only
//! Packs the files to install into the installer.
//!
//! `VORTEX_PAYLOAD_DIR` names a folder (vortex-desktop.exe, libmpv-2.dll, uninstall.exe, …);
//! its files are put in a tar archive, compressed with zstd and built into the executable.
//! Without it the payload is empty, and the program is the uninstaller.

use std::{env, fs, path::PathBuf};

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="Vortex.Setup" version="1.0.0.0"/>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <!-- Installs for the current user: never ask for administrator rights. -->
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
        processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#;

fn main() {
    println!("cargo:rerun-if-env-changed=VORTEX_PAYLOAD_DIR");
    println!("cargo:rerun-if-changed=../assets/vortex.ico");
    println!("cargo:rerun-if-changed=../Cargo.toml");

    // The app's version, from the main package.
    let manifest = fs::read_to_string("../Cargo.toml").expect("read ../Cargo.toml");
    let version = manifest
        .lines()
        .find_map(|line| line.strip_prefix("version = \""))
        .and_then(|rest| rest.split('"').next())
        .expect("version in ../Cargo.toml");
    println!("cargo:rustc-env=VORTEX_VERSION={version}");

    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("payload.tar.zst");
    let mut total = 0u64;
    let file = fs::File::create(&out).expect("create the payload");
    let mut encoder = zstd::Encoder::new(file, 19).expect("zstd");
    encoder.long_distance_matching(true).expect("zstd");
    encoder.window_log(27).expect("zstd");
    {
        let mut archive = tar::Builder::new(&mut encoder);
        if let Some(dir) = env::var_os("VORTEX_PAYLOAD_DIR").filter(|dir| !dir.is_empty()) {
            let dir = PathBuf::from(dir);
            println!("cargo:rerun-if-changed={}", dir.display());
            let mut files: Vec<_> = fs::read_dir(&dir)
                .expect("read VORTEX_PAYLOAD_DIR")
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
                .map(|entry| entry.path())
                .collect();
            // Small files first and the app last, so the progress text ends on the big ones.
            files.sort_by_key(|path| fs::metadata(path).map(|meta| meta.len()).unwrap_or(0));
            for path in files {
                println!("cargo:rerun-if-changed={}", path.display());
                total += fs::metadata(&path).unwrap().len();
                let name = path.file_name().unwrap();
                archive
                    .append_path_with_name(&path, name)
                    .expect("add a file to the payload");
            }
            assert!(total > 0, "VORTEX_PAYLOAD_DIR has no files");
        }
        archive.finish().expect("finish the payload");
    }
    encoder.finish().expect("finish the payload");
    println!("cargo:rustc-env=VORTEX_PAYLOAD_SIZE={total}");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("../assets/vortex.ico")
            .set_manifest(MANIFEST)
            .set("ProductName", "Vortex")
            .set(
                "FileDescription",
                if total > 0 {
                    "Vortex Setup"
                } else {
                    "Uninstall Vortex"
                },
            )
            .set("CompanyName", "Vortex")
            .set("LegalCopyright", "GPL-3.0-only");
        resource.compile().expect("compile the Windows resources");
    }
}
