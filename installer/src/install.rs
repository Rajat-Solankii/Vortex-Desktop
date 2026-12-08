// SPDX-License-Identifier: GPL-3.0-only
//! What the installer does: unpack the payload, add shortcuts and the Apps & features entry,
//! and take it all away again when uninstalling. Everything is per user, so no administrator
//! rights are needed.

use std::{
    ffi::OsStr,
    fs, io,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use winreg::{RegKey, enums::HKEY_CURRENT_USER};

/// The compressed files to install; empty in the uninstaller.
pub static PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.tar.zst"));
/// The size of the payload's files once unpacked.
pub const PAYLOAD_SIZE: u64 = parse(env!("VORTEX_PAYLOAD_SIZE"));
pub const VERSION: &str = env!("VORTEX_VERSION");

pub const APP_EXE: &str = "vortex-desktop.exe";
pub const UNINSTALLER: &str = "uninstall.exe";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Vortex";
/// The Inno Setup installer that came before this one.
const OLD_UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{CFD8E14F-C40A-41D5-8B27-11140F8D5B34}_is1";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// The app's data folder name under %APPDATA% (its eframe app id).
const DATA_FOLDER: &str = "me.watchvortex.desktop";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const fn parse(text: &str) -> u64 {
    let bytes = text.as_bytes();
    let mut value = 0;
    let mut index = 0;
    while index < bytes.len() {
        value = value * 10 + (bytes[index] - b'0') as u64;
        index += 1;
    }
    value
}

/// Choices made on the first screen.
#[derive(Clone, Debug)]
pub struct Options {
    pub dir: PathBuf,
    pub desktop: bool,
    pub start_menu: bool,
    pub at_login: bool,
}

/// Shared with the window while a job runs.
#[derive(Default)]
pub struct Progress {
    pub fraction: f32,
    pub step: String,
    pub result: Option<Result<(), String>>,
}

pub type Shared = Arc<Mutex<Progress>>;

fn report(progress: &Shared, fraction: f32, step: impl Into<String>) {
    let mut progress = progress.lock().unwrap();
    progress.fraction = fraction;
    progress.step = step.into();
}

/// Where Vortex is installed, if it is.
pub fn installed_dir() -> Option<PathBuf> {
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(UNINSTALL_KEY)
        .ok()?;
    let dir: String = key.get_value("InstallLocation").ok()?;
    let dir = PathBuf::from(dir);
    dir.join(APP_EXE).exists().then_some(dir)
}

pub fn installed_version() -> Option<String> {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(UNINSTALL_KEY)
        .ok()?
        .get_value("DisplayVersion")
        .ok()
}

pub fn default_dir() -> PathBuf {
    // For testing: install somewhere else without touching a real install.
    if let Some(dir) = std::env::var_os("VORTEX_SETUP_DIR").filter(|dir| !dir.is_empty()) {
        return PathBuf::from(dir);
    }
    installed_dir().unwrap_or_else(|| {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public"))
            .join("Programs")
            .join("Vortex")
    })
}

fn start_menu_link() -> Option<PathBuf> {
    Some(
        dirs::data_dir()?
            .join(r"Microsoft\Windows\Start Menu\Programs")
            .join("Vortex.lnk"),
    )
}

fn desktop_link() -> Option<PathBuf> {
    Some(dirs::desktop_dir()?.join("Vortex.lnk"))
}

pub fn has_desktop_link() -> bool {
    desktop_link().is_some_and(|link| link.exists())
}

pub fn has_start_menu_link() -> bool {
    start_menu_link().is_some_and(|link| link.exists())
}

pub fn starts_at_login() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .and_then(|key| key.get_value::<String, _>("Vortex"))
        .is_ok()
}

/// Bytes free on the drive that holds `path` (or its nearest existing parent).
pub fn free_space(path: &Path) -> Option<u64> {
    let mut existing = path;
    while !existing.exists() {
        existing = existing.parent()?;
    }
    let wide: Vec<u16> = existing
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free = 0u64;
    // SAFETY: `wide` is a NUL-terminated path and `free` outlives the call.
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

/// Whether Vortex is running from `dir`: Windows won't let a running program be replaced.
pub fn app_running(dir: &Path) -> bool {
    let exe = dir.join(APP_EXE);
    exe.exists() && running_exes().iter().any(|path| same_path(path, &exe))
}

/// The full paths of running `vortex-desktop.exe` processes.
fn running_exes() -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
    };
    let mut found = Vec::new();
    // SAFETY: plain Win32 calls; every handle opened here is closed here, and the buffers
    // outlive the calls that fill them.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            let length = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&entry.szExeFile[..length]);
            if name.eq_ignore_ascii_case(APP_EXE) {
                let process =
                    OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID);
                if !process.is_null() {
                    let mut buffer = [0u16; 1024];
                    let mut size = buffer.len() as u32;
                    if QueryFullProcessImageNameW(
                        process,
                        PROCESS_NAME_WIN32,
                        buffer.as_mut_ptr(),
                        &mut size,
                    ) != 0
                    {
                        found.push(PathBuf::from(std::ffi::OsString::from_wide(
                            &buffer[..size as usize],
                        )));
                    }
                    CloseHandle(process);
                }
            }
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    found
}

/// Asks the running app to close, the way its close button does, so it saves first.
pub fn close_app(dir: &Path) {
    let _ = Command::new("taskkill")
        .args(["/IM", APP_EXE])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    let deadline = Instant::now() + Duration::from_secs(6);
    while app_running(dir) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(150));
    }
}

pub fn launch(dir: &Path) {
    let _ = Command::new(dir.join(APP_EXE)).current_dir(dir).spawn();
}

fn shortcut(link: &Path, dir: &Path) -> io::Result<()> {
    let target = dir.join(APP_EXE);
    let mut shell = mslnk::ShellLink::new(&target).map_err(io::Error::other)?;
    shell.set_working_dir(Some(dir.display().to_string()));
    shell.set_icon_location(Some(target.display().to_string()));
    shell.set_name(Some("Watch movies and shows".to_owned()));
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent)?;
    }
    shell.create_lnk(link).map_err(io::Error::other)
}

fn set_link(link: Option<PathBuf>, wanted: bool, dir: &Path) -> io::Result<()> {
    let Some(link) = link else { return Ok(()) };
    if wanted {
        shortcut(&link, dir)
    } else {
        match fs::remove_file(&link) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

fn quoted(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

fn folder_size(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|entry| entry.metadata().ok())
                .filter(|meta| meta.is_file())
                .map(|meta| meta.len())
                .sum()
        })
        .unwrap_or(0)
}

/// Takes away what the earlier Inno Setup installer registered, so Apps & features lists
/// Vortex once.
fn remove_old_installer(dir: &Path) {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let same_folder = user
        .open_subkey(OLD_UNINSTALL_KEY)
        .and_then(|key| key.get_value::<String, _>("InstallLocation"))
        .is_ok_and(|old| same_path(Path::new(&old), dir));
    if !same_folder {
        return;
    }
    let _ = user.delete_subkey_all(OLD_UNINSTALL_KEY);
    for name in ["unins000.exe", "unins000.dat"] {
        let _ = fs::remove_file(dir.join(name));
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    let normal = |path: &Path| {
        path.display()
            .to_string()
            .trim_end_matches(['\\', '/'])
            .to_lowercase()
    };
    normal(a) == normal(b)
}

pub fn install(options: &Options, progress: &Shared) -> Result<(), String> {
    let dir = &options.dir;
    fs::create_dir_all(dir)
        .map_err(|error| format!("Couldn't create {}: {error}", dir.display()))?;

    report(progress, 0.0, "Preparing");
    let decoder = zstd::Decoder::with_buffer(PAYLOAD).map_err(|error| error.to_string())?;
    let mut archive = tar::Archive::new(decoder);
    let total = (PAYLOAD_SIZE as f64).max(1.0);
    let mut written = 0u64;
    let entries = archive.entries().map_err(|error| error.to_string())?;
    for entry in entries {
        let mut entry = entry.map_err(|error| error.to_string())?;
        let name = entry
            .path()
            .map_err(|error| error.to_string())?
            .file_name()
            .map(OsStr::to_owned)
            .ok_or("The installer is damaged. Download it again.")?;
        let label = format!("Copying {}", name.to_string_lossy());
        let target = dir.join(&name);
        let partial = dir.join(format!("{}.partial", name.to_string_lossy()));
        let mut file = fs::File::create(&partial)
            .map_err(|error| format!("Couldn't write {}: {error}", partial.display()))?;
        let mut buffer = vec![0u8; 1 << 20];
        loop {
            let read =
                io::Read::read(&mut entry, &mut buffer).map_err(|error| error.to_string())?;
            if read == 0 {
                break;
            }
            io::Write::write_all(&mut file, &buffer[..read])
                .map_err(|error| format!("Couldn't write {}: {error}", partial.display()))?;
            written += read as u64;
            report(progress, (written as f64 / total * 0.92) as f32, &label);
        }
        drop(file);
        // Antivirus may hold a file it is scanning for a moment: retry briefly.
        let mut attempt = 0;
        let renamed = loop {
            match fs::rename(&partial, &target) {
                Err(error)
                    if attempt < 12 && matches!(error.raw_os_error(), Some(5) | Some(32)) =>
                {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(250));
                }
                result => break result,
            }
        };
        renamed.map_err(|error| {
            let _ = fs::remove_file(&partial);
            if error.raw_os_error() == Some(5) || error.raw_os_error() == Some(32) {
                "Vortex is still open. Close it and try again.".to_owned()
            } else {
                format!("Couldn't replace {}: {error}", target.display())
            }
        })?;
    }

    report(progress, 0.94, "Adding shortcuts");
    remove_old_installer(dir);
    set_link(start_menu_link(), options.start_menu, dir)
        .map_err(|error| format!("Couldn't add the Start menu shortcut: {error}"))?;
    set_link(desktop_link(), options.desktop, dir)
        .map_err(|error| format!("Couldn't add the desktop shortcut: {error}"))?;

    report(progress, 0.97, "Registering Vortex");
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let app = dir.join(APP_EXE);
    let (run, _) = user
        .create_subkey(RUN_KEY)
        .map_err(|error| error.to_string())?;
    if options.at_login {
        run.set_value("Vortex", &quoted(&app))
            .map_err(|error| error.to_string())?;
    } else {
        let _ = run.delete_value("Vortex");
    }
    let (key, _) = user
        .create_subkey(UNINSTALL_KEY)
        .map_err(|error| error.to_string())?;
    let uninstaller = dir.join(UNINSTALLER);
    let values: [(&str, String); 7] = [
        ("DisplayName", "Vortex".to_owned()),
        ("DisplayVersion", VERSION.to_owned()),
        ("Publisher", "Vortex".to_owned()),
        ("DisplayIcon", format!("{},0", app.display())),
        ("InstallLocation", dir.display().to_string()),
        ("UninstallString", quoted(&uninstaller)),
        (
            "QuietUninstallString",
            format!("{} --quiet", quoted(&uninstaller)),
        ),
    ];
    for (name, value) in values {
        key.set_value(name, &value)
            .map_err(|error| error.to_string())?;
    }
    for (name, value) in [
        ("NoModify", 1u32),
        ("NoRepair", 1),
        ("EstimatedSize", (folder_size(dir) / 1024) as u32),
    ] {
        key.set_value(name, &value)
            .map_err(|error| error.to_string())?;
    }
    report(progress, 1.0, "Done");
    Ok(())
}

/// Removes Vortex. The uninstaller can't delete itself while it runs, so a hidden `cmd`
/// removes the folder a moment after it exits.
pub fn uninstall(dir: &Path, remove_data: bool, progress: &Shared) -> Result<(), String> {
    report(progress, 0.1, "Removing shortcuts");
    let _ = set_link(start_menu_link(), false, dir);
    let _ = set_link(desktop_link(), false, dir);
    let user = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(run) = user.open_subkey_with_flags(RUN_KEY, winreg::enums::KEY_SET_VALUE) {
        let _ = run.delete_value("Vortex");
    }

    report(progress, 0.3, "Removing Vortex");
    let me = std::env::current_exe().ok();
    if let Ok(entries) = fs::read_dir(dir) {
        let entries: Vec<_> = entries.filter_map(Result::ok).collect();
        let count = entries.len().max(1) as f32;
        for (index, entry) in entries.iter().enumerate() {
            let path = entry.path();
            if me.as_deref() == Some(path.as_path()) {
                continue;
            }
            let removed = if path.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
            if let Err(error) = removed
                && path.file_name() == Some(OsStr::new(APP_EXE))
            {
                return Err(
                    if error.raw_os_error() == Some(32) || error.raw_os_error() == Some(5) {
                        "Vortex is still open. Close it and try again.".to_owned()
                    } else {
                        format!("Couldn't remove {}: {error}", path.display())
                    },
                );
            }
            report(
                progress,
                0.3 + 0.5 * (index + 1) as f32 / count,
                "Removing Vortex",
            );
        }
    }

    if remove_data && let Some(data) = dirs::data_dir().map(|dir| dir.join(DATA_FOLDER)) {
        report(progress, 0.85, "Removing your profiles and history");
        let _ = fs::remove_dir_all(data);
    }
    let _ = user.delete_subkey_all(UNINSTALL_KEY);
    remove_old_installer(dir);

    // Remove the folder (and this program) once it has exited.
    let _ = Command::new("cmd")
        .raw_arg(format!(
            "/C ping -n 3 127.0.0.1 >NUL & rmdir /S /Q {}",
            quoted(dir)
        ))
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    report(progress, 1.0, "Done");
    Ok(())
}
