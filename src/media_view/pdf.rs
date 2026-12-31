use eframe::egui;
pub(crate) use scribbler::pdf_preview::Document;
#[cfg(test)]
use std::io;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_actual_pdf_pages_with_visible_ink() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("scribbler-pdf-{}.pdf", uuid::Uuid::new_v4()));
        let paragraphs = vec!["A rendered page with real PDF text."; 120].join("\n");
        scribbler::print::write_pdf(&[&paragraphs], &path)?;
        let bytes = std::fs::read(&path)?;
        std::fs::remove_file(path)?;
        let document = Document::open(&bytes)?;
        assert!(document.pages() > 1);
        for page in [0, document.pages() - 1] {
            let preview = document.render(page)?;
            assert!(preview.size.into_iter().max().unwrap() <= 1400);
            assert!(preview.pixels.iter().any(|pixel| pixel.r() < 128));
        }
        assert!(document.render(document.pages()).is_err());
        assert!(Document::open(b"invalid PDF").is_err());
        Ok(())
    }
}

mod find {
    use super::*;
    use objc2::{
        msg_send,
        rc::{Allocated, Retained},
        runtime::{AnyClass, AnyObject},
    };
    use objc2_foundation::{NSArray, NSData, NSRect, NSString};
    use scribbler::writing::FindDirection;

    #[link(name = "PDFKit", kind = "framework")]
    unsafe extern "C" {
        #[link_name = "OBJC_CLASS_$_PDFDocument"]
        static PDF_DOCUMENT_CLASS: AnyClass;
    }

    pub(in crate::media_view) struct Find {
        document: Option<Retained<AnyObject>>,
        selection: Option<Retained<AnyObject>>,
        selection_page: usize,
        selected: Option<String>,
    }

    impl Find {
        pub(in crate::media_view) fn new(bytes: &[u8]) -> Self {
            let data = NSData::with_bytes(bytes);
            // PDFKit retains the data and the returned document owns its pages.
            let document = unsafe {
                let allocated: Allocated<AnyObject> = msg_send![&PDF_DOCUMENT_CLASS, alloc];
                let document: Option<Retained<AnyObject>> =
                    msg_send![allocated, initWithData: &*data];
                document.filter(|doc| {
                    let text: Option<Retained<NSString>> = msg_send![&**doc, string];
                    text.is_some_and(|text| !text.to_string().trim().is_empty())
                })
            };
            Self {
                document,
                selection: None,
                selection_page: 0,
                selected: None,
            }
        }

        pub(in crate::media_view) fn eligible(&self) -> bool {
            self.document.is_some()
        }

        pub(in crate::media_view) fn selected_text(&self) -> Option<&str> {
            self.selected.as_deref()
        }

        pub(in crate::media_view) fn navigate(
            &mut self,
            query: &str,
            case_sensitive: bool,
            direction: FindDirection,
            current_page: usize,
        ) -> Option<usize> {
            let document = self.document.as_deref()?;
            let backwards = direction == FindDirection::Backward;
            // NSStringCompareOptions uses bits 0 and 2 for case-insensitive and backward search.
            let options = usize::from(!case_sensitive) | if backwards { 4 } else { 0 };
            let query = NSString::from_str(query);
            // PDFKit accepts a selection from this document as the search anchor.
            unsafe {
                let page: Option<Retained<AnyObject>> =
                    msg_send![document, pageAtIndex: current_page];
                let anchor = if self.selection_page == current_page {
                    self.selection.clone()
                } else {
                    None
                }
                .or_else(|| {
                    let page = page.as_deref()?;
                    let count: usize = msg_send![page, numberOfCharacters];
                    let index = if backwards { count.checked_sub(1)? } else { 0 };
                    let range = objc2_foundation::NSRange::new(index, 0);
                    msg_send![page, selectionForRange: range]
                });
                let selection: Option<Retained<AnyObject>> = msg_send![
                    document, findString: &*query, fromSelection: anchor.as_deref(), withOptions: options
                ];
                let selection = selection.or_else(|| msg_send![
                    document, findString: &*query, fromSelection: None::<&AnyObject>, withOptions: options
                ])?;
                let pages: Retained<NSArray<AnyObject>> = msg_send![&*selection, pages];
                let page = pages.firstObject()?;
                let index: usize = msg_send![document, indexForPage: &*page];
                let text: Option<Retained<NSString>> = msg_send![&*selection, string];
                self.selected = text.map(|text| text.to_string());
                self.selection_page = index;
                self.selection = Some(selection);
                Some(index)
            }
        }

        pub(in crate::media_view) fn highlight(
            &self,
            rendered: &Document,
            index: usize,
        ) -> Option<egui::Rect> {
            if self.selection_page != index {
                return None;
            }
            let document = self.document.as_deref()?;
            let selection = self.selection.as_deref()?;
            // PDFSelection coordinates are in PDF page space, as is the raster transform.
            let bounds: NSRect = unsafe {
                let page: Option<Retained<AnyObject>> = msg_send![document, pageAtIndex: index];
                msg_send![selection, boundsForPage: &*page?]
            };
            rendered.normalized_page_rect(
                index,
                [
                    bounds.origin.x,
                    bounds.origin.y,
                    bounds.size.width,
                    bounds.size.height,
                ],
            )
        }
    }
}

pub(super) use find::Find;

#[cfg(test)]
#[test]
fn qrf_t04_pdfkit_wraps_and_returns_highlight_geometry() -> io::Result<()> {
    use scribbler::writing::FindDirection::{Backward, Forward};

    let path = std::env::temp_dir().join(format!("scribbler-find-{}.pdf", uuid::Uuid::new_v4()));
    scribbler::print::write_compiled_pdf(
        &["First orion\u{c}Second orion"],
        &[],
        &scribbler::print::PageLayout::default(),
        &|_| None,
        &path,
    )?;
    let bytes = std::fs::read(&path)?;
    std::fs::remove_file(path)?;
    let rendered = Document::open(&bytes)?;
    let mut find = Find::new(&bytes);
    assert!(find.eligible());
    assert_eq!(find.navigate("orion", true, Forward, 0), Some(0));
    assert_eq!(find.selected_text(), Some("orion"));
    assert!(find.highlight(&rendered, 0).unwrap().is_positive());
    assert_eq!(find.navigate("orion", true, Forward, 0), Some(1));
    assert_eq!(find.navigate("orion", true, Forward, 1), Some(0));
    assert_eq!(find.navigate("orion", true, Backward, 0), Some(1));
    assert_eq!(find.navigate("ORION", true, Forward, 1), None);
    assert!(find.navigate("ORION", false, Forward, 1).is_some());
    Ok(())
}
