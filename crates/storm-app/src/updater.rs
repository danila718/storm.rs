use std::time::{Duration, Instant};
pub(crate) use storm_updater::{Phase, Snapshot};

pub(crate) trait Backend {
    fn snapshot(&self) -> Snapshot;
    fn check(&mut self, preview: bool) -> bool;
    fn download(&mut self) -> bool;
    fn cancel(&mut self) -> bool;
    fn install_after_checkpoint(&mut self) -> bool;
    fn retry_install(&mut self) -> bool {
        false
    }
}
impl Backend for storm_updater::Updater {
    fn snapshot(&self) -> Snapshot {
        self.snapshot()
    }
    fn check(&mut self, preview: bool) -> bool {
        self.check(preview)
    }
    fn download(&mut self) -> bool {
        self.download()
    }
    fn cancel(&mut self) -> bool {
        self.cancel()
    }
    fn install_after_checkpoint(&mut self) -> bool {
        self.install_after_checkpoint()
    }
    fn retry_install(&mut self) -> bool {
        self.retry_install()
    }
}

pub(crate) struct UpdateService {
    pub backend: Box<dyn Backend>,
    pub snapshot: Snapshot,
    pub visible: bool,
    pub preparing: bool,
    next_check: Instant,
}
impl UpdateService {
    pub fn new() -> Self {
        Self::with_backend(Box::new(storm_updater::Updater::new()))
    }
    pub fn with_backend(backend: Box<dyn Backend>) -> Self {
        let snapshot = backend.snapshot();
        Self {
            backend,
            snapshot,
            visible: false,
            preparing: false,
            next_check: Instant::now() + Duration::from_secs(30),
        }
    }
    pub fn poll(&mut self, automatic: bool, preview: bool) -> bool {
        let previous = self.snapshot.clone();
        if automatic && Instant::now() >= self.next_check && self.snapshot.can_check() {
            self.check(preview);
        }
        let snapshot = self.backend.snapshot();
        if snapshot == previous {
            return false;
        }
        self.snapshot = snapshot;
        true
    }
    pub fn check(&mut self, preview: bool) {
        if self.snapshot.can_check() {
            self.backend.check(preview);
            self.next_check = Instant::now() + Duration::from_secs(6 * 60 * 60);
        }
        self.snapshot = self.backend.snapshot();
    }
}
