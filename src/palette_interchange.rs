use std::{
    fs, io,
    path::{Path, PathBuf},
};

use objc2::{
    class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::{AnyObject, Bool},
};
use objc2_foundation::{NSError, NSString, NSURL};
use uuid::Uuid;

use crate::rich_text::TextColor;

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

type Swatch = (String, TextColor);

pub(super) fn read(path: &Path) -> io::Result<Vec<Swatch>> {
    let path = path.canonicalize()?;
    if !path.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose a palette file.",
        ));
    }
    let path = path.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "The palette path is not valid Unicode.",
        )
    })?;
    let path = NSString::from_str(path);
    autoreleasepool(|_| {
        // SAFETY: These AppKit messages match their Objective-C declarations. Color
        // components are read only after AppKit converts to the sRGB component space.
        unsafe {
            let name = NSString::from_str("");
            let list: Option<Retained<AnyObject>> = msg_send![msg_send![class!(NSColorList), alloc], initWithName: &*name, fromFile: &*path];
            let list =
                list.ok_or_else(|| invalid("The file is not a readable macOS color list."))?;
            let keys: Retained<AnyObject> = msg_send![&*list, allKeys];
            let count: usize = msg_send![&*keys, count];
            let srgb: Retained<AnyObject> = msg_send![class!(NSColorSpace), sRGBColorSpace];
            let mut swatches = Vec::with_capacity(count);
            for index in 0..count {
                let key: Retained<NSString> = msg_send![&*keys, objectAtIndex: index];
                let color: Option<Retained<AnyObject>> = msg_send![&*list, colorWithKey: &*key];
                let color = color.ok_or_else(|| invalid("A palette swatch has no color."))?;
                let color: Option<Retained<AnyObject>> =
                    msg_send![&*color, colorUsingColorSpace: &*srgb];
                let color =
                    color.ok_or_else(|| invalid("A swatch cannot be converted to sRGB."))?;
                let red: f64 = msg_send![&*color, redComponent];
                let green: f64 = msg_send![&*color, greenComponent];
                let blue: f64 = msg_send![&*color, blueComponent];
                let alpha: f64 = msg_send![&*color, alphaComponent];
                swatches.push((
                    key.to_string(),
                    TextColor {
                        red: channel(red)?,
                        green: channel(green)?,
                        blue: channel(blue)?,
                        alpha: channel(alpha)?,
                    },
                ));
            }
            Ok(swatches)
        }
    })
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn channel(value: f64) -> io::Result<u8> {
    if !value.is_finite() {
        return Err(invalid("A palette swatch has an invalid color component."));
    }
    Ok((value.clamp(0.0, 1.0) * 255.0).round() as u8)
}

struct StagingDirectory(PathBuf);

impl Drop for StagingDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn write(path: &Path, swatches: &[Swatch]) -> io::Result<()> {
    let staging = std::env::temp_dir().join(format!("scribbler-palette-{}", Uuid::new_v4()));
    fs::create_dir(&staging)?;
    let staging = StagingDirectory(staging);
    let archive = staging.0.join("Palette.clr");
    let url = NSURL::from_file_path(&archive).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Cannot prepare the palette output path.",
        )
    })?;
    autoreleasepool(|_| {
        // SAFETY: AppKit's color constructor takes CGFloat (f64 on supported Macs);
        // the archive URL is a file URL in an owned temporary directory.
        unsafe {
            let name = NSString::from_str("Scribbler");
            let list: Retained<AnyObject> =
                msg_send![msg_send![class!(NSColorList), alloc], initWithName: &*name];
            for (key, color) in swatches {
                let component = |value| f64::from(value) / 255.0;
                let color: Retained<AnyObject> = msg_send![class!(NSColor),
                    colorWithSRGBRed: component(color.red),
                    green: component(color.green),
                    blue: component(color.blue),
                    alpha: component(color.alpha)
                ];
                let key = NSString::from_str(key);
                let _: () = msg_send![&*list, setColor: &*color, forKey: &*key];
            }
            let mut error: *mut NSError = std::ptr::null_mut();
            let written: Bool = msg_send![&*list, writeToURL: &*url, error: &mut error];
            if !written.as_bool() {
                return Err(match error.as_ref() {
                    Some(error) => io::Error::other(error.localizedDescription().to_string()),
                    None => io::Error::other("AppKit could not write the palette."),
                });
            }
            Ok(())
        }
    })?;
    crate::writing::write_output(&fs::read(archive)?, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preferences::Preferences;

    fn temp() -> StagingDirectory {
        let path = std::env::temp_dir().join(format!("scribbler-palette-test-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        StagingDirectory(path)
    }

    #[test]
    fn swatch_palette_native_gray_import_round_trips_in_file_order() {
        let temp = temp();
        let source = temp.0.join("Native.clr");
        let url = NSURL::from_file_path(&source).unwrap();
        autoreleasepool(|_| {
            // SAFETY: Construct a native fixture using NSColorList and component-based
            // NSColor APIs. Both component arrays match their color spaces.
            unsafe {
                let name = NSString::from_str("Native Fixture");
                let list: Retained<AnyObject> =
                    msg_send![msg_send![class!(NSColorList), alloc], initWithName: &*name];
                let violet: Retained<AnyObject> = msg_send![class!(NSColor),
                    colorWithSRGBRed: 0.125f64, green: 0.5f64, blue: 0.875f64, alpha: 0.375f64
                ];
                let violet_name = NSString::from_str("Violet α");
                let _: () = msg_send![&*list, setColor: &*violet, forKey: &*violet_name];
                let space: Retained<AnyObject> =
                    msg_send![class!(NSColorSpace), genericGamma22GrayColorSpace];
                let components = [0.4f64, 0.75f64];
                let gray: Retained<AnyObject> = msg_send![class!(NSColor),
                    colorWithColorSpace: &*space, components: components.as_ptr(), count: 2isize
                ];
                let gray_name = NSString::from_str("Gray");
                let _: () = msg_send![&*list, setColor: &*gray, forKey: &*gray_name];
                let mut error: *mut NSError = std::ptr::null_mut();
                let written: Bool = msg_send![&*list, writeToURL: &*url, error: &mut error];
                assert!(written.as_bool());
            }
        });

        let mut prefs = Preferences::default();
        let applied = TextColor::rgb(9, 8, 7);
        prefs.text_palette.foreground = Some(applied);
        prefs.text_palette.import_file(&source).unwrap();
        let colors = &prefs.text_palette.swatches;
        assert_eq!(
            colors
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["Violet α", "Gray"]
        );
        assert_eq!(
            colors[0].1,
            TextColor {
                red: 32,
                green: 128,
                blue: 223,
                alpha: 96
            }
        );
        assert_eq!(colors[1].1.alpha, 191);
        assert!(colors[1].1.red.abs_diff(colors[1].1.green) <= 1);
        assert!(colors[1].1.green.abs_diff(colors[1].1.blue) <= 1);
        assert_eq!(prefs.text_palette.foreground, Some(applied));

        let destination = temp.0.join("Whole.clr");
        write(&destination, &[("Old".into(), applied)]).unwrap();
        prefs.text_palette.export_file(&destination).unwrap();
        assert_eq!(read(&destination).unwrap(), *colors);

        let settings = temp.0.join("preferences.json");
        prefs.write(&settings).unwrap();
        assert_eq!(
            Preferences::read(&settings).unwrap().text_palette,
            prefs.text_palette
        );
    }

    #[test]
    fn swatch_palette_invalid_input_and_output_leave_current_state_intact() {
        let temp = temp();
        let mut prefs = Preferences::default();
        prefs.text_palette.swatches = vec![("Only".into(), TextColor::rgb(1, 2, 3))];
        let prior = prefs.text_palette.clone();
        let malformed = temp.0.join("Malformed.clr");
        fs::write(&malformed, b"not a color list").unwrap();
        assert!(prefs.text_palette.import_file(&malformed).is_err());
        assert!(
            prefs
                .text_palette
                .import_file(&temp.0.join("missing.clr"))
                .is_err()
        );
        assert_eq!(prefs.text_palette, prior);
        let directory = temp.0.join("Occupied.clr");
        fs::create_dir(&directory).unwrap();
        let protected = directory.join("existing.clr");
        prior.export_file(&protected).unwrap();
        let before = fs::read(&protected).unwrap();
        assert!(prefs.text_palette.export_file(&directory).is_err());
        assert_eq!(fs::read(&protected).unwrap(), before);
        assert_eq!(prefs.text_palette, prior);
    }
}
