use super::{
    CFDataCreateMutable, CFDataGetBytePtr, CFDataGetLength, CGDataConsumerCreateWithCFData,
    CGPDFContextBeginPage, CGPDFContextClose, CGPDFContextCreate, CGPDFContextEndPage,
    CGPathCreateWithRect, CTFrameDraw, CTFramesetterSuggestFrameSizeWithConstraints, Native, Owned,
    Range, Rect, Size, font_typesetter, next_page,
};
use crate::print::{
    BoardPrintOptions, GroupPrintJob, GroupPrintOptions, OutlinePrintOptions, PageLayout,
    PrintCard, PrintFont, PrintOutlineEntry,
};
use std::{ffi::c_void, io, ptr::null, slice};

const CARD_WIDTH: f64 = 5.0 * 72.0;
const CARD_HEIGHT: f64 = 3.0 * 72.0;
const CARD_PADDING: f64 = 14.0;
const OUTLINE_ROW_HEIGHT: f64 = 34.0;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: isize) -> Native;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGContextSaveGState(context: Native);
    fn CGContextRestoreGState(context: Native);
    fn CGContextSetRGBFillColor(context: Native, red: f64, green: f64, blue: f64, alpha: f64);
    fn CGContextFillRect(context: Native, rect: Rect);
    fn CGContextSetRGBStrokeColor(context: Native, red: f64, green: f64, blue: f64, alpha: f64);
    fn CGContextStrokeRectWithWidth(context: Native, rect: Rect, width: f64);
    pub(super) fn CGContextDrawImage(context: Native, rect: Rect, image: Native);
    pub(super) fn CGImageGetWidth(image: Native) -> usize;
    pub(super) fn CGImageGetHeight(image: Native) -> usize;
}

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    fn CGImageSourceCreateWithData(data: Native, options: *const c_void) -> Native;
    fn CGImageSourceCreateImageAtIndex(
        source: Native,
        index: usize,
        options: *const c_void,
    ) -> Native;
}

pub(in crate::print) fn render_group(
    job: &GroupPrintJob,
    layout: &PageLayout,
    options: &GroupPrintOptions,
    save: impl FnOnce(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let landscape = job.landscape(layout, options);
    let (width, height) = layout.paper.dimensions();
    let page = Rect {
        x: 0.0,
        y: 0.0,
        width: if landscape { height } else { width },
        height: if landscape { width } else { height },
    };
    // SAFETY: Owned handles keep the PDF buffer, consumer, and context alive
    // through synchronous drawing and copying by the callback.
    unsafe {
        let output = Owned::new(CFDataCreateMutable(null(), 0), "group print PDF data")?;
        let consumer = Owned::new(
            CGDataConsumerCreateWithCFData(output.native()),
            "group print PDF consumer",
        )?;
        let context = Owned::new(
            CGPDFContextCreate(consumer.native(), &page, null()),
            "group print PDF context",
        )?;
        CGPDFContextBeginPage(context.native(), null());
        match job {
            GroupPrintJob::Board(cards) => {
                draw_board(&context, page, landscape, cards, &options.board)?;
            }
            GroupPrintJob::Outline {
                heading,
                entries,
                font,
            } => {
                let [top, right, bottom, left] = layout.print_margins();
                let area = Rect {
                    x: left,
                    y: bottom,
                    width: page.width - left - right,
                    height: page.height - top - bottom,
                };
                draw_outline(&context, area, heading, entries, font, &options.outline)?;
            }
        }
        CGPDFContextEndPage(context.native());
        CGPDFContextClose(context.native());
        let size = CFDataGetLength(output.native());
        let bytes = CFDataGetBytePtr(output.native());
        if size <= 0 || bytes.is_null() {
            return Err(io::Error::other("Could not produce a group print PDF."));
        }
        save(slice::from_raw_parts(bytes, size as usize))
    }
}

fn advance_page(context: &Owned) {
    // SAFETY: The caller has an open page in this PDF context.
    unsafe {
        CGPDFContextEndPage(context.native());
        CGPDFContextBeginPage(context.native(), null());
    }
}

fn tint(context: &Owned, area: Rect, color: [u8; 3]) {
    let [red, green, blue] = color.map(|component| 0.80 + f64::from(component) / 1275.0);
    // SAFETY: The context is drawing a page. Save and restore isolate the fill color.
    unsafe {
        CGContextSaveGState(context.native());
        CGContextSetRGBFillColor(context.native(), red, green, blue, 1.0);
        CGContextFillRect(context.native(), area);
        CGContextRestoreGState(context.native());
    }
}

struct Text {
    setter: Owned,
    length: isize,
}

impl Text {
    fn new(text: &str, font: &PrintFont, size: f64, bold: bool) -> io::Result<Self> {
        let (setter, length) = font_typesetter(text, &font.family, size, bold, &[])?;
        Ok(Self { setter, length })
    }

    fn size(&self, width: f64, limit: f64, offset: isize) -> Size {
        // SAFETY: The typesetter owns the attributed content. A null fit
        // pointer is valid when only the dimensions are needed.
        unsafe {
            CTFramesetterSuggestFrameSizeWithConstraints(
                self.setter.native(),
                Range {
                    location: offset,
                    length: 0,
                },
                std::ptr::null_mut(),
                Size {
                    width,
                    height: limit,
                },
                std::ptr::null_mut(),
            )
        }
    }

    fn height(&self, width: f64, limit: f64, offset: isize) -> f64 {
        self.size(width, limit, offset).height.ceil() + 2.0
    }

    fn draw(&self, context: &Owned, area: Rect, offset: &mut isize) -> io::Result<()> {
        // SAFETY: The path copies the supplied native rectangle.
        let path = Owned::new(
            unsafe { CGPathCreateWithRect(area, null()) },
            "group print text area",
        )?;
        if let Some(frame) = next_page(&self.setter, &path, offset, self.length)? {
            // SAFETY: Both frame and current PDF page are alive for the draw.
            unsafe { CTFrameDraw(frame.native(), context.native()) };
        }
        Ok(())
    }
}

fn board_slot(page: Rect, landscape: bool, slot: usize) -> Rect {
    let columns = if landscape { 2 } else { 1 };
    let rows = if landscape { 2 } else { 3 };
    let x = (page.width - columns as f64 * CARD_WIDTH) / 2.0;
    let top = (page.height + rows as f64 * CARD_HEIGHT) / 2.0;
    Rect {
        x: x + (slot % columns) as f64 * CARD_WIDTH,
        y: top - (slot / columns + 1) as f64 * CARD_HEIGHT,
        width: CARD_WIDTH,
        height: CARD_HEIGHT,
    }
}

pub(super) fn image_from_bytes(bytes: &[u8]) -> Option<Owned> {
    // SAFETY: CFData copies the byte slice. The source is retained while
    // requesting the first decoded image.
    unsafe {
        let data = Owned::new(
            CFDataCreate(null(), bytes.as_ptr(), bytes.len() as isize),
            "card image data",
        )
        .ok()?;
        let source = Owned::new(
            CGImageSourceCreateWithData(data.native(), null()),
            "card image source",
        )
        .ok()?;
        Owned::new(
            CGImageSourceCreateImageAtIndex(source.native(), 0, null()),
            "card image",
        )
        .ok()
    }
}

fn draw_thumbnail(context: &Owned, image: &Owned, area: Rect) {
    // SAFETY: The image and drawing context are alive. The size is drawn
    // proportionally and only if the decoded image dimensions are usable.
    unsafe {
        let width = CGImageGetWidth(image.native()) as f64;
        let height = CGImageGetHeight(image.native()) as f64;
        if width > 0.0 && height > 0.0 {
            let scale = (area.width / width).min(area.height / height);
            let width = width * scale;
            let height = height * scale;
            CGContextDrawImage(
                context.native(),
                Rect {
                    x: area.x + (area.width - width) / 2.0,
                    y: area.y + (area.height - height) / 2.0,
                    width,
                    height,
                },
                image.native(),
            );
        }
    }
}

fn numbered_title(title: &str, number: usize, numbered: bool) -> String {
    if numbered {
        format!("{number}. {title}").trim_end().to_owned()
    } else {
        title.to_owned()
    }
}

fn draw_board(
    context: &Owned,
    page: Rect,
    landscape: bool,
    cards: &[PrintCard],
    options: &BoardPrintOptions,
) -> io::Result<()> {
    let per_page = if landscape { 4 } else { 3 };
    let size = f64::from(options.font.size.clamp(6, 30));
    let mut slot = 0;
    let cards = cards
        .iter()
        .filter(|card| !options.omit_without_synopsis || !card.synopsis.trim().is_empty());
    for (index, card) in cards.enumerate() {
        let title = numbered_title(
            if options.titles { &card.title } else { "" },
            index + 1,
            options.numbers,
        );
        let title = Text::new(
            &title,
            &options.font,
            size,
            options.titles && options.bold_titles,
        )?;
        let thumbnail = card.image.as_deref().and_then(image_from_bytes);
        let keywords = if options.keywords && thumbnail.is_none() {
            card.keywords.join(", ")
        } else {
            String::new()
        };
        let keywords = Text::new(&keywords, &options.font, (size - 1.0).max(6.0), false)?;
        let body = Text::new(
            if thumbnail.is_none() {
                &card.synopsis
            } else {
                ""
            },
            &options.font,
            size,
            false,
        )?;
        let mut offset = 0;
        let mut keyword_offset = 0;
        loop {
            if slot > 0 && slot % per_page == 0 {
                advance_page(context);
            }
            let card_area = board_slot(page, landscape, slot % per_page);
            let mut area = Rect {
                x: card_area.x + CARD_PADDING,
                y: card_area.y + CARD_PADDING,
                width: card_area.width - 2.0 * CARD_PADDING,
                height: card_area.height - 2.0 * CARD_PADDING,
            };
            if title.length > 0 {
                let height = title.height(area.width, size * 2.75, 0).min(size * 2.75);
                let strip = Rect {
                    y: area.y + area.height - height,
                    height,
                    ..area
                };
                if options.titles
                    && options.label_colors
                    && let Some(color) = card.label_color
                {
                    tint(
                        context,
                        Rect {
                            x: strip.x - 4.0,
                            width: strip.width + 8.0,
                            ..strip
                        },
                        color,
                    );
                }
                title.draw(context, strip, &mut 0)?;
                area.height -= height + 4.0;
            }
            if keyword_offset < keywords.length {
                let height = keywords
                    .height(area.width, area.height, keyword_offset)
                    .min(area.height);
                let strip = Rect {
                    y: area.y + area.height - height,
                    height,
                    ..area
                };
                keywords.draw(context, strip, &mut keyword_offset)?;
                area.height -= height + 3.0;
            }
            if let Some(image) = &thumbnail {
                draw_thumbnail(context, image, area);
            } else if keyword_offset >= keywords.length && area.height >= size * 1.5 {
                body.draw(context, area, &mut offset)?;
            }
            if options.cutting_guides {
                // SAFETY: Rectangle fits on the active page. Stroke color
                // and line style are isolated from the rest of the job.
                unsafe {
                    CGContextSaveGState(context.native());
                    CGContextSetRGBStrokeColor(context.native(), 0.60, 0.60, 0.60, 1.0);
                    CGContextStrokeRectWithWidth(context.native(), card_area, 0.35);
                    CGContextRestoreGState(context.native());
                }
            }
            slot += 1;
            if offset >= body.length && keyword_offset >= keywords.length {
                break;
            }
        }
    }
    Ok(())
}

struct OutlinePage<'a> {
    context: &'a Owned,
    area: Rect,
    remaining: f64,
    font: &'a PrintFont,
    size: f64,
    page: usize,
}

impl OutlinePage<'_> {
    fn draw_footer(&self) -> io::Result<()> {
        let size = self.size.min(12.0);
        let text = Text::new(&format!("- {} -", self.page), self.font, size, false)?;
        let measured = text.size(self.area.width, self.area.y, 0);
        let width = measured.width.ceil() + 2.0;
        let height = measured.height.ceil() + 2.0;
        text.draw(
            self.context,
            Rect {
                x: self.area.x + (self.area.width - measured.width) / 2.0,
                y: (self.area.y - height) / 2.0,
                width,
                height,
            },
            &mut 0,
        )
    }

    fn advance(&mut self) -> io::Result<()> {
        self.draw_footer()?;
        advance_page(self.context);
        self.remaining = self.area.height;
        self.page += 1;
        Ok(())
    }

    fn draw(
        &mut self,
        text: &str,
        depth: usize,
        size: f64,
        bold: bool,
        color: Option<[u8; 3]>,
    ) -> io::Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        let indent = (depth as f64 * 14.0).min(self.area.width / 2.0);
        let width = self.area.width - indent;
        let text = Text::new(text, self.font, size, bold)?;
        let mut offset = 0;
        loop {
            if self.remaining < size * 1.5 {
                self.advance()?;
            }
            let height = text
                .height(width, self.remaining, offset)
                .min(self.remaining);
            let area = Rect {
                x: self.area.x + indent,
                y: self.area.y + self.remaining - height,
                width,
                height,
            };
            if let Some(color) = color {
                tint(self.context, area, color);
            }
            text.draw(self.context, area, &mut offset)?;
            self.remaining -= height;
            if offset >= text.length {
                return Ok(());
            }
            self.advance()?;
        }
    }
}

fn count_line(label: &str, value: usize, target: Option<usize>) -> String {
    match target {
        Some(target) => format!("{label}: {value} / {target}"),
        None => format!("{label}: {value}"),
    }
}

fn outline_metadata(entry: &PrintOutlineEntry, options: &OutlinePrintOptions) -> String {
    let mut fields = Vec::new();
    if let Some(status) = entry
        .status
        .as_deref()
        .filter(|status| options.status && !status.trim().is_empty())
    {
        fields.push(format!("Status: {status}"));
    }
    if options.custom_fields {
        fields.extend(
            entry
                .custom_fields
                .iter()
                .filter(|(_, value)| !value.trim().is_empty())
                .map(|(key, value)| format!("{key}: {value}")),
        );
    }
    if options.word_count {
        let target = entry.word_target.filter(|_| options.word_target);
        fields.push(count_line("Words", entry.words, target));
    }
    if options.character_count {
        let target = entry.character_target.filter(|_| options.character_target);
        fields.push(count_line("Characters", entry.characters, target));
    }
    fields.join("\n")
}

fn draw_outline(
    context: &Owned,
    area: Rect,
    heading: &str,
    entries: &[PrintOutlineEntry],
    font: &PrintFont,
    options: &OutlinePrintOptions,
) -> io::Result<()> {
    let font = options.font.as_ref().unwrap_or(font);
    let size = f64::from(font.size.clamp(6, 48));
    let mut outline = OutlinePage {
        context,
        area,
        remaining: area.height,
        font,
        size,
        page: 1,
    };
    if options.heading && !heading.is_empty() {
        outline.draw(heading, 0, size * 1.5, true, None)?;
        outline.remaining -= size;
    }
    let add_dedent_line = options.indentation
        && (options.synopsis
            || options.labels
            || options.status
            || options.keywords
            || options.custom_fields
            || options.word_count
            || options.character_count);
    let mut previous_depth = None;
    let mut number = 0;
    for entry in entries {
        let label = entry
            .label
            .as_deref()
            .filter(|label| options.labels && !label.trim().is_empty());
        let keywords = if options.keywords {
            entry
                .keywords
                .iter()
                .map(String::as_str)
                .filter(|keyword| !keyword.trim().is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            String::new()
        };
        let synopsis = if options.synopsis && !entry.synopsis.trim().is_empty() {
            &entry.synopsis
        } else {
            ""
        };
        let fields = outline_metadata(entry, options);
        let entry_title = if entry.title.trim().is_empty() {
            ""
        } else {
            &entry.title
        };
        if entry_title.is_empty()
            && label.is_none()
            && keywords.is_empty()
            && synopsis.is_empty()
            && fields.is_empty()
        {
            continue;
        }

        let depth = if options.indentation { entry.depth } else { 0 };
        let dedent_gap =
            if add_dedent_line && previous_depth.is_some_and(|previous| depth < previous) {
                (size * 1.5).ceil()
            } else {
                0.0
            };
        if outline.remaining < OUTLINE_ROW_HEIGHT.max(size * 1.5) + dedent_gap {
            outline.advance()?;
        } else {
            outline.remaining -= dedent_gap;
        }
        previous_depth = Some(depth);
        let start_page = outline.page;
        let start_remaining = outline.remaining;
        number += 1;
        let mut title = numbered_title(entry_title, number, options.numbers);
        if let Some(label) = label {
            if !title.is_empty() {
                title.push(' ');
            }
            use std::fmt::Write;
            write!(title, "({label})").expect("writing to a String succeeds");
        }
        let color = entry.label_color.filter(|_| label.is_some());
        outline.draw(&title, depth, size, true, color)?;
        outline.draw(&keywords, depth, size, false, None)?;
        outline.draw(synopsis, depth, size, false, None)?;
        outline.draw(&fields, depth, (size - 1.0).max(6.0), false, None)?;
        let gap = size * 0.75;
        // Short rows keep the default cadence. Wrapped text and metadata
        // expand the row, with the normal gap after its final line.
        outline.remaining = if outline.page == start_page {
            (outline.remaining - gap).min(start_remaining - OUTLINE_ROW_HEIGHT)
        } else {
            outline.remaining - gap
        };
    }
    outline.draw_footer()
}

#[cfg(test)]
#[path = "group_macos/tests.rs"]
mod tests;
