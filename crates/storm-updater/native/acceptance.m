// Real Sparkle installation in disposable bundles, never the user's Storm.app.
#import "updater.m"

static void record(NSString *line) {
    NSString *path = NSBundle.mainBundle.infoDictionary[@"StormTestReport"];
    NSFileHandle *file = [NSFileHandle fileHandleForWritingAtPath:path];
    [file seekToEndOfFile];
    [file writeData:[[line stringByAppendingString:@"\n"] dataUsingEncoding:NSUTF8StringEncoding]];
    [file closeFile];
}

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        NSString *version = NSBundle.mainBundle.infoDictionary[@"CFBundleVersion"];
        record([@"started:" stringByAppendingString:version]);
        if ([version isEqual:@"2"]) { record(@"relaunch:passed"); return 0; }
        StormUpdater *driver = [StormUpdater new];
        __block NSString *previous = @"";
        __block BOOL checked = NO;
        __block BOOL downloaded = NO;
        __block int readyTicks = 0;
        __block int ticks = 0;
        NSString *scenario = NSBundle.mainBundle.infoDictionary[@"StormTestScenario"];
        [NSTimer scheduledTimerWithTimeInterval:0.1 repeats:YES block:^(NSTimer *timer) {
            NSString *phase = driver.snapshot[@"phase"];
            if (![phase isEqual:previous]) { record(phase); previous = phase; }
            if (!checked && [phase isEqual:@"idle"]) checked = [driver command:0];
            if (!downloaded && [phase isEqual:@"available"]) downloaded = [driver command:2];
            if ([phase isEqual:@"ready"]) {
                // Demonstrate that no native install/relaunch happens before approval.
                if (++readyTicks == 10) {
                    record(@"checkpoint:acknowledged");
                    [driver command:4];
                }
            }
            if ([phase isEqual:@"error"]) {
                record(driver.snapshot[@"message"]);
                exit([scenario isEqual:@"invalid"] ? 0 : 1);
            }
            if ([phase isEqual:@"disabled"] || ++ticks > 1200) {
                record(driver.snapshot[@"message"]);
                exit(2);
            }
            if ([phase isEqual:@"up_to_date"]) {
                exit([scenario isEqual:@"current"] ? 0 : 3);
            }
        }];
        [NSApp run];
    }
}
