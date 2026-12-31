mod group;
pub mod keep_with_next;
mod research;
pub use group::{
    BoardPrintOptions, GroupPrintJob, GroupPrintOptions, OutlinePrintOptions, PrintCard, PrintFont,
    PrintOutlineEntry, show_group_print_panel, write_group_pdf,
};
pub use research::{ImageScale, ResearchPrintJob, show_research_print_panel};

use serde::{Deserialize, Serialize};
use std::{io, path::Path};

use crate::rich_text::{FontFormat, FormatSpan, ParagraphStyle};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Paper {
    #[default]
    Letter,
    A4,
    Legal,
    PaperbackFiveByEight,
    PaperbackSixByNine,
    PaperbackFivePointZeroSixBySevenPointEightOne,
}

impl Paper {
    pub const ALL: [Self; 6] = [
        Self::Letter,
        Self::A4,
        Self::Legal,
        Self::PaperbackFiveByEight,
        Self::PaperbackSixByNine,
        Self::PaperbackFivePointZeroSixBySevenPointEightOne,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Letter => "US Letter",
            Self::A4 => "A4",
            Self::Legal => "US Legal",
            Self::PaperbackFiveByEight => "5 × 8 in",
            Self::PaperbackSixByNine => "6 × 9 in",
            Self::PaperbackFivePointZeroSixBySevenPointEightOne => "5.06 × 7.81 in",
        }
    }

    pub fn dimensions(self) -> (f64, f64) {
        match self {
            Self::Letter => (612.0, 792.0),
            Self::A4 => (595.28, 841.89),
            Self::Legal => (612.0, 1008.0),
            Self::PaperbackFiveByEight => (360.0, 576.0),
            Self::PaperbackSixByNine => (432.0, 648.0),
            Self::PaperbackFivePointZeroSixBySevenPointEightOne => (364.32, 562.32),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FootnoteDivider {
    None,
    #[default]
    Short,
    Centered,
    FullWidth,
}

impl FootnoteDivider {
    pub const ALL: [Self; 4] = [Self::None, Self::Short, Self::Centered, Self::FullWidth];

    pub fn name(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Short => "Short rule",
            Self::Centered => "Centered rule",
            Self::FullWidth => "Full width",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PageFont {
    #[default]
    Serif,
    Courier,
    SansSerif,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PageMargins {
    pub top: u16,
    pub right: u16,
    pub bottom: u16,
    pub left: u16,
}

impl PageMargins {
    pub fn uniform(points: u16) -> Self {
        Self {
            top: points,
            right: points,
            bottom: points,
            left: points,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct PageLayout {
    pub paper: Paper,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paper_size_millipoints: Option<[u32; 2]>,
    #[serde(skip_serializing_if = "page_font_is_default")]
    pub font: PageFont,
    pub landscape: bool,
    pub margin_points: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub margins: Option<PageMargins>,
    pub header: String,
    pub footer: String,
    pub footnote_divider: FootnoteDivider,
    pub widow_orphan_protection: bool,
}

impl Default for PageLayout {
    fn default() -> Self {
        Self {
            paper: Paper::Letter,
            paper_size_millipoints: None,
            font: PageFont::default(),
            landscape: false,
            margin_points: 72,
            margins: None,
            header: String::new(),
            footer: String::new(),
            footnote_divider: FootnoteDivider::default(),
            widow_orphan_protection: false,
        }
    }
}

fn page_font_is_default(font: &PageFont) -> bool {
    *font == PageFont::default()
}

impl PageLayout {
    fn portrait_dimensions(&self) -> (f64, f64) {
        self.paper_size_millipoints
            .filter(|[width, height]| *width > 24_000 && *height > 24_000)
            .map_or_else(
                || self.paper.dimensions(),
                |[width, height]| (f64::from(width) / 1000.0, f64::from(height) / 1000.0),
            )
    }

    pub fn use_system_paper_size(&mut self) {
        self.paper = Paper::default();
        #[cfg(target_os = "macos")]
        {
            self.paper_size_millipoints = system_paper_size();
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.paper_size_millipoints = None;
        }
    }

    pub fn dimensions(&self) -> (f64, f64) {
        let (width, height) = self.portrait_dimensions();
        if self.landscape {
            (height, width)
        } else {
            (width, height)
        }
    }

    pub fn margins(&self) -> PageMargins {
        self.margins
            .unwrap_or_else(|| PageMargins::uniform(self.margin_points))
    }

    pub const MIN_TEXT_EXTENT: f64 = 24.0;

    /// Keep a usable text area even when loading margins set for a bigger sheet.
    pub fn fitted_margins(&self) -> [f64; 4] {
        fn fit(first: u16, second: u16, extent: f64) -> (f64, f64) {
            let (first, second) = (f64::from(first), f64::from(second));
            let scale = (extent / (first + second)).min(1.0);
            (first * scale, second * scale)
        }

        let (width, height) = self.dimensions();
        let PageMargins {
            top,
            right,
            bottom,
            left,
        } = self.margins();
        let (left, right) = fit(left, right, width - Self::MIN_TEXT_EXTENT);
        let (top, bottom) = fit(top, bottom, height - Self::MIN_TEXT_EXTENT);
        [top, right, bottom, left]
    }

    #[cfg(target_os = "macos")]
    fn print_margins(&self) -> [f64; 4] {
        if self.margins.is_some() {
            self.fitted_margins()
        } else {
            [f64::from(self.margin_points.clamp(36, 144)); 4]
        }
    }

    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

/// An explicit page break in manuscript text.
pub const MANUSCRIPT_PAGE_BREAK: &str = "\u{c}";

/// An annotation reference offset in the newline-joined, compiled manuscript.
#[derive(Clone)]
pub struct Footnote {
    pub offset: usize,
    pub number: usize,
    pub body: String,
}

#[derive(Clone)]
pub struct PdfProofLink {
    pub start: usize,
    pub destination: crate::pdf_proof::Destination,
}

#[derive(Debug)]
pub struct ScriptMarginNumber {
    pub(crate) paragraph: usize,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) left: bool,
    pub(crate) right: bool,
    pub(crate) number: usize,
    pub(crate) font: Option<FontFormat>,
}

#[derive(Clone, Copy, Default)]
pub struct PdfBody<'a> {
    pub footnotes: &'a [Footnote],
    pub formats: &'a [FormatSpan],
    pub proof_links: &'a [PdfProofLink],
    pub paragraphs: &'a [ParagraphStyle],
    pub script_numbers: &'a [ScriptMarginNumber],
    pub numbered_digits: &'a [FormatSpan<Option<FontFormat>>],
}

/// Typesets document sections in writing order and saves a printable PDF.
pub fn write_pdf(sections: &[&str], path: &Path) -> io::Result<()> {
    write_pdf_with_layout(sections, &PageLayout::default(), path)
}

pub fn write_pdf_with_layout(
    sections: &[&str],
    layout: &PageLayout,
    path: &Path,
) -> io::Result<()> {
    write_pdf_with_fields(sections, layout, &|_| None, path)
}

pub fn write_pdf_with_fields(
    sections: &[&str],
    layout: &PageLayout,
    field: &dyn Fn(&str) -> Option<String>,
    path: &Path,
) -> io::Result<()> {
    write_pdf_with_footnotes(sections, &[], layout, field, path)
}

pub fn write_pdf_with_footnotes(
    sections: &[&str],
    footnotes: &[Footnote],
    layout: &PageLayout,
    field: &dyn Fn(&str) -> Option<String>,
    path: &Path,
) -> io::Result<()> {
    write_pdf_document(
        sections,
        PdfBody {
            footnotes,
            ..PdfBody::default()
        },
        layout,
        field,
        path,
        false,
    )
}

/// Measures the compiled body at print scale without rendering a PDF or laying out footnote bodies.
pub fn count_compiled_pages(
    text: &str,
    footnotes: &[Footnote],
    formats: &[FormatSpan],
    layout: &PageLayout,
) -> io::Result<u64> {
    if text.trim().is_empty() && !text.contains(MANUSCRIPT_PAGE_BREAK) {
        return Ok(0);
    }
    #[cfg(target_os = "macos")]
    {
        macos::count_compiled_pages(text, footnotes, formats, layout)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (footnotes, formats, layout);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Compiled page measurement requires macOS.",
        ))
    }
}

/// Saves compiled body text with explicit page breaks and per-page counters.
pub fn write_compiled_pdf(
    sections: &[&str],
    footnotes: &[Footnote],
    layout: &PageLayout,
    field: &dyn Fn(&str) -> Option<String>,
    path: &Path,
) -> io::Result<()> {
    write_compiled_pdf_with_formats(sections, footnotes, &[], layout, field, path)
}

pub fn write_compiled_pdf_with_formats(
    sections: &[&str],
    footnotes: &[Footnote],
    formats: &[FormatSpan],
    layout: &PageLayout,
    field: &dyn Fn(&str) -> Option<String>,
    path: &Path,
) -> io::Result<()> {
    write_compiled_pdf_with_body(
        sections,
        PdfBody {
            footnotes,
            formats,
            ..PdfBody::default()
        },
        layout,
        field,
        path,
    )
}

pub fn write_compiled_pdf_with_body(
    sections: &[&str],
    body: PdfBody<'_>,
    layout: &PageLayout,
    field: &dyn Fn(&str) -> Option<String>,
    path: &Path,
) -> io::Result<()> {
    write_pdf_document(sections, body, layout, field, path, true)
}

fn write_pdf_document(
    sections: &[&str],
    body: PdfBody<'_>,
    layout: &PageLayout,
    field: &dyn Fn(&str) -> Option<String>,
    path: &Path,
    compiled: bool,
) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let text = sections.join("\n");
        macos::render(&text, body, layout, field, compiled, |data| {
            crate::writing::write_output(data, path)
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (sections, body, layout, field, path, compiled);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Print output requires macOS.",
        ))
    }
}

/// Presents the system print panel. Returns false if the print operation was cancelled.
pub fn show_print_panel(sections: &[&str]) -> io::Result<bool> {
    show_print_panel_with_layout(sections, &PageLayout::default())
}

pub fn show_print_panel_with_layout(sections: &[&str], layout: &PageLayout) -> io::Result<bool> {
    show_print_panel_with_fields(sections, layout, &|_| None)
}

pub fn show_print_panel_with_fields(
    sections: &[&str],
    layout: &PageLayout,
    field: &dyn Fn(&str) -> Option<String>,
) -> io::Result<bool> {
    show_print_panel_with_footnotes(sections, &[], layout, field)
}

pub fn show_print_panel_with_footnotes(
    sections: &[&str],
    footnotes: &[Footnote],
    layout: &PageLayout,
    field: &dyn Fn(&str) -> Option<String>,
) -> io::Result<bool> {
    show_print_panel_document(
        sections,
        PdfBody {
            footnotes,
            ..Default::default()
        },
        layout,
        field,
        false,
    )
}

/// Prints compiled body text using the same pagination as PDF Compile.
pub fn show_compiled_print_panel(
    sections: &[&str],
    footnotes: &[Footnote],
    layout: &PageLayout,
    field: &dyn Fn(&str) -> Option<String>,
) -> io::Result<bool> {
    show_compiled_print_panel_with_formats(sections, footnotes, &[], layout, field)
}

pub fn show_compiled_print_panel_with_formats(
    sections: &[&str],
    footnotes: &[Footnote],
    formats: &[FormatSpan],
    layout: &PageLayout,
    field: &dyn Fn(&str) -> Option<String>,
) -> io::Result<bool> {
    show_compiled_print_panel_with_body(
        sections,
        PdfBody {
            footnotes,
            formats,
            ..Default::default()
        },
        layout,
        field,
    )
}

pub fn show_compiled_print_panel_with_body(
    sections: &[&str],
    body: PdfBody<'_>,
    layout: &PageLayout,
    field: &dyn Fn(&str) -> Option<String>,
) -> io::Result<bool> {
    show_print_panel_document(sections, body, layout, field, true)
}

pub fn show_manuscript_print_panel(
    text: &str,
    body: PdfBody<'_>,
    layout: &PageLayout,
) -> io::Result<bool> {
    show_print_panel_document(&[text], body, layout, &|_| None, false)
}

fn show_print_panel_document(
    sections: &[&str],
    body: PdfBody<'_>,
    layout: &PageLayout,
    field: &dyn Fn(&str) -> Option<String>,
    compiled: bool,
) -> io::Result<bool> {
    #[cfg(target_os = "macos")]
    {
        let mut printed = false;
        macos::render(
            &sections.join("\n"),
            body,
            layout,
            field,
            compiled,
            |data| {
                printed = if compiled {
                    print_pdf_with_settings(
                        data,
                        Some((layout.portrait_dimensions(), layout.landscape)),
                        false,
                        None,
                    )?
                } else {
                    print_pdf(data)?
                };
                Ok(())
            },
        )?;
        Ok(printed)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (sections, body, layout, field, compiled);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Printing requires macOS.",
        ))
    }
}

#[cfg(target_os = "macos")]
#[repr(C)]
struct PaperSize {
    width: f64,
    height: f64,
}

// SAFETY: CGSize contains two consecutive 64-bit CGFloat values.
#[cfg(target_os = "macos")]
unsafe impl objc2::encode::Encode for PaperSize {
    const ENCODING: objc2::encode::Encoding =
        objc2::encode::Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}

#[cfg(target_os = "macos")]
fn system_paper_size() -> Option<[u32; 2]> {
    use objc2::{MainThreadMarker, class, msg_send, rc::Retained, runtime::AnyObject};

    let _main_thread = MainThreadMarker::new()?;
    // SAFETY: AppKit access stays on the main thread. NSPrintInfo supplies
    // a CGSize and NSPrintingOrientation in the corresponding ABI types.
    let (size, landscape) = unsafe {
        let info: Retained<AnyObject> = msg_send![class!(NSPrintInfo), sharedPrintInfo];
        let size: PaperSize = msg_send![&*info, paperSize];
        let orientation: isize = msg_send![&*info, orientation];
        (size, orientation == 1)
    };
    let (width, height) = if landscape {
        (size.height, size.width)
    } else {
        (size.width, size.height)
    };
    [width, height]
        .into_iter()
        .all(|points| points.is_finite() && points > PageLayout::MIN_TEXT_EXTENT)
        .then(|| {
            [
                (width * 1000.0).round() as u32,
                (height * 1000.0).round() as u32,
            ]
        })
}

#[cfg(target_os = "macos")]
fn print_pdf(pdf: &[u8]) -> io::Result<bool> {
    print_pdf_with_paper(pdf, None, None)
}

#[cfg(target_os = "macos")]
fn print_pdf_with_paper(
    pdf: &[u8],
    paper: Option<(Paper, bool)>,
    job_name: Option<&str>,
) -> io::Result<bool> {
    let paper = paper.map(|(paper, landscape)| (paper.dimensions(), landscape));
    print_pdf_with_settings(pdf, paper, paper.is_none(), job_name)
}

#[cfg(target_os = "macos")]
fn print_pdf_with_settings(
    pdf: &[u8],
    paper: Option<((f64, f64), bool)>,
    auto_rotate: bool,
    job_name: Option<&str>,
) -> io::Result<bool> {
    use objc2::{
        MainThreadMarker, class, msg_send,
        rc::Retained,
        runtime::{AnyObject, Bool},
    };

    #[link(name = "PDFKit", kind = "framework")]
    unsafe extern "C" {}

    MainThreadMarker::new()
        .ok_or_else(|| io::Error::other("Printing requires the main thread."))?;
    // NSData copies the bytes. The other retained objects stay alive until the
    // modal AppKit operation finishes. PDFPrintPageScaleDownToFit is 2.
    unsafe {
        let data: Retained<AnyObject> = msg_send![class!(NSData), dataWithBytes: pdf.as_ptr().cast::<std::ffi::c_void>(), length: pdf.len()];
        let document: Option<Retained<AnyObject>> =
            msg_send![msg_send![class!(PDFDocument), alloc], initWithData: &*data];
        let document = document.ok_or_else(|| io::Error::other("Could not open the PDF."))?;
        let shared: Retained<AnyObject> = msg_send![class!(NSPrintInfo), sharedPrintInfo];
        let settings = if let Some(((width, height), landscape)) = paper {
            let settings: Retained<AnyObject> = msg_send![&*shared, copy];
            let () = msg_send![&*settings, setOrientation: 0_isize];
            let () = msg_send![&*settings, setPaperSize: PaperSize { width, height }];
            let () = msg_send![&*settings, setOrientation: isize::from(landscape)];
            let () = msg_send![&*settings, setLeftMargin: 0.0_f64];
            let () = msg_send![&*settings, setRightMargin: 0.0_f64];
            let () = msg_send![&*settings, setTopMargin: 0.0_f64];
            let () = msg_send![&*settings, setBottomMargin: 0.0_f64];
            settings
        } else {
            shared
        };
        let scale = if auto_rotate { 2_isize } else { 0_isize };
        let auto_rotate = Bool::new(auto_rotate);
        let operation: Option<Retained<AnyObject>> = msg_send![
            &*document, printOperationForPrintInfo: &*settings, scalingMode: scale, autoRotate: auto_rotate
        ];
        let operation =
            operation.ok_or_else(|| io::Error::other("Could not create a print operation."))?;
        if let Some(job_name) = job_name {
            let title = objc2_foundation::NSString::from_str(job_name);
            let () = msg_send![&*operation, setJobTitle: &*title];
        }
        let () = msg_send![&*operation, setShowsPrintPanel: Bool::YES];
        let () = msg_send![&*operation, setShowsProgressPanel: Bool::YES];
        let printed: Bool = msg_send![&*operation, runOperation];
        Ok(printed.as_bool())
    }
}

#[cfg(target_os = "macos")]
mod macos {
    #[path = "group_macos.rs"]
    mod group_macos;
    pub(super) use group_macos::render_group;
    #[path = "research_macos.rs"]
    mod research_macos;
    pub(super) use research_macos::render_image;

    use super::{Footnote, FootnoteDivider, FormatSpan, MANUSCRIPT_PAGE_BREAK, PageLayout};
    use std::fmt::Write as _;
    use std::{
        ffi::c_void,
        io,
        ptr::{NonNull, null, null_mut},
        slice,
    };

    use super::keep_with_next::{Line, keep_adjusted_end};
    use super::{FontFormat, ParagraphStyle, PdfBody, PdfProofLink, ScriptMarginNumber};
    use crate::rich_text::{
        ParagraphAlignment, ParagraphKeep, ParagraphTabStop, TabAlignment, paragraph_breaks,
        remap_paragraph_styles,
    };

    type Native = *mut c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Range {
        location: isize,
        length: isize,
    }

    #[derive(Clone, Copy)]
    #[repr(C)]
    struct Rect {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    }

    #[repr(C)]
    struct Size {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    struct Point {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    struct ParagraphSetting {
        specifier: u32,
        size: usize,
        value: *const c_void,
    }

    impl ParagraphSetting {
        fn new<T>(specifier: u32, value: &T) -> Self {
            Self {
                specifier,
                size: std::mem::size_of::<T>(),
                value: (value as *const T).cast(),
            }
        }
    }

    const UTF8: u32 = 0x08000100;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithBytes(
            allocator: *const c_void,
            bytes: *const u8,
            length: isize,
            encoding: u32,
            external: u8,
        ) -> Native;
        static kCFTypeArrayCallBacks: u8;
        fn CFArrayCreate(
            allocator: Native,
            values: *const Native,
            count: isize,
            callbacks: Native,
        ) -> Native;
        fn CFArrayGetCount(array: Native) -> isize;
        fn CFArrayGetValueAtIndex(array: Native, index: isize) -> Native;
        fn CFURLCreateWithString(allocator: Native, string: Native, base: Native) -> Native;
        fn CFStringGetLength(string: Native) -> isize;
        fn CFAttributedStringCreateMutable(allocator: *const c_void, limit: isize) -> Native;
        fn CFAttributedStringReplaceString(string: Native, range: Range, replacement: Native);
        fn CFAttributedStringSetAttribute(string: Native, range: Range, key: Native, value: Native);
        fn CFDataCreateMutable(allocator: *const c_void, capacity: isize) -> Native;
        fn CFDataGetLength(data: Native) -> isize;
        fn CFDataGetBytePtr(data: Native) -> *const u8;
        fn CFNumberCreate(allocator: *const c_void, kind: isize, value: *const c_void) -> Native;
        fn CFRelease(object: Native);
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGDataConsumerCreateWithCFData(data: Native) -> Native;
        fn CGPDFContextCreate(consumer: Native, media_box: &Rect, info: *const c_void) -> Native;
        fn CGPDFContextBeginPage(context: Native, info: *const c_void);
        fn CGPDFContextEndPage(context: Native);
        fn CGPDFContextClose(context: Native);
        fn CGPDFContextSetURLForRect(context: Native, url: Native, rect: Rect);
        fn CGPathGetBoundingBox(path: Native) -> Rect;
        fn CGContextSetLineWidth(context: Native, width: f64);
        fn CGContextStrokeLineSegments(context: Native, points: *const Point, count: usize);
        fn CGPathCreateWithRect(rect: Rect, transform: *const c_void) -> Native;
    }

    #[link(name = "CoreText", kind = "framework")]
    unsafe extern "C" {
        static kCTFontAttributeName: Native;
        static kCTBaselineOffsetAttributeName: Native;
        static kCTUnderlineStyleAttributeName: Native;
        static kCTParagraphStyleAttributeName: Native;
        fn CTTextTabCreate(alignment: u8, location: f64, options: *const c_void) -> Native;
        fn CTParagraphStyleCreate(settings: *const ParagraphSetting, count: usize) -> Native;
        fn CTFontCreateWithName(name: Native, size: f64, transform: *const c_void) -> Native;
        fn CTFontCreateCopyWithSymbolicTraits(
            font: Native,
            size: f64,
            transform: *const c_void,
            value: u32,
            mask: u32,
        ) -> Native;
        fn CTFramesetterCreateWithAttributedString(string: Native) -> Native;
        fn CTFramesetterCreateFrame(
            typesetter: Native,
            range: Range,
            path: Native,
            options: *const c_void,
        ) -> Native;
        fn CTFramesetterSuggestFrameSizeWithConstraints(
            setter: Native,
            range: Range,
            attributes: Native,
            constraints: Size,
            fitted: *mut Range,
        ) -> Size;
        fn CTFrameGetVisibleStringRange(frame: Native) -> Range;
        fn CTFrameDraw(frame: Native, context: Native);
        fn CTFrameGetPath(frame: Native) -> Native;
        fn CTFrameGetLines(frame: Native) -> Native;
        fn CTFrameGetLineOrigins(frame: Native, range: Range, origins: *mut Point);
        fn CTLineGetStringRange(line: Native) -> Range;
        fn CTLineGetOffsetForStringIndex(line: Native, index: isize, secondary: *mut f64) -> f64;
        fn CTLineGetTypographicBounds(
            line: Native,
            ascent: *mut f64,
            descent: *mut f64,
            leading: *mut f64,
        ) -> f64;
    }

    // Each owned value comes from a Create function and follows the
    // Core Foundation ownership convention.
    struct Owned(NonNull<c_void>);

    impl Owned {
        fn new(value: Native, label: &str) -> io::Result<Self> {
            NonNull::new(value)
                .map(Self)
                .ok_or_else(|| io::Error::other(format!("Could not create {label}.")))
        }

        fn native(&self) -> Native {
            self.0.as_ptr()
        }
    }

    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: This wrapper owns one retain on a valid CF object.
            unsafe { CFRelease(self.native()) };
        }
    }

    fn cf_string(text: &str) -> io::Result<Owned> {
        // SAFETY: Rust strings contain UTF-8. The slice spans exactly the byte
        // count provided and Core Foundation copies it before returning.
        unsafe {
            Owned::new(
                CFStringCreateWithBytes(null(), text.as_ptr(), text.len() as isize, UTF8, 0),
                "PDF text",
            )
        }
    }

    fn typesetter(text: &str, point_size: f64) -> io::Result<(Owned, isize)> {
        font_typesetter(text, "Times New Roman", point_size, false, &[])
    }

    fn font_typesetter(
        text: &str,
        font_family: &str,
        point_size: f64,
        bold: bool,
        superscripts: &[(isize, isize)],
    ) -> io::Result<(Owned, isize)> {
        attributed_typesetter(
            text,
            font_family,
            point_size,
            bold,
            superscripts,
            PdfBody::default(),
        )
    }

    const ITALIC_TRAIT: u32 = 1 << 0;
    const BOLD_TRAIT: u32 = 1 << 1;

    fn attributed_typesetter(
        text: &str,
        font_family: &str,
        point_size: f64,
        bold: bool,
        superscripts: &[(isize, isize)],
        body: PdfBody<'_>,
    ) -> io::Result<(Owned, isize)> {
        let native_formats = native_formats(text, body.formats)?;
        let string = cf_string(text)?;
        let font_name = cf_string(font_family)?;
        // SAFETY: All input handles remain alive and match the native types.
        // The inserted content uses native UTF-16 offsets.
        unsafe {
            let length = CFStringGetLength(string.native());
            let formatted = Owned::new(CFAttributedStringCreateMutable(null(), 0), "PDF content")?;
            CFAttributedStringReplaceString(
                formatted.native(),
                Range {
                    location: 0,
                    length: 0,
                },
                string.native(),
            );
            let font = Owned::new(
                CTFontCreateWithName(font_name.native(), point_size, null()),
                "PDF font",
            )?;
            let bold_font = bold.then(|| font_with_traits(&font, BOLD_TRAIT)).flatten();
            let text_font = bold_font.as_ref().unwrap_or(&font);
            CFAttributedStringSetAttribute(
                formatted.native(),
                Range {
                    location: 0,
                    length,
                },
                kCTFontAttributeName,
                text_font.native(),
            );
            set_paragraph_geometry(text, body.paragraphs, body.numbered_digits, &formatted)?;
            if !native_formats.is_empty() {
                let fonts = [ITALIC_TRAIT, BOLD_TRAIT, BOLD_TRAIT | ITALIC_TRAIT]
                    .map(|traits| font_with_traits(&font, traits));
                let single = 1_i32;
                let underline = Owned::new(
                    CFNumberCreate(null(), 3, (&single as *const i32).cast()),
                    "underline attribute",
                )?;
                for (range, format) in native_formats {
                    let traits = (u32::from(format.bold || bold) * BOLD_TRAIT)
                        | (u32::from(format.italic) * ITALIC_TRAIT);
                    if traits > 0
                        && let Some(font) = &fonts[traits as usize - 1]
                    {
                        CFAttributedStringSetAttribute(
                            formatted.native(),
                            range,
                            kCTFontAttributeName,
                            font.native(),
                        );
                    }
                    if format.underline {
                        CFAttributedStringSetAttribute(
                            formatted.native(),
                            range,
                            kCTUnderlineStyleAttributeName,
                            underline.native(),
                        );
                    }
                }
            }
            let mut scanned = 0;
            let mut position = 0;
            for span in body.numbered_digits {
                let Some(format) = &span.format else { continue };
                let invalid = || io::Error::other("A PDF number has an invalid font range.");
                position += text
                    .get(scanned..span.range.start)
                    .ok_or_else(invalid)?
                    .encode_utf16()
                    .count() as isize;
                let length = text
                    .get(span.range.clone())
                    .ok_or_else(invalid)?
                    .encode_utf16()
                    .count() as isize;
                let name = cf_string(&format.family)?;
                let size = f64::from(format.half_points) / 2.0;
                if let Some(native) =
                    NonNull::new(CTFontCreateWithName(name.native(), size, null()))
                {
                    let source = Owned(native);
                    let plain = NonNull::new(CTFontCreateCopyWithSymbolicTraits(
                        source.native(),
                        0.0,
                        null(),
                        0,
                        BOLD_TRAIT | ITALIC_TRAIT,
                    ))
                    .map(Owned);
                    CFAttributedStringSetAttribute(
                        formatted.native(),
                        Range {
                            location: position,
                            length,
                        },
                        kCTFontAttributeName,
                        plain.as_ref().unwrap_or(&source).native(),
                    );
                }
                position += length;
                scanned = span.range.end;
            }
            if !superscripts.is_empty() {
                let raised = 4_i32;
                let small_font = Owned::new(
                    CTFontCreateWithName(font_name.native(), point_size * 0.75, null()),
                    "footnote reference font",
                )?;
                let value = Owned::new(
                    CFNumberCreate(null(), 3, (&raised as *const i32).cast()),
                    "superscript attribute",
                )?;
                for &(location, length) in superscripts {
                    CFAttributedStringSetAttribute(
                        formatted.native(),
                        Range { location, length },
                        kCTFontAttributeName,
                        small_font.native(),
                    );
                    CFAttributedStringSetAttribute(
                        formatted.native(),
                        Range { location, length },
                        kCTBaselineOffsetAttributeName,
                        value.native(),
                    );
                }
            }
            let setter = Owned::new(
                CTFramesetterCreateWithAttributedString(formatted.native()),
                "PDF typesetter",
            )?;
            Ok((setter, length))
        }
    }

    fn set_paragraph_geometry(
        text: &str,
        paragraphs: &[ParagraphStyle],
        numbered_digits: &[FormatSpan<Option<FontFormat>>],
        formatted: &Owned,
    ) -> io::Result<()> {
        let mut scanned = 0;
        let mut offset = 0;
        for paragraph in paragraphs {
            let start = paragraph.start;
            if start < scanned || start >= text.len() || !text.is_char_boundary(start) {
                continue;
            }
            offset += text[scanned..start].encode_utf16().count() as isize;
            scanned = start;
            let end = paragraph_breaks(&text[start..])
                .next()
                .map_or(text.len(), |line| start + line.end);
            let length = text[start..end].encode_utf16().count() as isize;
            let style = &paragraph.format;
            let alignment: u8 = match style.alignment {
                ParagraphAlignment::Left => 0,
                ParagraphAlignment::Right => 1,
                ParagraphAlignment::Center => 2,
                ParagraphAlignment::Justified => 3,
            };
            let points = |twips| f64::from(twips) / 20.0;
            let first = points(
                style
                    .left_inset_twips
                    .saturating_add(style.first_line_offset_twips),
            );
            let head = points(style.left_inset_twips);
            let tail = points(style.tail_indent_twips);
            let before = points(style.space_before_twips);
            let after = points(style.space_after_twips);
            let line_spacing = points(style.line_spacing_twips);
            let minimum = points(
                style
                    .fixed_line_height_twips
                    .or(style.minimum_line_height_twips)
                    .unwrap_or(0),
            );
            let maximum = points(
                style
                    .fixed_line_height_twips
                    .or(style.maximum_line_height_twips)
                    .unwrap_or(0),
            );

            // Core Text copies each setting value when creating the style.
            let mut settings = vec![
                ParagraphSetting::new(0, &alignment),
                ParagraphSetting::new(1, &first),
                ParagraphSetting::new(2, &head),
                ParagraphSetting::new(3, &tail),
                ParagraphSetting::new(8, &maximum),
                ParagraphSetting::new(9, &minimum),
                ParagraphSetting::new(11, &after),
                ParagraphSetting::new(12, &before),
                ParagraphSetting::new(16, &line_spacing),
            ];
            let numbered = numbered_digits
                .get(numbered_digits.partition_point(|span| span.range.start < start))
                .is_some_and(|span| span.range.start < end);
            let mut stops = if numbered {
                style.tab_stops.clone()
            } else {
                Vec::new()
            };
            if numbered
                && let Some(position) = style.left_tab_stop_twips
                && !stops.iter().any(|stop| stop.position_twips == position)
            {
                stops.push(ParagraphTabStop::left(position));
            }
            stops.sort_by_key(|stop| stop.position_twips);
            let native_stops: Vec<_> = stops
                .iter()
                .map(|stop| {
                    let alignment = match stop.alignment {
                        TabAlignment::Left => 0,
                        TabAlignment::Right | TabAlignment::Decimal => 1,
                        TabAlignment::Center => 2,
                    };
                    // SAFETY: Core Text owns the new tab, and copies the array in the style.
                    unsafe {
                        Owned::new(
                            CTTextTabCreate(alignment, points(stop.position_twips), null()),
                            "PDF tab stop",
                        )
                    }
                })
                .collect::<io::Result<_>>()?;
            let pointers: Vec<_> = native_stops.iter().map(Owned::native).collect();
            let tabs = if pointers.is_empty() {
                None
            } else {
                // SAFETY: All tabs outlive the array and paragraph style creation.
                Some(unsafe {
                    Owned::new(
                        CFArrayCreate(
                            null_mut(),
                            pointers.as_ptr(),
                            pointers.len() as isize,
                            std::ptr::addr_of!(kCFTypeArrayCallBacks).cast_mut().cast(),
                        ),
                        "PDF tab stops",
                    )?
                })
            };
            let tab_array = tabs.as_ref().map_or(null_mut(), Owned::native);
            if tabs.is_some() {
                settings.push(ParagraphSetting::new(4, &tab_array));
            }
            let interval = points(style.repeated_tab_stop_twips.unwrap_or_default());
            if numbered && interval > 0.0 {
                settings.push(ParagraphSetting::new(5, &interval));
            }
            unsafe {
                let native = Owned::new(
                    CTParagraphStyleCreate(settings.as_ptr(), settings.len()),
                    "PDF paragraph style",
                )?;
                CFAttributedStringSetAttribute(
                    formatted.native(),
                    Range {
                        location: offset,
                        length,
                    },
                    kCTParagraphStyleAttributeName,
                    native.native(),
                );
            }
        }
        Ok(())
    }

    fn font_with_traits(font: &Owned, traits: u32) -> Option<Owned> {
        // SAFETY: The source font is alive and zero size preserves its size.
        let copy = unsafe {
            CTFontCreateCopyWithSymbolicTraits(font.native(), 0.0, null(), traits, traits)
        };
        NonNull::new(copy).map(Owned)
    }

    fn native_formats(
        text: &str,
        formats: &[FormatSpan],
    ) -> io::Result<Vec<(Range, crate::rich_text::CharacterFormat)>> {
        let mut previous_byte = 0;
        let mut previous_position = 0;
        formats
            .iter()
            .filter(|span| span.format.bold || span.format.italic || span.format.underline)
            .map(|span| {
                let invalid = || io::Error::other("A PDF text style has an invalid range.");
                let preceding = text
                    .get(previous_byte..span.range.start)
                    .ok_or_else(invalid)?;
                let styled = text.get(span.range.clone()).ok_or_else(invalid)?;
                let location = previous_position + preceding.encode_utf16().count() as isize;
                let length = styled.encode_utf16().count() as isize;
                previous_byte = span.range.end;
                previous_position = location + length;
                Ok((Range { location, length }, span.format))
            })
            .collect()
    }

    fn frame_for(setter: &Owned, offset: isize, shape: &Owned) -> io::Result<Owned> {
        frame_for_range(
            setter,
            Range {
                location: offset,
                length: 0,
            },
            shape,
        )
    }

    fn frame_for_range(setter: &Owned, range: Range, shape: &Owned) -> io::Result<Owned> {
        // SAFETY: The setter and shape are valid and held for frame creation.
        unsafe {
            Owned::new(
                CTFramesetterCreateFrame(setter.native(), range, shape.native(), null()),
                "PDF page text",
            )
        }
    }

    fn next_page(
        setter: &Owned,
        shape: &Owned,
        offset: &mut isize,
        length: isize,
    ) -> io::Result<Option<Owned>> {
        if *offset >= length {
            return Ok(None);
        }
        let frame = frame_for(setter, *offset, shape)?;
        // SAFETY: The owned frame remains alive for the native call.
        let visible = unsafe { CTFrameGetVisibleStringRange(frame.native()) };
        let next = visible.location + visible.length;
        if visible.location != *offset || next <= *offset || next > length {
            return Err(io::Error::other(
                "Could not lay out all text on printable pages.",
            ));
        }
        *offset = next;
        Ok(Some(frame))
    }

    #[derive(Default)]
    struct PageFrames {
        body: Option<Owned>,
        notes: Option<Owned>,
        divider_y: Option<f64>,
        proof_links: Vec<(Rect, String)>,
    }

    fn attach_proof_links(
        text: &str,
        links: &[PdfProofLink],
        pages: &mut [PageFrames],
    ) -> io::Result<()> {
        use crate::pdf_proof::LABEL;

        let mut byte = 0;
        let mut position = 0;
        let mut anchors = Vec::with_capacity(links.len());
        for link in links {
            if !text
                .get(link.start..)
                .is_some_and(|tail| tail.starts_with(LABEL))
            {
                return Err(io::Error::other("Invalid PDF proof label offset."));
            }
            position += text[byte..link.start].encode_utf16().count() as isize;
            byte = link.start;
            anchors.push((position, &link.destination));
        }
        let mut anchors = anchors.into_iter().peekable();
        for page in pages {
            let Some(frame) = &page.body else { continue };
            if anchors.peek().is_none() {
                break;
            }
            // The frame owns its lines and path. Origins are relative to the path.
            unsafe {
                let frame = frame.native();
                let visible = CTFrameGetVisibleStringRange(frame);
                if anchors
                    .peek()
                    .is_some_and(|(start, _)| *start >= visible.location + visible.length)
                {
                    continue;
                }
                let bounds = CGPathGetBoundingBox(CTFrameGetPath(frame));
                let lines = CTFrameGetLines(frame);
                let count = CFArrayGetCount(lines);
                for index in 0..count {
                    let Some(&(start, destination)) = anchors.peek() else {
                        break;
                    };
                    let line = CFArrayGetValueAtIndex(lines, index);
                    let range = CTLineGetStringRange(line);
                    let end = start + LABEL.len() as isize;
                    if start < range.location || end > range.location + range.length {
                        continue;
                    }
                    let mut origin = Point { x: 0.0, y: 0.0 };
                    CTFrameGetLineOrigins(
                        frame,
                        Range {
                            location: index,
                            length: 1,
                        },
                        &mut origin,
                    );
                    let left = CTLineGetOffsetForStringIndex(line, start, null_mut());
                    let right = CTLineGetOffsetForStringIndex(line, end, null_mut());
                    let mut ascent = 0.0;
                    let mut descent = 0.0;
                    CTLineGetTypographicBounds(line, &mut ascent, &mut descent, null_mut());
                    page.proof_links.push((
                        Rect {
                            x: bounds.x + origin.x + left.min(right),
                            y: bounds.y + origin.y - descent,
                            width: (right - left).abs(),
                            height: ascent + descent,
                        },
                        destination.url()?,
                    ));
                    anchors.next();
                }
            }
        }
        if anchors.peek().is_some() {
            return Err(io::Error::other("Could not place a PDF proof link."));
        }
        Ok(())
    }

    fn page_shape(area: Rect) -> io::Result<Owned> {
        // SAFETY: Core Graphics copies this rectangle into the returned path.
        unsafe { Owned::new(CGPathCreateWithRect(area, null()), "PDF page shape") }
    }

    fn footnote_offsets(text: &str, footnotes: &[Footnote]) -> io::Result<Vec<isize>> {
        let mut previous = 0;
        let mut offset = 0;
        footnotes
            .iter()
            .map(|note| {
                let delta = text.get(previous..note.offset).ok_or_else(|| {
                    io::Error::other("A footnote reference has an invalid position.")
                })?;
                offset += delta.encode_utf16().count() as isize;
                previous = note.offset;
                Ok(offset)
            })
            .collect()
    }

    fn note_text(notes: &[Footnote]) -> String {
        let mut text = String::new();
        for (index, note) in notes.iter().enumerate() {
            if index != 0 {
                text.push('\n');
            }
            write!(text, "[{}] {}", note.number, note.body).expect("writing to a String succeeds");
        }
        text
    }

    fn note_height(setter: &Owned, width: f64) -> f64 {
        // SAFETY: The framesetter is live and the unbounded height requests
        // enough space for its complete text.
        unsafe {
            CTFramesetterSuggestFrameSizeWithConstraints(
                setter.native(),
                Range {
                    location: 0,
                    length: 0,
                },
                null_mut(),
                Size {
                    width,
                    height: f64::from(f32::MAX),
                },
                null_mut(),
            )
            .height
            .ceil()
                + 2.0
        }
    }

    fn body_frame(
        setter: &Owned,
        start: isize,
        area: Rect,
        height: f64,
    ) -> io::Result<(Owned, isize)> {
        let shape = page_shape(Rect {
            y: area.y + area.height - height,
            height,
            ..area
        })?;
        let frame = frame_for(setter, start, &shape)?;
        // SAFETY: The owned frame remains live until its measured range is read.
        let visible = unsafe { CTFrameGetVisibleStringRange(frame.native()) };
        let end = visible.location + visible.length;
        Ok((frame, if visible.length > 0 { end } else { start }))
    }

    fn paginate_footnotes(
        setter: &Owned,
        length: isize,
        offsets: &[isize],
        notes: &[Footnote],
        area: Rect,
        lines: Option<&MeasuredLines>,
        protected: bool,
    ) -> io::Result<Vec<PageFrames>> {
        const GAP: f64 = 8.0;
        const NOTE_FONT: f64 = 10.0;
        let mut pages = Vec::new();
        let mut start = 0;
        let mut first_note = 0;
        while start < length {
            let count_notes =
                |end| first_note + offsets[first_note..].partition_point(|&offset| offset < end);
            let (full, full_end) = body_frame(setter, start, area, area.height)?;
            if full_end <= start || full_end > length {
                return Err(io::Error::other(
                    "Could not lay out all text on printable pages.",
                ));
            }
            if count_notes(full_end) == first_note {
                let shape = page_shape(area)?;
                let (full, full_end) = adjusted_frame(
                    setter,
                    full,
                    start..full_end,
                    &shape,
                    area.height,
                    lines,
                    protected,
                )?;
                pages.push(PageFrames {
                    body: Some(full),
                    notes: None,
                    divider_y: None,
                    ..PageFrames::default()
                });
                start = full_end;
                continue;
            }

            // The more body lines a candidate admits, the more note text it
            // must reserve. Search for the largest fitting body region.
            let mut lower = 1;
            let mut upper = area.height.floor() as i32;
            let mut best = None;
            let mut first_line = None;
            while lower <= upper {
                let height = (lower + upper) / 2;
                let (body, end) = body_frame(setter, start, area, f64::from(height))?;
                let last_note = count_notes(end);
                let needed = if last_note == first_note {
                    0.0
                } else {
                    let (setter, _) =
                        typesetter(&note_text(&notes[first_note..last_note]), NOTE_FONT)?;
                    note_height(&setter, area.width) + GAP
                };
                if f64::from(height) + needed <= area.height {
                    lower = height + 1;
                    if end > start {
                        best = Some((body, end, f64::from(height), last_note));
                    }
                } else {
                    upper = height - 1;
                    if end > start {
                        first_line = Some((body, end, f64::from(height), last_note));
                    }
                }
            }
            // If even the first line's notes cannot fit with it, lay out that
            // line and begin the note here, then continue it on later pages.
            let (body, end, body_height, _) = best.or(first_line).ok_or_else(|| {
                io::Error::other("Could not fit a footnote reference on the page.")
            })?;
            let shape = page_shape(Rect {
                y: area.y + area.height - body_height,
                height: body_height,
                ..area
            })?;
            let (body, end) = adjusted_frame(
                setter,
                body,
                start..end,
                &shape,
                area.height,
                lines,
                protected,
            )?;
            let last_note = count_notes(end);
            if last_note == first_note {
                pages.push(PageFrames {
                    body: Some(body),
                    notes: None,
                    divider_y: None,
                    ..PageFrames::default()
                });
            } else {
                let (notes_setter, notes_length) =
                    typesetter(&note_text(&notes[first_note..last_note]), NOTE_FONT)?;
                let available = area.height - body_height - GAP;
                let first_height = available.min(note_height(&notes_setter, area.width));
                let shape = page_shape(Rect {
                    height: first_height,
                    ..area
                })?;
                let mut note_offset = 0;
                let note_frame = next_page(&notes_setter, &shape, &mut note_offset, notes_length)?;
                pages.push(PageFrames {
                    body: Some(body),
                    notes: note_frame,
                    divider_y: Some(area.y + first_height + GAP / 2.0),
                    ..PageFrames::default()
                });
                let continuation = page_shape(area)?;
                while let Some(frame) =
                    next_page(&notes_setter, &continuation, &mut note_offset, notes_length)?
                {
                    pages.push(PageFrames {
                        body: None,
                        notes: Some(frame),
                        divider_y: None,
                        ..PageFrames::default()
                    });
                }
            }
            start = end;
            first_note = last_note;
        }
        Ok(pages)
    }

    fn divider_points(style: FootnoteDivider, area: Rect, y: f64) -> Option<[Point; 2]> {
        let short = area.width / 3.0;
        let (left, width) = match style {
            FootnoteDivider::None => return None,
            FootnoteDivider::Short => (area.x, short),
            FootnoteDivider::Centered => (area.x + (area.width - short) / 2.0, short),
            FootnoteDivider::FullWidth => (area.x, area.width),
        };
        Some([Point { x: left, y }, Point { x: left + width, y }])
    }

    fn running_text(
        text: &str,
        area: &Rect,
        page: usize,
        page_count: usize,
        field: &dyn Fn(&str) -> Option<String>,
    ) -> io::Result<Option<Owned>> {
        use crate::compile::{roman, substitute_placeholders};
        use std::borrow::Cow;

        let Some(line) = text.lines().next().filter(|line| !line.trim().is_empty()) else {
            return Ok(None);
        };
        let expanded = substitute_placeholders(line, |tag, _, escaped| {
            Some(match tag {
                "p" if !escaped => Cow::Owned(page.to_string()),
                "p-r" if !escaped => Cow::Owned(roman(page).to_ascii_lowercase()),
                "P-R" if !escaped => Cow::Owned(roman(page)),
                "pagecount" if !escaped => Cow::Owned(page_count.to_string()),
                "p" | "p-r" | "P-R" | "pagecount" => Cow::Borrowed(""),
                _ => return field(tag).map(Cow::Owned),
            })
        });
        let (setter, _) = typesetter(expanded.as_deref().unwrap_or(line), 10.0)?;
        // SAFETY: Core Graphics copies the rectangle into the newly owned shape.
        let shape =
            unsafe { Owned::new(CGPathCreateWithRect(*area, null()), "running text area")? };
        frame_for(&setter, 0, &shape).map(Some)
    }

    fn body_typesetter(
        text: &str,
        body: PdfBody<'_>,
        font: super::PageFont,
    ) -> io::Result<(Owned, isize, Vec<isize>)> {
        let offsets = footnote_offsets(text, body.footnotes)?;
        let superscripts = body
            .footnotes
            .iter()
            .zip(&offsets)
            .map(|(note, &offset)| {
                let digits = note.number.to_string();
                if !text[note.offset..].starts_with(&digits) {
                    return Err(io::Error::other(
                        "A footnote reference is missing its number.",
                    ));
                }
                Ok((offset, digits.len() as isize))
            })
            .collect::<io::Result<Vec<_>>>()?;
        let (setter, length) = attributed_typesetter(
            text,
            match font {
                super::PageFont::Serif => "Times New Roman",
                super::PageFont::Courier => "Courier New",
                super::PageFont::SansSerif => "Helvetica",
            },
            12.0,
            false,
            &superscripts,
            body,
        )?;
        Ok((setter, length, offsets))
    }

    const PAGE_COUNTER: &str = "<$np>";

    fn plan_pages(
        text: &str,
        body: PdfBody<'_>,
        font: super::PageFont,
        area: Rect,
        lay_out_footnotes: bool,
        protected: bool,
    ) -> io::Result<Vec<PageFrames>> {
        let (setter, length, offsets) = body_typesetter(text, body, font)?;
        if length == 0 {
            return Ok(vec![PageFrames::default()]);
        }
        let lines = if protected
            || body
                .paragraphs
                .iter()
                .any(|style| !style.format.keep_with_next.is_off())
        {
            Some(measure_manuscript_lines(
                text,
                &setter,
                length,
                body.paragraphs,
                area,
            )?)
        } else {
            None
        };
        if lay_out_footnotes && !body.footnotes.is_empty() {
            return paginate_footnotes(
                &setter,
                length,
                &offsets,
                body.footnotes,
                area,
                lines.as_ref(),
                protected,
            );
        }
        let shape = page_shape(area)?;
        let mut offset = 0;
        let mut pages = Vec::new();
        while offset < length {
            let start = offset;
            let Some(frame) = next_page(&setter, &shape, &mut offset, length)? else {
                break;
            };
            let (body, end) = adjusted_frame(
                &setter,
                frame,
                start..offset,
                &shape,
                area.height,
                lines.as_ref(),
                protected,
            )?;
            offset = end;
            pages.push(PageFrames {
                body: Some(body),
                ..PageFrames::default()
            });
        }
        Ok(pages)
    }

    struct MeasuredLines {
        offsets: Vec<isize>,
        lines: Vec<Line>,
    }

    fn measure_manuscript_lines(
        text: &str,
        setter: &Owned,
        length: isize,
        styles: &[ParagraphStyle],
        area: Rect,
    ) -> io::Result<MeasuredLines> {
        let mut starts = Vec::new();
        let mut utf16 = 0;
        let mut previous = 0;
        for start in std::iter::once(0).chain(paragraph_breaks(text).map(|line| line.end)) {
            utf16 += text[previous..start].encode_utf16().count() as isize;
            previous = start;
            let keep = styles
                .binary_search_by_key(&start, |style| style.start)
                .ok()
                .map_or(ParagraphKeep::Off, |index| {
                    styles[index].format.keep_with_next
                });
            starts.push((utf16, keep));
        }

        // Measure at the final width with enough height to capture every line.
        // Each actual page still uses Core Text's ordinary visible range as its upper limit.
        unsafe {
            let size = CTFramesetterSuggestFrameSizeWithConstraints(
                setter.native(),
                Range {
                    location: 0,
                    length,
                },
                null_mut(),
                Size {
                    width: area.width,
                    height: f64::MAX,
                },
                null_mut(),
            );
            let height = size.height.ceil() + area.height;
            let shape = page_shape(Rect { height, ..area })?;
            let frame = frame_for(setter, 0, &shape)?;
            let rows = CTFrameGetLines(frame.native());
            let count = CFArrayGetCount(rows);
            let mut origins = (0..count)
                .map(|_| Point { x: 0.0, y: 0.0 })
                .collect::<Vec<_>>();
            CTFrameGetLineOrigins(
                frame.native(),
                Range {
                    location: 0,
                    length: 0,
                },
                origins.as_mut_ptr(),
            );
            let mut offsets = Vec::with_capacity(origins.len());
            let mut lines = Vec::with_capacity(origins.len());
            for (index, origin) in origins.iter().enumerate() {
                let row = CFArrayGetValueAtIndex(rows, index as isize);
                let range = CTLineGetStringRange(row);
                if range.location >= length {
                    break;
                }
                let mut ascent = 0.0;
                let mut descent = 0.0;
                let mut leading = 0.0;
                CTLineGetTypographicBounds(row, &mut ascent, &mut descent, &mut leading);
                let height = origins
                    .get(index + 1)
                    .map_or(ascent + descent + leading, |next| origin.y - next.y);
                let paragraph = starts
                    .binary_search_by_key(&range.location, |(offset, _)| *offset)
                    .ok();
                offsets.push(range.location);
                lines.push(Line {
                    height: height.max(0.01),
                    paragraph_start: paragraph.is_some(),
                    keep: paragraph.map_or(ParagraphKeep::Off, |index| starts[index].1),
                    break_before: false,
                });
            }
            Ok(MeasuredLines { offsets, lines })
        }
    }

    fn adjusted_frame(
        setter: &Owned,
        frame: Owned,
        visible: std::ops::Range<isize>,
        shape: &Owned,
        height: f64,
        measured: Option<&MeasuredLines>,
        protected: bool,
    ) -> io::Result<(Owned, isize)> {
        let start = visible.start;
        let ordinary = visible.end;
        if let Some(measured) = measured
            && let Ok(first) = measured.offsets.binary_search(&start)
        {
            let cut = measured
                .offsets
                .partition_point(|offset| *offset < ordinary);
            let lines = &measured.lines[first..];
            let keep_end = first + keep_adjusted_end(lines, cut - first, height, protected);
            if keep_end < cut {
                let end = measured.offsets[keep_end];
                let shortened = frame_for_range(
                    setter,
                    Range {
                        location: start,
                        length: end - start,
                    },
                    shape,
                )?;
                // The truncated range can affect the final line's wrapping.
                // Only adopt the cut if Core Text still consumed every byte.
                let visible = unsafe { CTFrameGetVisibleStringRange(shortened.native()) };
                if visible.location == start && visible.location + visible.length == end {
                    return Ok((shortened, end));
                }
            }
        }
        Ok((frame, ordinary))
    }

    fn expand_page_counters(
        text: &str,
        notes: &mut [Footnote],
        formats: &mut Vec<FormatSpan>,
        pages: &[PageFrames],
        links: &mut [PdfProofLink],
        paragraphs: &mut Vec<ParagraphStyle>,
        fonts: &mut Vec<FormatSpan<Option<FontFormat>>>,
    ) -> io::Result<String> {
        let mut page_ends = pages.iter().filter_map(|page| {
            let body = page.body.as_ref()?;
            // SAFETY: Each page owns its frame for the lifetime of the iterator.
            let visible = unsafe { CTFrameGetVisibleStringRange(body.native()) };
            Some(visible.location + visible.length)
        });
        let mut end = page_ends.next().unwrap_or(0);
        let mut number = 1;
        let mut utf16_position = 0;
        let mut scanned = 0;
        let mut copied = 0;
        let mut all_notes = notes.iter_mut().peekable();
        let mut all_links = links.iter_mut().peekable();
        let mut output = String::with_capacity(text.len());
        let mut style_edits = Vec::new();
        for (start, token) in text.match_indices(PAGE_COUNTER) {
            utf16_position += text[scanned..start].encode_utf16().count() as isize;
            scanned = start;
            while utf16_position >= end {
                let Some(next) = page_ends.next() else { break };
                end = next;
                number = 1;
            }
            let escaped = text[..start].ends_with('\\');
            let edit_start = start - usize::from(escaped);
            while all_notes
                .peek()
                .is_some_and(|note| note.offset < edit_start)
            {
                let note = all_notes.next().expect("peeked note is available");
                note.offset = output.len() + note.offset - copied;
            }
            while all_links.peek().is_some_and(|link| link.start < edit_start) {
                let link = all_links.next().expect("peeked link is available");
                link.start = output.len() + link.start - copied;
            }
            let edit_end = start + token.len();
            if all_notes.peek().is_some_and(|note| note.offset < edit_end) {
                return Err(io::Error::other(
                    "A footnote reference overlaps a page counter.",
                ));
            }
            output.push_str(&text[copied..edit_start]);
            let replacement_start = output.len();
            if escaped {
                output.push_str(token);
            } else {
                write!(output, "{number}").expect("writing to a String succeeds");
                number += 1;
            }
            if !formats.is_empty() || !paragraphs.is_empty() || !fonts.is_empty() {
                style_edits.push((edit_start..edit_end, output.len() - replacement_start));
            }
            copied = edit_end;
        }
        for note in all_notes {
            note.offset = output.len() + note.offset - copied;
        }
        for link in all_links {
            link.start = output.len() + link.start - copied;
        }
        output.push_str(&text[copied..]);
        for (edit, length) in style_edits.into_iter().rev() {
            crate::compile::remap_spans(formats, &edit, length);
            crate::compile::remap_spans(fonts, &edit, length);
            remap_paragraph_styles(paragraphs, &edit, length);
        }
        Ok(output)
    }

    fn body_area(layout: &PageLayout) -> (Rect, Rect) {
        let (width, height) = layout.dimensions();
        let [top, right, bottom, left] = layout.print_margins();
        (
            Rect {
                x: 0.0,
                y: 0.0,
                width,
                height,
            },
            Rect {
                x: left,
                y: bottom,
                width: width - left - right,
                height: height - top - bottom,
            },
        )
    }

    pub(super) fn count_compiled_pages(
        text: &str,
        footnotes: &[Footnote],
        formats: &[FormatSpan],
        layout: &PageLayout,
    ) -> io::Result<u64> {
        let (_, area) = body_area(layout);
        let body = PdfBody {
            footnotes,
            formats,
            ..Default::default()
        };
        Ok(plan_compiled_pages(
            text,
            body,
            layout.font,
            area,
            false,
            layout.widow_orphan_protection,
        )?
        .len() as u64)
    }

    struct FormattedFragment<'a> {
        paragraphs: &'a mut Vec<ParagraphStyle>,
        formats: &'a mut Vec<FormatSpan>,
        fonts: &'a mut Vec<FormatSpan<Option<FontFormat>>>,
        notes: &'a mut [Footnote],
        links: &'a mut [PdfProofLink],
    }

    fn insert_script_numbers(
        fragment: &str,
        base: usize,
        numbers: &[ScriptMarginNumber],
        width: f64,
        body: FormattedFragment<'_>,
    ) -> String {
        let FormattedFragment {
            paragraphs,
            formats,
            fonts,
            notes,
            links,
        } = body;
        let mut fragment = fragment.to_owned();
        for mark in numbers.iter().rev() {
            let start = mark.start - base;
            let end = mark.end - base;
            let original = mark.paragraph.saturating_sub(base);
            let Ok(index) = paragraphs.binary_search_by_key(&original, |style| style.start) else {
                continue;
            };
            let style = &mut paragraphs[index];
            style.start = start;
            let style = &mut style.format;
            if mark.left {
                let indent = style
                    .left_inset_twips
                    .saturating_add(style.first_line_offset_twips);
                style.first_line_offset_twips = style.left_inset_twips.saturating_neg();
                style.alignment = ParagraphAlignment::Left;
                let indent = indent / 20 * 20;
                style.tab_stops.insert(0, ParagraphTabStop::left(indent));
            }
            if mark.right {
                style.tab_stops.push(ParagraphTabStop {
                    position_twips: (width * 20.0).round() as i32,
                    alignment: TabAlignment::Right,
                    column_terminators: String::new(),
                });
            }
            let number = mark.number.to_string();
            let insertions = [
                (mark.right, end, format!("\t{number}"), 1),
                (mark.left, start, format!("{number}\t"), 0),
            ];
            for (show, offset, text, digits) in insertions {
                if !show {
                    continue;
                }
                fragment.insert_str(offset, &text);
                let insertion = offset..offset;
                crate::compile::remap_spans(formats, &insertion, text.len());
                crate::compile::clear_print_format(formats, offset..offset + text.len());
                crate::compile::remap_spans(fonts, &insertion, text.len());
                let start = offset + digits;
                let index = fonts.partition_point(|span| span.range.start < start);
                fonts.insert(
                    index,
                    FormatSpan {
                        range: start..start + number.len(),
                        format: mark.font.clone(),
                    },
                );
                remap_paragraph_styles(paragraphs, &insertion, text.len());
                let next_note = notes.partition_point(|note| note.offset < offset);
                for note in &mut notes[next_note..] {
                    note.offset += text.len();
                }
                let next_link = links.partition_point(|link| link.start < offset);
                for link in &mut links[next_link..] {
                    link.start += text.len();
                }
            }
        }
        fragment
    }

    fn plan_compiled_pages(
        text: &str,
        body: PdfBody<'_>,
        font: super::PageFont,
        area: Rect,
        lay_out_footnotes: bool,
        protected: bool,
    ) -> io::Result<Vec<PageFrames>> {
        // Validate original coordinates before partitioning footnotes at explicit breaks.
        let PdfBody {
            footnotes,
            formats,
            proof_links,
            paragraphs,
            script_numbers,
            ..
        } = body;
        footnote_offsets(text, footnotes)?;
        let mut notes = footnotes;
        let mut links = proof_links;
        let mut paragraphs = paragraphs;
        let mut numbers = script_numbers;
        let mut start = 0;
        let mut output = Vec::new();
        for fragment in text.split(MANUSCRIPT_PAGE_BREAK) {
            let end = start + fragment.len();
            let count = notes.partition_point(|note| note.offset <= end);
            let mut local_notes: Vec<_> = notes[..count]
                .iter()
                .map(|note| Footnote {
                    offset: note.offset - start,
                    number: note.number,
                    body: note.body.clone(),
                })
                .collect();
            let first_span = formats.partition_point(|span| span.range.end <= start);
            let mut local_formats: Vec<_> = formats[first_span..]
                .iter()
                .take_while(|span| span.range.start < end)
                .filter_map(|span| {
                    let range =
                        span.range.start.max(start) - start..span.range.end.min(end) - start;
                    (!range.is_empty()).then_some(FormatSpan {
                        range,
                        format: span.format,
                    })
                })
                .collect();
            let link_count = links.partition_point(|link| link.start < end);
            let mut local_links = links[..link_count].to_vec();
            for link in &mut local_links {
                link.start -= start;
            }
            let paragraph_count = paragraphs.partition_point(|style| style.start < end);
            let mut local_paragraphs: Vec<_> = paragraphs[..paragraph_count]
                .iter()
                .filter_map(|style| {
                    let mut style = style.clone();
                    style.start = style.start.checked_sub(start)?;
                    Some(style)
                })
                .collect();
            if let Some(number) = numbers.first()
                && number.start == start
                && number.paragraph < start
                && let Ok(index) = body
                    .paragraphs
                    .binary_search_by_key(&number.paragraph, |style| style.start)
            {
                let mut style = body.paragraphs[index].clone();
                style.start = 0;
                local_paragraphs.insert(0, style);
            }
            let numbered_count = numbers.partition_point(|number| number.start < end);
            let mut local_fonts = Vec::new();
            let numbered;
            let fragment = if numbered_count == 0 {
                fragment
            } else {
                numbered = insert_script_numbers(
                    fragment,
                    start,
                    &numbers[..numbered_count],
                    area.width,
                    FormattedFragment {
                        paragraphs: &mut local_paragraphs,
                        formats: &mut local_formats,
                        fonts: &mut local_fonts,
                        notes: &mut local_notes,
                        links: &mut local_links,
                    },
                );
                numbered.as_str()
            };
            numbers = &numbers[numbered_count..];
            let mut pages = plan_pages(
                fragment,
                PdfBody {
                    footnotes: &local_notes,
                    formats: &local_formats,
                    paragraphs: &local_paragraphs,
                    numbered_digits: &local_fonts,
                    ..Default::default()
                },
                font,
                area,
                lay_out_footnotes,
                protected,
            )?;
            let expanded;
            let layout_text = if fragment.contains(PAGE_COUNTER) {
                // Assign numbers to the original page ranges before laying out the
                // shorter replacement text for drawing.
                expanded = expand_page_counters(
                    fragment,
                    &mut local_notes,
                    &mut local_formats,
                    &pages,
                    &mut local_links,
                    &mut local_paragraphs,
                    &mut local_fonts,
                )?;
                pages = plan_pages(
                    &expanded,
                    PdfBody {
                        footnotes: &local_notes,
                        formats: &local_formats,
                        paragraphs: &local_paragraphs,
                        numbered_digits: &local_fonts,
                        ..Default::default()
                    },
                    font,
                    area,
                    lay_out_footnotes,
                    protected,
                )?;
                expanded.as_str()
            } else {
                fragment
            };
            attach_proof_links(layout_text, &local_links, &mut pages)?;
            output.extend(pages);
            start = end + MANUSCRIPT_PAGE_BREAK.len();
            notes = &notes[count..];
            links = &links[link_count..];
            paragraphs = &paragraphs[paragraph_count..];
        }
        Ok(output)
    }

    pub(super) fn render(
        text: &str,
        body: PdfBody<'_>,
        layout: &PageLayout,
        field: &dyn Fn(&str) -> Option<String>,
        compiled: bool,
        save: impl FnOnce(&[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let (page, text_area) = body_area(layout);
        let [top, _, bottom, _] = layout.print_margins();
        let header_area = Rect {
            x: text_area.x,
            y: page.height - top,
            width: text_area.width,
            height: top / 2.0,
        };
        let footer_area = Rect {
            x: text_area.x,
            y: bottom / 2.0,
            width: text_area.width,
            height: bottom / 2.0,
        };
        // SAFETY: All handles are checked for null and kept alive until usage
        // ends. Geometry and ranges have the native C representation.
        unsafe {
            let output = Owned::new(CFDataCreateMutable(null(), 0), "PDF data")?;
            let consumer = Owned::new(
                CGDataConsumerCreateWithCFData(output.native()),
                "PDF consumer",
            )?;
            let context = Owned::new(
                CGPDFContextCreate(consumer.native(), &page, null()),
                "PDF context",
            )?;
            let shape = Owned::new(CGPathCreateWithRect(text_area, null()), "PDF page shape")?;
            let pages = if (compiled
                && (!body.proof_links.is_empty()
                    || !body.script_numbers.is_empty()
                    || text.contains(PAGE_COUNTER)))
                || text.contains(MANUSCRIPT_PAGE_BREAK)
            {
                Some(plan_compiled_pages(
                    text,
                    body,
                    layout.font,
                    text_area,
                    true,
                    layout.widow_orphan_protection,
                )?)
            } else if !body.footnotes.is_empty()
                || !body.paragraphs.is_empty()
                || layout.widow_orphan_protection
            {
                Some(plan_pages(
                    text,
                    body,
                    layout.font,
                    text_area,
                    true,
                    layout.widow_orphan_protection,
                )?)
            } else {
                None
            };
            let unplanned = if pages.is_none() {
                Some(
                    body_typesetter(text, body, layout.font)
                        .map(|(setter, length, _)| (setter, length))?,
                )
            } else {
                None
            };
            let mut planned = pages.map(Vec::into_iter);
            let mut page_count = 0;
            if let Some(pages) = &planned {
                page_count = pages.len();
            } else if [&layout.header, &layout.footer]
                .iter()
                .any(|line| line.contains("<$pagecount>"))
            {
                let (setter, length) = unplanned.as_ref().expect("unplanned body typesetter");
                let mut offset = 0;
                while next_page(setter, &shape, &mut offset, *length)?.is_some() {
                    page_count += 1;
                }
                page_count = page_count.max(1);
            }
            let mut offset = 0;
            let mut page = 1;
            loop {
                let frames = if let Some(planned) = &mut planned {
                    let Some(frames) = planned.next() else { break };
                    frames
                } else {
                    let (setter, length) = unplanned.as_ref().expect("unplanned body typesetter");
                    PageFrames {
                        body: next_page(setter, &shape, &mut offset, *length)?,
                        ..PageFrames::default()
                    }
                };
                let header = running_text(&layout.header, &header_area, page, page_count, field)?;
                let footer = running_text(&layout.footer, &footer_area, page, page_count, field)?;
                CGPDFContextBeginPage(context.native(), null());
                for frame in [&header, &frames.body, &frames.notes, &footer]
                    .into_iter()
                    .flatten()
                {
                    CTFrameDraw(frame.native(), context.native());
                }
                if let Some(points) = frames
                    .divider_y
                    .and_then(|y| divider_points(layout.footnote_divider, text_area, y))
                {
                    CGContextSetLineWidth(context.native(), 0.5);
                    CGContextStrokeLineSegments(context.native(), points.as_ptr(), points.len());
                }
                for (rect, address) in frames.proof_links {
                    let string = cf_string(&address)?;
                    let url = Owned::new(
                        CFURLCreateWithString(null_mut(), string.native(), null_mut()),
                        "PDF proof destination",
                    )?;
                    CGPDFContextSetURLForRect(context.native(), url.native(), rect);
                }
                CGPDFContextEndPage(context.native());
                if unplanned
                    .as_ref()
                    .is_some_and(|(_, length)| offset >= *length)
                {
                    break;
                }
                page += 1;
            }
            CGPDFContextClose(context.native());
            let size = CFDataGetLength(output.native());
            let data = CFDataGetBytePtr(output.native());
            if size <= 0 || data.is_null() {
                return Err(io::Error::other("Could not produce PDF data."));
            }
            // The PDF context is closed. The still-owned data is immutable
            // for the duration of this synchronous callback.
            save(slice::from_raw_parts(data, size as usize))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::fs;

        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGDataProviderCreateWithCFData(data: Native) -> Native;
            fn CGPDFDocumentCreateWithProvider(provider: Native) -> Native;
            fn CGPDFDocumentGetNumberOfPages(document: Native) -> usize;
            fn CGPDFDocumentGetPage(document: Native, page_number: usize) -> Native;
            fn CGPDFPageGetBoxRect(page: Native, box_kind: i32) -> Rect;
        }

        #[link(name = "CoreFoundation", kind = "framework")]
        unsafe extern "C" {
            fn CFDataCreate(allocator: *const c_void, data: *const u8, length: isize) -> Native;
        }

        #[test]
        fn skn_t01_to_t05_direct_print_print_compile_and_pdf_compile() {
            use crate::{
                compile::{
                    CompileFormat, CompileSection, CompileSectionRole, CompileSettings,
                    SectionLayout,
                },
                project::{Item, Kind, Project},
                rich_text::{ParagraphFormat, ParagraphKeep::*, RichText},
            };
            use objc2::{
                class, msg_send,
                rc::{Retained, autoreleasepool},
                runtime::AnyObject,
            };
            use objc2_foundation::NSString;

            let font = super::super::PageFont::Courier;
            let width = 126.0;
            let witness = (1..=10)
                .map(|index| format!("Line{index:02}Witness"))
                .collect::<Vec<_>>();
            let probe = witness.join("\n");
            let (setter, length, _) = body_typesetter(&probe, PdfBody::default(), font).unwrap();
            let six_line_height = (50..130)
                .find(|height| {
                    let area = Rect {
                        x: 0.0,
                        y: 0.0,
                        width,
                        height: f64::from(*height),
                    };
                    let (_, end) = body_frame(&setter, 0, area, area.height).unwrap();
                    end < length && end == (witness[..6].join("\n").len() + 1) as isize
                })
                .unwrap();

            type PaginationCase<'a> = (&'a [(usize, ParagraphKeep, bool)], bool, &'a [usize]);
            let cases: &[PaginationCase<'_>] = &[
                (
                    &[(5, Off, false), (1, Atomic, false), (3, Off, false)],
                    false,
                    &[5, 4],
                ),
                (
                    &[(5, Off, false), (1, Off, false), (3, Off, false)],
                    false,
                    &[6, 3],
                ),
                (
                    &[(4, Off, false), (1, Atomic, false), (3, Off, false)],
                    false,
                    &[6, 2],
                ),
                (
                    &[(4, Off, false), (1, Atomic, false), (3, Off, false)],
                    true,
                    &[4, 4],
                ),
                (
                    &[(3, Off, false), (1, Atomic, false), (3, Off, false)],
                    true,
                    &[3, 4],
                ),
                (
                    &[
                        (4, Off, false),
                        (1, Atomic, false),
                        (1, Atomic, false),
                        (1, Off, false),
                    ],
                    false,
                    &[4, 3],
                ),
                (
                    &[(3, Off, false), (4, Atomic, false), (1, Off, false)],
                    false,
                    &[3, 5],
                ),
                (
                    &[(3, Off, false), (4, Splittable, false), (1, Off, false)],
                    false,
                    &[6, 2],
                ),
                (
                    &[(3, Off, false), (4, Splittable, false), (1, Off, false)],
                    true,
                    &[5, 3],
                ),
                (
                    &[(1, Off, false), (8, Atomic, false), (1, Off, false)],
                    false,
                    &[6, 4],
                ),
                (
                    &[
                        (5, Off, false),
                        (1, Atomic, false),
                        (1, Off, true),
                        (1, Atomic, false),
                    ],
                    false,
                    &[6, 2],
                ),
            ];
            for &(groups, protection, expected) in cases {
                let mut text = String::new();
                let mut rich = RichText::default();
                let mut line = 0;
                for &(count, keep, page_break) in groups {
                    if line > 0 {
                        text.push(if page_break { '\u{c}' } else { '\n' });
                    }
                    rich.apply_paragraph_style(
                        text.len(),
                        ParagraphFormat {
                            keep_with_next: keep,
                            ..Default::default()
                        },
                    );
                    text.push_str(&witness[line..line + count].join(" "));
                    line += count;
                }
                let mut item = Item::new("Keep witness", Kind::Text);
                item.text = text.clone();
                item.rich_text = Some(rich.clone());
                let layout = PageLayout {
                    paper_size_millipoints: Some([146_000, 1000 * (six_line_height as u32 + 20)]),
                    font,
                    margins: Some(super::super::PageMargins::uniform(10)),
                    widow_orphan_protection: protection,
                    ..Default::default()
                };
                let render_witness = |body: PdfBody<'_>, compiled: bool| {
                    let mut pages = Vec::new();
                    render(&text, body, &layout, &|_| None, compiled, |bytes| {
                        autoreleasepool(|_| unsafe {
                            let data: Retained<AnyObject> = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<c_void>(), length: bytes.len()];
                            let document: Retained<AnyObject> = msg_send![msg_send![class!(PDFDocument), alloc], initWithData: &*data];
                            let count: usize = msg_send![&*document, pageCount];
                            for index in 0..count {
                                let page: Retained<AnyObject> = msg_send![&*document, pageAtIndex: index];
                                let text: Option<Retained<NSString>> = msg_send![&*page, string];
                                pages.push(text.map_or_else(String::new, |text| text.to_string()));
                            }
                        });
                        Ok(())
                    }).unwrap();
                    let counts: Vec<_> = pages
                        .iter()
                        .map(|page| {
                            witness
                                .iter()
                                .filter(|label| page.contains(label.as_str()))
                                .count()
                        })
                        .collect();
                    assert_eq!(
                        counts, expected,
                        "{groups:?}, protection={protection}, {pages:?}"
                    );
                    for label in &witness[..line] {
                        assert_eq!(
                            pages
                                .iter()
                                .map(|page| page.matches(label).count())
                                .sum::<usize>(),
                            1
                        );
                    }
                };
                render_witness(
                    PdfBody {
                        paragraphs: rich.paragraph_styles(),
                        ..Default::default()
                    },
                    false,
                );
                for format in [CompileFormat::Print, CompileFormat::Pdf] {
                    let mut settings = CompileSettings::default();
                    settings.switch_output(format);
                    settings.set_item_layout(item.id, Some(SectionLayout::Text));
                    let project = Project::new("Keep project");
                    let mut renderer = settings.renderer(&project, "");
                    let sections = renderer.render_sections(&[CompileSection {
                        item: &item,
                        role: CompileSectionRole::MainText,
                    }]);
                    assert_eq!(sections.join("\n"), text);
                    render_witness(
                        PdfBody {
                            footnotes: renderer.page_footnotes(),
                            formats: renderer.page_formats(),
                            paragraphs: renderer.page_paragraphs(),
                            script_numbers: renderer.page_script_numbers(),
                            ..Default::default()
                        },
                        true,
                    );
                }
            }
        }

        #[test]
        fn page_counter_edits_preserve_adjacent_footnotes_and_reject_overlaps() {
            let text = r"1\<$np>2 <$np>3";
            let area = Rect {
                x: 0.0,
                y: 0.0,
                width: 360.0,
                height: 360.0,
            };
            let pages = plan_pages(
                text,
                PdfBody::default(),
                crate::print::PageFont::default(),
                area,
                true,
                false,
            )
            .unwrap();
            let note = |offset, number| Footnote {
                offset,
                number,
                body: String::new(),
            };
            let mut notes = [
                note(0, 1),
                note(text.find('2').unwrap(), 2),
                note(text.find('3').unwrap(), 3),
            ];
            let expanded = expand_page_counters(
                text,
                &mut notes,
                &mut Vec::new(),
                &pages,
                &mut [],
                &mut Vec::new(),
                &mut Vec::new(),
            )
            .unwrap();
            assert_eq!(expanded, "1<$np>2 13");
            assert_eq!(notes.map(|note| note.offset), [0, 6, 9]);
            for offset in [1, 4] {
                let error = expand_page_counters(
                    text,
                    &mut [note(offset, 1)],
                    &mut Vec::new(),
                    &pages,
                    &mut [],
                    &mut Vec::new(),
                    &mut Vec::new(),
                )
                .unwrap_err();
                assert_eq!(
                    error.to_string(),
                    "A footnote reference overlaps a page counter."
                );
            }
        }

        #[test]
        fn custom_landscape_pdf_repeats_running_text() {
            use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
            use std::ffi::CStr;

            let path =
                std::env::temp_dir().join(format!("scribbler-running-{}.pdf", uuid::Uuid::new_v4()));
            let paragraphs = "Body copy with enough text to flow.\n".repeat(140);
            let layout = PageLayout {
                paper: crate::print::Paper::A4,
                paper_size_millipoints: None,
                font: Default::default(),
                landscape: true,
                margin_points: 85,
                margins: None,
                header: r"Running header <$p>/<$pagecount> (\<$p>)".into(),
                footer: "Running footer <$P-R> / <$p-r>".into(),
                footnote_divider: Default::default(),
                widow_orphan_protection: false,
            };
            crate::print::write_pdf_with_layout(&[&paragraphs], &layout, &path).unwrap();
            let file = fs::read(&path).unwrap();
            fs::remove_file(path).unwrap();

            // SAFETY: The CF and Objective-C data objects copy the supplied Rust buffer.
            // The document owners outlive all borrowed pages and native strings.
            unsafe {
                let data = Owned::new(
                    CFDataCreate(null(), file.as_ptr(), file.len() as isize),
                    "test PDF data",
                )
                .unwrap();
                let provider = Owned::new(
                    CGDataProviderCreateWithCFData(data.native()),
                    "test PDF provider",
                )
                .unwrap();
                let document = Owned::new(
                    CGPDFDocumentCreateWithProvider(provider.native()),
                    "test PDF document",
                )
                .unwrap();
                let page = CGPDFDocumentGetPage(document.native(), 1);
                assert!(!page.is_null());
                let bounds = CGPDFPageGetBoxRect(page, 0);
                assert!((bounds.width - 841.89).abs() < 0.01);
                assert!((bounds.height - 595.28).abs() < 0.01);

                let data: Retained<AnyObject> = msg_send![class!(NSData), dataWithBytes: file.as_ptr().cast::<c_void>(), length: file.len()];
                let document: Option<Retained<AnyObject>> =
                    msg_send![msg_send![class!(PDFDocument), alloc], initWithData: &*data];
                let document = document.unwrap();
                let pages: usize = msg_send![&*document, pageCount];
                assert!(pages >= 2);
                for (index, (upper, lower)) in [("I", "i"), ("II", "ii")].into_iter().enumerate() {
                    let page: Option<Retained<AnyObject>> =
                        msg_send![&*document, pageAtIndex: index];
                    let page = page.unwrap();
                    let text: Option<Retained<AnyObject>> = msg_send![&*page, string];
                    let text = text.unwrap();
                    let bytes: *const std::ffi::c_char = msg_send![&*text, UTF8String];
                    assert!(!bytes.is_null());
                    let text = CStr::from_ptr(bytes).to_string_lossy();
                    assert!(
                        text.contains(&format!("Running header {}/{pages} (<$p>)", index + 1)),
                        "{text}"
                    );
                    assert!(
                        text.contains(&format!("Running footer {upper} / {lower}")),
                        "{text}"
                    );
                    assert!(text.contains("Body copy"), "{text}");
                }
            }
        }

        #[test]
        fn compiled_measurement_matches_rendered_page_geometry_and_skips_footnote_bodies() {
            let text = format!(
                "Reference 1. {}{MANUSCRIPT_PAGE_BREAK}Final page.",
                "Café manuscript wrapping and pagination. ".repeat(140)
            );
            let style = crate::rich_text::CharacterFormat {
                bold: true,
                ..Default::default()
            };
            let formats = [FormatSpan {
                range: 0.."Reference".len(),
                format: style,
            }];
            let render_count = |layout: &PageLayout| {
                let mut count = 0;
                render(
                    &text,
                    PdfBody {
                        formats: &formats,
                        ..Default::default()
                    },
                    layout,
                    &|_| None,
                    true,
                    |file| {
                        // SAFETY: The native data copies the callback's live buffer, and each
                        // checked object remains owned while querying the page count.
                        unsafe {
                            let data = Owned::new(
                                CFDataCreate(null(), file.as_ptr(), file.len() as isize),
                                "test PDF data",
                            )?;
                            let provider = Owned::new(
                                CGDataProviderCreateWithCFData(data.native()),
                                "test PDF provider",
                            )?;
                            let document = Owned::new(
                                CGPDFDocumentCreateWithProvider(provider.native()),
                                "test PDF document",
                            )?;
                            count = CGPDFDocumentGetNumberOfPages(document.native()) as u64;
                        }
                        Ok(())
                    },
                )
                .unwrap();
                count
            };
            let letter = PageLayout::default();
            let narrow = PageLayout {
                paper: crate::print::Paper::PaperbackFiveByEight,
                margin_points: 110,
                ..Default::default()
            };
            let letter_count = render_count(&letter);
            let narrow_count = render_count(&narrow);
            assert!(narrow_count > letter_count && letter_count >= 2);
            for (layout, count) in [(letter, letter_count), (narrow, narrow_count)] {
                assert_eq!(
                    crate::print::count_compiled_pages(&text, &[], &formats, &layout).unwrap(),
                    count
                );
                let note = |body| Footnote {
                    offset: "Reference ".len(),
                    number: 1,
                    body,
                };
                let measure = |note| {
                    crate::print::count_compiled_pages(&text, &[note], &formats, &layout).unwrap()
                };
                assert_eq!(
                    measure(note("Short note".into())),
                    measure(note("Long note. ".repeat(4000)))
                );
            }
        }

        #[test]
        fn writes_a_readable_multipage_pdf_from_unicode_text() {
            let path =
                std::env::temp_dir().join(format!("scribbler-print-{}.pdf", uuid::Uuid::new_v4()));
            let paragraphs = "Café — Ελληνικά — 日本語 — 😀\n".repeat(140);
            crate::print::write_pdf(&["Alpha beta.", &paragraphs], &path).unwrap();
            let file = fs::read(&path).unwrap();
            fs::remove_file(path).unwrap();
            assert!(file.starts_with(b"%PDF-"));
            // SAFETY: The file buffer spans the entire input and CFDataCreate
            // copies it. Every native object is checked before use.
            unsafe {
                let data = Owned::new(
                    CFDataCreate(null(), file.as_ptr(), file.len() as isize),
                    "test PDF bytes",
                )
                .unwrap();
                let provider = Owned::new(
                    CGDataProviderCreateWithCFData(data.native()),
                    "test PDF provider",
                )
                .unwrap();
                let document = Owned::new(
                    CGPDFDocumentCreateWithProvider(provider.native()),
                    "test PDF document",
                )
                .unwrap();
                assert!(CGPDFDocumentGetNumberOfPages(document.native()) >= 2);
            }
        }
    }
}
