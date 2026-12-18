//! The spot icon on the Windows desktop: a normal shortcut that opens spot.

use std::path::{Path, PathBuf};

/// Whether this is the Microsoft Store spot. Store apps live in WindowsApps,
/// are opened from Start, and update through the Store.
pub fn store_app() -> bool {
    std::env::current_exe().map(|e| e.to_string_lossy().to_lowercase().contains("\\windowsapps\\")).unwrap_or(false)
}

pub fn link() -> Option<PathBuf> {
    dirs::desktop_dir().map(|d| d.join("spot.lnk"))
}

/// Makes the shortcut, or points an old one at this spot.exe.
pub fn make(link: &Path, exe: &Path) -> bool {
    let (link, exe) = (link.to_path_buf(), exe.to_path_buf());
    // Windows wants this on a thread that's set up for it
    std::thread::spawn(move || write(&link, &exe).is_some()).join().unwrap_or(false)
}

#[cfg(windows)]
fn write(link: &Path, exe: &Path) -> Option<()> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    let text = |p: &Path| HSTRING::from(p.display().to_string());
    let save = || -> windows::core::Result<()> {
        // SAFETY: plain calls into Windows; every text passed in outlives its call
        unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            l.SetPath(&text(exe))?;
            l.SetIconLocation(&text(exe), 0)?;
            l.SetDescription(&HSTRING::from("spot music player"))?;
            if let Some(dir) = exe.parent() {
                l.SetWorkingDirectory(&text(dir))?;
            }
            l.cast::<IPersistFile>()?.Save(&text(link), true)
        }
    };
    // SAFETY: undone below, on the same thread
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().ok()?;
    let done = save();
    unsafe { CoUninitialize() };
    done.ok()
}

#[cfg(not(windows))]
fn write(_link: &Path, _exe: &Path) -> Option<()> {
    None
}

/// Whether opening spot should (re)make the icon: the first time ever, and when
/// a different spot.exe is opened while the icon is still there. Someone who
/// deleted the icon doesn't get it back.
pub fn wanted(made_for: &str, exe: &str, there: bool) -> bool {
    made_for.is_empty() || (there && made_for != exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_comes_once_and_follows_updates() {
        assert!(wanted("", "a.exe", false));
        assert!(!wanted("a.exe", "a.exe", true));
        assert!(!wanted("a.exe", "a.exe", false)); // deleted on purpose
        assert!(wanted("a.exe", "b.exe", true)); // newer spot
        assert!(!wanted("a.exe", "b.exe", false));
    }

    #[cfg(windows)]
    #[test]
    fn makes_a_shortcut_to_spot() {
        let dir = std::env::temp_dir().join(format!("spot-icon-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (link, exe) = (dir.join("spot.lnk"), std::env::current_exe().unwrap());
        assert!(make(&link, &exe));
        let bytes = std::fs::read(&link).unwrap();
        let name: Vec<u8> = exe.file_name().unwrap().to_string_lossy().encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(bytes.windows(name.len()).any(|w| w == name), "the shortcut doesn't name the exe");
        assert!(make(&link, &exe), "an existing one can be updated");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
