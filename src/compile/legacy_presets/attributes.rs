use super::super::LayoutFormattingSample;
use crate::rich_text::{FontFormat, ParagraphAlignment, ParagraphFormat, TextColor};

// Decode the supported typedstream data directly. Never instantiate archived classes.
pub(super) fn decode(bytes: &[u8]) -> Option<LayoutFormattingSample> {
    let mut archive = Archive {
        input: bytes.strip_prefix(b"\x04\x0bstreamtyped")?,
        strings: Vec::new(),
        classes: Vec::new(),
    };
    archive.integer()?; // system version
    archive.expect_type(b"@")?;
    archive.start_object(&[b"NSDictionary", b"NSMutableDictionary"], 0)?;
    archive.expect_type(b"i")?;
    let count = archive.integer()?;
    if !(0..=16).contains(&count) {
        return None;
    }
    let mut sample = LayoutFormattingSample::default();
    for _ in 0..count {
        archive.expect_type(b"@")?;
        archive.start_object(&[b"NSString"], 1)?;
        archive.expect_type(b"+")?;
        let key = archive.string()?;
        archive.expect(0x86)?;
        archive.expect_type(b"@")?;
        match key {
            b"NSFont" => {
                let (font, bold, italic) = archive.font()?;
                sample.font = Some(font);
                sample.bold = bold;
                sample.italic = italic;
            }
            b"NSParagraphStyle" => sample.paragraph = archive.paragraph()?,
            b"NSColor" => sample.foreground = Some(archive.color()?),
            _ => return None,
        }
        archive.expect(0x86)?;
    }
    archive.expect(0x86)?;
    archive.input.is_empty().then_some(sample)
}

struct Archive<'a> {
    input: &'a [u8],
    strings: Vec<&'a [u8]>,
    // Objects and their class records share the typedstream reference table.
    classes: Vec<Option<(&'a [u8], i32)>>,
}

impl<'a> Archive<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (value, rest) = self.input.split_at_checked(count)?;
        self.input = rest;
        Some(value)
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn expect(&mut self, value: u8) -> Option<()> {
        (self.byte()? == value).then_some(())
    }

    fn integer(&mut self) -> Option<i32> {
        match self.byte()? {
            0x81 => Some(i16::from_le_bytes(self.take(2)?.try_into().ok()?).into()),
            0x82 => Some(i32::from_le_bytes(self.take(4)?.try_into().ok()?)),
            0x80 | 0x83..=0x91 => None,
            value => Some(i32::from(value as i8)),
        }
    }

    fn float(&mut self) -> Option<f32> {
        let value = if self.input.first() == Some(&0x83) {
            self.byte()?;
            f32::from_le_bytes(self.take(4)?.try_into().ok()?)
        } else {
            self.integer()? as f32
        };
        value.is_finite().then_some(value)
    }

    fn string(&mut self) -> Option<&'a [u8]> {
        let length = usize::try_from(self.integer()?).ok()?;
        self.take(length)
    }

    fn shared_string(&mut self) -> Option<&'a [u8]> {
        if self.input.first() == Some(&0x84) {
            self.byte()?;
            let value = self.string()?;
            self.strings.push(value);
            Some(value)
        } else {
            let index = usize::try_from(self.integer()?.checked_add(110)?).ok()?;
            self.strings.get(index).copied()
        }
    }

    fn expect_type(&mut self, encoding: &[u8]) -> Option<()> {
        (self.shared_string()? == encoding).then_some(())
    }

    fn start_object(&mut self, names: &[&[u8]], version: i32) -> Option<()> {
        self.expect(0x84)?;
        self.classes.push(None);
        let mut first = None;
        let mut last = None;
        while self.input.first() == Some(&0x84) {
            self.byte()?;
            let class = (self.shared_string()?, self.integer()?);
            first.get_or_insert(class);
            last = Some(class);
            if self.classes.len() >= 64 {
                return None;
            }
            self.classes.push(Some(class));
        }
        match self.input.first()? {
            0x85 => {
                self.byte()?;
                if last? != (b"NSObject", 0) {
                    return None;
                }
            }
            _ => {
                let index = usize::try_from(self.integer()?.checked_add(110)?).ok()?;
                let class = self.classes.get(index).copied().flatten()?;
                if first.is_some() {
                    if class != (b"NSObject", 0) {
                        return None;
                    }
                } else {
                    first = Some(class);
                }
            }
        }
        let (class, actual_version) = first?;
        (version == actual_version && names.contains(&class)).then_some(())
    }

    fn font(&mut self) -> Option<(FontFormat, bool, bool)> {
        self.start_object(&[b"NSFont"], 30)?;
        self.expect_type(b"i")?;
        let expected_count = usize::try_from(self.integer()?).ok()?;
        let encoding = self.shared_string()?;
        let count = std::str::from_utf8(encoding.strip_prefix(b"[")?.strip_suffix(b"c]")?)
            .ok()?
            .parse::<usize>()
            .ok()?;
        if count != expected_count || count > 4096 {
            return None;
        }
        let data = self.take(count)?;
        let length = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?) as usize;
        let name = data
            .get(8..8_usize.checked_add(length)?)?
            .strip_prefix(b"\xff\xfe")?;
        if name.len() % 2 != 0 {
            return None;
        }
        let name = String::from_utf16(
            &name
                .chunks_exact(2)
                .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
                .collect::<Vec<_>>(),
        )
        .ok()?;
        if name.is_empty() || name.chars().any(char::is_control) {
            return None;
        }
        self.expect_type(b"f")?;
        let size = self.float()?;
        for _ in 0..4 {
            self.expect_type(b"c")?;
            self.byte()?;
        }
        let half_points = (size * 2.0).round();
        if !(1.0..=f32::from(u16::MAX)).contains(&half_points) {
            return None;
        }
        crate::interchange::legacy_named_face(&name, half_points as u16)
    }

    fn paragraph(&mut self) -> Option<ParagraphFormat> {
        self.start_object(&[b"NSParagraphStyle", b"NSMutableParagraphStyle"], 0)?;
        self.expect_type(b"CC@S")?;
        let alignment = match self.byte()? {
            0 | 4 => ParagraphAlignment::Left,
            1 => ParagraphAlignment::Right,
            2 => ParagraphAlignment::Center,
            3 => ParagraphAlignment::Justified,
            _ => return None,
        };
        self.byte()?;
        self.expect(0x85)?; // No custom tab stop array.
        let mask = self.integer()?;
        const SUPPORTED_PROPERTIES: i32 = 0x17f;
        if mask & !SUPPORTED_PROPERTIES != 0 {
            return None;
        }
        let mut values = [0; 9];
        if mask != 0 {
            let encoding = format!("[{}f]", mask.count_ones());
            self.expect_type(encoding.as_bytes())?;
            for (index, value) in values.iter_mut().enumerate() {
                if mask & (1 << index) != 0 {
                    let twips = (f64::from(self.float()?) * 20.0).round();
                    if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&twips) {
                        return None;
                    }
                    *value = twips as i32;
                }
            }
        }
        Some(ParagraphFormat {
            alignment,
            line_spacing_twips: values[0],
            space_after_twips: values[1],
            left_inset_twips: values[2],
            tail_indent_twips: values[3],
            first_line_offset_twips: values[4].checked_sub(values[2])?,
            minimum_line_height_twips: (values[5] > 0).then_some(values[5]),
            maximum_line_height_twips: (values[6] > 0).then_some(values[6]),
            space_before_twips: values[8],
            ..ParagraphFormat::default()
        })
    }

    fn color(&mut self) -> Option<TextColor> {
        self.start_object(&[b"NSColor"], 0)?;
        self.expect_type(b"c")?;
        let encoding: &[u8] = match self.byte()? {
            1 | 2 => b"ffff",
            3 | 4 => b"ff",
            _ => return None,
        };
        self.expect_type(encoding)?;
        let channel = |archive: &mut Self| {
            let value = archive.float()?;
            (0.0..=1.0)
                .contains(&value)
                .then_some((value * 255.0).round() as u8)
        };
        let red = channel(self)?;
        let (green, blue) = if encoding == b"ffff" {
            (channel(self)?, channel(self)?)
        } else {
            (red, red)
        };
        Some(TextColor {
            red,
            green,
            blue,
            alpha: channel(self)?,
        })
    }
}
