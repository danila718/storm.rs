//! Sparkle lifecycle owned by the UI thread, without a dependency on GPUI.
use serde::Deserialize;

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod ffi;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Disabled,
    Idle,
    Checking,
    Available,
    Downloading,
    Extracting,
    Ready,
    Installing,
    UpToDate,
    Error,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Snapshot {
    pub phase: Phase,
    pub version: String,
    pub notes: String,
    pub message: String,
    pub received: u64,
    pub total: u64,
    pub progress: f64,
    pub cancellable: bool,
    pub retry: bool,
}
impl Snapshot {
    pub fn can_check(&self) -> bool {
        matches!(self.phase, Phase::Idle | Phase::Error | Phase::UpToDate)
    }
}

/// Single-owner, main-thread-only backend. No callback enters Rust from Cocoa.
pub struct Updater {
    #[cfg(target_os = "macos")]
    native: ffi::Native,
    _main_thread: std::marker::PhantomData<std::rc::Rc<()>>,
}
impl Default for Updater {
    fn default() -> Self {
        Self::new()
    }
}
impl Updater {
    pub fn new() -> Self {
        Self {
            #[cfg(target_os = "macos")]
            native: ffi::Native::new(),
            _main_thread: std::marker::PhantomData,
        }
    }
    pub fn snapshot(&self) -> Snapshot {
        #[cfg(target_os = "macos")]
        {
            self.native.snapshot()
        }
        #[cfg(not(target_os = "macos"))]
        {
            Snapshot {
                message: "In-app updates are currently available on macOS only.".into(),
                ..Snapshot::default()
            }
        }
    }
    pub fn check(&mut self, preview: bool) -> bool {
        self.command(if preview { 1 } else { 0 })
    }
    pub fn download(&mut self) -> bool {
        self.command(2)
    }
    pub fn cancel(&mut self) -> bool {
        self.command(3)
    }
    /// Call ONLY after acknowledging recovery, settings and the open-project manifest.
    /// Accepted installation is scheduled on the next native event-loop turn.
    pub fn install_after_checkpoint(&mut self) -> bool {
        self.command(4)
    }
    pub fn retry_install(&mut self) -> bool {
        self.command(5)
    }
    fn command(&mut self, action: i32) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.native.command(action)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = action;
            false
        }
    }
}
