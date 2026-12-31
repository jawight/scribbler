use std::{
    fs,
    path::{Path, PathBuf},
};

use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
use objc2_foundation::NSString;
use scribbler::{
    compile::SectionLayout,
    pdf_proof::{Destination, LABEL},
    print::MANUSCRIPT_PAGE_BREAK,
    project::Project,
    rich_text::{AnnotationKind, RichText},
};

use super::*;

struct Fixture {
    root: PathBuf,
    workspace: Workspace,
    ids: [Uuid; 2],
    path: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("scribbler-proof-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let path = root.join("Notes café & 🦉.scbr");
        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let mut second = Item::new("Second", Kind::Text);
        second.text = format!("{MANUSCRIPT_PAGE_BREAK}Distinct source");
        let second = workspace.project.add_relative(second, Some(first)).unwrap();
        let source = workspace.project.get_mut(first).unwrap();
        source.text = "First café 🦉 <$np>".into();
        let mut rich = RichText::default();
        rich.add_annotation(
            &source.text,
            0..5,
            AnnotationKind::Footnote,
            "Generated note",
        )
        .unwrap();
        source.rich_text = Some(rich);
        workspace.compile_settings.format = CompileFormat::Pdf;
        workspace.compile_settings.paged_endnotes = true;
        for id in [first, second] {
            workspace
                .compile_settings
                .section_layouts
                .insert(id, SectionLayout::Text);
        }
        workspace.path = Some(path.clone());
        workspace.project.write(&path).unwrap();
        Self {
            root,
            workspace,
            ids: [first, second],
            path,
        }
    }

    fn destination(&self, page: usize) -> Destination {
        Destination {
            path: self.path.clone(),
            project: self.workspace.project.id,
            item: self.ids[page],
        }
    }

    fn compile(&self, name: &str) -> Vec<u8> {
        let path = self.root.join(name);
        self.workspace.compile_to(&self.ids, &path).unwrap();
        fs::read(path).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn page_text(bytes: &[u8], page: usize) -> String {
    // PDFKit copies NSData and owns each page while its string is extracted.
    unsafe {
        let data: Retained<AnyObject> = msg_send![class!(NSData),
            dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()];
        let document: Retained<AnyObject> =
            msg_send![msg_send![class!(PDFDocument), alloc], initWithData: &*data];
        let page: Retained<AnyObject> = msg_send![&*document, pageAtIndex: page];
        let text: Retained<NSString> = msg_send![&*page, string];
        text.to_string()
    }
}

#[test]
fn pdfp_t01_serializes_project_setting_labels_and_clickable_annotations() {
    let mut fixture = Fixture::new();
    let ordinary = fixture.compile("ordinary.pdf");
    let document = media_view::pdf::Document::open(&ordinary).unwrap();
    for page in 0..2 {
        assert!(!page_text(&ordinary, page).contains(LABEL));
        assert!(document.proof_rects(page).is_empty());
    }

    fixture.workspace.compile_settings.pdf_section_links = true;
    fixture.workspace.save_compile_settings();
    fixture.workspace.project.write(&fixture.path).unwrap();
    let project = Project::read(&fixture.path).unwrap();
    fixture.workspace.compile_settings = project.compile_settings.unwrap();
    assert!(fixture.workspace.compile_settings.pdf_section_links);

    let proof = fixture.compile("proof.pdf");
    let document = media_view::pdf::Document::open(&proof).unwrap();
    for (page, source) in ["First", "Distinct source"].into_iter().enumerate() {
        let text = page_text(&proof, page);
        let lines: Vec<_> = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        assert_eq!(lines[0], LABEL, "{text}");
        assert!(lines[1].starts_with(source), "{text}");
        let rects = document.proof_rects(page);
        assert_eq!(rects.len(), 1);
        let (rect, destination) = &rects[0];
        assert_eq!(*destination, fixture.destination(page));
        assert!(rect.left() > 0.0 && rect.right() < 0.5 && rect.width() > 0.05);
        assert!(rect.top() > 0.0 && rect.bottom() < 0.3 && rect.height() > 0.005);
        assert_eq!(
            document.proof_link_at(page, rect.center()),
            Some(destination.clone())
        );
        assert!(
            document
                .proof_link_at(page, egui::pos2(0.6, rect.center().y))
                .is_none()
        );
    }
    assert!(page_text(&proof, 1).contains("Generated note"));
}

#[test]
fn pdfp_t02_embedded_hit_targets_other_pane_and_keeps_proof() {
    let mut fixture = Fixture::new();
    fixture.workspace.compile_settings.pdf_section_links = true;
    let proof = fixture.compile("proof.pdf");
    let document = media_view::pdf::Document::open(&proof).unwrap();
    let mut attachment = Item::new("Proof", Kind::Text);
    attachment.external_media = Some(fixture.root.join("proof.pdf"));
    let proof_id = fixture
        .workspace
        .project
        .add_relative(attachment, Some(fixture.ids[1]))
        .unwrap();
    for origin in [false, true] {
        fixture.workspace.open_in_pane(Some(proof_id), origin);
        fixture
            .workspace
            .open_in_pane(Some(fixture.ids[1]), !origin);
        for page in 0..2 {
            let point = document.proof_rects(page)[0].0.center();
            let destination = document.proof_link_at(page, point).unwrap();
            fixture.workspace.follow_pdf_proof_link(destination, origin);
            assert_eq!(
                fixture.workspace.pane_location(origin).unwrap().primary,
                proof_id
            );
            assert_eq!(
                fixture.workspace.pane_location(!origin).unwrap().primary,
                fixture.ids[page]
            );
            assert!(document.proof_link_at(page, egui::pos2(0.9, 0.9)).is_none());
        }
        fixture.workspace.editor_lock.panes[usize::from(!origin)] = true;
        fixture
            .workspace
            .follow_pdf_proof_link(fixture.destination(0), origin);
        assert!(
            fixture
                .workspace
                .reference_panels
                .open_items()
                .any(|id| id == fixture.ids[0])
        );
        assert_eq!(
            fixture.workspace.pane_location(origin).unwrap().primary,
            proof_id
        );
        fixture.workspace.editor_lock.panes[usize::from(!origin)] = false;
    }
}

#[test]
fn pdfp_t04_invalid_destinations_and_unsaved_compile_do_not_change_project() {
    let mut fixture = Fixture::new();
    let destination = fixture.destination(1);
    let address = destination.url().unwrap();
    for address in [
        format!("{address}&editor=1"),
        format!("{address}&item={}", fixture.ids[0]),
        format!("{address}#extra"),
        address.replace("/open", "/unexpected"),
        address.replace("location", "path"),
    ] {
        assert!(Destination::parse(&address).is_none());
    }
    assert_eq!(Destination::parse(&address), Some(destination.clone()));

    let path = fixture.path.clone();
    let moved = fixture.root.join("moved.scbr");
    fs::rename(&path, &moved).unwrap();
    assert!(destination.read_project().is_err());
    let replacement = Workspace::blank().project;
    replacement.write(&path).unwrap();
    let current = fixture.workspace.selected;
    fixture
        .workspace
        .follow_pdf_proof_link(destination.clone(), false);
    assert_eq!(fixture.workspace.selected, current);
    assert_eq!(Project::read(&path).unwrap().id, replacement.id);
    fs::rename(&moved, &path).unwrap();
    fixture.workspace.project.trash(&[destination.item]);
    let snapshot = fixture.workspace.project.clone();
    fixture.workspace.follow_pdf_proof_link(destination, false);
    assert_eq!(fixture.workspace.selected, current);
    assert_eq!(fixture.workspace.project, snapshot);

    fixture.workspace.path = None;
    fixture.workspace.compile_settings.pdf_section_links = true;
    let output = fixture.root.join("unsaved.pdf");
    let error = fixture
        .workspace
        .compile_to(&[fixture.ids[0]], Path::new(&output))
        .unwrap_err();
    assert!(error.to_string().contains("Save this project"));
    assert!(!output.exists());
}
