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

// The categories registered so far, one per "copy code" button label: a
// category's actions are fixed when it is registered, and the label follows
// the app language. Touched only on the main queue.
static NSMutableDictionary<NSString *, NSString *> *meronCodeCategories = nil;

// The category whose action button reads `label`, registering it on first use.
// Runs on the main queue.
static NSString *meronCodeCategory(NSString *label) API_AVAILABLE(macos(10.14)) {
    if (meronCodeCategories == nil) {
        meronCodeCategories = [[NSMutableDictionary alloc] init];
    }
    NSString *existing = [meronCodeCategories objectForKey:label];
    if (existing != nil) {
        return existing;
    }
    NSString *identifier = [NSString stringWithFormat:@"meron.code.%lu", (unsigned long)meronCodeCategories.count];
    [meronCodeCategories setObject:identifier forKey:label];

    NSMutableSet<UNNotificationCategory *> *categories = [NSMutableSet set];
    for (NSString *title in meronCodeCategories) {
        UNNotificationAction *copy = [UNNotificationAction actionWithIdentifier:MeronCopyCodeAction
                                                                          title:title
                                                                        options:UNNotificationActionOptionNone];
        UNNotificationCategory *category =
            [UNNotificationCategory categoryWithIdentifier:[meronCodeCategories objectForKey:title]
                                                   actions:@[ copy ]
                                         intentIdentifiers:@[]
                                                   options:UNNotificationCategoryOptionNone];
        [categories addObject:category];
    }
    [[UNUserNotificationCenter currentNotificationCenter] setNotificationCategories:categories];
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

void setupNotificationDelegate() {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (meronNotifyDelegate != nil) {
            return;
        }
        if (meronUseUserNotifications()) {
            if (@available(macOS 10.14, *)) {
                UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
                meronNotifyDelegate = [[MeronUNDelegate alloc] init];
                center.delegate = meronNotifyDelegate;
                // Asks once; later launches get the stored answer without a
                // prompt. A denial is the user's to undo in System Settings.
                [center requestAuthorizationWithOptions:(UNAuthorizationOptionAlert | UNAuthorizationOptionSound |
                                                         UNAuthorizationOptionBadge)
                                      completionHandler:^(BOOL granted, NSError *error) {
                                          if (error != nil) {
                                              NSLog(@"meron: notification authorization failed: %@", error);
                                          }
                                      }];
            }
            return;
        }
        meronNotifyDelegate = [[MeronNotificationDelegate alloc] init];
        [NSUserNotificationCenter defaultUserNotificationCenter].delegate = meronNotifyDelegate;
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
                [[UNUserNotificationCenter currentNotificationCenter]
                    addNotificationRequest:request
                     withCompletionHandler:^(NSError *error) {
                         if (error != nil) {
                             NSLog(@"meron: notification not delivered: %@", error);
                         }
                     }];
                [content release];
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
                switch (settings.authorizationStatus) {
                    case UNAuthorizationStatusDenied:
                        status = @"denied";
                        break;
                    case UNAuthorizationStatusNotDetermined:
                        status = @"undetermined";
                        break;
                    default:
                        // Authorized, provisional (and ephemeral) all deliver.
                        status = @"granted";
                        break;
                }
                dispatch_semaphore_signal(done);
            }];
        dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_SEC));
        dispatch_release(done);
    }
    return strdup([status UTF8String]);
}

// Asks for permission again (a no-op prompt-wise once answered), then opens
// Meron's page in System Settings → Notifications, where a denial is undone.
void openNotificationSettings() {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (meronUseUserNotifications()) {
            if (@available(macOS 10.14, *)) {
                [[UNUserNotificationCenter currentNotificationCenter]
                    requestAuthorizationWithOptions:(UNAuthorizationOptionAlert | UNAuthorizationOptionSound |
                                                     UNAuthorizationOptionBadge)
                                  completionHandler:^(BOOL granted, NSError *error) {
                                  }];
            }
        }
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
