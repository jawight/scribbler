use std::collections::HashMap;

use uuid::Uuid;

use crate::{
    project::Item,
    rich_text::{BinderImageSource, IMAGE_MARKER},
};

const PREFIX: &str = "{$SCRImageLink[w:";
const MAX_DISPLAY_DIMENSION: u32 = 8192;
const MAX_EXTENSION_LENGTH: usize = 16;
const MAX_TOKEN_BODY: usize = "8192;h:8192]=$PROJECT://".len() + 36 + 1 + MAX_EXTENSION_LENGTH;

pub(super) fn restore(item: &mut Item, titles: &HashMap<Uuid, &str>) {
    let links: Vec<_> = item
        .text
        .match_indices(PREFIX)
        .filter_map(|(start, _)| {
            let (length, source, extension) = parse(&item.text[start + PREFIX.len()..])?;
            let name = titles.get(&source.item_id).map_or_else(
                || source.original_filename.clone(),
                |title| format!("{title}.{extension}"),
            );
            Some((start..start + PREFIX.len() + length, source, name))
        })
        .collect();
    if links.is_empty() {
        return;
    }

    let rich = item.rich_text.get_or_insert_with(Default::default);
    let mut marker_bytes = [0; 4];
    let marker = IMAGE_MARKER.encode_utf8(&mut marker_bytes);
    // Apply edits right to left so the decoded byte offsets remain valid.
    for (range, source, name) in links.into_iter().rev() {
        let anchor = range.start;
        if rich.reconcile_edit(&item.text, range.clone(), marker) {
            item.text.replace_range(range, marker);
            rich.register_binder_image(&item.text, anchor, name, source);
        }
    }
}

fn parse(suffix: &str) -> Option<(usize, BinderImageSource, &str)> {
    let end = suffix
        .bytes()
        .take(MAX_TOKEN_BODY + 1)
        .position(|byte| byte == b'}')?;
    let (width, tail) = suffix[..end].split_once(";h:")?;
    let (height, target) = tail.split_once("]=$PROJECT://")?;
    let (identity, extension) = target.split_once('.')?;
    if identity.len() != 36
        || extension.is_empty()
        || extension.len() > MAX_EXTENSION_LENGTH
        || !extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return None;
    }
    let item_id = Uuid::parse_str(identity).ok()?;
    let source = BinderImageSource {
        item_id,
        original_filename: format!("content.{extension}"),
        width: dimension(width)?,
        height: dimension(height)?,
    };
    Some((end + 1, source, extension))
}

fn dimension(value: &str) -> Option<u32> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value = value.parse().ok()?;
    (1..=MAX_DISPLAY_DIMENSION)
        .contains(&value)
        .then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE_ID: &str = "B42BED02-8374-5531-92B4-3F45919003D8";

    #[test]
    fn rejects_malformed_dimensions_and_non_project_targets() {
        for (dimensions, target) in [
            ("0;h:78", format!("$PROJECT://{SOURCE_ID}.png")),
            ("168;h:8193", format!("$PROJECT://{SOURCE_ID}.png")),
            ("+168;h:78", format!("$PROJECT://{SOURCE_ID}.png")),
            ("168;h:78", format!("$PROJECT://{SOURCE_ID}.png/../outside")),
            ("168;h:78", format!("$PROJECT://../{SOURCE_ID}.png")),
            ("168;h:78", format!("$PROJECT://{SOURCE_ID}.%2Fpng")),
            ("168;h:78", "$PROJECT://invalid.png".into()),
            ("168;h:78", "/tmp/image.png".into()),
        ] {
            assert!(parse(&format!("{dimensions}]={target}}}")).is_none());
        }
    }

    #[test]
    fn restores_multiple_links_and_preserves_manuscript_metadata() {
        use crate::{
            organization::ReferenceTarget,
            project::Kind,
            rich_text::{AnnotationKind, FormatChange, ImageSource},
        };

        let mut item = Item::new("Manuscript", Kind::Text);
        let source = Uuid::parse_str(SOURCE_ID).unwrap();
        let missing = Uuid::new_v4();
        let tag = |id| format!("{PREFIX}168;h:78]=$PROJECT://{id}.png}}");
        let malformed = format!("{PREFIX}0;h:78]=$PROJECT://{SOURCE_ID}.png}}");
        item.text = format!(
            "É😀 {} middle {} {malformed} suffix",
            tag(source),
            tag(missing)
        );
        let middle = item.text.find("middle").unwrap();
        let suffix = item.text.find("suffix").unwrap();
        let rich = item.rich_text.get_or_insert_with(Default::default);
        assert!(rich.apply(&item.text, middle..middle + 6, FormatChange::Bold(true)));
        assert!(rich.set_link(
            &item.text,
            middle..middle + 6,
            ReferenceTarget::Item(source)
        ));
        rich.add_annotation(
            &item.text,
            suffix..suffix + 6,
            AnnotationKind::Comment,
            "Check",
        )
        .unwrap();

        restore(&mut item, &HashMap::from([(source, "Field Map")]));

        assert_eq!(
            item.text,
            format!("É😀 {IMAGE_MARKER} middle {IMAGE_MARKER} {malformed} suffix")
        );
        let rich = item.rich_text.as_ref().unwrap();
        assert!(rich.format_at(item.text.find("middle").unwrap()).bold);
        assert_eq!(&item.text[rich.links()[0].range.clone()], "middle");
        assert_eq!(&item.text[rich.annotations()[0].range.clone()], "suffix");
        assert_eq!(rich.images().len(), 2);
        for (image, (item_id, name)) in rich
            .images()
            .iter()
            .zip([(source, "Field Map.png"), (missing, "content.png")])
        {
            assert!(image.is_anchored_in(&item.text));
            assert_eq!(image.name, name);
            assert_eq!(
                image.source,
                ImageSource::Binder(BinderImageSource {
                    item_id,
                    original_filename: "content.png".into(),
                    width: 168,
                    height: 78,
                })
            );
        }
    }
}
