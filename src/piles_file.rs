//! Where the piles are kept between runs: `%LOCALAPPDATA%\Snowdrift\piles.txt`
//! (core::pile_state's text). Per user and per machine, apart from the
//! settings, since it changes all the time and only fits this PC's monitors
//! and windows.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use snowdrift::core::pile_state::SavedPiles;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsWindow};

/// Set by the UI thread as Windows signs out or shuts down; the snow thread
/// saves the piles and clears it.
pub static SAVE_NOW: AtomicBool = AtomicBool::new(false);
/// Set by the UI thread ("Clear snow piles" in the settings or the tray);
/// the snow thread melts the bottom piles away and clears it.
pub static CLEAR_NOW: AtomicBool = AtomicBool::new(false);

/// Asks the snow thread to clear the bottom piles of every monitor.
pub fn clear_bottom_piles() {
    CLEAR_NOW.store(true, Ordering::Relaxed);
}

fn path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Snowdrift").join("piles.txt"))
}

/// When Windows started, Unix seconds (the clock minus the uptime, which
/// counts sleep too).
pub fn boot_time() -> i64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    now - (unsafe { GetTickCount64() } / 1000) as i64
}

/// The piles saved by the last run, with only the window snow that can
/// still apply: same Windows session, window still there, same process.
pub fn load() -> Option<SavedPiles> {
    let text = std::fs::read_to_string(path()?).ok()?;
    let Some(mut saved) = SavedPiles::from_text(&text) else {
        crate::log("ignoring saved piles (unreadable or another version)");
        return None;
    };
    if saved.same_boot(boot_time()) {
        saved.windows.retain(|w| {
            let hwnd = HWND(w.id as usize as *mut _);
            let mut pid = 0u32;
            unsafe {
                IsWindow(Some(hwnd)).as_bool()
                    && GetWindowThreadProcessId(hwnd, Some(&mut pid)) != 0
                    && pid == w.pid
            }
        });
    } else {
        saved.windows.clear();
    }
    crate::log(&format!(
        "saved piles: {} monitor(s), {} window(s) still open",
        saved.monitors.len(),
        saved.windows.len()
    ));
    Some(saved)
}

/// Writes `text` (write then rename, so a crash never leaves half a file).
pub fn save(text: &str) {
    let Some(path) = path() else { return };
    let result = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            let tmp = path.with_extension("txt.tmp");
            std::fs::write(&tmp, text)?;
            std::fs::rename(&tmp, &path)
        });
    if let Err(e) = result {
        crate::log(&format!(
            "could not save the piles to {}: {e}",
            path.display()
        ));
    }
}

/// The window's process id (0 if it is gone).
pub fn window_pid(id: u64) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(HWND(id as usize as *mut _), Some(&mut pid)) };
    pid
}

/// Asks the snow thread to save now and waits up to `wait` for it (UI thread,
/// as the session ends: the process may be stopped right after).
pub fn save_now_and_wait(wait: Duration) {
    SAVE_NOW.store(true, Ordering::Relaxed);
    let start = std::time::Instant::now();
    while SAVE_NOW.load(Ordering::Relaxed) && start.elapsed() < wait {
        std::thread::sleep(Duration::from_millis(20));
    }
}
