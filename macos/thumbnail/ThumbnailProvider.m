#import <AppKit/AppKit.h>
#import <QuickLookThumbnailing/QuickLookThumbnailing.h>

#import "../quicklook/ProjectReader.h"

static NSString *boundedLine(id value, NSUInteger limit) {
    if (![value isKindOfClass:NSString.class]) {
        return @"";
    }
    NSString *text = value;
    // Search only the prefix needed for the thumbnail.
    NSRange prefix = NSMakeRange(0, MIN(text.length, limit));
    NSRange newline = [text rangeOfCharacterFromSet:NSCharacterSet.newlineCharacterSet options:0 range:prefix];
    if (newline.location != NSNotFound) {
        return [text substringToIndex:newline.location];
    }
    if (text.length <= limit) {
        return text;
    }
    NSRange last = [text rangeOfComposedCharacterSequenceAtIndex:limit];
    return [[text substringToIndex:last.location] stringByAppendingString:@"…"];
}

@interface ScribblerThumbnailProvider : QLThumbnailProvider
@end

@implementation ScribblerThumbnailProvider
- (void)provideThumbnailForFileRequest:(QLFileThumbnailRequest *)request
                     completionHandler:(void (^)(QLThumbnailReply *, NSError *))handler {
    NSError *error = nil;
    NSDictionary *project = ScribblerProjectAtURL(request.fileURL, &error);
    if (!project) {
        handler(nil, error);
        return;
    }
    NSString *title = boundedLine(project[@"title"], 120);
    if (!title.length) {
        title = boundedLine(request.fileURL.lastPathComponent.stringByDeletingPathExtension, 120);
    }
    CGSize size = request.maximumSize;
    QLThumbnailReply *reply = [QLThumbnailReply replyWithContextSize:size currentContextDrawingBlock:^BOOL {
        NSRect bounds = NSMakeRect(0, 0, size.width, size.height);
        [[NSColor colorWithSRGBRed:0.96 green:0.94 blue:0.88 alpha:1] setFill];
        NSRectFill(bounds);
        CGFloat inset = size.width * 0.10;
        CGFloat top = size.height * 0.84;
        [[NSColor colorWithSRGBRed:0.07 green:0.41 blue:0.36 alpha:1] setFill];
        NSRectFill(NSMakeRect(inset, top, size.width - 2 * inset, MAX(1, size.height * 0.025)));
        NSMutableParagraphStyle *paragraph = [[NSMutableParagraphStyle alloc] init];
        paragraph.lineBreakMode = NSLineBreakByTruncatingTail;
        NSDictionary *attributes = @{
            NSFontAttributeName: [NSFont systemFontOfSize:MAX(8, size.width * 0.09) weight:NSFontWeightSemibold],
            NSForegroundColorAttributeName: [NSColor colorWithSRGBRed:0.11 green:0.20 blue:0.19 alpha:1],
            NSParagraphStyleAttributeName: paragraph
        };
        [title drawInRect:NSMakeRect(inset, 0, size.width - 2 * inset, top - inset)
           withAttributes:attributes];
        return YES;
    }];
    handler(reply, nil);
}
@end
