// SPDX-License-Identifier: GPL-3.0-only
//! Gives the Windows executable the Vortex icon and file details, so Explorer, shortcuts and the
//! taskbar show it.

fn main() {
    println!("cargo:rerun-if-changed=assets/vortex.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("assets/vortex.ico")
            .set("ProductName", "Vortex")
            .set("FileDescription", "Vortex")
            .set("CompanyName", "Vortex")
            .set("LegalCopyright", "GPL-3.0-only");
        resource.compile().expect("compile the Windows resources");
    }
}
