//! The daily update check. A background thread asks GitHub for the latest
//! release (`releases/latest`, which leaves out drafts and pre-releases) at
//! most once a day, and tells the tray when it is newer than this build.
//! Nothing is sent but the request itself; nothing is downloaded or
//! installed. The last answer is kept in `%LOCALAPPDATA%\Snowdrift\update.txt`,
//! so a restart neither asks again nor forgets a newer release.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use snowdrift::core::update::{self, State, Version};
use windows::Win32::Foundation::HWND;
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts,
};
use windows::core::{HSTRING, PCWSTR, w};

pub const RELEASES_URL: &str = "https://github.com/dsideb/snowdrift-windows/releases/latest";
const HOST: &str = "api.github.com";
const PATH: &str = "/repos/dsideb/snowdrift-windows/releases/latest";

/// A newer release, once known; read by the tray and the settings window.
static AVAILABLE: Mutex<Option<Version>> = Mutex::new(None);

pub fn available() -> Option<Version> {
    *AVAILABLE.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn current() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version(0, 0, 0))
}

fn state_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Snowdrift").join("update.txt"))
}

fn load() -> State {
    state_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| State::from_text(&t))
        .unwrap_or_default()
}

fn save(state: &State) {
    if let Some(p) = state_path() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, state.to_text());
    }
}

/// Remembers that the user was shown a notification for `v`.
pub fn mark_notified(v: Version) {
    let mut s = load();
    s.notified = Some(v.to_string());
    save(&s);
}

/// Whether a notification for `v` is still to be shown.
pub fn should_notify(v: Version) -> bool {
    load().should_notify(v)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Starts the checking thread. `tray` gets `msg` whenever a newer release
/// becomes known.
pub fn start(tray: HWND, msg: u32) {
    let tray = tray.0 as isize;
    let _ = std::thread::Builder::new()
        .name("update".into())
        .spawn(move || run(HWND(tray as *mut _), msg));
}

fn run(tray: HWND, msg: u32) {
    let announce = |state: &State| {
        if let Some(v) = state.newer_than(current()) {
            let mut slot = AVAILABLE.lock().unwrap_or_else(|e| e.into_inner());
            if *slot != Some(v) {
                *slot = Some(v);
                drop(slot);
                unsafe {
                    use windows::Win32::Foundation::{LPARAM, WPARAM};
                    use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
                    let _ = PostMessageW(Some(tray), msg, WPARAM(0), LPARAM(0));
                }
            }
        }
    };
    // What the last check found, without asking again.
    announce(&load());
    // `--check-updates-now`: ask at once, whenever the last check was.
    let mut force = std::env::args().any(|a| a == "--check-updates-now");
    if !force {
        // Let sign-in settle before the first request.
        std::thread::sleep(Duration::from_secs(60));
    }
    loop {
        if crate::store::current().check_updates || force {
            let mut state = load();
            if std::mem::take(&mut force) || update::due(&state, now()) {
                match latest_tag() {
                    Ok(tag) => {
                        crate::log(&format!("update check: latest release {tag:?}"));
                        state.checked = now();
                        state.latest = tag;
                        save(&state);
                        announce(&state);
                    }
                    // Offline or GitHub unreachable: try again next hour.
                    Err(e) => crate::log(&format!("update check failed: {e}")),
                }
            }
        }
        std::thread::sleep(Duration::from_secs(60 * 60));
    }
}

/// Handle that WinHTTP closes on drop.
struct Handle(*mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn check(h: *mut core::ffi::c_void) -> windows::core::Result<Handle> {
    if h.is_null() {
        Err(windows::core::Error::from_thread())
    } else {
        Ok(Handle(h))
    }
}

/// The latest release's tag, or None when there is no release yet.
fn latest_tag() -> windows::core::Result<Option<String>> {
    unsafe {
        let agent = HSTRING::from(format!("Snowdrift/{}", env!("CARGO_PKG_VERSION")));
        let session = check(WinHttpOpen(
            &agent,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000)?;
        let connect = check(WinHttpConnect(session.0, &HSTRING::from(HOST), 443, 0))?;
        let request = check(WinHttpOpenRequest(
            connect.0,
            w!("GET"),
            &HSTRING::from(PATH),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let headers: Vec<u16> = "Accept: application/vnd.github+json\r\n"
            .encode_utf16()
            .collect();
        WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;

        let mut status = 0u32;
        let mut size = size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut _),
            &mut size,
            std::ptr::null_mut(),
        )?;
        if status == 404 {
            // No published release yet.
            return Ok(None);
        }
        if status != 200 {
            return Err(windows::core::Error::new(
                windows::core::HRESULT(0x80004005u32 as i32),
                format!("HTTP {status}"),
            ));
        }

        let mut body = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let mut read = 0u32;
            WinHttpReadData(
                request.0,
                buf.as_mut_ptr() as *mut _,
                buf.len() as u32,
                &mut read,
            )?;
            if read == 0 || body.len() > 1 << 20 {
                break;
            }
            body.extend_from_slice(&buf[..read as usize]);
        }
        Ok(update::tag_name(&String::from_utf8_lossy(&body)))
    }
}
