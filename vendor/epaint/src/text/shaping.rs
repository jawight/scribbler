//! OpenType shaping for joining scripts. Layout keeps one logical slot per source scalar.

use std::{collections::BTreeMap, ops::Range, sync::Arc};

use emath::{OrderedFloat, vec2};
use rustybuzz::{BufferClusterLevel, Direction, UnicodeBuffer};
use unicode_script::{Script, UnicodeScript as _};
use unicode_segmentation::UnicodeSegmentation as _;

use super::{
    FontsImpl, LayoutJob,
    font::{GlyphInfo, UvRect},
    fonts::FontFaceKey,
};

pub(super) struct Slot {
    pub advance_px: f32,
    pub paint: Arc<[UvRect]>,
    pub continues_cluster: bool,
}

struct Scalar {
    byte: usize,
    chr: char,
    section: usize,
    face: FontFaceKey,
}

fn joining_script(script: Script) -> bool {
    matches!(
        script,
        Script::Arabic
            | Script::Syriac
            | Script::Nko
            | Script::Mandaic
            | Script::Manichaean
            | Script::Psalter_Pahlavi
            | Script::Mongolian
            | Script::Adlam
            | Script::Hanifi_Rohingya
            | Script::Sogdian
            | Script::Old_Uyghur
    )
}

pub(super) fn contains_joining_script(text: &str) -> bool {
    !text.is_ascii() && text.chars().any(|chr| joining_script(chr.script()))
}

fn joining_control(chr: char) -> bool {
    matches!(chr, '\u{200c}' | '\u{200d}')
}

/// Resolve concrete faces before shaping, so a rich-text section boundary need not divide
/// an otherwise identical face, and context can cross a change of face.
pub(super) fn shape(
    fonts: &mut FontsImpl,
    job: &LayoutJob,
    pixels_per_point: f32,
) -> BTreeMap<usize, Slot> {
    let mut slots = BTreeMap::new();
    let mut scalars = Vec::new();
    let mut script = Script::Unknown;
    let mut script_runs = Vec::new();
    let mut start = 0;
    for (section_index, section) in job.sections.iter().enumerate() {
        let mut font = fonts.font(&section.format.font_id.family);
        for (offset, chr) in job.text[section.byte_range.clone()].char_indices() {
            let chr_script = chr.script();
            let inherited =
                chr_script == Script::Inherited || joining_control(chr) || chr == '\u{0640}'; // Arabic tatweel
            let same_script = chr_script == script || inherited;
            if !same_script || (offset == 0 && section.leading_space != 0.0) {
                if start < scalars.len() {
                    script_runs.push(start..scalars.len());
                    start = scalars.len();
                }
                script = chr_script;
            }
            if !joining_script(script) {
                continue;
            }
            let face = if joining_control(chr) && start < scalars.len() {
                scalars.last().map(|scalar: &Scalar| scalar.face).unwrap()
            } else {
                font.glyph_info(chr).0
            };
            scalars.push(Scalar {
                byte: section.byte_range.start + offset,
                chr,
                section: section_index,
                face,
            });
        }
    }
    if start < scalars.len() {
        script_runs.push(start..scalars.len());
    }

    for run in script_runs {
        let run = &scalars[run];
        let range_end = |scalar: &Scalar| scalar.byte + scalar.chr.len_utf8();
        let context = run[0].byte..range_end(run.last().unwrap());
        let grapheme_starts: Vec<_> = job.text[context.clone()]
            .grapheme_indices(true)
            .map(|(byte, _)| context.start + byte)
            .collect();
        let mut start = 0;
        while start < run.len() {
            let first = &run[start];
            let format = &job.sections[first.section].format;
            let same_style = |scalar: &Scalar| {
                let other = &job.sections[scalar.section].format;
                first.face == scalar.face
                    && format.font_id.size == other.font_id.size
                    && format.coords == other.coords
                    && format.extra_letter_spacing == other.extra_letter_spacing
            };
            let end = start
                + run[start..]
                    .iter()
                    .take_while(|scalar| same_style(scalar))
                    .count();
            shape_segment(
                fonts,
                job,
                &run[start..end],
                context.clone(),
                &grapheme_starts,
                pixels_per_point,
                &mut slots,
            );
            start = end;
        }
    }

    slots
}

fn shape_segment(
    fonts: &mut FontsImpl,
    job: &LayoutJob,
    scalars: &[Scalar],
    context: Range<usize>,
    grapheme_starts: &[usize],
    pixels_per_point: f32,
    slots: &mut BTreeMap<usize, Slot>,
) {
    let first = &scalars[0];
    let last = scalars.last().unwrap();
    let end = last.byte + last.chr.len_utf8();
    let format = &job.sections[first.section].format;
    let font = fonts.font(&format.font_id.family);
    let Some(face) = font.fonts_by_id.get_mut(&first.face) else {
        return;
    };

    let source = &job.text[first.byte..end];
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(source);
    buffer.set_cluster_level(BufferClusterLevel::MonotoneCharacters);
    buffer.set_pre_context(&job.text[context.start..first.byte]);
    buffer.set_post_context(&job.text[end..context.end]);
    if let Some(script) = job.text[context.start..context.end]
        .chars()
        .next()
        .and_then(|chr| chr.script().short_name().parse().ok())
    {
        buffer.set_script(script);
    }
    buffer.guess_segment_properties();
    let rtl = buffer.direction() == Direction::RightToLeft;
    let Some(shaping_face) = face.shaping_face(&format.coords) else {
        return;
    };
    let shaped = rustybuzz::shape(&shaping_face, &[], buffer);
    let metrics = face.styled_metrics(pixels_per_point, format.font_id.size, &format.coords);
    let scale = metrics.px_scale_factor;
    let infos = shaped.glyph_infos();
    if infos.iter().any(|info| info.glyph_id == 0) {
        // Retain normal missing-glyph fallback for unsupported font data.
        return;
    }
    let positions = shaped.glyph_positions();
    let mut clusters = BTreeMap::new();
    let mut pen = 0;
    for (info, position) in infos.iter().zip(positions) {
        let cluster = clusters
            .entry(first.byte + info.cluster as usize)
            .or_insert_with(|| (pen, 0, Vec::new()));
        let offset_x = pen - cluster.0 + position.x_offset;
        cluster.1 += position.x_advance;
        pen += position.x_advance;
        if info.glyph_id != 0 {
            let (allocation, _) = face.allocate_glyph(
                font.atlas,
                &metrics,
                GlyphInfo {
                    id: Some(skrifa::GlyphId::new(info.glyph_id)),
                    advance_width_unscaled: OrderedFloat(position.x_advance as f32),
                },
                first.chr,
                0.0,
            );
            let mut paint = allocation.uv_rect;
            if !paint.is_nothing() {
                paint.offset +=
                    vec2(offset_x as f32, -position.y_offset as f32) * (scale / pixels_per_point);
                cluster.2.push(paint);
            }
        }
    }

    // Divide a ligature's advance between the logical letters it consumes. Combining
    // marks and join controls never consume a caret interval inside the base cluster.
    let mut clusters = clusters.into_iter().peekable();
    let mut scalar_start = 0;
    while let Some((byte, (_, advance, paint))) = clusters.next() {
        let next = clusters.peek().map_or(end, |(byte, _)| *byte);
        let count = scalars[scalar_start..].partition_point(|scalar| scalar.byte < next);
        if count == 0 {
            continue;
        }
        let cluster = &scalars[scalar_start..scalar_start + count];
        scalar_start += count;
        let has_advance = |scalar: &Scalar| {
            !joining_control(scalar.chr) && grapheme_starts.binary_search(&scalar.byte).is_ok()
        };
        let intervals = cluster.iter().filter(|scalar| has_advance(scalar)).count();
        let advance_px = advance as f32 * scale;
        let interval = advance_px / intervals.max(1) as f32;
        let mut paint = paint;
        // Attach paint to its cluster's logical first scalar, which carries the color.
        // Its visual origin in RTL text follows all other scalars in this cluster.
        if rtl && count > 1 {
            let origin_px = advance_px
                - if has_advance(&cluster[0]) {
                    interval
                } else {
                    0.0
                };
            for glyph in &mut paint {
                glyph.offset.x -= origin_px / pixels_per_point;
            }
        }
        let paint: Arc<[_]> = paint.into();
        for (index, scalar) in cluster.iter().enumerate() {
            let starts_grapheme = grapheme_starts.binary_search(&scalar.byte).is_ok();
            slots.insert(
                scalar.byte,
                Slot {
                    advance_px: if has_advance(scalar) {
                        interval
                    } else if index == 0 && intervals == 0 {
                        advance_px
                    } else {
                        0.0
                    },
                    paint: if index == 0 {
                        paint.clone()
                    } else {
                        Arc::from([])
                    },
                    continues_cluster: index > 0
                        || (scalar.byte > context.start && !starts_grapheme)
                        || scalar.byte < byte,
                },
            );
        }
    }
}
