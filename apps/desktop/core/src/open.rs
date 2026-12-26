//! Opening the Hub's Web pages in the person's own browser. The person signs
//! in there; this app never sees the session, and no Hub page is loaded in
//! its window.

/// How a page is opened, behind a trait so tests open nothing.
pub trait Opener: Send + Sync {
    fn open(&self, url: &str) -> Result<(), String>;
}

/// The default browser of the Windows account.
pub struct SystemBrowser;

/// Debug builds only: a file that gets the address instead of the browser,
/// so an automatic check opens nothing on the person's screen.
#[cfg(debug_assertions)]
const TEST_LOG: &str = "RAG_DESKTOP_TEST_OPEN_LOG";

impl Opener for SystemBrowser {
    fn open(&self, url: &str) -> Result<(), String> {
        #[cfg(debug_assertions)]
        if let Some(path) = std::env::var_os(TEST_LOG).filter(|v| !v.is_empty()) {
            use std::io::Write;
            return std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| writeln!(file, "{url}"))
                .map_err(|error| error.to_string());
        }
        shell_open(url)
    }
}

#[cfg(windows)]
fn shell_open(url: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |text: &str| text.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (verb, target) = (wide("open"), wide(url));
    // SAFETY: both strings are NUL-terminated UTF-16 and outlive the call;
    // the other pointers may be null (no window, no parameters, no folder).
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    // Documented: a value greater than 32 means success.
    if result > 32 {
        Ok(())
    } else {
        Err(format!(
            "Windows could not open the browser (code {result})"
        ))
    }
}

#[cfg(not(windows))]
fn shell_open(_: &str) -> Result<(), String> {
    Err("opening a browser is supported on Windows only".into())
}
