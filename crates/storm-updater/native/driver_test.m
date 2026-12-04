// Compile as a separate test executable; no Sparkle binary or GUI is required.
#import "updater.m"
#include <assert.h>

int main(void) {
    @autoreleasepool {
        StormUpdater *driver = [StormUpdater new];
        __block int installs = 0;
        [driver showReadyToInstallAndRelaunch:^(SPUUserUpdateChoice choice) {
            assert(choice == SPUUserUpdateChoiceInstall);
            installs++;
        }];
        assert(installs == 0);
        assert(![driver command:2]); // Download must never double as restart.
        assert(![driver command:3]); // Hiding UI cannot authorize an installation.
        assert(installs == 0);
        assert([driver command:4]);
        assert(![driver command:4]); // Repeated clicks cannot invoke the reply twice.
        assert(installs == 0); // Must not re-enter GPUI's current entity update.
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:1];
        while (installs == 0 && deadline.timeIntervalSinceNow > 0) {
            [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.01]];
        }
        assert(installs == 1);
        __block BOOL cancelled = NO;
        [driver showDownloadInitiatedWithCancellation:^{ cancelled = YES; }];
        [driver showDownloadDidReceiveExpectedContentLength:100];
        [driver showDownloadDidReceiveDataOfLength:25];
        assert([driver.snapshot[@"received"] intValue] == 25);
        assert([driver command:3]);
        assert(cancelled);
        assert([driver.snapshot[@"phase"] isEqual:@"idle"]);
        __block BOOL acknowledged = NO;
        [driver showUpdaterError:[NSError errorWithDomain:@"test" code:1 userInfo:nil] acknowledgement:^{ acknowledged = YES; }];
        assert(acknowledged && !driver.authorized && ![driver command:4]);
    }
    puts("Native update driver: checkpoint gate, deferred install, cancellation and errors passed");
}
