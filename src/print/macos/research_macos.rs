use super::{
    CFDataCreateMutable, CFDataGetBytePtr, CFDataGetLength, CGDataConsumerCreateWithCFData,
    CGPDFContextBeginPage, CGPDFContextClose, CGPDFContextCreate, CGPDFContextEndPage, Native,
    Owned, Rect,
    group_macos::{CGContextDrawImage, CGImageGetHeight, CGImageGetWidth, image_from_bytes},
};
use crate::print::{ImageScale, PageLayout};
use std::{io, ptr::null, slice};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGContextClipToRect(context: Native, rect: Rect);
}

fn image_rect(area: Rect, width: f64, height: f64, scale: ImageScale) -> Rect {
    let multiplier = match scale {
        ImageScale::ActualSize => 1.0,
        ImageScale::ScaleToFit => (area.width / width).min(area.height / height),
    };
    let width = width * multiplier;
    let height = height * multiplier;
    Rect {
        x: area.x + (area.width - width) / 2.0,
        y: area.y + (area.height - height) / 2.0,
        width,
        height,
    }
}

pub(in crate::print) fn render_image(
    bytes: &[u8],
    layout: &PageLayout,
    scale: ImageScale,
    use_pdf: impl FnOnce(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let image =
        image_from_bytes(bytes).ok_or_else(|| io::Error::other("Could not open the image."))?;
    let (width, height) = layout.dimensions();
    let page = Rect {
        x: 0.0,
        y: 0.0,
        width,
        height,
    };
    let [top, right, bottom, left] = layout.print_margins();
    let area = Rect {
        x: left,
        y: bottom,
        width: width - left - right,
        height: height - top - bottom,
    };
    // SAFETY: The image, data, consumer, and context stay alive through drawing.
    // The closed context leaves readable PDF data for the synchronous callback.
    unsafe {
        let rect = image_rect(
            area,
            CGImageGetWidth(image.native()) as f64,
            CGImageGetHeight(image.native()) as f64,
            scale,
        );
        let output = Owned::new(CFDataCreateMutable(null(), 0), "image print PDF data")?;
        let consumer = Owned::new(
            CGDataConsumerCreateWithCFData(output.native()),
            "image print PDF consumer",
        )?;
        let context = Owned::new(
            CGPDFContextCreate(consumer.native(), &page, null()),
            "image print PDF context",
        )?;
        CGPDFContextBeginPage(context.native(), null());
        CGContextClipToRect(context.native(), area);
        CGContextDrawImage(context.native(), rect, image.native());
        CGPDFContextEndPage(context.native());
        CGPDFContextClose(context.native());
        let size = CFDataGetLength(output.native());
        let data = CFDataGetBytePtr(output.native());
        if size <= 0 || data.is_null() {
            return Err(io::Error::other("Could not produce an image print PDF."));
        }
        use_pdf(slice::from_raw_parts(data, size as usize))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centers_preserved_enlarged_and_oversized_image_dimensions() {
        let printable = Rect {
            x: 72.0,
            y: 72.0,
            width: 480.0,
            height: 600.0,
        };
        let rect = image_rect(printable, 160.0, 100.0, ImageScale::ActualSize);
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height),
            (232.0, 322.0, 160.0, 100.0)
        );

        let rect = image_rect(printable, 160.0, 100.0, ImageScale::ScaleToFit);
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height),
            (72.0, 222.0, 480.0, 300.0)
        );

        let rect = image_rect(printable, 640.0, 320.0, ImageScale::ActualSize);
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height),
            (-8.0, 212.0, 640.0, 320.0)
        );

        let rect = image_rect(printable, 640.0, 320.0, ImageScale::ScaleToFit);
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height),
            (72.0, 252.0, 480.0, 240.0)
        );
    }

    #[test]
    fn renders_one_pdf_page_with_either_image_scaling_choice() -> io::Result<()> {
        use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
        use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
        use std::{ffi::c_void, io::Cursor};

        let mut image = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(160, 100, Rgba([30, 80, 180, 128])))
            .write_to(&mut image, ImageFormat::Png)
            .map_err(io::Error::other)?;
        let layout = PageLayout::default();
        for scale in [ImageScale::ActualSize, ImageScale::ScaleToFit] {
            render_image(image.get_ref(), &layout, scale, |pdf| {
                // SAFETY: NSData copies the slice and both retained objects stay
                // alive until after PDFKit has inspected the page count.
                unsafe {
                    let data: Retained<AnyObject> = msg_send![
                        class!(NSData), dataWithBytes: pdf.as_ptr().cast::<c_void>(), length: pdf.len()
                    ];
                    let document: Option<Retained<AnyObject>> =
                        msg_send![msg_send![class!(PDFDocument), alloc], initWithData: &*data];
                    let document = document.ok_or_else(|| io::Error::other("Invalid test PDF."))?;
                    let pages: usize = msg_send![&*document, pageCount];
                    assert_eq!(pages, 1);
                }
                Ok(())
            })?;
        }
        Ok(())
    }
}
