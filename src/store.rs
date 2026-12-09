//! The live settings, shared by the tray, the settings window and the snow,
//! and where they are kept: `%APPDATA%\Snowdrift\settings.ini` (with the
//! saved presets at its end), plus the "start with Windows" entry under
//! HKCU\...\Run.
//!
//! The UI thread (tray, settings window) writes, the snow thread reads; the
//! mutexes keep the two apart. Writers call `update()`, which flags the
//! change; the snow thread picks it up in `App::housekeeping()`, applies it
//! and saves it shortly after.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};

use snowdrift::core::settings::{
    Preset, Settings, file_from_text, file_has_unknown_keys, file_to_text,
};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::{HSTRING, w};

static SETTINGS: LazyLock<Mutex<Settings>> = LazyLock::new(|| Mutex::new(Settings::default()));
static CHANGED: AtomicBool = AtomicBool::new(false);
/// The presets saved on the Presets tab, in the list's order.
static PRESETS: LazyLock<Mutex<Vec<Preset>>> = LazyLock::new(|| Mutex::new(Vec::new()));

pub fn current() -> Settings {
    *SETTINGS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Replaces the settings without flagging a change (startup).
pub fn init(s: Settings) {
    *SETTINGS.lock().unwrap_or_else(|e| e.into_inner()) = s.sanitized();
}

/// Changes the settings; the snow follows on its next loop turn.
pub fn update(f: impl FnOnce(&mut Settings)) {
    let mut g = SETTINGS.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut g);
    *g = g.sanitized();
    CHANGED.store(true, Ordering::Relaxed);
}

pub fn presets() -> Vec<Preset> {
    PRESETS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Replaces the saved presets and writes the file at once.
pub fn set_presets(presets: Vec<Preset>) {
    *PRESETS.lock().unwrap_or_else(|e| e.into_inner()) = presets;
    save(&current());
}

/// True once after each `update()`.
pub fn take_changed() -> bool {
    CHANGED.swap(false, Ordering::Relaxed)
}

fn settings_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Snowdrift").join("settings.ini"))
}

pub fn load() -> Settings {
    let Some(text) = settings_path().and_then(|p| std::fs::read_to_string(p).ok()) else {
        return Settings::default();
    };
    let (s, presets) = file_from_text(&text);
    *PRESETS.lock().unwrap_or_else(|e| e.into_inner()) = presets;
    // Rewrite a file that still holds removed settings, so it lists only
    // what the app uses.
    if file_has_unknown_keys(&text) {
        save(&s);
    }
    s
}

pub fn save(s: &Settings) {
    let Some(path) = settings_path() else { return };
    let result = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            // Write then rename, so a crash never leaves half a file.
            let tmp = path.with_extension("ini.tmp");
            std::fs::write(&tmp, file_to_text(s, &presets()))?;
            std::fs::rename(&tmp, &path)
        });
    if let Err(e) = result {
        crate::log(&format!(
            "could not save settings to {}: {e}",
            path.display()
        ));
    }
}

const RUN_KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: windows::core::PCWSTR = w!("Snowdrift");

/// Whether Windows starts Snowdrift at sign-in (any value under our name counts).
pub fn autostart() -> bool {
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        ) == ERROR_SUCCESS
    }
}

/// Points the sign-in entry at this exe, or removes it.
pub fn set_autostart(on: bool) {
    unsafe {
        let err = if on {
            let Ok(exe) = std::env::current_exe() else {
                return;
            };
            let value = HSTRING::from(format!("\"{}\"", exe.display()));
            let bytes = (value.len() + 1) * 2;
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                RUN_VALUE,
                REG_SZ.0,
                Some(value.as_ptr() as *const _),
                bytes as u32,
            )
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE)
        };
        if err != ERROR_SUCCESS && on {
            crate::log(&format!("could not set start with Windows: {err:?}"));
        }
    }
}
