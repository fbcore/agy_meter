//! Single-instance Named Mutex + Named Pipe wake signal for Windows.

#[cfg(windows)]
mod win_impl {
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
    use windows::Win32::Storage::FileSystem::{ReadFile, PIPE_ACCESS_INBOUND};
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
        PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    use windows::Win32::System::Threading::CreateMutexW;

    const MUTEX_NAME: &str = "Local\\agy_meter_single_instance_v1";
    const PIPE_NAME: &str = r"\\.\pipe\agy_meter_single_instance_v1";

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub struct SingleInstanceGuard {
        mutex_handle: HANDLE,
        stop_flag: Arc<AtomicBool>,
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            self.stop_flag.store(true, Ordering::Relaxed);
            // Wake the blocking ConnectNamedPipe thread cleanly.
            if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(PIPE_NAME) {
                let _ = f.write_all(b"QUIT\n");
            }
            unsafe {
                let _ = CloseHandle(self.mutex_handle);
            }
        }
    }

    pub fn try_acquire<F>(on_show: F) -> Option<SingleInstanceGuard>
    where
        F: Fn() + Send + 'static,
    {
        let mutex_w = to_wide(MUTEX_NAME);
        let handle = unsafe { CreateMutexW(None, true, PCWSTR(mutex_w.as_ptr())).ok()? };
        let already = unsafe { GetLastError() == ERROR_ALREADY_EXISTS };
        if already {
            unsafe {
                let _ = CloseHandle(handle);
            }
            // Ask running instance to show & focus itself.
            if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(PIPE_NAME) {
                let _ = f.write_all(b"SHOW\n");
                let _ = f.flush();
            }
            return None;
        }

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop_flag);
        let pipe_w = to_wide(PIPE_NAME);

        let _ = std::thread::Builder::new()
            .name("agy-ipc-listener".to_string())
            .spawn(move || {
                while !stop_clone.load(Ordering::Relaxed) {
                    let pipe = unsafe {
                        CreateNamedPipeW(
                            PCWSTR(pipe_w.as_ptr()),
                            PIPE_ACCESS_INBOUND,
                            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                            1,
                            64,
                            64,
                            0,
                            None,
                        )
                    };
                    if pipe.is_invalid() {
                        std::thread::sleep(std::time::Duration::from_millis(250));
                        continue;
                    }
                    let connected = unsafe { ConnectNamedPipe(pipe, None) }.is_ok();
                    if connected && !stop_clone.load(Ordering::Relaxed) {
                        let mut buf = [0u8; 32];
                        let mut n = 0u32;
                        let _ = unsafe { ReadFile(pipe, Some(&mut buf), Some(&mut n), None) };
                        let msg = std::str::from_utf8(&buf[..n as usize]).unwrap_or("");
                        if msg.contains("SHOW") {
                            on_show();
                        }
                    }
                    unsafe {
                        let _ = DisconnectNamedPipe(pipe);
                        let _ = CloseHandle(pipe);
                    }
                }
            });

        Some(SingleInstanceGuard {
            mutex_handle: handle,
            stop_flag,
        })
    }
}

#[cfg(windows)]
pub use win_impl::{try_acquire, SingleInstanceGuard};

#[cfg(not(windows))]
pub struct SingleInstanceGuard;

#[cfg(not(windows))]
pub fn try_acquire<F>(_on_show: F) -> Option<SingleInstanceGuard>
where
    F: Fn() + Send + 'static,
{
    Some(SingleInstanceGuard)
}
