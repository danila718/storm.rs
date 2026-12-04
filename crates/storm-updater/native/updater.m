#import <AppKit/AppKit.h>
#import <Sparkle/SPUUpdater.h>
#import <Sparkle/SPUUpdaterDelegate.h>
#import <Sparkle/SUAppcastItem.h>
#import <Sparkle/SUUpdatePermissionResponse.h>

static BOOL StormSecureURL(NSURL *url) {
#ifdef STORM_UPDATER_TEST
    // Only the standalone acceptance harness enables loopback HTTP. Cargo's
    // build.rs never defines this macro; installed Storm always requires HTTPS.
    if ([url.scheme isEqual:@"http"] && [url.host isEqual:@"127.0.0.1"]) return YES;
#endif
    return [url.scheme isEqual:@"https"];
}

// Sparkle is loaded only from this application's signed bundle. There is no
// runtime search path, environment override, standard UI or Cocoa delegate swap.
@interface StormUpdater : NSObject <SPUUserDriver, SPUUpdaterDelegate>
@property(nonatomic, strong) SPUUpdater *updater;
@property(nonatomic, strong) NSMutableDictionary *snapshot;
@property(nonatomic, copy) void (^choice)(SPUUserUpdateChoice);
@property(nonatomic, copy) void (^cancellation)(void);
@property(nonatomic, copy) void (^postponedInstall)(void);
@property(nonatomic, copy) void (^retryTermination)(void);
@property(nonatomic) BOOL preview;
@property(nonatomic) BOOL authorized;
- (void)setPhase:(NSString *)phase message:(NSString *)message;
- (BOOL)command:(int)action;
@end

@implementation StormUpdater
- (void)setPhase:(NSString *)phase message:(NSString *)message {
    self.snapshot[@"phase"] = phase;
    self.snapshot[@"message"] = message ?: @"";
    // C comparisons have type int. Boxing the expression would emit JSON 0/1,
    // which is not a boolean for the Rust Snapshot contract.
    self.snapshot[@"cancellable"] = self.cancellation != nil ? @YES : @NO;
}
- (instancetype)init {
    if (!(self = [super init])) return nil;
    _snapshot = [NSMutableDictionary dictionary];
    NSBundle *host = NSBundle.mainBundle;
    NSString *path = host.bundlePath;
    NSNumber *readOnly = nil;
    [host.bundleURL getResourceValue:&readOnly forKey:NSURLVolumeIsReadOnlyKey error:nil];
    if (![path.pathExtension isEqual:@"app"] ||
        [host.infoDictionary[@"StormDevelopmentBundle"] boolValue]) {
        [self setPhase:@"disabled" message:@"Updates are available in the installed Storm.app, not in development builds."];
        return self;
    }
    if (readOnly.boolValue || [path containsString:@"/AppTranslocation/"]) {
        [self setPhase:@"disabled" message:@"Move Storm.app to Applications and reopen it before updating."];
        return self;
    }
    NSURL *feed = [NSURL URLWithString:host.infoDictionary[@"SUFeedURL"] ?: @""];
    NSURL *preview = [NSURL URLWithString:host.infoDictionary[@"StormPreviewFeedURL"] ?: @""];
    NSData *key = [[NSData alloc] initWithBase64EncodedString:host.infoDictionary[@"SUPublicEDKey"] ?: @"" options:0];
    if (!StormSecureURL(feed) || !StormSecureURL(preview) || key.length != 32 ||
        ![host.infoDictionary[@"SUVerifyUpdateBeforeExtraction"] boolValue] ||
        ![host.infoDictionary[@"SURequireSignedFeed"] boolValue]) {
        [self setPhase:@"disabled" message:@"This build has no valid signed HTTPS update configuration. Download a release manually."];
        return self;
    }
    NSError *error = nil;
    NSBundle *framework = [NSBundle bundleWithPath:[host.privateFrameworksPath stringByAppendingPathComponent:@"Sparkle.framework"]];
    if (![framework loadAndReturnError:&error]) {
        [self setPhase:@"disabled" message:error.localizedDescription ?: @"Sparkle is missing from this application."];
        return self;
    }
    Class cls = NSClassFromString(@"SPUUpdater");
    _updater = [[cls alloc] initWithHostBundle:host applicationBundle:host userDriver:self delegate:self];
    // Storm is the sole scheduler. Sparkle must never download or restart silently.
    _updater.automaticallyChecksForUpdates = NO;
    _updater.automaticallyDownloadsUpdates = NO;
    _updater.sendsSystemProfile = NO;
    [_updater clearFeedURLFromUserDefaults];
    if (!_updater || ![_updater startUpdater:&error]) {
        [self setPhase:@"disabled" message:error.localizedDescription ?: @"Unable to start Sparkle."];
        _updater = nil;
    } else {
        [self setPhase:@"idle" message:@"Check for a newer version of Storm."];
    }
    return self;
}
- (NSString *)feedURLStringForUpdater:(SPUUpdater *)updater {
    return NSBundle.mainBundle.infoDictionary[self.preview ? @"StormPreviewFeedURL" : @"SUFeedURL"];
}
- (NSSet<NSString *> *)allowedChannelsForUpdater:(SPUUpdater *)updater {
    return self.preview ? [NSSet setWithObject:@"preview"] : [NSSet set];
}
- (BOOL)updater:(SPUUpdater *)updater shouldDownloadReleaseNotesForUpdate:(SUAppcastItem *)item { return NO; }
- (BOOL)updater:(SPUUpdater *)updater shouldPostponeRelaunchForUpdate:(SUAppcastItem *)item untilInvokingBlock:(void (^)(void))handler {
    if (self.authorized) return NO;
    self.postponedInstall = handler;
    [self setPhase:@"ready" message:@"Ready to restart and update."];
    return YES;
}
- (BOOL)command:(int)action {
    NSString *phase = self.snapshot[@"phase"];
    if (action == 0 || action == 1) {
        if (!self.updater.canCheckForUpdates ||
            ![@[@"idle", @"up_to_date", @"error"] containsObject:phase]) return NO;
        self.preview = action == 1;
        self.authorized = NO;
        [self.snapshot removeAllObjects];
        [self setPhase:@"checking" message:@"Checking for updates…"];
        [self.updater checkForUpdates];
        return YES;
    }
    if (action == 2 && [phase isEqual:@"available"] && self.choice) {
        void (^reply)(SPUUserUpdateChoice) = self.choice;
        self.choice = nil;
        [self setPhase:@"downloading" message:@"Downloading update…"];
        reply(SPUUserUpdateChoiceInstall);
        return YES;
    }
    if (action == 3 && (self.cancellation || [phase isEqual:@"available"])) {
        void (^cancel)(void) = self.cancellation;
        void (^reply)(SPUUserUpdateChoice) = self.choice;
        self.cancellation = nil;
        self.choice = nil;
        if (cancel) cancel();
        else if (reply) reply(SPUUserUpdateChoiceDismiss);
        [self setPhase:@"idle" message:@"Update postponed. You can check again later."];
        return YES;
    }
    if (action == 4 && [phase isEqual:@"ready"] && (self.choice || self.postponedInstall)) {
        void (^reply)(SPUUserUpdateChoice) = self.choice;
        void (^install)(void) = self.postponedInstall;
        self.choice = nil;
        self.postponedInstall = nil;
        self.authorized = YES;
        [self setPhase:@"installing" message:@"Installing update and restarting…"];
        // Avoid re-entering the GPUI entity borrow when Sparkle asks NSApp to quit.
        dispatch_async(dispatch_get_main_queue(), ^{
            if (install) install();
            else reply(SPUUserUpdateChoiceInstall);
        });
        return YES;
    }
    if (action == 5 && [phase isEqual:@"installing"] && self.authorized && self.retryTermination) {
        void (^retry)(void) = self.retryTermination;
        dispatch_async(dispatch_get_main_queue(), retry);
        return YES;
    }
    return NO;
}
- (void)showUpdatePermissionRequest:(SPUUpdatePermissionRequest *)request reply:(void (^)(SUUpdatePermissionResponse *))reply {
    reply([[NSClassFromString(@"SUUpdatePermissionResponse") alloc] initWithAutomaticUpdateChecks:NO sendSystemProfile:NO]);
}
- (void)showUserInitiatedUpdateCheckWithCancellation:(void (^)(void))cancellation {
    self.cancellation = cancellation;
    [self setPhase:@"checking" message:@"Checking for updates…"];
}
- (void)showUpdateFoundWithAppcastItem:(SUAppcastItem *)item state:(SPUUserUpdateState *)state reply:(void (^)(SPUUserUpdateChoice))reply {
    self.cancellation = nil;
    if (!StormSecureURL(item.fileURL) || item.informationOnlyUpdate) {
        reply(SPUUserUpdateChoiceDismiss);
        [self setPhase:@"error" message:@"The update does not contain a downloadable HTTPS archive."];
        return;
    }
    self.choice = reply;
    self.snapshot[@"version"] = item.displayVersionString;
    // Our feeds use plain-text descriptions. Do not fetch or render remote HTML.
    self.snapshot[@"notes"] = item.itemDescription ?: @"";
    self.snapshot[@"total"] = @(item.contentLength);
    [self setPhase:state.stage == SPUUserUpdateStageNotDownloaded ? @"available" : @"ready"
          message:state.stage == SPUUserUpdateStageNotDownloaded ? @"A new version is available." : @"Ready to restart and update."];
}
- (void)showUpdateReleaseNotesWithDownloadData:(SPUDownloadData *)data {}
- (void)showUpdateReleaseNotesFailedToDownloadWithError:(NSError *)error {}
- (void)showUpdateNotFoundWithError:(NSError *)error acknowledgement:(void (^)(void))ack {
    self.cancellation = nil;
    [self setPhase:@"up_to_date" message:@"You have the latest compatible version."];
    ack();
}
- (void)showUpdaterError:(NSError *)error acknowledgement:(void (^)(void))ack {
    self.cancellation = nil;
    self.choice = nil;
    self.postponedInstall = nil;
    self.retryTermination = nil;
    self.snapshot[@"retry"] = @NO;
    self.authorized = NO;
    [self setPhase:@"error" message:error.localizedDescription];
    ack();
}
- (void)showDownloadInitiatedWithCancellation:(void (^)(void))cancel {
    self.cancellation = cancel;
    self.snapshot[@"received"] = @0;
    [self setPhase:@"downloading" message:@"Downloading update…"];
}
- (void)showDownloadDidReceiveExpectedContentLength:(uint64_t)length { self.snapshot[@"total"] = @(length); }
- (void)showDownloadDidReceiveDataOfLength:(uint64_t)length {
    self.snapshot[@"received"] = @([self.snapshot[@"received"] unsignedLongLongValue] + length);
}
- (void)showDownloadDidStartExtractingUpdate {
    self.cancellation = nil;
    [self setPhase:@"extracting" message:@"Verifying and preparing update…"];
}
- (void)showExtractionReceivedProgress:(double)progress { self.snapshot[@"progress"] = @(progress); }
- (void)showReadyToInstallAndRelaunch:(void (^)(SPUUserUpdateChoice))reply {
    self.choice = reply;
    [self setPhase:@"ready" message:@"Ready to restart and update."];
}
- (void)showInstallingUpdateWithApplicationTerminated:(BOOL)terminated retryTerminatingApplication:(void (^)(void))retry {
    // A user-triggered retry remains covered by the same acknowledged checkpoint.
    self.retryTermination = terminated ? nil : retry;
    self.snapshot[@"retry"] = !terminated && self.authorized ? @YES : @NO;
    [self setPhase:@"installing" message:@"Installing update and restarting…"];
}
- (void)showUpdateInstalledAndRelaunched:(BOOL)relaunched acknowledgement:(void (^)(void))ack { ack(); }
- (void)dismissUpdateInstallation {}
- (void)showUpdateInFocus {}
@end

void *storm_updater_create(void) {
    if (!NSThread.isMainThread) return NULL;
    @autoreleasepool { return (__bridge_retained void *)[StormUpdater new]; }
}
char *storm_updater_snapshot(void *handle) {
    if (!handle || !NSThread.isMainThread) return NULL;
    @autoreleasepool {
        NSData *data = [NSJSONSerialization dataWithJSONObject:((__bridge StormUpdater *)handle).snapshot options:0 error:nil];
        NSString *json = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
        return json ? strdup(json.UTF8String) : NULL;
    }
}
void storm_updater_free_string(char *value) { free(value); }
bool storm_updater_command(void *handle, int action) {
    if (!handle || !NSThread.isMainThread) return false;
    @autoreleasepool { return [(__bridge StormUpdater *)handle command:action]; }
}
void storm_updater_destroy(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        StormUpdater *driver = (__bridge_transfer StormUpdater *)handle;
        driver.updater = nil;
        driver.choice = nil;
        driver.cancellation = nil;
        driver.postponedInstall = nil;
        driver.retryTermination = nil;
    }
}
