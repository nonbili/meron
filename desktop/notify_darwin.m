//go:build darwin && !server

#import <Foundation/Foundation.h>
#import <AppKit/AppKit.h>
#import <UserNotifications/UserNotifications.h>
#include <string.h>

extern void goNotificationClicked(char *account, char *threadID);
extern void goNotificationCopyCode(char *code);

// Notifications go through UserNotifications.framework (UNUserNotificationCenter):
// it asks the user for permission, which is what puts Meron in System Settings →
// Notifications, and current macOS releases show nothing for an app that has
// never asked. The framework needs a bundled app (it throws without a bundle
// identifier), so an unbundled run such as `wails3 dev` keeps the older
// NSUserNotification path, as do macOS releases before 10.14.
//
// This file is built without ARC: every object made here is released by hand,
// and a block that outlives the call holds +1 copies it releases itself.

// The action of a verification mail's "copy code" button.
static NSString *const MeronCopyCodeAction = @"meron.copy-code";

static BOOL meronUseUserNotifications(void) {
    if (@available(macOS 10.14, *)) {
        return [[NSBundle mainBundle] bundleIdentifier] != nil;
    }
    return NO;
}

// Hands a clicked notification's thread to Go. The strings are copied by Go
// before this returns, so the UTF8String buffers only need to live that long.
static void meronOpenThread(NSDictionary *info) {
    NSString *accountStr = @"";
    NSString *threadIDStr = @"";
    if ([info isKindOfClass:[NSDictionary class]]) {
        id accountObj = [info objectForKey:@"account"];
        if ([accountObj isKindOfClass:[NSString class]]) {
            accountStr = accountObj;
        }
        id threadIDObj = [info objectForKey:@"threadID"];
        if ([threadIDObj isKindOfClass:[NSString class]]) {
            threadIDStr = threadIDObj;
        }
    }
    goNotificationClicked((char *)[accountStr UTF8String], (char *)[threadIDStr UTF8String]);
}

// The code a verification mail's notification carries, or nil.
static NSString *meronCodeOf(NSDictionary *info) {
    if (![info isKindOfClass:[NSDictionary class]]) {
        return nil;
    }
    id codeObj = [info objectForKey:@"code"];
    if ([codeObj isKindOfClass:[NSString class]] && [codeObj length] > 0) {
        return codeObj;
    }
    return nil;
}

#pragma mark - UserNotifications

API_AVAILABLE(macos(10.14))
@interface MeronUNDelegate : NSObject <UNUserNotificationCenterDelegate>
@end

@implementation MeronUNDelegate
// Show the banner even when Meron is the frontmost app.
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
       willPresentNotification:(UNNotification *)notification
         withCompletionHandler:(void (^)(UNNotificationPresentationOptions))completionHandler {
    if (@available(macOS 11.0, *)) {
        completionHandler(UNNotificationPresentationOptionBanner | UNNotificationPresentationOptionList);
    } else {
        completionHandler(UNNotificationPresentationOptionAlert);
    }
}

- (void)userNotificationCenter:(UNUserNotificationCenter *)center
    didReceiveNotificationResponse:(UNNotificationResponse *)response
             withCompletionHandler:(void (^)(void))completionHandler {
    NSDictionary *info = response.notification.request.content.userInfo;
    NSString *action = response.actionIdentifier;
    if ([action isEqualToString:MeronCopyCodeAction]) {
        // The "copy code" button: put the code on the clipboard and leave the
        // window where it is.
        NSString *code = meronCodeOf(info);
        if (code != nil) {
            goNotificationCopyCode((char *)[code UTF8String]);
        }
    } else if ([action isEqualToString:UNNotificationDefaultActionIdentifier]) {
        meronOpenThread(info);
    }
    // A dismissal (UNNotificationDismissActionIdentifier) needs nothing.
    completionHandler();
}
@end

// Every "copy code" category Meron has registered, by identifier: this run's
// and, once loaded at startup (meronLoadCategories), earlier runs'. Setting
// the categories replaces the registered ones, so each set passes them all and
// older notifications keep their button. Touched only on the main queue.
static NSMutableDictionary<NSString *, UNNotificationCategory *> *meronCategories API_AVAILABLE(macos(10.14)) = nil;

static void meronSetCategories(void) API_AVAILABLE(macos(10.14)) {
    [[UNUserNotificationCenter currentNotificationCenter]
        setNotificationCategories:[NSSet setWithArray:[meronCategories allValues]]];
}

// Adds the categories earlier runs registered to meronCategories. Runs on the
// main queue.
static void meronLoadCategories(void) API_AVAILABLE(macos(10.14)) {
    if (meronCategories == nil) {
        meronCategories = [[NSMutableDictionary alloc] init];
    }
    [[UNUserNotificationCenter currentNotificationCenter]
        getNotificationCategoriesWithCompletionHandler:^(NSSet<UNNotificationCategory *> *registered) {
            [registered retain];
            dispatch_async(dispatch_get_main_queue(), ^{
                BOOL added = NO;
                for (UNNotificationCategory *category in registered) {
                    if ([meronCategories objectForKey:category.identifier] == nil) {
                        [meronCategories setObject:category forKey:category.identifier];
                        added = YES;
                    }
                }
                [registered release];
                if (added) {
                    meronSetCategories();
                }
            });
        }];
}

// The category whose action button reads `label`, registering it on first
// use: one per label, as a category's actions are fixed when it is registered
// and the label follows the app language. The identifier comes from the label,
// so it means the same button across launches. Runs on the main queue.
static NSString *meronCodeCategory(NSString *label) API_AVAILABLE(macos(10.14)) {
    NSString *identifier = [@"meron.code." stringByAppendingString:label];
    if (meronCategories == nil) {
        meronCategories = [[NSMutableDictionary alloc] init];
    }
    if ([meronCategories objectForKey:identifier] != nil) {
        return identifier;
    }
    UNNotificationAction *copy = [UNNotificationAction actionWithIdentifier:MeronCopyCodeAction
                                                                      title:label
                                                                    options:UNNotificationActionOptionNone];
    UNNotificationCategory *category = [UNNotificationCategory categoryWithIdentifier:identifier
                                                                              actions:@[ copy ]
                                                                    intentIdentifiers:@[]
                                                                              options:UNNotificationCategoryOptionNone];
    [meronCategories setObject:category forKey:identifier];
    meronSetCategories();
    return identifier;
}

#pragma mark - NSUserNotification fallback

@interface MeronNotificationDelegate : NSObject <NSUserNotificationCenterDelegate>
@end

@implementation MeronNotificationDelegate
// Show the banner even when Meron is the frontmost app.
- (BOOL)userNotificationCenter:(NSUserNotificationCenter *)center
     shouldPresentNotification:(NSUserNotification *)notification {
    return YES;
}

- (void)userNotificationCenter:(NSUserNotificationCenter *)center
        didActivateNotification:(NSUserNotification *)notification {
    NSDictionary *info = notification.userInfo;
    if (notification.activationType == NSUserNotificationActivationTypeActionButtonClicked) {
        NSString *code = meronCodeOf(info);
        if (code != nil) {
            goNotificationCopyCode((char *)[code UTF8String]);
            return;
        }
    }
    meronOpenThread(info);
}
@end

static id meronNotifyDelegate = nil;

#pragma mark - Entry points

// The permissions Meron asks for. Badge is included because once Meron is
// listed in System Settings → Notifications, its "Badge app icon" switch also
// gates the dock badge.
static const UNAuthorizationOptions MeronAuthorizationOptions API_AVAILABLE(macos(10.14)) =
    UNAuthorizationOptionAlert | UNAuthorizationOptionSound | UNAuthorizationOptionBadge;

// Whether this run has the user's answer to the permission request: until it
// does, a notification waits for the answer instead of being posted unseen.
// Touched only on the main queue.
static BOOL meronAuthorizationSettled = NO;

// Identifiers of notifications being added (addNotificationRequest not yet
// completed), and those of them withdrawn meanwhile: removing a delivered
// notification misses one still being added, so it is removed again once the
// add completes. Touched only on the main queue.
static NSMutableSet<NSString *> *meronAddingIdentifiers = nil;
static NSMutableSet<NSString *> *meronWithdrawnWhileAdding = nil;

// Identifiers of notifications waiting for that answer. Withdrawing one takes
// it out, so it is dropped instead of posted once the user answers. Touched
// only on the main queue.
static NSMutableSet<NSString *> *meronWaitingIdentifiers = nil;

// Asks for permission, then runs `then` (may be NULL) on the main queue. macOS
// prompts only while the answer is undetermined; after that the stored answer
// comes back at once. Runs on the main queue.
static void meronRequestAuthorization(void (^then)(void)) API_AVAILABLE(macos(10.14)) {
    void (^next)(void) = then != NULL ? Block_copy(then) : NULL;
    [[UNUserNotificationCenter currentNotificationCenter]
        requestAuthorizationWithOptions:MeronAuthorizationOptions
                      completionHandler:^(BOOL granted, NSError *error) {
                          if (error != nil) {
                              NSLog(@"meron: notification authorization failed: %@", error);
                          }
                          dispatch_async(dispatch_get_main_queue(), ^{
                              // An error leaves the answer unknown: the next
                              // notification asks again.
                              if (error == nil) {
                                  meronAuthorizationSettled = YES;
                              }
                              if (next != NULL) {
                                  next();
                                  Block_release(next);
                              }
                          });
                      }];
}

static NSString *meronStatusName(UNAuthorizationStatus status) API_AVAILABLE(macos(10.14)) {
    switch (status) {
        case UNAuthorizationStatusDenied:
            return @"denied";
        case UNAuthorizationStatusNotDetermined:
            return @"undetermined";
        default:
            // Authorized, provisional (and ephemeral) all deliver.
            return @"granted";
    }
}

// Sets the delegate that shows banners in front and hands clicks to Go. Runs
// on the main queue. It does not ask for permission: that waits until Meron
// has an account (see requestNotificationAuthorization), so a first launch
// does not open with a prompt the user has no reason to answer yet.
static void meronInstallDelegate(void) {
    if (meronNotifyDelegate != nil) {
        return;
    }
    if (meronUseUserNotifications()) {
        if (@available(macOS 10.14, *)) {
            meronNotifyDelegate = [[MeronUNDelegate alloc] init];
            [UNUserNotificationCenter currentNotificationCenter].delegate = meronNotifyDelegate;
            meronLoadCategories();
        }
        return;
    }
    meronNotifyDelegate = [[MeronNotificationDelegate alloc] init];
    [NSUserNotificationCenter defaultUserNotificationCenter].delegate = meronNotifyDelegate;
}

// Installs the delegate right away when called on the main thread, as main()
// does before the app finishes launching: a click on a notification that
// launched Meron is handed only to a delegate set by then.
void setupNotificationDelegate() {
    if ([NSThread isMainThread]) {
        meronInstallDelegate();
        return;
    }
    dispatch_async(dispatch_get_main_queue(), ^{
        meronInstallDelegate();
    });
}

// Asks for permission without waiting for the answer: called when Meron has
// an account to notify about (at launch, or once one is added).
void requestNotificationAuthorization() {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (meronUseUserNotifications()) {
            if (@available(macOS 10.14, *)) {
                meronRequestAuthorization(NULL);
            }
        }
    });
}

void deliverUserNotification(char *title, char *body, char *account, char *threadID, char *identifier, char *code, char *copyLabel) {
    // Owned (+1) copies, released by the block: the char* args are consumed
    // synchronously here, before Go frees them.
    NSString *t = [[NSString alloc] initWithUTF8String:title];
    NSString *b = [[NSString alloc] initWithUTF8String:body];
    NSString *acc = [[NSString alloc] initWithUTF8String:account];
    NSString *tid = [[NSString alloc] initWithUTF8String:threadID];
    NSString *ident = [[NSString alloc] initWithUTF8String:identifier];
    NSString *otp = [[NSString alloc] initWithUTF8String:code];
    NSString *label = [[NSString alloc] initWithUTF8String:copyLabel];
    dispatch_async(dispatch_get_main_queue(), ^{
        NSDictionary *info = @{@"account": acc, @"threadID": tid, @"code": otp};
        if (meronUseUserNotifications()) {
            if (@available(macOS 10.14, *)) {
                UNMutableNotificationContent *content = [[UNMutableNotificationContent alloc] init];
                content.title = t;
                content.body = b;
                content.userInfo = info;
                // The thread groups its notifications together in Notification Center.
                if (tid.length > 0) {
                    content.threadIdentifier = tid;
                }
                // Without a code there is no button: a click anywhere opens the thread.
                if (otp.length > 0 && label.length > 0) {
                    content.categoryIdentifier = meronCodeCategory(label);
                }
                UNNotificationRequest *request = [UNNotificationRequest requestWithIdentifier:ident
                                                                                      content:content
                                                                                      trigger:nil];
                [content release];
                void (^post)(void) = ^{
                    if (meronAddingIdentifiers == nil) {
                        meronAddingIdentifiers = [[NSMutableSet alloc] init];
                        meronWithdrawnWhileAdding = [[NSMutableSet alloc] init];
                    }
                    [meronAddingIdentifiers addObject:ident];
                    [[UNUserNotificationCenter currentNotificationCenter]
                        addNotificationRequest:request
                         withCompletionHandler:^(NSError *error) {
                             if (error != nil) {
                                 NSLog(@"meron: notification not delivered: %@", error);
                             }
                             dispatch_async(dispatch_get_main_queue(), ^{
                                 [meronAddingIdentifiers removeObject:ident];
                                 if ([meronWithdrawnWhileAdding containsObject:ident]) {
                                     [meronWithdrawnWhileAdding removeObject:ident];
                                     [[UNUserNotificationCenter currentNotificationCenter]
                                         removeDeliveredNotificationsWithIdentifiers:@[ ident ]];
                                 }
                             });
                         }];
                };
                if (meronAuthorizationSettled) {
                    post();
                } else {
                    // An account that came in without being added here (a
                    // restored backup, a synced profile) still gets asked,
                    // and the notification that prompted it is posted once
                    // the user answers, unless it was withdrawn meanwhile.
                    if (meronWaitingIdentifiers == nil) {
                        meronWaitingIdentifiers = [[NSMutableSet alloc] init];
                    }
                    [meronWaitingIdentifiers addObject:ident];
                    meronRequestAuthorization(^{
                        if ([meronWaitingIdentifiers containsObject:ident]) {
                            [meronWaitingIdentifiers removeObject:ident];
                if ([meronAddingIdentifiers containsObject:ident]) {
                    [meronWithdrawnWhileAdding addObject:ident];
                }
                            post();
                        }
                    });
                }
            }
        } else {
            NSUserNotification *n = [[NSUserNotification alloc] init];
            n.identifier = ident;
            n.title = t;
            n.informativeText = b;
            n.userInfo = info;
            n.hasActionButton = otp.length > 0;
            if (otp.length > 0) {
                n.actionButtonTitle = label;
            }
            [[NSUserNotificationCenter defaultUserNotificationCenter] deliverNotification:n];
            [n release];
        }
        [t release];
        [b release];
        [acc release];
        [tid release];
        [ident release];
        [otp release];
        [label release];
    });
}

// Withdraws a delivered notification by the identifier it was posted with.
void removeUserNotification(char *identifier) {
    NSString *ident = [[NSString alloc] initWithUTF8String:identifier];
    dispatch_async(dispatch_get_main_queue(), ^{
        if (meronUseUserNotifications()) {
            if (@available(macOS 10.14, *)) {
                [meronWaitingIdentifiers removeObject:ident];
                if ([meronAddingIdentifiers containsObject:ident]) {
                    [meronWithdrawnWhileAdding addObject:ident];
                }
                UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
                [center removeDeliveredNotificationsWithIdentifiers:@[ ident ]];
                [center removePendingNotificationRequestsWithIdentifiers:@[ ident ]];
            }
        } else {
            NSUserNotificationCenter *center = [NSUserNotificationCenter defaultUserNotificationCenter];
            for (NSUserNotification *n in center.deliveredNotifications) {
                if ([n.identifier isEqualToString:ident]) {
                    [center removeDeliveredNotification:n];
                    break;
                }
            }
        }
        [ident release];
    });
}

// The notification permission as the settings page shows it: "granted",
// "denied", "undetermined", or "unsupported" for a run without the framework
// (unbundled or before 10.14), whose old API asks for nothing. Blocks the
// calling (non-main) thread for the answer, at most two seconds.
char *notificationAuthorizationStatus() {
    if (!meronUseUserNotifications()) {
        return strdup("unsupported");
    }
    __block NSString *status = @"undetermined";
    if (@available(macOS 10.14, *)) {
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        [[UNUserNotificationCenter currentNotificationCenter]
            getNotificationSettingsWithCompletionHandler:^(UNNotificationSettings *settings) {
                status = meronStatusName(settings.authorizationStatus);
                dispatch_semaphore_signal(done);
            }];
        long timedOut = dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_SEC));
        dispatch_release(done);
        if (timedOut != 0) {
            // The callback may still write `status`: leave it alone.
            return strdup("undetermined");
        }
    }
    return strdup([status UTF8String]);
}

// Asks for permission and waits for the answer, at most `seconds`: the
// settings page's "Allow" button, shown while the answer is undetermined.
// Returns the status as notificationAuthorizationStatus does. Blocks the
// calling (non-main) thread.
char *requestNotificationAuthorizationAndWait(int seconds) {
    if (!meronUseUserNotifications()) {
        return strdup("unsupported");
    }
    if (@available(macOS 10.14, *)) {
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        dispatch_async(dispatch_get_main_queue(), ^{
            meronRequestAuthorization(^{
                dispatch_semaphore_signal(done);
            });
        });
        dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, (int64_t)seconds * NSEC_PER_SEC));
        dispatch_release(done);
    }
    return notificationAuthorizationStatus();
}

// Opens Meron's page in System Settings → Notifications, where a denial is
// undone.
void openNotificationSettings() {
    dispatch_async(dispatch_get_main_queue(), ^{
        NSString *bundleID = [[NSBundle mainBundle] bundleIdentifier];
        NSString *link = @"x-apple.systempreferences:com.apple.preference.notifications";
        if (bundleID != nil) {
            link = [link stringByAppendingFormat:@"?id=%@", bundleID];
        }
        NSURL *url = [NSURL URLWithString:link];
        if (url != nil) {
            [[NSWorkspace sharedWorkspace] openURL:url];
        }
    });
}
