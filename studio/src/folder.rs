//! Window to choose the folder of the night.

use std::path::PathBuf;

#[cfg(windows)]
pub fn ask() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;

    #[repr(C)]
    struct BrowseInfo {
        owner: *mut u8,
        root: *const u8,
        display_name: *mut u16,
        title: *const u16,
        flags: u32,
        callback: *const u8,
        param: isize,
        image: i32,
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHBrowseForFolderW(info: *mut BrowseInfo) -> *mut u8;
        fn SHGetPathFromIDListW(list: *const u8, path: *mut u16) -> i32;
    }
    #[link(name = "ole32")]
    extern "system" {
        fn OleInitialize(reserved: *mut u8) -> i32;
        fn CoTaskMemFree(p: *mut u8);
    }
    const RETURN_ONLY_FOLDERS: u32 = 0x1;
    const NEW_DIALOG: u32 = 0x40;
    const MAX_PATH: usize = 260;

    let title: Vec<u16> = "Dossier de la nuit Aurion (photos DNG)".encode_utf16().chain([0]).collect();
    let (mut name, mut path) = ([0u16; MAX_PATH], [0u16; MAX_PATH]);
    let mut info = BrowseInfo {
        owner: std::ptr::null_mut(),
        root: std::ptr::null(),
        display_name: name.as_mut_ptr(),
        title: title.as_ptr(),
        flags: RETURN_ONLY_FOLDERS | NEW_DIALOG,
        callback: std::ptr::null(),
        param: 0,
        image: 0,
    };
    // SAFETY: documented calls of shell32; the structure has the layout of
    // BROWSEINFOW and both buffers hold the MAX_PATH characters required. The
    // list returned is freed once, as the documentation asks.
    let found = unsafe {
        OleInitialize(std::ptr::null_mut());
        let list = SHBrowseForFolderW(&mut info);
        if list.is_null() {
            return None;
        }
        let ok = SHGetPathFromIDListW(list, path.as_mut_ptr()) != 0;
        CoTaskMemFree(list);
        ok
    };
    let len = path.iter().position(|&c| c == 0).unwrap_or(0);
    (found && len > 0).then(|| std::ffi::OsString::from_wide(&path[..len]).into())
}

#[cfg(not(windows))]
pub fn ask() -> Option<PathBuf> {
    use std::io::Write;
    use std::process::Command;
    let windows: [(&str, &[&str]); 2] = [
        ("zenity", &["--file-selection", "--directory", "--title=Dossier de la nuit Aurion"]),
        ("kdialog", &["--getexistingdirectory", "."]),
    ];
    for (program, args) in windows {
        if let Ok(o) = Command::new(program).args(args).stderr(std::process::Stdio::null()).output() {
            let path = String::from_utf8_lossy(&o.stdout).trim_end_matches('\n').to_string();
            if o.status.success() && !path.is_empty() {
                return Some(path.into());
            }
            // 1: the user cancelled; anything else: no display
            if o.status.code() == Some(1) && std::env::var_os("DISPLAY").or(std::env::var_os("WAYLAND_DISPLAY")).is_some() {
                return None;
            }
        }
    }
    print!("Dossier de la nuit : ");
    std::io::stdout().flush().ok()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).ok()?;
    let line = line.trim().trim_matches(['"', '\'']);
    (!line.is_empty()).then(|| line.into())
}
