#import "ProjectReader.h"

static const NSUInteger maximumProjectBytes = 16 * 1024 * 1024;

NSDictionary *ScribblerProjectAtURL(NSURL *url, NSError **error) {
    NSFileHandle *file = [NSFileHandle fileHandleForReadingFromURL:url error:error];
    if (!file) {
        return nil;
    }
    NSData *data = [file readDataUpToLength:maximumProjectBytes + 1 error:error];
    [file closeAndReturnError:nil];
    if (!data) {
        return nil;
    }
    if (data.length <= maximumProjectBytes) {
        id envelope = [NSJSONSerialization JSONObjectWithData:data options:0 error:error];
        if ([envelope isKindOfClass:NSDictionary.class]
            && [envelope[@"version"] isEqual:@1]
            && [envelope[@"project"] isKindOfClass:NSDictionary.class]) {
            return envelope[@"project"];
        }
    }
    if (error && !*error) {
        *error = [NSError errorWithDomain:NSCocoaErrorDomain code:NSFileReadCorruptFileError userInfo:nil];
    }
    return nil;
}
