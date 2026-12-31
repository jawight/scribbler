use super::word_processing::Image;
use crate::{print::PageLayout, rich_text::Table};
use std::io;

pub(super) struct Raster {
    bytes: Vec<u8>,
    width: u32,
    height: u32,
}

impl Raster {
    pub fn image(&self) -> Image<'_> {
        Image {
            offset: 0,
            bytes: &self.bytes,
            format: image::ImageFormat::Png,
            width: self.width,
            height: self.height,
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) fn render(
    _table: &Table,
    _max_width: u32,
    _layout: Option<&PageLayout>,
) -> io::Result<Raster> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Table rasterization requires macOS.",
    ))
}

#[cfg(target_os = "macos")]
pub(super) fn render(
    table: &Table,
    max_width: u32,
    layout: Option<&PageLayout>,
) -> io::Result<Raster> {
    use objc2::{
        class,
        encode::{Encoding, RefEncode},
        msg_send,
        rc::{Retained, autoreleasepool},
        runtime::{AnyObject, Bool},
    };
    use objc2_foundation::{NSPoint, NSRange, NSRect, NSSize};
    use std::{ffi::c_void, ptr, slice};

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {
        static NSDeviceRGBColorSpace: &'static AnyObject;
    }

    #[repr(C)]
    struct GraphicsPort {
        opaque: [u8; 0],
    }

    // CGContextRef is an opaque Core Graphics pointer.
    unsafe impl RefEncode for GraphicsPort {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGContext", &[]));
    }

    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Could not rasterize the compiled table.",
        )
    };
    let (rtf, natural_width) = super::rtf::raster_source(table, layout);
    // Include the outer border stroke around the table's point width.
    let natural_width = natural_width.ceil() + 2.0;
    // Reject geometry outside the layout engine's supported drawing range.
    if natural_width > 100_000.0 {
        return Err(invalid());
    }
    let width = (natural_width as u32).min(max_width).max(1);
    let scale = f64::from(width) / natural_width;

    // Each layout object and the bitmap graphics context belong to this render.
    // This uses no view, window, clipboard, or screen backing scale factor.
    autoreleasepool(|_| unsafe {
        let rtf: Retained<AnyObject> = msg_send![
            class!(NSData), dataWithBytes: rtf.as_ptr().cast::<c_void>(), length: rtf.len()
        ];
        let attributed: Option<Retained<AnyObject>> = msg_send![
            msg_send![class!(NSAttributedString), alloc], initWithRTF: &*rtf,
            documentAttributes: ptr::null_mut::<*mut AnyObject>()
        ];
        let attributed = attributed.ok_or_else(invalid)?;
        let storage: Retained<AnyObject> = msg_send![
            msg_send![class!(NSTextStorage), alloc], initWithAttributedString: &*attributed
        ];
        let manager: Retained<AnyObject> = msg_send![class!(NSLayoutManager), new];
        let container: Retained<AnyObject> = msg_send![
            msg_send![class!(NSTextContainer), alloc],
            initWithContainerSize: NSSize::new(natural_width, f64::MAX)
        ];
        let _: () = msg_send![&*container, setLineFragmentPadding: 1.0_f64];
        let _: () = msg_send![&*storage, addLayoutManager: &*manager];
        let _: () = msg_send![&*manager, addTextContainer: &*container];
        let _: () = msg_send![&*manager, ensureLayoutForTextContainer: &*container];
        let glyphs: NSRange = msg_send![&*manager, glyphRangeForTextContainer: &*container];
        let glyph_count: usize = msg_send![&*manager, numberOfGlyphs];
        let bounds: NSRect = msg_send![&*manager, usedRectForTextContainer: &*container];
        let height = ((bounds.origin.y + bounds.size.height + 2.0) * scale).ceil();
        if glyphs.length == 0
            || glyphs.length != glyph_count
            || !height.is_finite()
            || height <= 0.0
            || height * f64::from(width) > 32_000_000.0
        {
            return Err(invalid());
        }
        let height = height as u32;
        let bitmap: Option<Retained<AnyObject>> = msg_send![
            msg_send![class!(NSBitmapImageRep), alloc],
            initWithBitmapDataPlanes: ptr::null_mut::<*mut u8>(),
            pixelsWide: width as isize,
            pixelsHigh: height as isize,
            bitsPerSample: 8_isize,
            samplesPerPixel: 4_isize,
            hasAlpha: Bool::YES,
            isPlanar: Bool::NO,
            colorSpaceName: NSDeviceRGBColorSpace,
            bytesPerRow: 0_isize,
            bitsPerPixel: 0_isize
        ];
        let bitmap = bitmap.ok_or_else(invalid)?;
        let graphics: Option<Retained<AnyObject>> =
            msg_send![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: &*bitmap];
        let graphics = graphics.ok_or_else(invalid)?;
        let port: *mut GraphicsPort = msg_send![&*graphics, CGContext];
        if port.is_null() {
            return Err(invalid());
        }
        let flipped: Option<Retained<AnyObject>> = msg_send![
            class!(NSGraphicsContext), graphicsContextWithCGContext: port, flipped: Bool::YES
        ];
        let flipped = flipped.ok_or_else(invalid)?;
        let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
        let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: &*graphics];
        let white: Retained<AnyObject> = msg_send![class!(NSColor), whiteColor];
        let _: () = msg_send![&*white, setFill];
        let rect = NSRect::new(
            NSPoint::ZERO,
            NSSize::new(f64::from(width), f64::from(height)),
        );
        let _: () = msg_send![class!(NSBezierPath), fillRect: rect];
        let transform: Retained<AnyObject> = msg_send![class!(NSAffineTransform), transform];
        let _: () = msg_send![&*transform, translateXBy: 0.0_f64, yBy: f64::from(height)];
        let _: () = msg_send![&*transform, scaleXBy: scale, yBy: -scale];
        let _: () = msg_send![&*transform, concat];
        let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: &*flipped];
        let origin = NSPoint::new(0.0, 1.0);
        let _: () = msg_send![&*manager, drawBackgroundForGlyphRange: glyphs, atPoint: origin];
        let _: () = msg_send![&*manager, drawGlyphsForGlyphRange: glyphs, atPoint: origin];
        let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];

        let properties: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
        const PNG_FILE_TYPE: usize = 4;
        let png: Option<Retained<AnyObject>> = msg_send![
            &*bitmap, representationUsingType: PNG_FILE_TYPE, properties: &*properties
        ];
        let png = png.ok_or_else(invalid)?;
        let bytes: *const c_void = msg_send![&*png, bytes];
        let length: usize = msg_send![&*png, length];
        if bytes.is_null() || length < 33 {
            return Err(invalid());
        }
        let bytes =
            png_at_72_dpi(slice::from_raw_parts(bytes.cast(), length)).ok_or_else(invalid)?;
        Ok(Raster {
            bytes,
            width,
            height,
        })
    })
}

#[cfg(target_os = "macos")]
fn png_at_72_dpi(bytes: &[u8]) -> Option<Vec<u8>> {
    // PNG pHYs stores pixels per metre. 2,835 pixels/metre rounds to 72 dpi.
    const DENSITY: &[u8] =
        b"\x00\x00\x00\x09pHYs\x00\x00\x0b\x13\x00\x00\x0b\x13\x01\x00\x9a\x9c\x18";
    let (header, mut chunks) = bytes.split_at_checked(33)?;
    let mut png = Vec::with_capacity(bytes.len() + DENSITY.len());
    png.extend_from_slice(header);
    png.extend_from_slice(DENSITY);
    while !chunks.is_empty() {
        let length = u32::from_be_bytes(chunks.get(..4)?.try_into().ok()?) as usize;
        let (chunk, next) = chunks.split_at_checked(length.checked_add(12)?)?;
        if &chunk[4..8] != b"pHYs" {
            png.extend_from_slice(chunk);
        }
        chunks = next;
    }
    Some(png)
}

#[cfg(all(test, target_os = "macos"))]
mod tests;
