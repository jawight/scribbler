#include <CoreFoundation/CFPlugInCOM.h>
#include <CoreServices/CoreServices.h>
#import <Foundation/Foundation.h>
#include <fcntl.h>
#include <stdatomic.h>
#include <sys/stat.h>
#include <unistd.h>

static NSString *const projectKind = @"Scribbler Rust Project";
static NSString *const projectType = @"local.scribbler.rust.project";
static const NSUInteger maximumProjectBytes = 16 * 1024 * 1024;
static const unsigned maximumDepth = 128;

typedef enum {
    Ignore, Root, Project, Items, Item, RichText, Annotations, Annotation
} Scope;

typedef struct {
    const unsigned char *bytes;
    NSUInteger length;
    NSUInteger offset;
    BOOL invalid;
    BOOL versionSeen;
    BOOL versionSupported;
    BOOL envelopeSeen;
    __unsafe_unretained NSMutableString *legacyText;
    __unsafe_unretained NSMutableString *projectText;
} Reader;

static unsigned char peek(Reader *reader) {
    while (reader->offset < reader->length) {
        unsigned char byte = reader->bytes[reader->offset];
        if (byte != ' ' && byte != '\n' && byte != '\r' && byte != '\t') {
            return byte;
        }
        reader->offset++;
    }
    return 0;
}

static BOOL reject(Reader *reader) {
    reader->invalid = reader->offset < reader->length;
    return NO;
}

static BOOL consume(Reader *reader, unsigned char expected) {
    if (peek(reader) != expected) {
        return reject(reader);
    }
    reader->offset++;
    return YES;
}

static NSString *readString(Reader *reader) {
    NSUInteger start = reader->offset++;
    while (reader->offset < reader->length) {
        unsigned char byte = reader->bytes[reader->offset++];
        if (byte == '\\' && reader->offset < reader->length) {
            reader->offset++;
        } else if (byte == '"') {
            NSData *data = [NSData dataWithBytesNoCopy:(void *)(reader->bytes + start)
                                              length:reader->offset - start
                                        freeWhenDone:NO];
            NSString *value = [NSJSONSerialization JSONObjectWithData:data
                                                               options:NSJSONReadingFragmentsAllowed
                                                                 error:nil];
            if (!value) {
                reader->invalid = YES;
            }
            return value;
        }
    }
    return nil;
}

static void appendText(NSMutableString *text, NSString *value) {
    if (value.length) {
        [text appendString:@" "];
        [text appendString:value];
    }
}

static BOOL readValue(Reader *reader, Scope scope, NSMutableString *text, unsigned depth);

static BOOL readArray(Reader *reader, Scope scope, NSMutableString *text, unsigned depth) {
    reader->offset++;
    if (peek(reader) == ']') {
        reader->offset++;
        return YES;
    }
    Scope entry = scope == Items ? Item : (scope == Annotations ? Annotation : Ignore);
    do {
        @autoreleasepool {
            if (!readValue(reader, entry, text, depth + 1)) {
                return NO;
            }
        }
        if (peek(reader) == ']') {
            reader->offset++;
            return YES;
        }
    } while (consume(reader, ','));
    return NO;
}

static Scope memberScope(Scope scope, NSString *key) {
    switch (scope) {
        case Root: case Project:
            if ([key isEqualToString:@"items"]) return Items;
            if (scope == Root && [key isEqualToString:@"project"]) return Project;
            break;
        case Item:
            if ([key isEqualToString:@"children"]) return Items;
            if ([key isEqualToString:@"rich_text"]) return RichText;
            break;
        case RichText:
            if ([key isEqualToString:@"annotations"]) return Annotations;
            break;
        default:
            break;
    }
    return Ignore;
}

static BOOL isTextField(NSString *key) {
    return [key isEqualToString:@"title"] || [key isEqualToString:@"text"]
        || [key isEqualToString:@"synopsis"] || [key isEqualToString:@"notes"];
}

static BOOL readObject(Reader *reader, Scope scope, NSMutableString *text, unsigned depth) {
    reader->offset++;
    if (peek(reader) == '}') {
        reader->offset++;
        return YES;
    }
    NSString *annotationKind = nil;
    NSString *annotationBody = nil;
    BOOL complete = NO;
    do {
        @autoreleasepool {
            if (peek(reader) != '"') {
                reject(reader);
                break;
            }
            NSString *key = readString(reader);
            if (!key || !consume(reader, ':')) {
                break;
            }
            unsigned char token = peek(reader);
            Scope next = memberScope(scope, key);
            if (scope == Root && [key isEqualToString:@"version"]) {
                reader->versionSeen = YES;
                NSUInteger start = reader->offset;
                if (!readValue(reader, Ignore, text, depth + 1)) {
                    break;
                }
                reader->versionSupported = token == '1' && reader->offset - start == 1;
            } else if (token == '"' && ((scope == Item && isTextField(key)) ||
                                        (scope == Annotation && ([key isEqualToString:@"body"] ||
                                                                  [key isEqualToString:@"kind"])))) {
                NSString *value = readString(reader);
                if (!value) {
                    break;
                }
                if (scope == Item) {
                    appendText(text, value);
                } else if ([key isEqualToString:@"body"]) {
                    annotationBody = value;
                } else {
                    annotationKind = value;
                }
            } else {
                NSMutableString *destination = text;
                if (next == Project) {
                    reader->envelopeSeen = YES;
                    destination = reader->projectText;
                }
                if (!readValue(reader, next, destination, depth + 1)) {
                    break;
                }
            }
            if (peek(reader) == '}') {
                reader->offset++;
                complete = YES;
                break;
            }
        }
    } while (consume(reader, ','));
    if ([annotationKind isEqualToString:@"comment"]) {
        appendText(text, annotationBody);
    }
    return complete;
}

static BOOL isDelimiter(unsigned char byte) {
    return byte == ' ' || byte == '\n' || byte == '\r' || byte == '\t'
        || byte == ',' || byte == ']' || byte == '}';
}

static BOOL readValue(Reader *reader, Scope scope, NSMutableString *text, unsigned depth) {
    if (depth >= maximumDepth) {
        reader->invalid = YES;
        return NO;
    }
    switch (peek(reader)) {
        case '{':
            return readObject(reader, scope == Items || scope == Annotations ? Ignore : scope,
                              text, depth);
        case '[':
            return readArray(reader, scope, text, depth);
        case '"':
            return readString(reader) != nil;
        default: {
            NSUInteger start = reader->offset;
            while (reader->offset < reader->length && !isDelimiter(reader->bytes[reader->offset])) {
                reader->offset++;
            }
            if (start == reader->offset) {
                return reject(reader);
            }
            NSData *data = [NSData dataWithBytesNoCopy:(void *)(reader->bytes + start)
                                              length:reader->offset - start
                                        freeWhenDone:NO];
            id value = [NSJSONSerialization JSONObjectWithData:data
                                                       options:NSJSONReadingFragmentsAllowed
                                                         error:nil];
            if (!value) {
                reader->invalid = YES;
                return NO;
            }
            return YES;
        }
    }
}

static NSString *searchableText(NSData *data) {
    NSMutableString *legacyText = [NSMutableString string];
    NSMutableString *projectText = [NSMutableString string];
    Reader reader = {
        .bytes = data.bytes, .length = data.length,
        .legacyText = legacyText, .projectText = projectText,
    };
    if (peek(&reader) != '{') {
        return @"";
    }
    if (readObject(&reader, Root, legacyText, 0)) {
        peek(&reader);
        if (reader.offset != reader.length) {
            return @"";
        }
    }
    if (reader.invalid) {
        return @"";
    }
    if (reader.versionSeen && reader.envelopeSeen) {
        return reader.versionSupported ? projectText : @"";
    }
    return legacyText;
}

static NSData *readProject(NSURL *url) {
    int descriptor = open(url.fileSystemRepresentation, O_RDONLY | O_CLOEXEC | O_NONBLOCK | O_NOFOLLOW);
    if (descriptor < 0) {
        return nil;
    }
    struct stat info;
    NSData *data = nil;
    if (fstat(descriptor, &info) == 0 && S_ISREG(info.st_mode)
        && info.st_size >= 0 && (uint64_t)info.st_size <= maximumProjectBytes) {
        NSFileHandle *file = [[NSFileHandle alloc] initWithFileDescriptor:descriptor closeOnDealloc:YES];
        data = [file readDataUpToLength:maximumProjectBytes + 1 error:nil];
        [file closeAndReturnError:nil];
        if (data.length > maximumProjectBytes) {
            data = nil;
        }
    } else {
        close(descriptor);
    }
    return data;
}

static Boolean importProject(void *unused __attribute__((unused)), CFMutableDictionaryRef attributes,
                             CFStringRef contentType, CFStringRef path) {
    @autoreleasepool {
        if (!path || !contentType || !CFEqual(contentType, (__bridge CFStringRef)projectType)) {
            return false;
        }
        NSURL *url = [NSURL fileURLWithPath:(__bridge NSString *)path];
        if ([url.pathExtension caseInsensitiveCompare:@"scbr"] != NSOrderedSame) {
            return false;
        }
        NSData *data = readProject(url);
        if (!data) {
            return false;
        }
        CFDictionarySetValue(attributes, kMDItemDisplayName, (__bridge CFStringRef)url.lastPathComponent);
        CFDictionarySetValue(attributes, kMDItemKind, (__bridge CFStringRef)projectKind);
        CFDictionarySetValue(attributes, kMDItemTextContent, (__bridge CFStringRef)searchableText(data));
        return true;
    }
}

// The first field is the COM interface pointer returned to CFPlugIn.
typedef struct {
    MDImporterInterfaceStruct *interface;
    _Atomic ULONG references;
} ProjectImporter;

static CFUUIDRef factoryID(void) {
    return CFUUIDGetConstantUUIDWithBytes(NULL, 0x2B, 0x01, 0xE4, 0x69, 0xB6, 0xD8,
                                         0x40, 0x2F, 0x8A, 0x66, 0x4A, 0x2A,
                                         0x86, 0x0C, 0xB2, 0x19);
}

static ULONG STDMETHODCALLTYPE retainImporter(void *pointer) {
    ProjectImporter *importer = pointer;
    return atomic_fetch_add(&importer->references, 1) + 1;
}

static ULONG STDMETHODCALLTYPE releaseImporter(void *pointer) {
    ProjectImporter *importer = pointer;
    ULONG remaining = atomic_fetch_sub(&importer->references, 1) - 1;
    if (remaining == 0) {
        free(importer);
        CFPlugInRemoveInstanceForFactory(factoryID());
    }
    return remaining;
}

static HRESULT STDMETHODCALLTYPE queryInterface(void *pointer, REFIID requested, LPVOID *result) {
    CFUUIDRef interfaceID = CFUUIDCreateFromUUIDBytes(NULL, requested);
    Boolean supported = CFEqual(interfaceID, kMDImporterInterfaceID) ||
                        CFEqual(interfaceID, IUnknownUUID);
    CFRelease(interfaceID);
    if (!supported) {
        *result = NULL;
        return E_NOINTERFACE;
    }
    retainImporter(pointer);
    *result = pointer;
    return S_OK;
}

static MDImporterInterfaceStruct projectInterface = {
    .QueryInterface = queryInterface,
    .AddRef = retainImporter,
    .Release = releaseImporter,
    .ImporterImportData = importProject,
};

__attribute__((visibility("default")))
void *ScribblerSpotlightFactory(CFAllocatorRef unused __attribute__((unused)), CFUUIDRef type) {
    if (!CFEqual(type, kMDImporterTypeID)) {
        return NULL;
    }
    ProjectImporter *importer = malloc(sizeof(*importer));
    if (!importer) {
        return NULL;
    }
    importer->interface = &projectInterface;
    atomic_init(&importer->references, 1);
    CFPlugInAddInstanceForFactory(factoryID());
    return importer;
}
