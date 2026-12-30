use anyhow::{Result, ensure};
use windows_sys::Win32::{Foundation::*, System::Threading::*, UI::WindowsAndMessaging::*};
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub struct Instance(HANDLE);
// Windows event handles are process-wide. The single owner closes it on drop.
unsafe impl Send for Instance {}
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
impl Instance {
    pub fn acquire() -> Result<Option<Self>> {
        unsafe {
            let name = wide(r"Local\RunePort-Rust-Wake");
            let handle = CreateEventW(std::ptr::null(), 0, 0, name.as_ptr());
            let status = GetLastError();
            ensure!(!handle.is_null(), "Не удалось создать событие RunePort.");
            let guard = Self(handle);
            if status == ERROR_ALREADY_EXISTS {
                SetEvent(handle);
                return Ok(None);
            }
            Ok(Some(guard))
        }
    }
    pub fn wake(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
}
pub fn error(s: &str) {
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(s).as_ptr(),
            wide("RunePort").as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}
pub fn open(url: &str) -> Result<()> {
    let u = url::Url::parse(url)?;
    let host = u.host_str().unwrap_or_default();
    let guest = host
        .strip_prefix("rp-")
        .and_then(|s| s.strip_suffix(".localhost"))
        .is_some_and(|s| s.len() == 24 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    ensure!(
        matches!(u.scheme(), "http" | "https")
            && (host == "127.0.0.1" || guest)
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
            && u.path()
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b)),
        "Неверный адрес Foundry."
    );
    let result = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            std::ptr::null_mut(),
            wide("open").as_ptr(),
            wide(url).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    ensure!(result as usize > 32, "Не удалось открыть браузер.");
    Ok(())
}
pub fn message(s: &str) {
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(s).as_ptr(),
            wide("RunePort").as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}
