//! The live settings, shared by the tray, the settings window and the snow,
//! and where they are kept: `%APPDATA%\Snowdrift\settings.ini` (with the
//! saved presets at its end), plus the "start with Windows" entry under
//! HKCU\...\Run.
//!
//! The UI thread (tray, settings window) writes, the snow thread reads; the
//! mutexes keep the two apart. Writers call `update()`, which flags the
//! change; the snow thread picks it up in `App::housekeeping()`, applies it
//! and saves it shortly after. The UI thread saves what is left on quit and
//! as Windows signs out.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use snowdrift::core::settings::{
    Preset, Settings, file_from_text, file_has_unknown_keys, file_to_text,
};
use snowdrift::core::{startup, text_file};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
    RegSetKeyValueW,
};
use windows::core::{HSTRING, w};

static SETTINGS: LazyLock<Mutex<Settings>> = LazyLock::new(|| Mutex::new(Settings::default()));
static CHANGED: AtomicBool = AtomicBool::new(false);
/// When the settings last changed, while that is not saved yet.
static UNSAVED: Mutex<Option<Instant>> = Mutex::new(None);
/// The settings in the file, during a run with tuning flags: the live ones
/// are then temporary and never written.
static KEPT: Mutex<Option<Settings>> = Mutex::new(None);
/// The presets saved on the Presets tab, in the list's order.
static PRESETS: LazyLock<Mutex<Vec<Preset>>> = LazyLock::new(|| Mutex::new(Vec::new()));
/// Held while the file is written (both threads save), with the state of the
/// file when the app last read or wrote it in full. Anything else found
/// there is not ours to lose: it is copied to `settings.ini.bak` first.
static FILE: Mutex<Option<Stamp>> = Mutex::new(None);

/// Settings are saved this long after the last change, so dragging a slider
/// writes the file once.
const SAVE_DELAY: Duration = Duration::from_millis(800);
/// Tries at reading a file that something else holds (a virus scanner, a
/// backup or sync program at sign-in), and the time between them.
const READ_TRIES: u32 = 10;
const READ_WAIT: Duration = Duration::from_millis(200);

/// Tells one state of a file from another: its time and size.
type Stamp = (Option<SystemTime>, u64);

/// A lock that a panic elsewhere does not take away.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn current() -> Settings {
    *lock(&SETTINGS)
}

/// Sets the settings to start with, without flagging a change. `save` is
/// false in a run with tuning flags: the settings read from the file stay
/// the ones in it.
pub fn init(s: Settings, saved: Settings, save: bool) {
    *lock(&KEPT) = (!save).then_some(saved);
    *lock(&SETTINGS) = s.sanitized();
}

/// Changes the settings; the snow follows on its next loop turn.
pub fn update(f: impl FnOnce(&mut Settings)) {
    {
        let mut g = lock(&SETTINGS);
        f(&mut g);
        *g = g.sanitized();
    }
    CHANGED.store(true, Ordering::Relaxed);
    if lock(&KEPT).is_none() {
        *lock(&UNSAVED) = Some(Instant::now());
    }
}

pub fn presets() -> Vec<Preset> {
    lock(&PRESETS).clone()
}

/// Replaces the saved presets and writes the file at once.
pub fn set_presets(presets: Vec<Preset>) {
    *lock(&PRESETS) = presets;
    save();
}

/// True once after each `update()`.
pub fn take_changed() -> bool {
    CHANGED.swap(false, Ordering::Relaxed)
}

fn settings_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Snowdrift").join("settings.ini"))
}

fn stamp(path: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok(), m.len()))
}

/// Reads the settings file. Only a file that is not there means a first run;
/// one that cannot be read, or not in full, is kept as `settings.ini.bak`
/// before anything is saved over it.
pub fn load() -> Settings {
    let Some(path) = settings_path() else {
        return Settings::default();
    };
    let mut tries = 0;
    let (bytes, seen) = loop {
        let seen = stamp(&path);
        match std::fs::read(&path) {
            Ok(b) => break (b, seen),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Settings::default(),
            Err(e) => {
                tries += 1;
                if tries >= READ_TRIES {
                    crate::log(&format!(
                        "could not read {}, using the default settings: {e}",
                        path.display()
                    ));
                    return Settings::default();
                }
                std::thread::sleep(READ_WAIT);
            }
        }
    };
    let decoded = text_file::decode(&bytes);
    let text = decoded.text;
    let (s, presets) = file_from_text(&text);
    *lock(&PRESETS) = presets.clone();
    let newer = Settings::is_newer(&text);
    if newer {
        crate::log("the settings are from a newer version of Snowdrift");
    }
    // Zeros after a power cut, or some other file: not ours either.
    let ours = text.contains('=') && !text.contains('\0');
    if decoded.utf8 && !newer && (ours || bytes.is_empty()) {
        *lock(&FILE) = seen;
        // Rewrite a file that still holds removed settings, so it lists only
        // what the app uses.
        if file_has_unknown_keys(&text) {
            write(&s, &presets);
        }
    }
    s
}

/// Saves a change made SAVE_DELAY ago or more.
pub fn save_if_due() {
    let due = lock(&UNSAVED).is_some_and(|t| t.elapsed() >= SAVE_DELAY);
    if due {
        save();
    }
}

/// Saves the last change now if it is not saved yet: on quit, as Windows
/// signs out, and before the app ends on an error.
pub fn save_pending() {
    if lock(&UNSAVED).is_some() {
        save();
    }
}

fn save() {
    // Taken first: a change made from here on is saved by the next one.
    let pending = lock(&UNSAVED).take();
    let kept = *lock(&KEPT);
    if !write(&kept.unwrap_or_else(current), &presets()) && pending.is_some() {
        // Tried again after the next delay, and on quit.
        lock(&UNSAVED).get_or_insert_with(Instant::now);
    }
}

fn write(s: &Settings, presets: &[Preset]) -> bool {
    let Some(path) = settings_path() else {
        return false;
    };
    let mut file = lock(&FILE);
    match write_file(&path, &file_to_text(s, presets), *file) {
        Ok(()) => {
            *file = stamp(&path);
            true
        }
        Err(e) => {
            crate::log(&format!(
                "could not save settings to {}: {e}",
                path.display()
            ));
            false
        }
    }
}

/// Writes then renames, so a crash or a power cut never leaves half a file.
/// `ours` is the file as the app last saw it.
fn write_file(path: &Path, text: &str, ours: Option<Stamp>) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // With no copy of it, the file stays as it is and nothing is saved.
    if path.try_exists()? && stamp(path) != ours {
        let bak = path.with_extension("ini.bak");
        std::fs::copy(path, &bak)?;
        crate::log(&format!(
            "kept the settings file found as {}",
            bak.display()
        ));
    }
    let tmp = path.with_extension("ini.tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

const RUN_KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
/// Task Manager's choices for the entries of the Run key (core::startup).
const APPROVED_KEY: windows::core::PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const RUN_VALUE: windows::core::PCWSTR = w!("Snowdrift");

/// Whether Windows starts Snowdrift at sign-in: any value under our name
/// counts, unless it is turned off in Task Manager or Settings > Apps.
pub fn autostart() -> bool {
    unsafe {
        let in_run_key = RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        ) == ERROR_SUCCESS;
        let mut data = [0u8; 64];
        let mut size = data.len() as u32;
        let found = RegGetValueW(
            HKEY_CURRENT_USER,
            APPROVED_KEY,
            RUN_VALUE,
            RRF_RT_REG_BINARY,
            None,
            Some(data.as_mut_ptr() as *mut _),
            Some(&mut size),
        ) == ERROR_SUCCESS;
        in_run_key && startup::approved(found.then(|| &data[..size as usize]))
    }
}

/// Points the sign-in entry at this exe, or removes it. Either way Task
/// Manager's earlier choice goes: this is the user's latest one.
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
        let err = RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED_KEY, RUN_VALUE);
        if err != ERROR_SUCCESS && err != ERROR_FILE_NOT_FOUND {
            crate::log(&format!("could not clear the startup choice: {err:?}"));
        }
    }
}
