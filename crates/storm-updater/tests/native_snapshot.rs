fn main() {
    #[cfg(target_os = "macos")]
    {
        // Exercise the real NSObject -> JSON -> serde boundary. Unit tests using
        // mock Rust snapshots cannot catch NSNumber being serialized as 0/1.
        let mut updater = storm_updater::Updater::new();
        let snapshot = updater.snapshot();
        assert_eq!(snapshot.phase, storm_updater::Phase::Disabled);
        assert!(
            snapshot.message.contains("development builds"),
            "Native snapshot did not deserialize: {snapshot:?}"
        );
        assert!(!snapshot.cancellable);
        assert!(!snapshot.retry);
        assert!(!updater.check(false));
        assert!(!updater.install_after_checkpoint());
        println!("Native Sparkle snapshot deserialized through the production Rust FFI");
    }
}
