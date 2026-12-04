// Compile as a separate test executable; no Sparkle binary or GUI is required.
#import "updater.m"
#include <assert.h>

static void assertBooleanSnapshot(StormUpdater *driver, NSString *field, BOOL expected) {
    // Validate the actual serialized wire format, not NSNumber's coercing boolValue.
    char *json = storm_updater_snapshot((__bridge void *)driver);
    assert(json != NULL);
    NSData *data = [[NSString stringWithUTF8String:json] dataUsingEncoding:NSUTF8StringEncoding];
    NSDictionary *snapshot = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
    storm_updater_free_string(json);
    assert(CFGetTypeID((__bridge CFTypeRef)snapshot[field]) == CFBooleanGetTypeID());
    assert([snapshot[field] boolValue] == expected);
}

int main(void) {
    @autoreleasepool {
        StormUpdater *driver = [StormUpdater new];
        assertBooleanSnapshot(driver, @"cancellable", NO);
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
        assertBooleanSnapshot(driver, @"cancellable", YES);
        [driver showDownloadDidReceiveExpectedContentLength:100];
        [driver showDownloadDidReceiveDataOfLength:25];
        assert([driver.snapshot[@"received"] intValue] == 25);
        assert([driver command:3]);
        assert(cancelled);
        assert([driver.snapshot[@"phase"] isEqual:@"idle"]);
        assertBooleanSnapshot(driver, @"cancellable", NO);
        [driver showInstallingUpdateWithApplicationTerminated:NO retryTerminatingApplication:^{}];
        assertBooleanSnapshot(driver, @"retry", YES);
        [driver showInstallingUpdateWithApplicationTerminated:YES retryTerminatingApplication:^{}];
        assertBooleanSnapshot(driver, @"retry", NO);
        __block BOOL acknowledged = NO;
        [driver showUpdaterError:[NSError errorWithDomain:@"test" code:1 userInfo:nil] acknowledgement:^{ acknowledged = YES; }];
        assert(acknowledged && !driver.authorized && ![driver command:4]);
        assertBooleanSnapshot(driver, @"retry", NO);
    }
    puts("Native update driver: checkpoint gate, deferred install, cancellation and errors passed");
}
