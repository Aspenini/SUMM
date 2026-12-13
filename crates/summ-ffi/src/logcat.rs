//! Sends `tracing` output to Android's logcat (tag `SUMM`). No-op elsewhere.

#[cfg(target_os = "android")]
mod imp {
    use std::ffi::CString;
    use std::io::Write;

    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(prio: i32, tag: *const std::ffi::c_char, text: *const std::ffi::c_char) -> i32;
    }

    pub struct Logcat(Vec<u8>);

    impl Write for Logcat {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            if self.0.is_empty() {
                return Ok(());
            }
            let text = String::from_utf8_lossy(&self.0).replace('\0', " ");
            self.0.clear();
            let prio = if text.contains("ERROR") { 6 } else if text.contains("WARN") { 5 } else { 4 };
            if let (Ok(tag), Ok(msg)) = (CString::new("SUMM"), CString::new(text.trim_end())) {
                // SAFETY: both pointers are valid NUL-terminated strings for the call.
                unsafe {
                    __android_log_write(prio, tag.as_ptr(), msg.as_ptr());
                }
            }
            Ok(())
        }
    }

    impl Drop for Logcat {
        fn drop(&mut self) {
            let _ = self.flush();
        }
    }

    pub fn init() {
        let _ = tracing_subscriber::fmt().with_ansi(false).without_time().with_writer(|| Logcat(Vec::new())).with_max_level(tracing::Level::INFO).try_init();
    }
}

#[cfg(not(target_os = "android"))]
mod imp {
    pub fn init() {}
}

pub fn init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(imp::init);
}
