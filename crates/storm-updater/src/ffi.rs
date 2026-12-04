use super::Snapshot;
use std::ffi::{CStr, c_char, c_void};

unsafe extern "C" {
    fn storm_updater_create() -> *mut c_void;
    fn storm_updater_snapshot(handle: *mut c_void) -> *mut c_char;
    fn storm_updater_free_string(value: *mut c_char);
    fn storm_updater_command(handle: *mut c_void, action: i32) -> bool;
    fn storm_updater_destroy(handle: *mut c_void);
}

pub(super) struct Native(*mut c_void);
impl Native {
    pub fn new() -> Self {
        // The native constructor refuses non-main threads and returns null. This
        // handle cannot escape the creating thread because Updater is !Send/!Sync.
        Self(unsafe { storm_updater_create() })
    }
    pub fn snapshot(&self) -> Snapshot {
        // Only this owner releases the retained NSObject; native returns a fresh
        // malloc-owned NUL-terminated UTF-8 string, including for a null handle.
        let value = unsafe { storm_updater_snapshot(self.0) };
        if value.is_null() {
            return Snapshot {
                message: "Updater unavailable on this thread.".into(),
                ..Snapshot::default()
            };
        }
        let result = unsafe { serde_json::from_slice(CStr::from_ptr(value).to_bytes()) };
        unsafe { storm_updater_free_string(value) };
        result.unwrap_or_else(|e| Snapshot {
            message: format!("Invalid updater response: {e}"),
            ..Snapshot::default()
        })
    }
    pub fn command(&mut self, action: i32) -> bool {
        // Valid retained handle or null; command verifies the thread and state.
        unsafe { storm_updater_command(self.0, action) }
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        // Balanced with create, called once on the creating thread.
        unsafe { storm_updater_destroy(self.0) }
    }
}
