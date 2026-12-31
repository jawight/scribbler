use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use scribbler::{
    formatting_search::{self as search, Criterion, Settings},
    project::Attachment,
    rich_text::{BinderImageSource, IMAGE_MARKER, ImageSource, InlineImage, RichText},
};
use std::{fs, io::Cursor, ops::Range};

fn png(pixel: [u8; 3]) -> Vec<u8> {
    let mut output = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(3, 2, image::Rgb(pixel)))
        .write_to(&mut output, image::ImageFormat::Png)
        .unwrap();
    output.into_inner()
}

fn media(title: &str, name: &str, data: &[u8]) -> Item {
    let mut item = Item::new(title, Kind::Text);
    item.attachments.push(Attachment {
        name: name.into(),
        data_base64: STANDARD.encode(data),
    });
    item
}

fn add_media(project: &mut Project, item: Item) -> Uuid {
    let research = project.items[1].id;
    project.add_relative(item, Some(research)).unwrap()
}

fn occurrence(project: &Project, document: Uuid, index: usize) -> &InlineImage {
    &project
        .get(document)
        .unwrap()
        .rich_text
        .as_ref()
        .unwrap()
        .images()[index]
}

fn search_images(project: &Project, document: Uuid, phrase: &str) -> Vec<Range<usize>> {
    search::ranges_in_project(
        Some(project),
        project.get(document).unwrap(),
        &Settings {
            criterion: Criterion::Image,
            ..Default::default()
        },
        phrase,
        None,
        Default::default(),
    )
    .into_iter()
    .map(|hit| hit.range)
    .collect()
}

fn run_ui(draw: impl FnMut(&mut egui::Ui)) {
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), draw);
}

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("scribbler-binder-images-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn binder_inline_images_bii_t01_candidates_insert_reveal_and_invalid_source() {
    let mut workspace = Workspace::blank();
    assert!(workspace.project.binder_image_documents().is_empty());
    let manuscript = workspace.project.items[0].children[0].id;
    let source = add_media(
        &mut workspace.project,
        media("Field Map", "disk-name.png", &png([1, 2, 3])),
    );
    let directory = TestDirectory::new();
    let path = directory.path().join("atlas.pdf");
    scribbler::print::write_pdf(&["Atlas"], &path).unwrap();
    let pdf = add_media(
        &mut workspace.project,
        media("atlas", "atlas.pdf", &fs::read(path).unwrap()),
    );
    #[cfg(target_os = "macos")]
    assert_eq!(
        image::guess_format(&workspace.project.binder_image_bytes(pdf).unwrap()).unwrap(),
        image::ImageFormat::Png,
    );
    #[cfg(not(target_os = "macos"))]
    let _ = pdf;
    let plain = add_media(&mut workspace.project, Item::new("Plain", Kind::Text));
    assert_eq!(
        workspace
            .project
            .binder_image_documents()
            .iter()
            .map(|item| item.title.as_str())
            .collect::<Vec<_>>(),
        ["atlas", "Field Map"],
    );
    workspace.project.get_mut(manuscript).unwrap().text = "BeforeAfter".into();
    run_ui(|ui| {
        let editor = Id::new("bii-t01");
        workspace
            .rich_editor
            .prepare_binder_images(ui.ctx(), &workspace.project, manuscript);
        assert!(!workspace.insert_binder_image(ui, manuscript, editor, plain, 6..6, false));
        assert_eq!(
            workspace.project.get(manuscript).unwrap().text,
            "BeforeAfter"
        );
        assert!(workspace.insert_binder_image(ui, manuscript, editor, source, 6..6, false));
        workspace.rich_editor.binder_image_action =
            Some(rich_view::BinderImageAction::Reveal(source));
        workspace.finish_binder_image_action(ui, manuscript, editor);
        assert_eq!(workspace.binder_reveal_selection, Some(source));
    });
    assert_eq!(
        workspace.project.get(manuscript).unwrap().text,
        format!("Before{IMAGE_MARKER}After")
    );
    assert!(workspace.project.get(source).is_some());
}

#[test]
fn binder_inline_images_bii_t02_drop_policy_backlinks_and_replacement() {
    let mut workspace = Workspace::blank();
    let draft = workspace.project.items[0].id;
    let first = workspace.project.items[0].children[0].id;
    let second = workspace
        .project
        .add_relative(Item::new("Second", Kind::Text), Some(draft))
        .unwrap();
    let original = png([1, 2, 3]);
    let replacement = png([3, 2, 1]);
    let source = add_media(
        &mut workspace.project,
        media("Field Map", "disk-name.png", &original),
    );
    run_ui(|ui| {
        let editor = Id::new("bii-t02");
        workspace
            .rich_editor
            .prepare_binder_images(ui.ctx(), &workspace.project, first);
        workspace.preferences.link_dropped_binder_images = true;
        workspace.preferences.bookmark_linked_binder_image_origins = true;
        assert!(workspace.insert_binder_image(ui, first, editor, source, 0..0, true));
        workspace.preferences.bookmark_linked_binder_image_origins = false;
        assert!(workspace.insert_binder_image(ui, second, editor, source, 0..0, true));
        workspace.preferences.link_dropped_binder_images = false;
        let end = IMAGE_MARKER.len_utf8();
        assert!(workspace.insert_binder_image(ui, second, editor, source, end..end, true));
    });
    let bookmarks = workspace
        .project
        .organization_state
        .as_ref()
        .unwrap()
        .bookmarks_for(Some(source))
        .collect::<Vec<_>>();
    assert_eq!(bookmarks.len(), 1);
    assert_eq!(
        bookmarks[0].target,
        scribbler::organization::ReferenceTarget::Item(first)
    );
    workspace.project.get_mut(source).unwrap().attachments[0].data_base64 =
        STANDARD.encode(&replacement);
    for document in [first, second] {
        let linked = occurrence(&workspace.project, document, 0);
        assert!(matches!(linked.source, ImageSource::Binder(_)));
        assert_eq!(
            workspace.project.inline_image_bytes(linked).unwrap(),
            replacement
        );
    }
    let embedded = occurrence(&workspace.project, second, 1);
    assert!(matches!(embedded.source, ImageSource::Embedded(_)));
    assert_eq!(
        workspace.project.inline_image_bytes(embedded).unwrap(),
        original
    );
}

const DOCUMENT: &str = "B22C3E53-BAB2-5D3E-8648-6432991EE312";
const SOURCE: &str = "B42BED02-8374-5531-92B4-3F45919003D8";

fn package_fixture(root: &std::path::Path) -> (PathBuf, PathBuf) {
    let package = root.join("Witness.scriv");
    let manifest = package.join("Witness.scrivx");
    let data = package.join("Files/Data");
    fs::create_dir_all(data.join(DOCUMENT)).unwrap();
    fs::create_dir_all(data.join(SOURCE)).unwrap();
    fs::write(&manifest, format!(
        r#"<ScrivenerProject Version="2.0"><Binder>
<BinderItem UUID="8e80f392-7dff-4ff8-82d5-ad54b8441ad0" Type="DraftFolder"><Title>Draft</Title><Children>
<BinderItem UUID="{DOCUMENT}" Type="Text"><Title>Manuscript</Title></BinderItem>
</Children></BinderItem>
<BinderItem UUID="cf45da67-1b70-4eee-ae8b-c5aad840662a" Type="ResearchFolder"><Title>Research</Title><Children>
<BinderItem UUID="{SOURCE}" Type="Image"><Title>Field Map</Title><MetaData><FileExtension>png</FileExtension></MetaData></BinderItem>
</Children></BinderItem>
<BinderItem UUID="8f3b7927-3e77-4376-9bd7-525fb951a2eb" Type="TrashFolder"><Title>Trash</Title></BinderItem>
</Binder></ScrivenerProject>"#
    )).unwrap();
    fs::write(data.join(SOURCE).join("content.png"), png([1, 2, 3])).unwrap();
    fs::write(
        data.join(DOCUMENT).join("content.rtf"),
        format!(
            r"{{\rtf1\ansi Before\{{$SCRImageLink[w:168;h:78]=$PROJECT://{SOURCE}.png\}}After}}"
        ),
    )
    .unwrap();
    (package, manifest)
}

fn assert_import(project: &Project, available: bool) {
    let document = Uuid::parse_str(DOCUMENT).unwrap();
    let item = project.get(document).unwrap();
    assert_eq!(item.text.trim_end(), format!("Before{IMAGE_MARKER}After"));
    let image = occurrence(project, document, 0);
    assert_eq!(image.anchor, "Before".len());
    assert!(image.is_anchored_in(&item.text));
    let ImageSource::Binder(source) = &image.source else {
        panic!("Expected a Binder source");
    };
    assert_eq!(source.item_id, Uuid::parse_str(SOURCE).unwrap());
    assert_eq!((source.width, source.height), (168, 78));
    assert_eq!(project.inline_image_bytes(image).is_ok(), available);
    assert!(search::binder_text(project).contains(&document));
    assert_eq!(
        search_images(project, document, "").len(),
        usize::from(available)
    );
}

#[test]
fn binder_inline_images_bii_t03_package_manifest_save_duplicate_move_rename() {
    let root = TestDirectory::new();
    let (package, manifest) = package_fixture(root.path());
    for entry in [&package, &manifest] {
        let project = scribbler::interchange::import_scrivener(entry).unwrap();
        assert_import(&project, true);
        let native = root.path().join("Native.scribbler");
        project.write(&native).unwrap();
        let mut reopened = Project::read(&native).unwrap();
        assert_import(&reopened, true);
        let duplicate = root.path().join("Duplicate.scribbler");
        fs::copy(&native, &duplicate).unwrap();
        assert_import(&Project::read(&duplicate).unwrap(), true);
        let moved = root.path().join("Moved.scribbler");
        fs::rename(duplicate, &moved).unwrap();
        assert_import(&Project::read(&moved).unwrap(), true);
        let source = Uuid::parse_str(SOURCE).unwrap();
        reopened.get_mut(source).unwrap().title = "Renamed".into();
        let folder = add_media(&mut reopened, Item::new("Images", Kind::Folder));
        assert!(reopened.file_items(&[source], folder));
        reopened.write(&moved).unwrap();
        let reopened = Project::read(&moved).unwrap();
        assert_import(&reopened, true);
        assert_eq!(
            search_images(&reopened, Uuid::parse_str(DOCUMENT).unwrap(), "Field Map").len(),
            1
        );
    }
}

#[test]
fn binder_inline_images_bii_t04_unavailable_restore_trash_deleted_and_invalid() {
    let root = TestDirectory::new();
    let (package, manifest) = package_fixture(root.path());
    let source_file = package.join("Files/Data").join(SOURCE).join("content.png");
    let original = fs::read(&source_file).unwrap();
    fs::remove_file(&source_file).unwrap();
    assert_import(
        &scribbler::interchange::import_scrivener(&manifest).unwrap(),
        false,
    );
    fs::write(&source_file, original).unwrap();
    let mut project = scribbler::interchange::import_scrivener(&manifest).unwrap();
    assert_import(&project, true);
    let source = Uuid::parse_str(SOURCE).unwrap();
    assert!(project.trash(&[source]));
    let native = root.path().join("Trash.scribbler");
    project.write(&native).unwrap();
    let mut reopened = Project::read(&native).unwrap();
    assert_import(&reopened, true);
    assert!(reopened.purge_trash_items(&[source]));
    reopened.write(&native).unwrap();
    assert_import(&Project::read(&native).unwrap(), false);
    fs::write(source_file, b"not a PNG").unwrap();
    assert_import(
        &scribbler::interchange::import_scrivener(&manifest).unwrap(),
        false,
    );
}

#[test]
fn binder_inline_images_bii_t05_search_titles_names_and_retained_preferred_name() {
    let mut project = Project::new("Image search");
    let document = project.items[0].children[0].id;
    let source = add_media(
        &mut project,
        media("Field Map", "disk-name.png", &png([1, 2, 3])),
    );
    let item = project.get_mut(document).unwrap();
    item.text = "placeholder image".into();
    let mut rich = RichText::default();
    rich.insert_inline_image(
        &mut item.text,
        0..0,
        "Field Map.png".into(),
        ImageSource::Binder(BinderImageSource {
            item_id: source,
            original_filename: "disk-name.png".into(),
            width: 160,
            height: 72,
        }),
    )
    .unwrap();
    rich.insert_inline_image(
        &mut item.text,
        0..0,
        "embedded.png".into(),
        ImageSource::Embedded(STANDARD.encode(png([1, 2, 3])).into()),
    )
    .unwrap();
    rich.insert_inline_image(
        &mut item.text,
        0..0,
        "disk.png".into(),
        ImageSource::Linked("external/other.png".into()),
    )
    .unwrap();
    item.rich_text = Some(rich);
    let length = IMAGE_MARKER.len_utf8();
    let preferred_image = 2 * length..3 * length;
    let disk_image = 0..length;
    for _ in 0..2 {
        assert_eq!(
            search_images(&project, document, ""),
            [0..length, length..2 * length, 2 * length..3 * length]
        );
        assert_eq!(
            search_images(&project, document, "FIELD MAP"),
            std::slice::from_ref(&preferred_image),
        );
        assert_eq!(
            search_images(&project, document, "disk-name"),
            std::slice::from_ref(&preferred_image),
        );
        assert_eq!(
            search_images(&project, document, "other"),
            std::slice::from_ref(&disk_image),
        );
        assert!(search_images(&project, document, "placeholder").is_empty());
        assert!(search_images(&project, document, "New title").is_empty());
        project.get_mut(source).unwrap().title = "New title".into();
        project = serde_json::from_slice(&serde_json::to_vec(&project).unwrap()).unwrap();
    }
}

#[test]
fn binder_inline_images_cross_project_copies_remap_or_materialize_source() {
    let root = TestDirectory::new();
    let (package, _) = package_fixture(root.path());
    let mut source = scribbler::interchange::import_scrivener(&package).unwrap();
    let manuscript = Uuid::parse_str(DOCUMENT).unwrap();
    let image_source = Uuid::parse_str(SOURCE).unwrap();
    let bytes = source.binder_image_bytes(image_source).unwrap();
    let item = source.get_mut(manuscript).unwrap();
    let snapshot = item.snapshot("Before move");
    item.text_snapshots.push(snapshot);
    let mut destination = Project::new("Destination");
    let parent = destination.items[1].id;
    let both = destination
        .copy_from_project(&source, &[manuscript, image_source], parent, None)
        .unwrap();
    assert_ne!(both[1], image_source);
    let linked = occurrence(&destination, both[0], 0);
    assert!(matches!(&linked.source, ImageSource::Binder(info) if info.item_id == both[1]));
    assert_eq!(destination.inline_image_bytes(linked).unwrap(), bytes);
    let snapshot_image = &destination.get(both[0]).unwrap().text_snapshots[0]
        .rich_text
        .as_ref()
        .unwrap()
        .images()[0];
    assert!(matches!(&snapshot_image.source, ImageSource::Binder(info) if info.item_id == both[1]));

    let partial = destination
        .copy_from_project(&source, &[manuscript], parent, None)
        .unwrap();
    let embedded = occurrence(&destination, partial[0], 0);
    assert!(matches!(&embedded.source, ImageSource::Embedded(_)));
    assert_eq!(destination.inline_image_bytes(embedded).unwrap(), bytes);

    source.get_mut(image_source).unwrap().attachments.clear();
    let partial = destination
        .copy_from_project(&source, &[manuscript], parent, None)
        .unwrap();
    let fallback = occurrence(&destination, partial[0], 0);
    assert!(
        matches!(&fallback.source, ImageSource::BinderUnavailable(info) if (info.width, info.height) == (168, 78))
    );
    assert!(search_images(&destination, partial[0], "").is_empty());
}
