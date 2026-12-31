#include <CoreFoundation/CFPlugInCOM.h>
#include <CoreServices/CoreServices.h>
#import <Foundation/Foundation.h>

static void require(BOOL condition, NSString *message) {
    if (!condition) {
        fprintf(stderr, "%s\n", message.UTF8String);
        exit(EXIT_FAILURE);
    }
}

static NSURL *fixture(NSURL *directory, NSString *name, NSString *contents) {
    NSURL *url = [directory URLByAppendingPathComponent:name];
    require([contents writeToURL:url atomically:YES encoding:NSUTF8StringEncoding error:nil],
            @"Could not create fixture");
    return url;
}

static void check(MDImporterInterfaceStruct **importer, NSURL *url, NSString *expectedText) {
    NSData *before = [NSData dataWithContentsOfURL:url];
    NSMutableDictionary *attributes = [NSMutableDictionary dictionary];
    Boolean imported = (*importer)->ImporterImportData(importer,
        (__bridge CFMutableDictionaryRef)attributes, CFSTR("local.scribbler.rust.project"),
        (__bridge CFStringRef)url.path);
    require(imported == (expectedText != nil),
            [NSString stringWithFormat:@"%@ unexpected import result", url.lastPathComponent]);
    if (imported) {
        require([attributes[(__bridge NSString *)kMDItemDisplayName] isEqualToString:url.lastPathComponent],
                @"Wrong display name");
        require([attributes[(__bridge NSString *)kMDItemKind] isEqualToString:@"Scribbler Rust Project"],
                @"Wrong project kind");
        require(attributes[(__bridge NSString *)kMDItemTitle] == nil, @"Unexpected title");
        require(attributes[(__bridge NSString *)kMDItemAuthors] == nil, @"Unexpected authors");
        NSString *text = attributes[(__bridge NSString *)kMDItemTextContent];
        require([text isEqualToString:expectedText],
                [NSString stringWithFormat:@"%@ yielded %@", url.lastPathComponent, text]);
    } else {
        require(attributes.count == 0, @"Rejected file supplied metadata");
    }
    if (before) {
        require([before isEqualToData:[NSData dataWithContentsOfURL:url]], @"Importer modified fixture");
    }
}

int main(int argc, const char **argv) {
    @autoreleasepool {
        require(argc == 3, @"Expected importer bundle and fixture directory");
        NSURL *bundleURL = [NSURL fileURLWithPath:@(argv[1]) isDirectory:YES];
        CFPlugInRef plugin = CFPlugInCreate(NULL, (__bridge CFURLRef)bundleURL);
        require(plugin != NULL, @"Could not load importer bundle");
        CFArrayRef factories = CFPlugInFindFactoriesForPlugInTypeInPlugIn(kMDImporterTypeID, plugin);
        require(factories != NULL && CFArrayGetCount(factories) == 1, @"Missing Spotlight importer factory");
        CFUUIDRef factory = CFArrayGetValueAtIndex(factories, 0);
        IUnknownVTbl **instance = CFPlugInInstanceCreate(NULL, factory, kMDImporterTypeID);
        require(instance != NULL, @"Could not create importer instance");
        MDImporterInterfaceStruct **importer = NULL;
        require((*instance)->QueryInterface(instance, CFUUIDGetUUIDBytes(kMDImporterInterfaceID),
                                             (LPVOID *)&importer) == S_OK && importer != NULL,
                @"Missing Spotlight importer interface");
        (*instance)->Release(instance);
        CFRelease(factories);

        NSURL *directory = [NSURL fileURLWithPath:@(argv[2]) isDirectory:YES];
        NSString *project = @"{\"project\":{\"title\":\"excluded-title\",\"items\":["
            "{\"status\":\"excluded-status\",\"notes\":\"  Café \\n\",\"title\":\"repeat\","
            "\"metadata\":{\"keywords\":[\"excluded-keyword\"],\"notes\":\"excluded-custom\"},"
            "\"children\":[{\"synopsis\":\"nested\",\"text\":\"\\uD83D\\uDE80\",\"title\":\"\"}],"
            "\"rich_text\":{\"annotations\":[{\"body\":\"excluded-footnote\",\"kind\":\"footnote\"},"
            "{\"body\":\"comment\",\"kind\":\"comment\"},{\"kind\":\"comment\",\"body\":\"repeat\"}]},"
            "\"text\":\"body\",\"label\":\"excluded-label\"},"
            "{\"synopsis\":\"outline\",\"text\":\"repeat\"}]},\"version\":1}";
        NSString *expected = @"   Café \n repeat nested 🚀 comment repeat body outline repeat";
        NSURL *original = fixture(directory, @"Original.scbr", project);
        check(importer, original, expected);
        NSURL *renamed = [directory URLByAppendingPathComponent:@"Renamed.scbr"];
        require([[NSFileManager defaultManager] copyItemAtURL:original toURL:renamed error:nil], @"Copy failed");
        check(importer, renamed, expected);

        check(importer, fixture(directory, @"Legacy.scbr", @"{\"items\":[{\"text\":\"legacy\"}]}"), @" legacy");
        check(importer, fixture(directory, @"Empty.scbr", @"{\"version\":1,\"project\":{\"items\":[{}]}}"), @"");
        check(importer, fixture(directory, @"Unknown.scbr", @"{\"unknown\":{\"items\":[{\"text\":\"ignored\"}]}}"), @"");
        check(importer, fixture(directory, @"Unsupported.scbr", @"{\"version\":2,\"project\":{\"items\":[{\"text\":\"ignored\"}]}}"), @"");
        check(importer, fixture(directory, @"Partial.scbr", @"{\"version\":1,\"project\":{\"items\":[{\"text\":\"complete\",\"notes\":\"unfinished"), @" complete");
        check(importer, fixture(directory, @"Malformed.scbr", @"{\"items\":[{\"title\":\"ignored\"}]}?"), @"");
        NSURL *archive = [directory URLByAppendingPathComponent:@"Archive.zip"];
        NSTask *zip = [NSTask launchedTaskWithExecutableURL:[NSURL fileURLWithPath:@"/usr/bin/zip"]
                                                arguments:@[@"-q", @"-j", archive.path, original.path]
                                                    error:nil
                                       terminationHandler:nil];
        [zip waitUntilExit];
        require(zip && zip.terminationStatus == 0, @"Could not archive project fixture");
        check(importer, archive, nil);
        check(importer, fixture(directory, @"Component.json", project), nil);

        NSURL *large = fixture(directory, @"Large.scbr", @"");
        NSFileHandle *file = [NSFileHandle fileHandleForWritingToURL:large error:nil];
        require([file truncateAtOffset:16 * 1024 * 1024 + 1 error:nil], @"Could not create oversized fixture");
        [file closeAndReturnError:nil];
        check(importer, large, nil);

        NSURL *symlink = [directory URLByAppendingPathComponent:@"Link.scbr"];
        require([[NSFileManager defaultManager] createSymbolicLinkAtURL:symlink withDestinationURL:original error:nil],
                @"Could not create symlink fixture");
        check(importer, symlink, nil);
        NSMutableDictionary *attributes = [NSMutableDictionary dictionary];
        require(!(*importer)->ImporterImportData(importer, (__bridge CFMutableDictionaryRef)attributes,
                                                CFSTR("public.plain-text"), (__bridge CFStringRef)original.path),
                @"Unexpected import for unrelated type");
        (*importer)->Release(importer);
        CFRelease(plugin);
        puts("Packaged Spotlight importer extraction passed.");
    }
    return EXIT_SUCCESS;
}
