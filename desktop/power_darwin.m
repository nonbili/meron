#import <Foundation/Foundation.h>
#import <AppKit/AppKit.h>

extern void goSystemResumed(void);

// How long the screen has to have been locked, asleep or switched away from
// before coming back counts as a resume. A lock of a few seconds leaves the
// connections as they were, and reconnecting every account for it is waste.
static const NSTimeInterval MeronAwayThreshold = 60;

// Tells Go when the Mac comes back after its connections may have died, so the
// sidecar reconnects its IDLE watchers and resyncs:
//
// - NSWorkspaceDidWakeNotification: the Mac woke from sleep.
// - Coming back to the session after it was away: the screen unlocked
//   (com.apple.screenIsUnlocked), the user switched back to this account
//   (NSWorkspaceSessionDidBecomeActiveNotification), or the displays woke
//   (NSWorkspaceScreensDidWakeNotification, which also ends the screensaver's
//   display sleep). None of these wake the system, so DidWake never fires for
//   them, yet a long lock or screensaver stretch lets the network drop and
//   servers close idle sockets just the same. These count only once the
//   session was away for MeronAwayThreshold.
//
// Several of these arrive together (wake, then displays, then unlock); Go
// collapses the burst into one resume.
@interface MeronResumeObserver : NSObject {
    NSDate *awaySince;
}
@end

@implementation MeronResumeObserver
- (void)dealloc {
    [awaySince release];
    [super dealloc];
}

- (void)didWake:(NSNotification *)note {
    [self clearAway];
    goSystemResumed();
}

// The session went away: locked, switched out, or its displays slept. Keeps
// the earliest time, so a lock followed by display sleep counts from the lock.
- (void)wentAway:(NSNotification *)note {
    if (awaySince == nil) {
        awaySince = [[NSDate alloc] init];
    }
}

- (void)cameBack:(NSNotification *)note {
    if (awaySince == nil) {
        return;
    }
    NSTimeInterval away = -[awaySince timeIntervalSinceNow];
    [self clearAway];
    if (away >= MeronAwayThreshold) {
        goSystemResumed();
    }
}

- (void)clearAway {
    [awaySince release];
    awaySince = nil;
}
@end

static MeronResumeObserver *meronResumeObserver = nil;

void setupResumeObserver() {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (meronResumeObserver != nil) {
            return;
        }
        meronResumeObserver = [[MeronResumeObserver alloc] init];
        NSNotificationCenter *workspace = [[NSWorkspace sharedWorkspace] notificationCenter];
        [workspace addObserver:meronResumeObserver
                      selector:@selector(didWake:)
                          name:NSWorkspaceDidWakeNotification
                        object:nil];
        [workspace addObserver:meronResumeObserver
                      selector:@selector(wentAway:)
                          name:NSWorkspaceSessionDidResignActiveNotification
                        object:nil];
        [workspace addObserver:meronResumeObserver
                      selector:@selector(cameBack:)
                          name:NSWorkspaceSessionDidBecomeActiveNotification
                        object:nil];
        [workspace addObserver:meronResumeObserver
                      selector:@selector(wentAway:)
                          name:NSWorkspaceScreensDidSleepNotification
                        object:nil];
        [workspace addObserver:meronResumeObserver
                      selector:@selector(cameBack:)
                          name:NSWorkspaceScreensDidWakeNotification
                        object:nil];
        // Screen lock has no public NSWorkspace notification; the distributed
        // pair loginwindow posts is what lock-aware apps observe.
        NSDistributedNotificationCenter *distributed = [NSDistributedNotificationCenter defaultCenter];
        [distributed addObserver:meronResumeObserver
                        selector:@selector(wentAway:)
                            name:@"com.apple.screenIsLocked"
                          object:nil];
        [distributed addObserver:meronResumeObserver
                        selector:@selector(cameBack:)
                            name:@"com.apple.screenIsUnlocked"
                          object:nil];
    });
}

void teardownResumeObserver() {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (meronResumeObserver != nil) {
            [[[NSWorkspace sharedWorkspace] notificationCenter] removeObserver:meronResumeObserver];
            [[NSDistributedNotificationCenter defaultCenter] removeObserver:meronResumeObserver];
        }
    });
}
