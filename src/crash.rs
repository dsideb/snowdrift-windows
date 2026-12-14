//! Crash reports. A Rust panic (the release build aborts on one) or a
//! native fault (access violation, a driver fault in our process) writes a
//! text report and a minidump to `%LOCALAPPDATA%\Snowdrift\crashes`, then
//! tells the user where they are. Only the five newest crashes are kept.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Diagnostics::Debug::{
    EXCEPTION_POINTERS, MINIDUMP_EXCEPTION_INFORMATION, MiniDumpNormal, MiniDumpWithThreadInfo,
    MiniDumpWriteDump, SetUnhandledExceptionFilter,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId,
};

/// How many crashes are kept (a report and a dump each).
const KEEP: usize = 5;

/// Set by the first crash: a crash while reporting one only ends the process.
static REPORTING: AtomicBool = AtomicBool::new(false);

/// Installs the panic hook and the native fault handler. Call first thing.
pub fn install() {
    std::panic::set_hook(Box::new(|info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".into());
        let at = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "(unknown)".into());
        let detail = format!(
            "Panic: {message}\nAt: {at}\n\nBacktrace:\n{}",
            std::backtrace::Backtrace::force_capture()
        );
        report(&detail, None);
    }));
    unsafe {
        SetUnhandledExceptionFilter(Some(on_fault));
    }
}

/// `--crash-test panic` or `--crash-test fault`: crash on purpose 5 s after
/// start, on a thread of its own, to try the crash report.
pub fn test_from_args() {
    let args: Vec<String> = std::env::args().collect();
    let Some(kind) = args
        .iter()
        .position(|a| a == "--crash-test")
        .and_then(|i| args.get(i + 1))
        .cloned()
    else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("crash-test".into())
        .spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(5));
            if kind == "fault" {
                // An access violation, as a driver or a bad pointer would cause.
                unsafe { std::ptr::null_mut::<u32>().write_volatile(1) };
            }
            panic!("crash test ({kind})");
        });
}

unsafe extern "system" fn on_fault(info: *const EXCEPTION_POINTERS) -> i32 {
    let detail = unsafe {
        match info.as_ref().and_then(|p| p.ExceptionRecord.as_ref()) {
            Some(r) => format!(
                "Exception 0x{:08X} at address {:p}\n\nBacktrace:\n{}",
                r.ExceptionCode.0 as u32,
                r.ExceptionAddress,
                std::backtrace::Backtrace::force_capture()
            ),
            None => "Exception (no record)".into(),
        }
    };
    report(&detail, Some(info));
    // EXCEPTION_EXECUTE_HANDLER: end the process without Windows' own dialog.
    1
}

/// `%LOCALAPPDATA%\Snowdrift\crashes`.
pub fn folder() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Snowdrift").join("crashes"))
}

fn report(detail: &str, fault: Option<*const EXCEPTION_POINTERS>) {
    if REPORTING.swap(true, Ordering::SeqCst) {
        return;
    }
    let thread = std::thread::current();
    let t = unsafe { GetLocalTime() };
    let stamp = format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
    let mut text = String::new();
    let _ = writeln!(
        text,
        "Snowdrift {} stopped after an error.",
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(
        text,
        "Time: {:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
    let _ = writeln!(text, "Windows: {}", windows_version());
    let _ = writeln!(text, "Thread: {}", thread.name().unwrap_or("(unnamed)"));
    let _ = writeln!(text, "{detail}");
    crate::log(&format!("crash: {}", detail.lines().next().unwrap_or("")));

    let saved = folder().and_then(|dir| {
        std::fs::create_dir_all(&dir).ok()?;
        prune(&dir);
        std::fs::write(dir.join(format!("crash-{stamp}.txt")), &text).ok()?;
        write_dump(&dir.join(format!("crash-{stamp}.dmp")), fault);
        Some(dir)
    });
    tell_user(saved);
}

/// Keeps the newest KEEP - 1 crashes, making room for this one.
fn prune(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut stamps: Vec<String> = entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter_map(|n| {
            let stem = n.strip_prefix("crash-")?.split('.').next()?.to_string();
            Some(stem)
        })
        .collect();
    stamps.sort();
    stamps.dedup();
    let excess = stamps.len().saturating_sub(KEEP - 1);
    for s in &stamps[..excess] {
        for ext in ["txt", "dmp"] {
            let _ = std::fs::remove_file(dir.join(format!("crash-{s}.{ext}")));
        }
    }
}

fn write_dump(path: &std::path::Path, fault: Option<*const EXCEPTION_POINTERS>) {
    use std::os::windows::io::AsRawHandle;
    let Ok(file) = std::fs::File::create(path) else {
        return;
    };
    let exception = fault.map(|p| MINIDUMP_EXCEPTION_INFORMATION {
        ThreadId: unsafe { GetCurrentThreadId() },
        ExceptionPointers: p as *mut _,
        ClientPointers: false.into(),
    });
    unsafe {
        let _ = MiniDumpWriteDump(
            GetCurrentProcess(),
            GetCurrentProcessId(),
            HANDLE(file.as_raw_handle()),
            MiniDumpNormal | MiniDumpWithThreadInfo,
            exception.as_ref().map(|e| e as *const _),
            None,
            None,
        );
    }
}

fn windows_version() -> String {
    use windows::Win32::System::SystemInformation::{GetVersionExW, OSVERSIONINFOW};
    let mut v = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // The manifest lists Windows 10, so this reports the real version.
    #[allow(deprecated)]
    let ok = unsafe { GetVersionExW(&mut v).is_ok() };
    if ok {
        format!(
            "{}.{}.{}",
            v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber
        )
    } else {
        "(unknown)".into()
    }
}

fn tell_user(saved: Option<PathBuf>) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MessageBoxW,
        SW_SHOWNORMAL,
    };
    use windows::core::{HSTRING, w};
    let flags = MB_ICONERROR | MB_TOPMOST | MB_SETFOREGROUND;
    unsafe {
        match saved {
            Some(dir) => {
                let text = HSTRING::from(format!(
                    "Snowdrift stopped after an unexpected error.\n\n\
                     A report was saved in {}. Please send the newest \
                     crash-….txt and crash-….dmp files with a description of \
                     what was happening.\n\nOpen that folder now?",
                    dir.display()
                ));
                if MessageBoxW(None, &text, w!("Snowdrift"), flags | MB_YESNO) == IDYES {
                    ShellExecuteW(
                        None,
                        w!("open"),
                        &HSTRING::from(dir.as_os_str()),
                        None,
                        None,
                        SW_SHOWNORMAL,
                    );
                }
            }
            None => {
                MessageBoxW(
                    None,
                    w!("Snowdrift stopped after an unexpected error."),
                    w!("Snowdrift"),
                    flags | MB_OK,
                );
            }
        }
    }
}
