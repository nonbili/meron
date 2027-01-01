//go:build darwin && !server

#import <Foundation/Foundation.h>
#import <AppKit/AppKit.h>

extern void goSystemAppearanceChanged(int dark);
extern void goSystemClockChanged(char *format);
extern void goSystemDatesChanged(char *locale, int firstDay);

// The system appearance is read from the AppleInterfaceStyle default rather
// than NSApp.effectiveAppearance: setAppAppearanceDark pins NSApp to the app's
// own theme, so its effective appearance no longer reflects the system. The
// default is "Dark" while the system is dark (Auto included) and absent in
// light mode; AppleInterfaceThemeChangedNotification fires when it flips.
@interface MeronAppearanceObserver : NSObject
@end

@implementation MeronAppearanceObserver
- (void)themeChanged:(NSNotification *)note {
    [self report];
}

- (void)report {
    NSString *style = [[NSUserDefaults standardUserDefaults] stringForKey:@"AppleInterfaceStyle"];
    goSystemAppearanceChanged([@"Dark" isEqualToString:style] ? 1 : 0);
}

// The "j" template is the hour as the user has it, the 24-hour time switch in
// System Settings included.
- (void)reportClock:(NSNotification *)note {
    NSString *format = [NSDateFormatter dateFormatFromTemplate:@"j"
                                                       options:0
                                                        locale:[NSLocale autoupdatingCurrentLocale]];
    if (format != nil) {
        goSystemClockChanged((char *)format.UTF8String);
    }
}

// The region and "First day of week" in System Settings. NSCalendar numbers
// Sunday 1.
- (void)reportDates:(NSNotification *)note {
    NSString *locale = [NSLocale autoupdatingCurrentLocale].localeIdentifier;
    NSInteger firstDay = [NSCalendar autoupdatingCurrentCalendar].firstWeekday;
    goSystemDatesChanged((char *)locale.UTF8String, (int)firstDay - 1);
}
@end

static MeronAppearanceObserver *meronAppearanceObserver = nil;

void setupAppearanceObserver() {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (meronAppearanceObserver == nil) {
            meronAppearanceObserver = [[MeronAppearanceObserver alloc] init];
        }
        [[NSDistributedNotificationCenter defaultCenter]
            addObserver:meronAppearanceObserver
               selector:@selector(themeChanged:)
                   name:@"AppleInterfaceThemeChangedNotification"
                 object:nil];
        // Coming back to the app covers a change that wasn't announced.
        for (NSNotificationName name in @[ NSCurrentLocaleDidChangeNotification, NSApplicationDidBecomeActiveNotification ]) {
            [[NSNotificationCenter defaultCenter] addObserver:meronAppearanceObserver
                                                     selector:@selector(reportClock:)
                                                         name:name
                                                       object:nil];
            [[NSNotificationCenter defaultCenter] addObserver:meronAppearanceObserver
                                                     selector:@selector(reportDates:)
                                                         name:name
                                                       object:nil];
        }
        [meronAppearanceObserver reportClock:nil];
        [meronAppearanceObserver reportDates:nil];
        [meronAppearanceObserver report];
    });
}

void teardownAppearanceObserver() {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (meronAppearanceObserver != nil) {
            [[NSDistributedNotificationCenter defaultCenter]
                removeObserver:meronAppearanceObserver];
            [[NSNotificationCenter defaultCenter] removeObserver:meronAppearanceObserver];
        }
    });
}
