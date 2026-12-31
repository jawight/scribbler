use std::{
    ffi::c_int,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    ptr::NonNull,
    time::Duration,
};

use eframe::egui;
use objc2::{
    Encode, Encoding, RefEncode, class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool},
};
use objc2_foundation::NSURL;
use uuid::Uuid;

#[repr(C)]
#[derive(Clone, Copy)]
struct MediaTime {
    value: i64,
    scale: i32,
    flags: u32,
    epoch: i64,
}

// SAFETY: The fields match the SDK's CMTime declaration and Objective-C ABI.
unsafe impl Encode for MediaTime {
    const ENCODING: Encoding = Encoding::Struct(
        "?",
        &[
            Encoding::LongLong,
            Encoding::Int,
            Encoding::UInt,
            Encoding::LongLong,
        ],
    );
}

// SAFETY: The pointee uses the same layout as CMTime.
unsafe impl RefEncode for MediaTime {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
}

impl MediaTime {
    fn from_seconds(seconds: f64) -> Self {
        Self {
            value: (seconds * 60_000.0).round() as i64,
            scale: 60_000,
            flags: 1,
            epoch: 0,
        }
    }

    fn seconds(self) -> Option<f64> {
        (self.flags & 0b11101 == 1 && self.scale > 0)
            .then(|| self.value as f64 / f64::from(self.scale))
    }
}

#[repr(C)]
struct PixelBuffer {
    private: [u8; 0],
}

// SAFETY: CVPixelBufferRef is a pointer to the SDK's opaque __CVBuffer.
unsafe impl RefEncode for PixelBuffer {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__CVBuffer", &[]));
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: *const AnyObject;
    fn CVPixelBufferRelease(buffer: *mut PixelBuffer);
    fn CVPixelBufferLockBaseAddress(buffer: *mut PixelBuffer, flags: u64) -> c_int;
    fn CVPixelBufferUnlockBaseAddress(buffer: *mut PixelBuffer, flags: u64) -> c_int;
    fn CVPixelBufferGetBaseAddress(buffer: *mut PixelBuffer) -> *const u8;
    fn CVPixelBufferGetWidth(buffer: *mut PixelBuffer) -> usize;
    fn CVPixelBufferGetHeight(buffer: *mut PixelBuffer) -> usize;
    fn CVPixelBufferGetBytesPerRow(buffer: *mut PixelBuffer) -> usize;
    fn CVPixelBufferGetDataSize(buffer: *mut PixelBuffer) -> usize;
}

const BGRA: u32 = u32::from_be_bytes(*b"BGRA");
const READ_ONLY: u64 = 1;
const FRAME_INTERVAL: Duration = Duration::from_millis(33);
const STATUS_UNKNOWN: isize = 0;
const STATUS_READY_TO_PLAY: isize = 1;
const STATUS_FAILED: isize = 2;

struct VideoFrame(NonNull<PixelBuffer>);

impl Drop for VideoFrame {
    fn drop(&mut self) {
        // SAFETY: The player output returned an owned buffer.
        unsafe { CVPixelBufferRelease(self.0.as_ptr()) }
    }
}

impl VideoFrame {
    fn image(&self) -> Option<egui::ColorImage> {
        let buffer = self.0.as_ptr();
        // SAFETY: The owned buffer remains live; the lock brackets every CPU access.
        unsafe {
            if CVPixelBufferLockBaseAddress(buffer, READ_ONLY) != 0 {
                return None;
            }
            let width = CVPixelBufferGetWidth(buffer);
            let height = CVPixelBufferGetHeight(buffer);
            let stride = CVPixelBufferGetBytesPerRow(buffer);
            let address = CVPixelBufferGetBaseAddress(buffer);
            let image = (|| {
                let row_len = width.checked_mul(4)?;
                let byte_len = stride.checked_mul(height)?;
                if address.is_null()
                    || width == 0
                    || height == 0
                    || stride < row_len
                    || byte_len > isize::MAX as usize
                    || byte_len > CVPixelBufferGetDataSize(buffer)
                {
                    return None;
                }
                let bytes = std::slice::from_raw_parts(address, byte_len);
                let sample = width.div_ceil(1280).max(height.div_ceil(720));
                let preview_width = width.div_ceil(sample);
                let preview_height = height.div_ceil(sample);
                let mut pixels = Vec::with_capacity(preview_width * preview_height);
                for row in bytes.chunks_exact(stride).step_by(sample) {
                    pixels.extend(
                        row[..row_len]
                            .chunks_exact(4)
                            .step_by(sample)
                            .map(|pixel| egui::Color32::from_rgb(pixel[2], pixel[1], pixel[0])),
                    );
                }
                Some(egui::ColorImage::new(
                    [preview_width, preview_height],
                    pixels,
                ))
            })();
            CVPixelBufferUnlockBaseAddress(buffer, READ_ONLY);
            image
        }
    }
}

pub(super) struct ManagedFile(PathBuf);

impl ManagedFile {
    pub(super) fn path(&self) -> &Path {
        &self.0
    }

    pub(super) fn create(
        extension: &str,
        write: impl FnOnce(&mut fs::File) -> io::Result<()>,
    ) -> io::Result<Self> {
        let path =
            std::env::temp_dir().join(format!("scribbler-play-{}.{extension}", Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)?;
        let temporary = Self(path);
        write(&mut file)?;
        file.flush()?;
        Ok(temporary)
    }
}

impl Drop for ManagedFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Transport {
    Toggle,
    Jump(f64),
    Rate(i8),
    Step(i8),
}

impl Transport {
    pub(crate) fn modified(self, option: bool) -> Self {
        match self {
            Self::Rate(direction) if option => Self::Step(direction),
            _ => self,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Settings {
    pub rewind_on_pause: bool,
    pub rewind_seconds: u32,
}

pub(super) struct Player {
    player: Retained<AnyObject>,
    item: Retained<AnyObject>,
    output: Retained<AnyObject>,
    texture: Option<egui::TextureHandle>,
    restore_seconds: Option<f64>,
    managed: Option<ManagedFile>,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.pause();
    }
}

impl Player {
    pub(super) fn open_linked(path: &Path, seconds: f64) -> io::Result<Self> {
        let file = fs::File::open(path)?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("Media is not a regular file."));
        }
        Self::open(path, None, seconds)
    }

    pub(super) fn open_managed(file: ManagedFile, seconds: f64) -> io::Result<Self> {
        let path = file.0.clone();
        Self::open(&path, Some(file), seconds)
    }

    fn open(path: &Path, managed: Option<ManagedFile>, seconds: f64) -> io::Result<Self> {
        let path = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)?;
        // SAFETY: AVFoundation is linked. Every sender has the documented framework type.
        unsafe {
            let url: Retained<NSURL> = msg_send![
                class!(NSURL), fileURLWithFileSystemRepresentation: path.as_ptr(),
                isDirectory: Bool::NO, relativeToURL: std::ptr::null::<NSURL>()
            ];
            let item: Retained<AnyObject> =
                msg_send![class!(AVPlayerItem), playerItemWithURL: &*url];
            let player: Retained<AnyObject> =
                msg_send![class!(AVPlayer), playerWithPlayerItem: &*item];
            let format: Retained<AnyObject> =
                msg_send![class!(NSNumber), numberWithUnsignedInt: BGRA];
            let attributes: Retained<AnyObject> = msg_send![
                class!(NSDictionary), dictionaryWithObject: &*format,
                forKey: kCVPixelBufferPixelFormatTypeKey
            ];
            let output: Retained<AnyObject> = msg_send![
                msg_send![class!(AVPlayerItemVideoOutput), alloc],
                initWithPixelBufferAttributes: &*attributes
            ];
            let _: () = msg_send![&*item, addOutput: &*output];
            Ok(Self {
                player,
                item,
                output,
                texture: None,
                restore_seconds: (seconds.is_finite() && seconds >= 1.0).then(|| seconds.trunc()),
                managed,
            })
        }
    }

    fn status(&self) -> isize {
        // SAFETY: This is the AVPlayerItem status property (NSInteger).
        unsafe { msg_send![&*self.item, status] }
    }

    pub(super) fn ready(&self) -> bool {
        self.status() == STATUS_READY_TO_PLAY
    }

    pub(super) fn timestamp_seconds(&self) -> Option<f64> {
        timestamp_for_status(self.status(), || self.position())
    }

    fn duration(&self) -> Option<f64> {
        // SAFETY: This is the AVPlayerItem duration property (CMTime).
        let time: MediaTime = unsafe { msg_send![&*self.item, duration] };
        time.seconds().filter(|value| *value > 0.0)
    }

    pub(super) fn position(&self) -> f64 {
        if let Some(seconds) = self.restore_seconds {
            return seconds;
        }
        // SAFETY: This is AVPlayer's currentTime method (CMTime).
        let time: MediaTime = unsafe { msg_send![&*self.player, currentTime] };
        time.seconds().unwrap_or_default().max(0.0)
    }

    fn rate(&self) -> f32 {
        // SAFETY: This is the AVPlayer rate property (float).
        unsafe { msg_send![&*self.player, rate] }
    }

    fn set_rate(&self, rate: f32) {
        // SAFETY: This is the AVPlayer rate setter (float).
        let _: () = unsafe { msg_send![&*self.player, setRate: rate] };
    }

    pub(super) fn pause(&self) {
        self.set_rate(0.0);
    }

    fn seek(&self, seconds: f64) {
        let target =
            MediaTime::from_seconds(seconds.clamp(0.0, self.duration().unwrap_or(f64::MAX)));
        let tolerance = MediaTime::from_seconds(0.0);
        // SAFETY: AVPlayer accepts three CMTime values and a nil completion block.
        let _: () = unsafe {
            msg_send![&*self.player, seekToTime: target, toleranceBefore: tolerance, toleranceAfter: tolerance, completionHandler: None::<&AnyObject>]
        };
    }

    pub(super) fn command(&mut self, action: Transport, settings: Settings) {
        if !self.ready() {
            return;
        }
        let rate = self.rate();
        let position = self.position();
        match action {
            Transport::Toggle if rate == 0.0 => {
                if self.duration().is_some_and(|end| position >= end - 0.02) {
                    self.seek(0.0);
                }
                self.set_rate(1.0);
            }
            Transport::Toggle => {
                self.pause();
                if rate > 0.0 && settings.rewind_on_pause {
                    self.seek(position - f64::from(settings.rewind_seconds));
                }
            }
            Transport::Jump(delta) => self.seek(position + delta),
            Transport::Rate(direction) => {
                let direction = f32::from(direction);
                let speed = if rate.signum() == direction && rate.abs() >= 2.0 {
                    (rate.abs() * 2.0).min(8.0)
                } else {
                    2.0
                };
                self.set_rate(speed * direction);
            }
            Transport::Step(direction) => {
                self.pause();
                // SAFETY: AVPlayerItem exposes frame stepping via an NSInteger count.
                let _: () = unsafe { msg_send![&*self.item, stepByCount: isize::from(direction)] };
            }
        }
    }

    pub(super) fn source_path<'a>(&'a self, linked: Option<&'a Path>) -> Option<&'a Path> {
        self.managed
            .as_ref()
            .map(|file| file.0.as_path())
            .or(linked)
    }

    fn failure_message(&self) -> &'static str {
        // SAFETY: AVPlayerItem returns an optional NSError with an NSInteger code.
        unsafe {
            let error: Option<Retained<AnyObject>> = msg_send![&*self.item, error];
            if let Some(error) = error {
                let domain: Retained<objc2_foundation::NSString> = msg_send![&*error, domain];
                let code: isize = msg_send![&*error, code];
                if domain.to_string() == "AVFoundationErrorDomain"
                    && matches!(code, -11828 | -11833 | -11838)
                {
                    return "This audio or video format cannot be played.";
                }
            }
        }
        "Could not load this audio or video."
    }

    fn frame(&self) -> Option<egui::ColorImage> {
        // SAFETY: The output is attached to the current, retained player item.
        unsafe {
            let time: MediaTime = msg_send![&*self.player, currentTime];
            let new: Bool = msg_send![&*self.output, hasNewPixelBufferForItemTime: time];
            if !new.as_bool() {
                return None;
            }
            let buffer: *mut PixelBuffer = msg_send![
                &*self.output, copyPixelBufferForItemTime: time,
                itemTimeForDisplay: std::ptr::null_mut::<MediaTime>()
            ];
            VideoFrame(NonNull::new(buffer)?).image()
        }
    }

    pub(super) fn draw(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        match self.status() {
            STATUS_UNKNOWN => {
                ui.spinner();
                ui.label("Loading media…");
                ui.ctx().request_repaint_after(FRAME_INTERVAL);
                return;
            }
            STATUS_READY_TO_PLAY => {}
            _ => {
                ui.label(self.failure_message());
                return;
            }
        }
        if let Some(seconds) = self.restore_seconds.take() {
            self.seek(seconds);
        }
        if let Some(frame) = self.frame() {
            if let Some(texture) = &mut self.texture {
                texture.set(frame, egui::TextureOptions::LINEAR);
            } else {
                self.texture = Some(super::texture(ui.ctx(), "Research video", frame));
            }
        }
        let video_hovered = if let Some(texture) = &self.texture {
            let natural = texture.size_vec2();
            let factor = (ui.available_width() / natural.x)
                .min((ui.available_height() - 100.0).max(60.0) / natural.y)
                .min(1.0);
            ui.image((texture.id(), natural * factor)).hovered()
        } else {
            false
        };
        if self.texture.is_some()
            && self.rate() != 0.0
            && !video_hovered
            && !ui.rect_contains_pointer(ui.max_rect())
        {
            ui.ctx().request_repaint_after(FRAME_INTERVAL);
            return;
        }
        let mut position = self.position();
        if let Some(duration) = self.duration() {
            ui.horizontal(|ui| {
                if ui
                    .add(egui::Slider::new(&mut position, 0.0..=duration).show_value(false))
                    .changed()
                {
                    self.seek(position);
                }
                ui.label(format!(
                    "{} / {}",
                    time_label(position),
                    time_label(duration)
                ));
            });
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(if self.rate() == 0.0 { "Play" } else { "Pause" })
                .clicked()
            {
                self.command(Transport::Toggle, *settings);
            }
            for (label, action) in [
                ("−2 s", Transport::Jump(-2.0)),
                ("+2 s", Transport::Jump(2.0)),
                ("Rewind", Transport::Rate(-1)),
                ("Fast-forward", Transport::Rate(1)),
                ("Previous frame", Transport::Step(-1)),
                ("Next frame", Transport::Step(1)),
            ] {
                let response = ui.button(label);
                let response = if matches!(action, Transport::Rate(_)) {
                    response.on_hover_text("Hold Option to step one frame")
                } else {
                    response
                };
                if response.clicked() {
                    self.command(
                        action.modified(ui.input(|input| input.modifiers.alt)),
                        *settings,
                    );
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            // SAFETY: The AVPlayer volume property uses a float in the unit interval.
            let mut volume: f32 = unsafe { msg_send![&*self.player, volume] };
            if ui
                .add(egui::Slider::new(&mut volume, 0.0..=1.0).text("Volume"))
                .changed()
            {
                let _: () = unsafe { msg_send![&*self.player, setVolume: volume] };
            }
            ui.checkbox(&mut settings.rewind_on_pause, "Rewind on pause");
        });
        // Also poll while paused so the first frame and asynchronous seeks are visible.
        let interval = if self.rate() == 0.0 {
            Duration::from_millis(120)
        } else {
            FRAME_INTERVAL
        };
        ui.ctx().request_repaint_after(interval);
    }
}

fn timestamp_for_status(status: isize, position: impl FnOnce() -> f64) -> Option<f64> {
    match status {
        STATUS_READY_TO_PLAY => Some(position()),
        STATUS_FAILED => Some(0.0),
        _ => None,
    }
}

fn time_label(seconds: f64) -> String {
    let seconds = seconds as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav_fixture(file: &mut fs::File) -> io::Result<()> {
        let rate = 8_000_u32;
        let data_len = rate * 12 * 2;
        file.write_all(b"RIFF")?;
        file.write_all(&(36 + data_len).to_le_bytes())?;
        file.write_all(b"WAVEfmt ")?;
        file.write_all(&16_u32.to_le_bytes())?;
        file.write_all(&1_u16.to_le_bytes())?;
        file.write_all(&1_u16.to_le_bytes())?;
        file.write_all(&rate.to_le_bytes())?;
        file.write_all(&(rate * 2).to_le_bytes())?;
        file.write_all(&2_u16.to_le_bytes())?;
        file.write_all(&16_u16.to_le_bytes())?;
        file.write_all(b"data")?;
        file.write_all(&data_len.to_le_bytes())?;
        file.write_all(&vec![0; data_len as usize])
    }

    #[test]
    fn playback_managed_wav_restores_paused_and_cleans_up() -> io::Result<()> {
        let staged = ManagedFile::create("wav", wav_fixture)?;
        let path = staged.0.clone();
        let player = Player::open_managed(staged, 5.8)?;
        assert_eq!(player.rate(), 0.0);
        assert_eq!(player.position(), 5.0);
        assert!(path.is_file());
        drop(player);
        assert!(!path.exists());
        assert!(
            matches!(Player::open_linked(&path, 0.0), Err(error) if error.kind() == io::ErrorKind::NotFound)
        );
        Ok(())
    }

    #[test]
    fn playback_timestamp_uses_position_when_ready_and_zero_on_failure() {
        assert_eq!(
            timestamp_for_status(STATUS_READY_TO_PLAY, || 65.4),
            Some(65.4)
        );
        assert_eq!(
            timestamp_for_status(STATUS_FAILED, || panic!("failed player position read")),
            Some(0.0)
        );
        assert_eq!(
            timestamp_for_status(STATUS_UNKNOWN, || panic!("loading player position read")),
            None
        );
    }

    #[test]
    fn playback_time_handles_non_numeric_timestamps() {
        assert_eq!(MediaTime::from_seconds(5.25).seconds(), Some(5.25));
        assert_eq!(
            MediaTime {
                flags: 17,
                ..MediaTime::from_seconds(5.25)
            }
            .seconds(),
            None
        );
        assert_eq!(time_label(125.75), "2:05");
    }
}
