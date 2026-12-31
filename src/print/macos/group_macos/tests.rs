use super::*;
use crate::print::Paper;
use objc2::{
    class,
    encode::{Encode, Encoding},
    msg_send,
    rc::Retained,
    runtime::AnyObject,
};
use objc2_foundation::NSString;

#[link(name = "PDFKit", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDataProviderCreateWithCFData(data: Native) -> Native;
    fn CGPDFDocumentCreateWithProvider(provider: Native) -> Native;
    fn CGPDFDocumentGetPage(document: Native, page_number: usize) -> Native;
    fn CGPDFPageGetBoxRect(page: Native, box_kind: i32) -> Rect;
}

// SAFETY: Rect has the same C layout as CGRect, with an origin and size.
unsafe impl Encode for Rect {
    const ENCODING: Encoding = Encoding::Struct(
        "CGRect",
        &[
            Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]),
            Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]),
        ],
    );
}

struct Pdf {
    bounds: Rect,
    pages: Vec<String>,
    document: Retained<AnyObject>,
}

impl Pdf {
    fn glyph_at(&self, page_index: usize, byte_index: usize) -> Rect {
        // PDFKit inserts line separators in extracted text that have no
        // corresponding glyph index.
        let offset = self.pages[page_index][..byte_index]
            .lines()
            .map(|line| line.encode_utf16().count())
            .sum::<usize>() as isize;
        // SAFETY: The PDF document retains the requested page. The index
        // addresses a drawn character from this page.
        unsafe {
            let page: Option<Retained<AnyObject>> =
                msg_send![&*self.document, pageAtIndex: page_index];
            let page = page.unwrap();
            msg_send![&*page, characterBoundsAtIndex: offset]
        }
    }
}

fn inspect(job: &GroupPrintJob, layout: &PageLayout, options: &GroupPrintOptions) -> Pdf {
    let mut pdf = None;
    render_group(job, layout, options, |bytes| {
        assert!(bytes.starts_with(b"%PDF-"));
        // SAFETY: Both APIs copy the complete PDF buffer. Their documents
        // outlive borrowed pages and all retained strings.
        unsafe {
            let data = Owned::new(
                CFDataCreate(null(), bytes.as_ptr(), bytes.len() as isize),
                "test PDF data",
            )
            .unwrap();
            let provider =
                Owned::new(CGDataProviderCreateWithCFData(data.native()), "test provider").unwrap();
            let document =
                Owned::new(CGPDFDocumentCreateWithProvider(provider.native()), "test PDF").unwrap();
            let first = CGPDFDocumentGetPage(document.native(), 1);
            assert!(!first.is_null());
            let bounds = CGPDFPageGetBoxRect(first, 0);
            let data: Retained<AnyObject> = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<c_void>(), length: bytes.len()];
            let document: Option<Retained<AnyObject>> =
                msg_send![msg_send![class!(PDFDocument), alloc], initWithData: &*data];
            let document = document.unwrap();
            let count: usize = msg_send![&*document, pageCount];
            let pages = (0..count)
                .map(|index| {
                    let page: Option<Retained<AnyObject>> = msg_send![&*document, pageAtIndex: index];
                    let page = page.unwrap();
                    let text: Option<Retained<NSString>> = msg_send![&*page, string];
                    text.map_or_else(String::new, |text| text.to_string())
                })
                .collect();
            pdf = Some(Pdf { bounds, pages, document });
        }
        Ok(())
    })
    .unwrap();
    pdf.unwrap()
}

#[test]
fn board_uses_three_portrait_or_four_landscape_slots_at_actual_size() {
    let layout = PageLayout::default();
    let jobs = GroupPrintJob::Board(
        (1..=4)
            .map(|index| PrintCard {
                title: format!("Marker {index}"),
                ..Default::default()
            })
            .collect(),
    );
    let mut options = GroupPrintOptions::default();
    options.board.numbers = true;
    options.board.cutting_guides = true;
    let portrait = inspect(&jobs, &layout, &options);
    assert_eq!(
        (portrait.bounds.width, portrait.bounds.height),
        (612.0, 792.0)
    );
    assert_eq!(portrait.pages.len(), 2);
    assert!(portrait.pages[0].contains("1. Marker 1"));
    assert!(portrait.pages[0].contains("3. Marker 3"));
    assert!(portrait.pages[1].contains("4. Marker 4"));
    let card = board_slot(portrait.bounds, false, 0);
    assert_eq!((card.width, card.height), (360.0, 216.0));

    options.board.force_landscape = true;
    let landscape = inspect(&jobs, &layout, &options);
    assert_eq!(
        (landscape.bounds.width, landscape.bounds.height),
        (792.0, 612.0)
    );
    assert_eq!(landscape.pages.len(), 1);
    assert!(landscape.pages[0].contains("4. Marker 4"));
    let card = board_slot(landscape.bounds, true, 3);
    assert_eq!((card.width, card.height), (360.0, 216.0));
}

#[test]
fn board_continues_synopsis_and_omits_image_or_title_only_cards() {
    let mut image = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(15, 10)
        .write_to(&mut image, image::ImageFormat::Png)
        .unwrap();
    let job = GroupPrintJob::Board(vec![
        PrintCard {
            title: "Synopsis Card".into(),
            synopsis: format!("{}Final Synopsis Token", "Synopsis Line\n".repeat(52)),
            keywords: vec!["one".into(), "two".into()],
            ..Default::default()
        },
        PrintCard {
            title: "Image Card".into(),
            keywords: vec!["Hidden Image Metadata".into()],
            image: Some(image.into_inner()),
            ..Default::default()
        },
        PrintCard {
            title: "Title Only Card".into(),
            ..Default::default()
        },
    ]);
    let mut options = GroupPrintOptions::default();
    options.board.keywords = true;
    options.board.numbers = true;
    let layout = PageLayout::default();
    let rendered = inspect(&job, &layout, &options);
    let text = rendered.pages.join("\n");
    assert!(rendered.pages.len() > 1);
    assert!(text.contains("1. Synopsis Card"), "{text}");
    assert!(text.contains("one, two"), "{text}");
    assert!(text.contains("Final Synopsis Token"), "{text}");
    assert!(text.contains("Image Card"));
    assert!(!text.contains("Hidden Image Metadata"));
    assert!(text.contains("Title Only Card"));

    options.board.omit_without_synopsis = true;
    let text = inspect(&job, &layout, &options).pages.join("\n");
    assert!(text.contains("Final Synopsis Token"));
    assert!(!text.contains("Image Card"));
    assert!(!text.contains("Title Only Card"));
}

#[test]
fn outline_renders_heading_metadata_targets_and_full_synopsis() {
    let job = GroupPrintJob::Outline {
        heading: "Container Heading".into(),
        font: PrintFont::default(),
        entries: vec![PrintOutlineEntry {
            title: "Nested Item".into(),
            depth: 1,
            synopsis: format!("{}Ending Marker", "Synopsis Line\n".repeat(75)),
            keywords: vec!["Outline Keyword".into()],
            label: Some("Outline Label".into()),
            label_color: Some([28, 128, 211]),
            status: Some("Ready".into()),
            custom_fields: vec![("Approved".into(), "Unchecked".into())],
            words: 17,
            characters: 85,
            word_target: Some(23),
            character_target: Some(90),
        }],
    };
    let layout = PageLayout {
        paper: Paper::A4,
        ..Default::default()
    };
    let options = GroupPrintOptions {
        outline: OutlinePrintOptions {
            heading: true,
            numbers: true,
            keywords: true,
            labels: true,
            status: true,
            custom_fields: true,
            word_count: true,
            character_count: true,
            word_target: true,
            character_target: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let rendered = inspect(&job, &layout, &options);
    assert!(rendered.pages.len() > 1);
    assert!(rendered.pages[0].contains("- 1 -"));
    assert!(rendered.pages[1].contains("- 2 -"));
    let text = rendered.pages.join("\n");
    for marker in [
        "Container Heading",
        "1. Nested Item (Outline Label)",
        "Outline Keyword",
        "Ending Marker",
        "Status: Ready",
        "Approved: Unchecked",
        "Words: 17 / 23",
        "Characters: 85 / 90",
    ] {
        assert!(text.contains(marker), "Missing {marker}: {text}");
    }
}

#[test]
fn default_outline_uses_letter_indents_and_centered_page_footer() {
    let mut entries = (1..=7)
        .map(|number| PrintOutlineEntry {
            title: format!("Witness {number}"),
            ..Default::default()
        })
        .collect::<Vec<_>>();
    for (index, title) in ["Witness Child A", "Witness Child B"]
        .into_iter()
        .enumerate()
    {
        entries.insert(
            index + 3,
            PrintOutlineEntry {
                title: title.into(),
                depth: 1,
                ..Default::default()
            },
        );
    }
    let job = GroupPrintJob::Outline {
        heading: "Hidden Container Heading".into(),
        entries,
        font: PrintFont::default(),
    };
    let pdf = inspect(&job, &PageLayout::default(), &GroupPrintOptions::default());
    assert_eq!(pdf.pages.len(), 1);
    assert_eq!((pdf.bounds.width, pdf.bounds.height), (612.0, 792.0));
    let text = &pdf.pages[0];
    assert!(!text.contains("Hidden Container Heading"));
    let mut previous = 0;
    let mut previous_y: Option<f64> = None;
    for title in [
        "Witness 1",
        "Witness 2",
        "Witness 3",
        "Witness Child A",
        "Witness Child B",
        "Witness 4",
        "Witness 5",
        "Witness 6",
        "Witness 7",
    ] {
        let index = text.find(title).unwrap();
        assert!(index >= previous, "{text}");
        previous = index + title.len();
        let glyph = pdf.glyph_at(0, index);
        let left = if title.contains("Child") { 86.0 } else { 72.0 };
        assert!(
            (glyph.x - left).abs() < 1.5,
            "{title} starts at {}",
            glyph.x
        );
        if let Some(y) = previous_y {
            let expected = if title == "Witness 4" { 51.0 } else { 34.0 };
            assert!(
                (y - glyph.y - expected).abs() < 0.5,
                "{title} starts {} points below the preceding row",
                y - glyph.y
            );
        }
        previous_y = Some(glyph.y);
    }
    let footer_index = text.find("- 1 -").unwrap();
    let first = pdf.glyph_at(0, footer_index);
    let last = pdf.glyph_at(0, footer_index + 4);
    assert!(((first.x + last.x + last.width) / 2.0 - 306.0).abs() < 2.0);
    assert!(first.y < 72.0);
}

#[test]
fn outline_row_spacing_reserves_room_before_the_footer() {
    let job = GroupPrintJob::Outline {
        heading: String::new(),
        entries: (1..=20)
            .map(|number| PrintOutlineEntry {
                title: format!("Row {number:02}"),
                ..Default::default()
            })
            .collect(),
        font: PrintFont::default(),
    };
    let pdf = inspect(&job, &PageLayout::default(), &GroupPrintOptions::default());
    assert_eq!(pdf.pages.len(), 2);
    assert!(pdf.pages[0].contains("Row 19"));
    assert!(!pdf.pages[0].contains("Row 20"));
    assert!(pdf.pages[1].contains("Row 20"));
    assert!(pdf.pages[1].contains("- 2 -"));
}

#[test]
fn outline_ignores_empty_entries_and_adds_a_conditional_dedent_line() {
    let item = |title: &str, depth| PrintOutlineEntry {
        title: title.into(),
        depth,
        ..Default::default()
    };
    let make_job = |include_empty| {
        let mut entries = vec![item("Parent", 0), item("Child A", 1), item("Child B", 1)];
        if include_empty {
            entries.push(item(" 	", 1));
        }
        entries.push(item("Following", 0));
        GroupPrintJob::Outline {
            heading: String::new(),
            entries,
            font: PrintFont::default(),
        }
    };
    let layout = PageLayout::default();
    for (include_empty, indentation, synopsis, expected) in [
        (true, true, true, 51.0),
        (false, true, true, 51.0),
        (true, false, true, 34.0),
        (true, true, false, 34.0),
    ] {
        let options = GroupPrintOptions {
            outline: OutlinePrintOptions {
                indentation,
                synopsis,
                numbers: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let pdf = inspect(&make_job(include_empty), &layout, &options);
        let text = &pdf.pages[0];
        let rows = ["1. Parent", "2. Child A", "3. Child B", "4. Following"]
            .map(|row| pdf.glyph_at(0, text.find(row).unwrap()));
        assert!((rows[0].y - rows[1].y - 34.0).abs() < 0.5);
        assert!((rows[1].y - rows[2].y - 34.0).abs() < 0.5);
        assert!((rows[2].y - rows[3].y - expected).abs() < 0.5);
    }
}

#[test]
fn outline_includes_titleless_items_only_when_enabled_fields_print() {
    let job = GroupPrintJob::Outline {
        heading: String::new(),
        font: PrintFont::default(),
        entries: vec![
            PrintOutlineEntry::default(),
            PrintOutlineEntry {
                synopsis: "Titleless synopsis".into(),
                ..Default::default()
            },
            PrintOutlineEntry {
                status: Some("Titleless status".into()),
                ..Default::default()
            },
            PrintOutlineEntry {
                title: "Titled row".into(),
                ..Default::default()
            },
        ],
    };
    let layout = PageLayout::default();
    let mut options = GroupPrintOptions::default();
    options.outline.numbers = true;
    let rendered = inspect(&job, &layout, &options);
    let text = &rendered.pages[0];
    assert!(text.contains("Titleless synopsis"));
    assert!(!text.contains("Titleless status"));
    assert!(text.contains("2. Titled row"));

    options.outline.synopsis = false;
    options.outline.status = true;
    let rendered = inspect(&job, &layout, &options);
    let text = &rendered.pages[0];
    assert!(!text.contains("Titleless synopsis"));
    assert!(text.contains("Titleless status"));
    assert!(text.contains("2. Titled row"));
}
