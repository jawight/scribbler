use std::{
    ffi::c_void,
    io,
    ptr::{NonNull, null, null_mut},
    slice,
};

use crate::pdf_proof::Destination;
use eframe::egui::{self, ColorImage};

#[repr(C)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[repr(C)]
struct Transform {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    tx: f64,
    ty: f64,
}

type Native = *mut c_void;
const CROP_BOX: i32 = 1;
const MEDIA_BOX: i32 = 0;
const MAX_EDGE: f64 = 1400.0;
const RGBA_PREMULTIPLIED: u32 = (4 << 12) | 1;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: isize) -> Native;
    fn CFDataGetLength(data: Native) -> isize;
    fn CFDataGetBytePtr(data: Native) -> *const u8;
    fn CFRelease(object: Native);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDataProviderCreateWithCFData(data: Native) -> Native;
    fn CGPDFDocumentCreateWithProvider(provider: Native) -> Native;
    fn CGPDFDocumentIsUnlocked(document: Native) -> bool;
    fn CGPDFDocumentGetNumberOfPages(document: Native) -> usize;
    fn CGPDFDocumentGetPage(document: Native, page: usize) -> Native;
    fn CGPDFPageGetBoxRect(page: Native, kind: i32) -> Rect;
    fn CGPDFPageGetRotationAngle(page: Native) -> i32;
    fn CGPDFPageGetDictionary(page: Native) -> Native;
    fn CGPDFDictionaryGetArray(
        dictionary: Native,
        key: *const core::ffi::c_char,
        array: *mut Native,
    ) -> bool;
    fn CGPDFDictionaryGetName(
        dictionary: Native,
        key: *const core::ffi::c_char,
        name: *mut *const core::ffi::c_char,
    ) -> bool;
    fn CGPDFDictionaryGetDictionary(
        dictionary: Native,
        key: *const core::ffi::c_char,
        value: *mut Native,
    ) -> bool;
    fn CGPDFDictionaryGetStream(
        dictionary: Native,
        key: *const core::ffi::c_char,
        value: *mut Native,
    ) -> bool;
    fn CGPDFDictionaryGetObject(
        dictionary: Native,
        key: *const core::ffi::c_char,
        value: *mut Native,
    ) -> bool;
    fn CGPDFDictionaryGetInteger(
        dictionary: Native,
        key: *const core::ffi::c_char,
        value: *mut core::ffi::c_long,
    ) -> bool;
    fn CGPDFStreamGetDictionary(stream: Native) -> Native;
    fn CGPDFStreamCopyData(stream: Native, format: *mut i32) -> Native;
    fn CGPDFDictionaryGetString(
        dictionary: Native,
        key: *const core::ffi::c_char,
        value: *mut Native,
    ) -> bool;
    fn CGPDFArrayGetCount(array: Native) -> usize;
    fn CGPDFArrayGetDictionary(array: Native, index: usize, dictionary: *mut Native) -> bool;
    fn CGPDFArrayGetNumber(array: Native, index: usize, value: *mut f64) -> bool;
    fn CGPDFStringGetLength(string: Native) -> usize;
    fn CGPDFStringGetBytePtr(string: Native) -> *const u8;
    fn CGPDFPageGetDrawingTransform(
        page: Native,
        kind: i32,
        bounds: Rect,
        rotate: i32,
        preserve_aspect: bool,
    ) -> Transform;
    fn CGColorSpaceCreateDeviceRGB() -> Native;
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        color_space: Native,
        bitmap_info: u32,
    ) -> Native;
    fn CGContextConcatCTM(context: Native, transform: Transform);
    fn CGContextDrawPDFPage(context: Native, page: Native);
}

struct Owned(NonNull<c_void>);

impl Owned {
    fn new(object: Native, message: &str) -> io::Result<Self> {
        NonNull::new(object)
            .map(Self)
            .ok_or_else(|| invalid(message))
    }

    fn get(&self) -> Native {
        self.0.as_ptr()
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // CoreGraphics objects here follow the Create rule and may be CFReleased.
        unsafe { CFRelease(self.get()) };
    }
}

pub struct Document {
    document: Owned,
    pages: usize,
}

impl Document {
    pub fn open(bytes: &[u8]) -> io::Result<Self> {
        // CFData copies the input. The provider retains the data, and the document
        // retains the provider, so page rendering never borrows a Rust buffer.
        let document = unsafe {
            let length = isize::try_from(bytes.len()).map_err(|_| invalid("PDF is too large."))?;
            let data = Owned::new(
                CFDataCreate(null(), bytes.as_ptr(), length),
                "Could not allocate PDF data.",
            )?;
            let provider = Owned::new(
                CGDataProviderCreateWithCFData(data.get()),
                "Could not read PDF data.",
            )?;
            Owned::new(
                CGPDFDocumentCreateWithProvider(provider.get()),
                "The PDF could not be opened.",
            )?
        };
        if !unsafe { CGPDFDocumentIsUnlocked(document.get()) } {
            return Err(invalid("Password-protected PDF preview is unavailable."));
        }
        let pages = unsafe { CGPDFDocumentGetNumberOfPages(document.get()) };
        if pages == 0 {
            return Err(invalid("The PDF has no readable pages."));
        }
        Ok(Self { document, pages })
    }

    pub fn pages(&self) -> usize {
        self.pages
    }

    pub fn first_page_media_size(&self) -> Option<(f64, f64)> {
        // The document owns its page and stays alive through the bounds read.
        let page = unsafe { CGPDFDocumentGetPage(self.document.get(), 1) };
        if page.is_null() {
            return None;
        }
        let bounds = unsafe { CGPDFPageGetBoxRect(page, MEDIA_BOX) };
        [bounds.width, bounds.height]
            .into_iter()
            .all(|dimension| dimension.is_finite() && dimension > 0.0)
            .then_some((bounds.width, bounds.height))
    }

    /// Recognizes persisted equation metadata without attempting to decode proprietary source.
    pub(crate) fn imported_equation(&self) -> Option<crate::rich_text::Equation> {
        let (page, _) = self.page_bounds(0).ok()?;
        // Each dictionary and stream is owned by the live document. The copied
        // stream data is independently retained until its bytes are decoded.
        let mathml = unsafe {
            let dictionary = |owner, key: &std::ffi::CStr| {
                let mut value = null_mut();
                CGPDFDictionaryGetDictionary(owner, key.as_ptr(), &mut value)
                    .then_some(value)
                    .filter(|value| !value.is_null())
            };
            let page = NonNull::new(CGPDFPageGetDictionary(page))?.as_ptr();
            let piece_info = dictionary(page, c"PieceInfo")?;
            let source = dictionary(dictionary(piece_info, c"DesignScience")?, c"Private")?;
            dictionary(dictionary(piece_info, c"EGO")?, c"Private")?;
            let mut stream = null_mut();
            if CGPDFDictionaryGetStream(source, c"MathML".as_ptr(), &mut stream)
                && !stream.is_null()
            {
                read_pdf_mathml(stream)
            } else {
                None
            }
        };
        let display = mathml
            .as_ref()
            .and_then(|markup| roxmltree::Document::parse(markup).ok())
            .is_some_and(|document| document.root_element().attribute("display") == Some("block"));
        let mut equation = crate::rich_text::Equation {
            source: "".into(),
            mathml: mathml.map(Into::into),
            display,
        };
        if crate::ebook::mathml(&equation).is_none() {
            equation.mathml = None;
        }
        Some(equation)
    }

    fn page_bounds(&self, index: usize) -> io::Result<(Native, [f64; 2])> {
        if index >= self.pages {
            return Err(invalid("The requested page does not exist."));
        }
        // CGPDFDocument owns the page for the lifetime of this document.
        let page = unsafe { CGPDFDocumentGetPage(self.document.get(), index + 1) };
        if page.is_null() {
            return Err(invalid("The PDF page is damaged."));
        }
        let bounds = unsafe { CGPDFPageGetBoxRect(page, CROP_BOX) };
        let rotation = unsafe { CGPDFPageGetRotationAngle(page) };
        let size = if rotation.rem_euclid(180) == 90 {
            [bounds.height, bounds.width]
        } else {
            [bounds.width, bounds.height]
        };
        if !size
            .into_iter()
            .all(|dimension| dimension.is_finite() && dimension > 0.0)
        {
            return Err(invalid("The PDF page has invalid dimensions."));
        }
        Ok((page, size))
    }

    pub fn page_size(&self, index: usize) -> io::Result<egui::Vec2> {
        let (_, [width, height]) = self.page_bounds(index)?;
        Ok(egui::vec2(width as f32, height as f32))
    }

    pub fn normalized_page_rect(
        &self,
        index: usize,
        [x, y, width, height]: [f64; 4],
    ) -> Option<egui::Rect> {
        let (page, [page_width, page_height]) = self.page_bounds(index).ok()?;
        let size = bitmap_size(page_width, page_height);
        let transform = drawing_transform(page, size);
        let normalized = |x, y| {
            egui::pos2(
                ((transform.a * x + transform.c * y + transform.tx) / size[0] as f64) as f32,
                (1.0 - (transform.b * x + transform.d * y + transform.ty) / size[1] as f64) as f32,
            )
        };
        Some(egui::Rect::from_two_pos(
            normalized(x, y),
            normalized(x + width, y + height),
        ))
    }

    pub fn proof_link_at(&self, index: usize, point: egui::Pos2) -> Option<Destination> {
        let (page, [width, height]) = self.page_bounds(index).ok()?;
        let size = bitmap_size(width, height);
        let [width, height] = size.map(|value| value as f64);
        // The preview uses the bitmap transform and a top-left origin.
        let transform = drawing_transform(page, size);
        let x = f64::from(point.x) * width - transform.tx;
        let y = (1.0 - f64::from(point.y)) * height - transform.ty;
        let determinant = transform.a * transform.d - transform.b * transform.c;
        if !determinant.is_finite() || determinant == 0.0 {
            return None;
        }
        let x_pdf = (transform.d * x - transform.c * y) / determinant;
        let y_pdf = (transform.a * y - transform.b * x) / determinant;
        // The document owns the annotations while the iterator is live.
        unsafe { proof_links(page) }.find_map(|([x1, y1, x2, y2], destination)| {
            ((x1.min(x2)..=x1.max(x2)).contains(&x_pdf)
                && (y1.min(y2)..=y1.max(y2)).contains(&y_pdf))
            .then_some(destination)
        })
    }

    #[doc(hidden)]
    pub fn proof_rects(&self, index: usize) -> Vec<(egui::Rect, Destination)> {
        let (page, [width, height]) = self.page_bounds(index).unwrap();
        let size = bitmap_size(width, height);
        let [width, height] = size.map(|value| value as f64);
        let transform = drawing_transform(page, size);
        let normalized = |x, y| {
            egui::pos2(
                ((transform.a * x + transform.c * y + transform.tx) / width) as f32,
                (1.0 - (transform.b * x + transform.d * y + transform.ty) / height) as f32,
            )
        };
        // Test fixtures are unrotated and their MediaBox equals their CropBox.
        unsafe {
            proof_links(page)
                .map(|([x1, y1, x2, y2], destination)| {
                    (
                        egui::Rect::from_two_pos(normalized(x1, y1), normalized(x2, y2)),
                        destination,
                    )
                })
                .collect()
        }
    }

    pub fn render(&self, index: usize) -> io::Result<ColorImage> {
        let (page, [width, height]) = self.page_bounds(index)?;
        let [width, height] = bitmap_size(width, height);
        let mut pixels = vec![255; width * height * 4];
        unsafe {
            let color_space = Owned::new(
                CGColorSpaceCreateDeviceRGB(),
                "Could not allocate a color space.",
            )?;
            // The bitmap context borrows pixels and is released before Rust reads them.
            let context = Owned::new(
                CGBitmapContextCreate(
                    pixels.as_mut_ptr().cast(),
                    width,
                    height,
                    8,
                    width * 4,
                    color_space.get(),
                    RGBA_PREMULTIPLIED,
                ),
                "Could not allocate a PDF preview.",
            )?;
            let transform = drawing_transform(page, [width, height]);
            CGContextConcatCTM(context.get(), transform);
            CGContextDrawPDFPage(context.get(), page);
        }
        Ok(ColorImage::from_rgba_premultiplied(
            [width, height],
            &pixels,
        ))
    }
}

fn read_pdf_mathml(stream: Native) -> Option<String> {
    const MAX_MATHML_BYTES: core::ffi::c_long = 256 * 1024;
    // The stream belongs to the live PDF. Restrict optional markup to bounded
    // local, unfiltered streams since CoreGraphics provides no decode limit.
    unsafe {
        let dictionary = NonNull::new(CGPDFStreamGetDictionary(stream))?.as_ptr();
        let mut value = null_mut();
        let mut length = 0;
        if CGPDFDictionaryGetObject(dictionary, c"Filter".as_ptr(), &mut value)
            || CGPDFDictionaryGetObject(dictionary, c"F".as_ptr(), &mut value)
            || !CGPDFDictionaryGetInteger(dictionary, c"Length".as_ptr(), &mut length)
            || !(1..=MAX_MATHML_BYTES).contains(&length)
        {
            return None;
        }
        let mut format = 0;
        let data = Owned(NonNull::new(CGPDFStreamCopyData(stream, &mut format))?);
        if format != 0 || CFDataGetLength(data.get()) != length as isize {
            return None;
        }
        let bytes = NonNull::new(CFDataGetBytePtr(data.get()).cast_mut())?;
        std::str::from_utf8(slice::from_raw_parts(bytes.as_ptr(), length as usize))
            .ok()
            .map(str::to_owned)
    }
}

fn drawing_transform(page: Native, [width, height]: [usize; 2]) -> Transform {
    let target = Rect {
        x: 0.0,
        y: 0.0,
        width: width as f64,
        height: height as f64,
    };
    // Callers hold the PDF document through the page draw or hit test.
    unsafe { CGPDFPageGetDrawingTransform(page, CROP_BOX, target, 0, true) }
}

fn bitmap_size(width: f64, height: f64) -> [usize; 2] {
    let longest = width.max(height);
    [width, height].map(|dimension| ((dimension / longest * MAX_EDGE).ceil() as usize).max(1))
}

// The caller keeps the owning PDF document and page live during iteration.
unsafe fn proof_links(page: Native) -> impl Iterator<Item = ([f64; 4], Destination)> {
    let mut annotations = null_mut();
    let count = unsafe {
        if CGPDFDictionaryGetArray(
            CGPDFPageGetDictionary(page),
            c"Annots".as_ptr(),
            &mut annotations,
        ) {
            CGPDFArrayGetCount(annotations)
        } else {
            0
        }
    };
    (0..count).filter_map(move |index| unsafe {
        let mut annotation = null_mut();
        let mut subtype = null();
        let mut rect = null_mut();
        let mut action = null_mut();
        let mut kind = null();
        let mut uri = null_mut();
        if !CGPDFArrayGetDictionary(annotations, index, &mut annotation)
            || !CGPDFDictionaryGetName(annotation, c"Subtype".as_ptr(), &mut subtype)
            || std::ffi::CStr::from_ptr(subtype) != c"Link"
            || !CGPDFDictionaryGetArray(annotation, c"Rect".as_ptr(), &mut rect)
            || CGPDFArrayGetCount(rect) != 4
            || !CGPDFDictionaryGetDictionary(annotation, c"A".as_ptr(), &mut action)
            || !CGPDFDictionaryGetName(action, c"S".as_ptr(), &mut kind)
            || std::ffi::CStr::from_ptr(kind) != c"URI"
            || !CGPDFDictionaryGetString(action, c"URI".as_ptr(), &mut uri)
        {
            return None;
        }
        let mut coordinates = [0.0; 4];
        for (index, coordinate) in coordinates.iter_mut().enumerate() {
            if !CGPDFArrayGetNumber(rect, index, coordinate) || !coordinate.is_finite() {
                return None;
            }
        }
        let length = CGPDFStringGetLength(uri);
        let bytes = CGPDFStringGetBytePtr(uri);
        if bytes.is_null() || length > 65_536 {
            return None;
        }
        let address = std::str::from_utf8(slice::from_raw_parts(bytes, length)).ok()?;
        Some((coordinates, Destination::parse(address)?))
    })
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
