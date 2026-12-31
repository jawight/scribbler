#import <QuickLookUI/QuickLookUI.h>
#import "../quicklook/ProjectReader.h"

static NSString *text(id value, NSUInteger limit) {
    if (![value isKindOfClass:NSString.class]) {
        return @"";
    }
    NSString *string = value;
    if (string.length <= limit) {
        return string;
    }
    NSRange boundary = [string rangeOfComposedCharacterSequenceAtIndex:limit];
    return [[string substringToIndex:boundary.location] stringByAppendingString:@"…"];
}

static NSString *escapeHTML(NSString *value) {
    NSString *result = [value stringByReplacingOccurrencesOfString:@"&" withString:@"&amp;"];
    result = [result stringByReplacingOccurrencesOfString:@"<" withString:@"&lt;"];
    return [result stringByReplacingOccurrencesOfString:@">" withString:@"&gt;"];
}

static void appendItems(NSMutableString *html, id items, NSUInteger depth, NSUInteger *remaining) {
    if (depth == 8 || ![items isKindOfClass:NSArray.class] || !*remaining) {
        return;
    }
    for (id item in items) {
        if (!*remaining) {
            break;
        }
        if (![item isKindOfClass:NSDictionary.class] || [item[@"kind"] isEqual:@"trash"]) {
            continue;
        }
        --*remaining;
        NSUInteger heading = MIN(depth + 2, 6);
        [html appendFormat:@"<section><h%lu>%@</h%lu>", heading, escapeHTML(text(item[@"title"], 160)), heading];
        NSString *body = text(item[@"text"], 1600);
        if (body.length) {
            [html appendFormat:@"<p>%@</p>", escapeHTML(body)];
        }
        appendItems(html, item[@"children"], depth + 1, remaining);
        [html appendString:@"</section>"];
    }
}

NSData *ScribblerPreviewData(NSDictionary *project, NSString *title) {
    NSMutableString *html = [NSMutableString stringWithString:
        @"<!doctype html><html><head><meta charset='utf-8'><style>"
        "html{color-scheme:light dark}body{font:16px system-ui;padding:2rem;max-width:52rem;margin:auto}"
        "section{padding-left:.8rem;border-left:1px solid #8885}p{white-space:pre-wrap;overflow-wrap:anywhere}"
        "</style></head><body>"];
    [html appendFormat:@"<h1>%@</h1>", escapeHTML(title)];
    NSUInteger remaining = 48;
    appendItems(html, project[@"items"], 0, &remaining);
    if (!remaining) {
        [html appendString:@"<p>Additional content available in Scribbler.</p>"];
    }
    [html appendString:@"</body></html>"];
    return [html dataUsingEncoding:NSUTF8StringEncoding];
}

@interface ScribblerPreviewProvider : QLPreviewProvider <QLPreviewingController>
@end

@implementation ScribblerPreviewProvider
- (void)providePreviewForFileRequest:(QLFilePreviewRequest *)request
                   completionHandler:(void (^)(QLPreviewReply *, NSError *))handler {
    NSError *error = nil;
    NSDictionary *project = ScribblerProjectAtURL(request.fileURL, &error);
    if (!project) {
        handler(nil, error);
        return;
    }
    NSString *title = text(project[@"title"], 160);
    if (!title.length) {
        title = text(request.fileURL.lastPathComponent.stringByDeletingPathExtension, 160);
    }
    QLPreviewReply *reply = [[QLPreviewReply alloc] initWithDataOfContentType:UTTypeHTML
                                                               contentSize:CGSizeMake(680, 740)
                                                         dataCreationBlock:^NSData *(QLPreviewReply *preview, NSError **failure) {
        (void)preview;
        (void)failure;
        return ScribblerPreviewData(project, title);
    }];
    reply.title = title;
    handler(reply, nil);
}
@end
