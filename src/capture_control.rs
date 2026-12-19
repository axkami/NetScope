// ETW control test helpers

use std::sync::atomic::{AtomicBool, Ordering};

static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

pub fn request_stop() {
    STOP_REQUESTED.store(true, Ordering::SeqCst);
}

pub fn stop_requested() -> bool {
    STOP_REQUESTED.load(Ordering::SeqCst)
}

pub fn install_ctrl_handler() -> Result<(), String> {
    unsafe extern "system" fn handler(event: u32) -> windows::core::BOOL {
        if event == 0 {
            request_stop();
            windows::core::BOOL(1)
        } else {
            windows::core::BOOL(0)
        }
    }

    unsafe {
        windows::Win32::System::Console::SetConsoleCtrlHandler(Some(handler), true)
            .map_err(|error| error.to_string())
    }
}

pub fn take_stop_request() -> bool {
    STOP_REQUESTED.swap(false, Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::{STOP_REQUESTED, request_stop, take_stop_request};
    use std::sync::atomic::Ordering;

    #[test]
    fn stop_request_is_consumed_once() {
        STOP_REQUESTED.store(false, Ordering::SeqCst);
        request_stop();
        assert!(take_stop_request());
        assert!(!take_stop_request());
    }
}
