//go:build darwin && !server

#import <Foundation/Foundation.h>
#import <AppKit/AppKit.h>
#include <time.h>

extern void goSystemResumed(void);
extern void goSystemSuspending(void);

// How long the screen has to have been locked, asleep or switched away from
// before coming back counts as a resume. A lock of a few seconds leaves the
// connections as they were, and reconnecting every account for it is waste.
static const uint64_t MeronAwayThresholdNs = 60ull * NSEC_PER_SEC;

// Monotonic, counting sleep, so setting the clock doesn't change how long the
// session was away.
static uint64_t meronNow(void) {
    return clock_gettime_nsec_np(CLOCK_MONOTONIC);
}

// The ways the session can be away. They overlap (a lock is often followed by
// the displays sleeping), and each ends with its own notification.
typedef NS_OPTIONS(NSUInteger, MeronAwayReason) {
    MeronAwayLocked = 1 << 0,
    MeronAwayScreensAsleep = 1 << 1,
    MeronAwaySessionInactive = 1 << 2,
};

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
//   session was away for MeronAwayThresholdNs.
//
// NSWorkspaceWillSleepNotification tells Go a new sleep begins, so the wake
// that ends it isn't taken for part of the previous resume's burst.
//
// Several of these arrive together (wake, then displays, then unlock); Go
// collapses the burst into one resume.
@interface MeronResumeObserver : NSObject {
    MeronAwayReason away;
    // When the session last went from present to away, or when it was last
    // reconnected while still away, from meronNow; 0 while present.
    uint64_t awaySince;
}
@end

@implementation MeronResumeObserver

- (void)willSleep:(NSNotification *)note {
    goSystemSuspending();
}

// The wake resumes; whatever is still away (usually the lock) counts from now.
- (void)didWake:(NSNotification *)note {
    awaySince = away != 0 ? meronNow() : 0;
    goSystemResumed();
}

- (void)screenLocked:(NSNotification *)note { [self wentAway:MeronAwayLocked]; }
- (void)screenUnlocked:(NSNotification *)note { [self cameBack:MeronAwayLocked]; }
- (void)screensSlept:(NSNotification *)note { [self wentAway:MeronAwayScreensAsleep]; }
- (void)screensWoke:(NSNotification *)note { [self cameBack:MeronAwayScreensAsleep]; }
- (void)sessionResigned:(NSNotification *)note { [self wentAway:MeronAwaySessionInactive]; }
- (void)sessionBecameActive:(NSNotification *)note { [self cameBack:MeronAwaySessionInactive]; }

// Keeps the earliest time, so a lock followed by display sleep counts from the
// lock.
- (void)wentAway:(MeronAwayReason)reason {
    away |= reason;
    if (awaySince == 0) {
        awaySince = meronNow();
    }
}

// One way of being away ended. Resumes once the session was away long enough,
// even if it is still away another way (the displays woke at the lock screen),
// and then counts what remains from now. A short return that leaves the
// session still away keeps the clock running, so a display waking briefly
// during a long lock doesn't lose the lock's time.
- (void)cameBack:(MeronAwayReason)reason {
    away &= ~reason;
    if (awaySince == 0) {
        return;
    }
    uint64_t now = meronNow();
    if (now - awaySince >= MeronAwayThresholdNs) {
        awaySince = away != 0 ? now : 0;
        goSystemResumed();
    } else if (away == 0) {
        awaySince = 0;
    }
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
        struct { SEL selector; NSString *name; } workspaceEvents[] = {
            { @selector(willSleep:), NSWorkspaceWillSleepNotification },
            { @selector(didWake:), NSWorkspaceDidWakeNotification },
            { @selector(sessionResigned:), NSWorkspaceSessionDidResignActiveNotification },
            { @selector(sessionBecameActive:), NSWorkspaceSessionDidBecomeActiveNotification },
            { @selector(screensSlept:), NSWorkspaceScreensDidSleepNotification },
            { @selector(screensWoke:), NSWorkspaceScreensDidWakeNotification },
        };
        for (size_t i = 0; i < sizeof(workspaceEvents) / sizeof(workspaceEvents[0]); i++) {
            [workspace addObserver:meronResumeObserver
                          selector:workspaceEvents[i].selector
                              name:workspaceEvents[i].name
                            object:nil];
        }
        // Screen lock has no public NSWorkspace notification; the distributed
        // pair loginwindow posts is what lock-aware apps observe. By default
        // AppKit holds distributed notifications back while the app is
        // inactive, which Meron usually is when the screen locks; the lock
        // time is measured from delivery, so it has to arrive at once.
        NSDistributedNotificationCenter *distributed = [NSDistributedNotificationCenter defaultCenter];
        [distributed addObserver:meronResumeObserver
                        selector:@selector(screenLocked:)
                            name:@"com.apple.screenIsLocked"
                          object:nil
              suspensionBehavior:NSNotificationSuspensionBehaviorDeliverImmediately];
        [distributed addObserver:meronResumeObserver
                        selector:@selector(screenUnlocked:)
                            name:@"com.apple.screenIsUnlocked"
                          object:nil
              suspensionBehavior:NSNotificationSuspensionBehaviorDeliverImmediately];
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
