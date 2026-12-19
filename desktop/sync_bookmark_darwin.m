//go:build darwin && !server

#import <AppKit/AppKit.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    NSURL *url;
    BOOL accessing;
} MeronSyncBookmarkHandle;

static char *copyNSString(NSString *str) {
    if (str == nil) return NULL;
    const char *utf8 = [str UTF8String];
    if (utf8 == NULL) return NULL;
    return strdup(utf8);
}

static void copyNSData(NSData *data, void **outBytes, int *outLen) {
    *outBytes = NULL;
    *outLen = 0;
    if (data == nil || data.length == 0) return;
    void *buf = malloc(data.length);
    if (buf == NULL) return;
    memcpy(buf, data.bytes, data.length);
    *outBytes = buf;
    *outLen = (int)data.length;
}

static NSData *createBookmarkForURL(NSURL *url, int sandboxed, NSError **outError) {
    NSError *err = nil;
    NSData *data = [url bookmarkDataWithOptions:NSURLBookmarkCreationWithSecurityScope
                 includingResourceValuesForKeys:nil
                                  relativeToURL:nil
                                          error:&err];
    if (data != nil || sandboxed) {
        if (outError != NULL) *outError = err;
        return data;
    }
    // Outside the App Sandbox, fall back to a regular bookmark so non-MAS
    // builds still persist the chosen directory cleanly.
    err = nil;
    data = [url bookmarkDataWithOptions:0
         includingResourceValuesForKeys:nil
                          relativeToURL:nil
                                  error:&err];
    if (outError != NULL) *outError = err;
    return data;
}

// Runs NSOpenPanel configured for directory selection on the main thread and
// immediately captures a security-scoped bookmark from panel.URL while the
// panel's sandbox grant is active.
// Returns 1 on selection, 0 on cancel, -1 on error.
int meronPickSyncFolder(
    const char *title,
    const char *defaultDir,
    int sandboxed,
    char **outPath,
    void **outBookmark,
    int *outBookmarkLen,
    char **outError
) {
    *outPath = NULL;
    *outBookmark = NULL;
    *outBookmarkLen = 0;
    *outError = NULL;

    @autoreleasepool {
        NSOpenPanel *panel = [NSOpenPanel openPanel];
        panel.canChooseDirectories = YES;
        panel.canChooseFiles = NO;
        panel.canCreateDirectories = YES;
        panel.allowsMultipleSelection = NO;

        if (title != NULL && title[0] != '\0') {
            NSString *nsTitle = [NSString stringWithUTF8String:title];
            if (nsTitle != nil) {
                panel.title = nsTitle;
                panel.message = nsTitle;
            }
        }
        if (defaultDir != NULL && defaultDir[0] != '\0') {
            NSString *nsDir = [NSString stringWithUTF8String:defaultDir];
            if (nsDir != nil) {
                panel.directoryURL = [NSURL fileURLWithPath:nsDir isDirectory:YES];
            }
        }

        NSModalResponse response = [panel runModal];
        if (response != NSModalResponseOK) {
            return 0;
        }
        NSURL *url = panel.URL;
        if (url == nil || url.path == nil) {
            return 0;
        }

        *outPath = copyNSString(url.path);
        NSError *err = nil;
        NSData *bookmark = createBookmarkForURL(url, sandboxed, &err);
        if (bookmark != nil) {
            copyNSData(bookmark, outBookmark, outBookmarkLen);
        } else if (sandboxed) {
            free(*outPath);
            *outPath = NULL;
            *outError = copyNSString(err.localizedDescription ?: @"Failed to create security-scoped bookmark");
            return -1;
        }
        return 1;
    }
}

int meronCreateSyncBookmark(
    const char *path,
    int sandboxed,
    void **outBookmark,
    int *outBookmarkLen,
    char **outError
) {
    *outBookmark = NULL;
    *outBookmarkLen = 0;
    *outError = NULL;

    @autoreleasepool {
        if (path == NULL || path[0] == '\0') {
            *outError = strdup("empty folder path");
            return -1;
        }
        NSString *nsPath = [NSString stringWithUTF8String:path];
        if (nsPath == nil) {
            *outError = strdup("invalid UTF-8 folder path");
            return -1;
        }
        NSURL *url = [NSURL fileURLWithPath:nsPath isDirectory:YES];
        NSError *err = nil;
        NSData *bookmark = createBookmarkForURL(url, sandboxed, &err);
        if (bookmark == nil) {
            *outError = copyNSString(err.localizedDescription ?: @"Failed to create folder bookmark");
            return -1;
        }
        copyNSData(bookmark, outBookmark, outBookmarkLen);
        return 0;
    }
}

int meronResolveSyncBookmark(
    const void *data,
    int dataLen,
    int sandboxed,
    char **outPath,
    void **outRefreshed,
    int *outRefreshedLen,
    void **outHandle,
    char **outError
) {
    *outPath = NULL;
    *outRefreshed = NULL;
    *outRefreshedLen = 0;
    *outHandle = NULL;
    *outError = NULL;

    @autoreleasepool {
        if (data == NULL || dataLen <= 0) {
            *outError = strdup("empty bookmark data");
            return -1;
        }
        NSData *nsData = [NSData dataWithBytes:data length:(NSUInteger)dataLen];
        BOOL isStale = NO;
        NSError *err = nil;
        NSURL *url = [NSURL URLByResolvingBookmarkData:nsData
                                               options:NSURLBookmarkResolutionWithSecurityScope
                                         relativeToURL:nil
                                   bookmarkDataIsStale:&isStale
                                                 error:&err];
        if (url == nil && !sandboxed) {
            isStale = NO;
            err = nil;
            url = [NSURL URLByResolvingBookmarkData:nsData
                                            options:0
                                      relativeToURL:nil
                                bookmarkDataIsStale:&isStale
                                              error:&err];
        }
        if (url == nil || url.path == nil) {
            *outError = copyNSString(err.localizedDescription ?: @"Failed to resolve sync folder bookmark");
            return -1;
        }

        BOOL accessing = [url startAccessingSecurityScopedResource];
        if (sandboxed && !accessing) {
            // Inside the sandbox the folder is unreachable without access.
            *outError = strdup("Could not access the sync folder; choose it again");
            return -1;
        }
        MeronSyncBookmarkHandle *handle = (MeronSyncBookmarkHandle *)malloc(sizeof(MeronSyncBookmarkHandle));
        if (handle != NULL) {
            handle->url = [url retain];
            handle->accessing = accessing;
            *outHandle = (void *)handle;
        }

        *outPath = copyNSString(url.path);
        if (isStale) {
            NSError *refreshErr = nil;
            NSData *refreshed = createBookmarkForURL(url, sandboxed, &refreshErr);
            if (refreshed != nil) {
                copyNSData(refreshed, outRefreshed, outRefreshedLen);
            }
        }
        return 0;
    }
}

void meronReleaseSyncBookmark(void *rawHandle) {
    if (rawHandle == NULL) return;
    @autoreleasepool {
        MeronSyncBookmarkHandle *handle = (MeronSyncBookmarkHandle *)rawHandle;
        if (handle->accessing && handle->url != nil) {
            [handle->url stopAccessingSecurityScopedResource];
        }
        if (handle->url != nil) {
            [handle->url release];
        }
        free(handle);
    }
}
