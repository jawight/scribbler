use super::{Workspace, collection_editor::CollectionPrintScope, compile_format_view};
use eframe::egui;
use scribbler::{
    group_views::custom_display,
    metadata::FieldValue,
    print::{
        self, GroupPrintJob, GroupPrintOptions, ImageScale, PageLayout, PrintCard, PrintFont,
        PrintOutlineEntry, ResearchPrintJob,
    },
    progress::{Counts, Unit},
    project::{Item, Kind, Project},
    project_search::ancestor_path,
};
use std::collections::HashSet;
use uuid::Uuid;

pub(super) enum Target<'a> {
    Text(&'a Item),
    Research {
        item: &'a Item,
        job: ResearchPrintJob<'a>,
    },
    Group {
        container: Option<&'a Item>,
        cards: bool,
        secondary: bool,
    },
    Collection(CollectionPrintScope),
}

impl Target<'_> {
    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Text(_) | Self::Research { .. } => "Print Current Document…",
            Self::Group { cards: true, .. }
            | Self::Collection(CollectionPrintScope { cards: true, .. }) => "Print Index Cards…",
            Self::Group { cards: false, .. }
            | Self::Collection(CollectionPrintScope { cards: false, .. }) => "Print Outline…",
        }
    }
}

pub(super) struct PageSetup {
    layout: PageLayout,
    options: GroupPrintOptions,
    image_scale: ImageScale,
}

impl From<&Project> for PageSetup {
    fn from(project: &Project) -> Self {
        Self {
            layout: project.direct_page_layout.clone(),
            options: project.group_print_options.clone(),
            image_scale: project.research_image_scale,
        }
    }
}

impl Workspace {
    pub(super) fn direct_print_target(&self) -> Option<Target<'_>> {
        let secondary = self.active_secondary && self.secondary.is_some();
        if self.collections.panes[usize::from(secondary)].is_some() {
            return self
                .collection_print_scope(secondary)
                .map(Target::Collection);
        }
        let (selected, cards) = if secondary {
            (self.secondary, self.secondary_cards)
        } else {
            (self.selected, self.cards)
        };
        if !secondary && self.binder_selection.len() > 1 {
            return (!self.continuous[0]).then_some(Target::Group {
                container: None,
                cards,
                secondary,
            });
        }
        let item = self.project.get(selected?)?;
        if item.kind == Kind::Text {
            if item.text.is_empty() {
                return self
                    .media_viewer
                    .print_job(item, secondary)
                    .map(|job| Target::Research { item, job });
            }
            return (!item.text.trim().is_empty()).then_some(Target::Text(item));
        }
        (!self.continuous[usize::from(secondary)]).then_some(Target::Group {
            container: Some(item),
            cards,
            secondary,
        })
    }

    pub(super) fn print_current_document(&mut self) {
        let Some(target) = self.direct_print_target() else {
            return;
        };
        let result = match target {
            Target::Text(item) => {
                let mut text = item.text.clone();
                let mut rich = item.rich_text.clone().unwrap_or_default();
                for (start, _) in item.text.rmatch_indices(scribbler::rich_text::IMAGE_MARKER) {
                    let end = start + scribbler::rich_text::IMAGE_MARKER.len_utf8();
                    rich.reconcile_edit(&text, start..end, "");
                    text.replace_range(start..end, "");
                }
                print::show_manuscript_print_panel(
                    &text,
                    print::PdfBody {
                        paragraphs: rich.paragraph_styles(),
                        ..Default::default()
                    },
                    &self.project.direct_page_layout,
                )
            }
            Target::Research { item, job } => print::show_research_print_panel(
                job,
                &self.project.direct_page_layout,
                self.project.research_image_scale,
                &item.title,
            ),
            Target::Group {
                container,
                cards,
                secondary,
            } => print::show_group_print_panel(
                &self.group_print_job(container, cards, secondary),
                &self.project.direct_page_layout,
                &self.project.group_print_options,
                &self.group_print_name(container),
            ),
            Target::Collection(scope) => print::show_group_print_panel(
                &self.collection_print_job(&scope),
                &self.project.direct_page_layout,
                &self.project.group_print_options,
                &scope.title,
            ),
        };
        if let Err(error) = result {
            self.problem = Some(format!("Could not print the active editor. {error}"));
        }
    }

    fn group_print_job(
        &self,
        container: Option<&Item>,
        cards: bool,
        secondary: bool,
    ) -> GroupPrintJob {
        let project = &self.project;
        let ids = if let Some(container) = container {
            self.board
                .group_print_ids(project, container, secondary, cards)
        } else {
            self.board
                .selection_print_ids(project, &self.selection_ids(), cards)
        };
        self.print_group_items(&ids, cards, self.group_print_name(container), false)
    }

    fn collection_print_job(&self, scope: &CollectionPrintScope) -> GroupPrintJob {
        self.print_group_items(&scope.ids, scope.cards, scope.title.clone(), true)
    }

    fn print_group_items(
        &self,
        ids: &[Uuid],
        cards: bool,
        heading: String,
        collection: bool,
    ) -> GroupPrintJob {
        let project = &self.project;
        let items = ids.iter().filter_map(|&id| project.get(id));
        if cards {
            let cards = items
                .map(|item| PrintCard {
                    title: item.title.clone(),
                    synopsis: item.synopsis.clone().unwrap_or_default(),
                    keywords: item_keywords(project, item.id),
                    label_color: label_color(project, item),
                    image: crate::media_view::card_image_bytes(item),
                })
                .collect();
            return GroupPrintJob::Board(cards);
        }

        let ids: HashSet<_> = ids.iter().copied().collect();
        let options = &project.group_print_options.outline;
        let minimum_depth = if options.indentation && collection {
            items
                .clone()
                .filter_map(|item| ancestor_path(project, item.id).map(|path| path.len()))
                .min()
                .unwrap_or_default()
        } else {
            0
        };
        let entries = items
            .map(|item| {
                let depth = if options.indentation {
                    let path = ancestor_path(project, item.id).unwrap_or_default();
                    if collection {
                        path.len().saturating_sub(minimum_depth)
                    } else {
                        path.into_iter().filter(|id| ids.contains(id)).count()
                    }
                } else {
                    0
                };
                outline_entry(project, item, depth)
            })
            .collect();
        GroupPrintJob::Outline {
            heading,
            entries,
            font: self.preferences.outline_font.clone(),
        }
    }

    fn group_print_name(&self, container: Option<&Item>) -> String {
        container.map_or_else(
            || {
                self.path
                    .as_deref()
                    .and_then(std::path::Path::file_name)
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| self.project.title.clone())
            },
            |item| item.title.clone(),
        )
    }

    pub(super) fn page_setup_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.page_setup.take() else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        egui::Window::new("Page Setup")
            .open(&mut open)
            .collapsible(false)
            .vscroll(true)
            .show(ctx, |ui| {
                compile_format_view::page_options(ui, &mut draft.layout);
                ui.collapsing("Images", |ui| {
                    ui.radio_value(
                        &mut draft.image_scale,
                        ImageScale::ActualSize,
                        "Actual Size",
                    );
                    ui.radio_value(
                        &mut draft.image_scale,
                        ImageScale::ScaleToFit,
                        "Scale to Fit Page",
                    );
                });
                ui.collapsing("Index Cards", |ui| board_options(ui, &mut draft.options));
                ui.collapsing("Outline", |ui| {
                    outline_options(ui, &mut draft.options, &self.preferences.outline_font);
                });
                ui.horizontal(|ui| {
                    apply = ui.button("Apply").clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        if apply {
            if self.project.direct_page_layout != draft.layout
                || self.project.group_print_options != draft.options
                || self.project.research_image_scale != draft.image_scale
            {
                self.project.direct_page_layout = draft.layout;
                self.project.group_print_options = draft.options;
                self.project.research_image_scale = draft.image_scale;
                self.edited();
            }
        } else if open && !cancel {
            self.page_setup = Some(draft);
        }
    }
}

fn item_keywords(project: &Project, id: Uuid) -> Vec<String> {
    project
        .organization_state
        .iter()
        .flat_map(|organization| organization.item_keywords(id))
        .map(|keyword| keyword.name.clone())
        .collect()
}

fn label_color(project: &Project, item: &Item) -> Option<[u8; 3]> {
    scribbler::metadata::item_label_color(&project.metadata.labels, item)
}

fn outline_entry(project: &Project, item: &Item, depth: usize) -> PrintOutlineEntry {
    let metadata = &project.metadata;
    let custom_fields = metadata
        .fields
        .iter()
        .filter_map(|field| {
            let value = match item.metadata.custom.get(&field.id)? {
                FieldValue::Checkbox(true) => "Checked",
                FieldValue::Checkbox(false) => "Unchecked",
                _ => custom_display(item, field)?,
            };
            Some((field.name.clone(), value.to_owned()))
        })
        .collect();
    let counts = Counts::from_text(&item.text);
    let goal = project
        .targets
        .as_ref()
        .and_then(|targets| targets.item_goals.get(&item.id));
    let target = |unit| {
        goal.filter(|goal| goal.unit == unit)
            .and_then(|goal| usize::try_from(goal.amount).ok())
    };
    PrintOutlineEntry {
        title: item.title.clone(),
        depth,
        synopsis: item.synopsis.clone().unwrap_or_default(),
        keywords: item_keywords(project, item.id),
        label: metadata.label_name(item).map(str::to_owned),
        label_color: label_color(project, item),
        status: metadata.status_name(item).map(str::to_owned),
        custom_fields,
        words: counts.words as usize,
        characters: counts.characters as usize,
        word_target: target(Unit::Words),
        character_target: target(Unit::Characters),
    }
}

pub(super) fn font_options(ui: &mut egui::Ui, font: &mut PrintFont) {
    ui.horizontal(|ui| {
        ui.label("Font Family");
        ui.text_edit_singleline(&mut font.family);
    });
    ui.horizontal(|ui| {
        ui.label("Font Size");
        ui.add(
            egui::DragValue::new(&mut font.size)
                .range(6..=72)
                .suffix(" pt"),
        );
    });
}

fn board_options(ui: &mut egui::Ui, options: &mut GroupPrintOptions) {
    let board = &mut options.board;
    ui.checkbox(&mut board.titles, "Card titles");
    ui.add_enabled_ui(board.titles, |ui| {
        ui.checkbox(&mut board.bold_titles, "Bold titles");
        ui.checkbox(&mut board.label_colors, "Label colors");
    });
    ui.checkbox(&mut board.numbers, "Card numbers");
    ui.checkbox(&mut board.keywords, "Keywords");
    ui.checkbox(
        &mut board.omit_without_synopsis,
        "Omit cards without a synopsis",
    );
    ui.checkbox(&mut board.cutting_guides, "Cutting guides");
    ui.checkbox(&mut board.force_landscape, "Always print in landscape");
    font_options(ui, &mut board.font);
}

fn outline_options(ui: &mut egui::Ui, options: &mut GroupPrintOptions, default_font: &PrintFont) {
    let outline = &mut options.outline;
    ui.checkbox(&mut outline.heading, "Heading");
    ui.checkbox(&mut outline.synopsis, "Synopsis");
    ui.checkbox(&mut outline.numbers, "Item numbers");
    ui.checkbox(&mut outline.keywords, "Keywords");
    ui.checkbox(&mut outline.labels, "Labels");
    ui.checkbox(&mut outline.status, "Status");
    ui.checkbox(&mut outline.custom_fields, "Custom fields");
    ui.checkbox(&mut outline.word_count, "Word counts");
    ui.add_enabled_ui(outline.word_count, |ui| {
        ui.checkbox(&mut outline.word_target, "Word targets");
    });
    ui.checkbox(&mut outline.character_count, "Character counts");
    ui.add_enabled_ui(outline.character_count, |ui| {
        ui.checkbox(&mut outline.character_target, "Character targets");
    });
    ui.checkbox(&mut outline.indentation, "Indent nested items");
    let mut override_font = outline.font.is_some();
    if ui
        .checkbox(&mut override_font, "Override outline font")
        .changed()
    {
        outline.font = override_font.then(|| default_font.clone());
    }
    if let Some(font) = &mut outline.font {
        font_options(ui, font);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::{
        metadata::{Choice, FieldDefinition, FieldKind},
        progress::Goal,
    };

    fn active_group_job(workspace: &Workspace) -> GroupPrintJob {
        let Some(Target::Group {
            container,
            cards,
            secondary,
        }) = workspace.direct_print_target()
        else {
            panic!("Expected a group print target");
        };
        workspace.group_print_job(container, cards, secondary)
    }

    fn collection_print_fixture() -> (Workspace, [Uuid; 3], Uuid, Uuid) {
        use scribbler::{
            organization::{CollectionKind, CollectionView},
            project_search::{SearchField, SearchOptions},
        };

        let mut workspace = Workspace::blank();
        let a = Item::new("Proof A", Kind::Text);
        let b = Item::new("Proof B", Kind::Text);
        let mut c = Item::new("Proof C", Kind::Text);
        c.synopsis = Some("Third proof synopsis".into());
        let ids = [a.id, b.id, c.id];
        let mut nested = Item::new("Nested Folder", Kind::Folder);
        nested.children.push(c);
        workspace.project.items[0].children = vec![a, b, nested];
        let organization = workspace
            .project
            .organization_state
            .get_or_insert_with(Default::default);
        let standard = organization.create_collection(
            "Ordered Probe",
            CollectionKind::Standard {
                items: vec![ids[2], ids[0], ids[1]],
            },
        );
        let saved = organization.create_collection(
            "Proof Search",
            CollectionKind::search_with_options(
                "Proof",
                SearchOptions {
                    field: SearchField::Title,
                    ..Default::default()
                },
            ),
        );
        for id in [standard, saved] {
            organization
                .set_collection_view(
                    id,
                    CollectionView {
                        outline: true,
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        (workspace, ids, standard, saved)
    }

    fn active_collection_job(workspace: &Workspace) -> (String, GroupPrintJob) {
        let Some(Target::Collection(scope)) = workspace.direct_print_target() else {
            panic!("Expected the active collection to print");
        };
        let job = workspace.collection_print_job(&scope);
        (scope.title, job)
    }

    #[test]
    fn collection_print_outline_uses_active_split_title_order_and_binder_depth() {
        let (mut workspace, _, standard, saved) = collection_print_fixture();
        workspace.open_in_pane(Some(standard), false);
        workspace.open_in_pane(Some(saved), true);
        for (secondary, title, expected) in [
            (
                false,
                "Ordered Probe",
                [("Proof C", 1), ("Proof A", 0), ("Proof B", 0)],
            ),
            (
                true,
                "Proof Search",
                [("Proof A", 0), ("Proof B", 0), ("Proof C", 1)],
            ),
        ] {
            workspace.active_secondary = secondary;
            let (name, job) = active_collection_job(&workspace);
            assert_eq!(name, title);
            let GroupPrintJob::Outline {
                heading, entries, ..
            } = job
            else {
                panic!("Expected outline print job");
            };
            assert_eq!(heading, title);
            assert_eq!(
                entries
                    .iter()
                    .map(|entry| (entry.title.as_str(), entry.depth))
                    .collect::<Vec<_>>(),
                expected
            );
            assert!(!workspace.project.group_print_options.outline.heading);
        }

        workspace.project.items[0]
            .children
            .push(Item::new("Proof D", Kind::Text));
        let (_, GroupPrintJob::Outline { entries, .. }) = active_collection_job(&workspace) else {
            panic!()
        };
        assert_eq!(entries.len(), 3);
        workspace.open_in_pane(Some(saved), true);
        let (_, GroupPrintJob::Outline { entries, .. }) = active_collection_job(&workspace) else {
            panic!()
        };
        assert_eq!(entries.last().unwrap().title, "Proof D");
    }

    #[test]
    fn collection_print_board_uses_collection_card_order_and_synopses() {
        let (mut workspace, _, standard, saved) = collection_print_fixture();
        let organization = workspace.project.organization_state.as_mut().unwrap();
        for id in [standard, saved] {
            organization
                .set_collection_view(id, Default::default())
                .unwrap();
        }
        for (id, title, expected) in [
            (standard, "Ordered Probe", ["Proof C", "Proof A", "Proof B"]),
            (saved, "Proof Search", ["Proof A", "Proof B", "Proof C"]),
        ] {
            workspace.open_in_pane(Some(id), false);
            let (name, job) = active_collection_job(&workspace);
            assert_eq!(name, title);
            let GroupPrintJob::Board(cards) = job else {
                panic!("Expected index cards")
            };
            assert_eq!(
                cards
                    .iter()
                    .map(|card| card.title.as_str())
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(
                cards
                    .iter()
                    .find(|card| card.title == "Proof C")
                    .unwrap()
                    .synopsis,
                "Third proof synopsis"
            );
        }
    }

    #[test]
    fn collection_print_distinguishes_subset_from_whole_and_disables_empty_views() {
        use scribbler::organization::CollectionKind;
        let (mut workspace, [a, b, c], standard, _) = collection_print_fixture();
        workspace.open_in_pane(Some(standard), false);
        assert!(
            matches!(workspace.direct_print_target(), Some(Target::Collection(scope)) if scope.ids == [c, a, b])
        );
        workspace.open_location(
            Some(crate::pane_view::Location {
                ordinary_selection: false,
                content: None,
                primary: standard,
                selection: vec![a, b],
            }),
            false,
        );
        assert!(
            matches!(workspace.direct_print_target(), Some(Target::Collection(scope)) if scope.ids == [a, b] && scope.title == "Multiple Selection")
        );

        let organization = workspace.project.organization_state.as_mut().unwrap();
        let empty = organization.create_collection("Empty", CollectionKind::standard());
        let no_match = organization.create_collection("No match", CollectionKind::search("Zebra"));
        for id in [empty, no_match] {
            workspace.open_in_pane(Some(id), false);
            assert!(workspace.direct_print_target().is_none());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn collection_print_letter_pdfs_preserve_observed_positions_and_fail_cleanly_at_missing_destination()
    -> Result<(), Box<dyn std::error::Error>> {
        use objc2::{
            class,
            encode::{Encode, Encoding},
            msg_send,
            rc::Retained,
            runtime::AnyObject,
        };
        use objc2_foundation::NSString;

        #[repr(C)]
        struct GlyphBounds {
            x: f64,
            y: f64,
            width: f64,
            height: f64,
        }

        // SAFETY: GlyphBounds has the C layout of CGRect on macOS.
        unsafe impl Encode for GlyphBounds {
            const ENCODING: Encoding = Encoding::Struct(
                "CGRect",
                &[
                    Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]),
                    Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]),
                ],
            );
        }

        let pdf_page = |bytes: &[u8]| {
            // SAFETY: NSData copies the bytes. PDFKit retains its page and text objects.
            unsafe {
                let data: Retained<AnyObject> = msg_send![
                    class!(NSData), dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()
                ];
                let document: Option<Retained<AnyObject>> =
                    msg_send![msg_send![class!(PDFDocument), alloc], initWithData: &*data];
                let document = document.unwrap();
                let count: usize = msg_send![&*document, pageCount];
                assert_eq!(count, 1);
                let page: Option<Retained<AnyObject>> = msg_send![&*document, pageAtIndex: 0_usize];
                let page = page.unwrap();
                let text: Option<Retained<NSString>> = msg_send![&*page, string];
                (document, page, text.unwrap().to_string())
            }
        };

        let (mut workspace, _, standard, saved) = collection_print_fixture();
        let path = std::env::temp_dir().join(format!("scribbler-collection-{}.pdf", Uuid::new_v4()));
        for (id, cards, titles) in [
            (standard, false, ["Proof C", "Proof A", "Proof B"]),
            (saved, false, ["Proof A", "Proof B", "Proof C"]),
            (standard, true, ["Proof C", "Proof A", "Proof B"]),
            (saved, true, ["Proof A", "Proof B", "Proof C"]),
        ] {
            if cards {
                workspace
                    .project
                    .organization_state
                    .as_mut()
                    .unwrap()
                    .set_collection_view(id, Default::default())?;
            }
            workspace.open_in_pane(Some(id), false);
            let (title, job) = active_collection_job(&workspace);
            print::write_group_pdf(
                &job,
                &workspace.project.direct_page_layout,
                &workspace.project.group_print_options,
                &path,
            )?;
            let bytes = std::fs::read(&path);
            std::fs::remove_file(&path)?;
            let (_document, page, text) = pdf_page(&bytes?);
            assert!(!text.contains(&title), "{text}");
            assert_eq!(text.contains("- 1 -"), !cards, "{text}");
            let indices = titles.map(|title| text.find(title).unwrap());
            assert!(indices.is_sorted(), "{text}");
            let bounds = indices.map(|index| {
                let offset = text[..index]
                    .lines()
                    .map(|line| line.encode_utf16().count())
                    .sum::<usize>();
                // SAFETY: Each offset refers to a character on the retained PDF page.
                unsafe { msg_send![&*page, characterBoundsAtIndex: offset as isize] }
            });
            if cards {
                let [first, second, third]: [GlyphBounds; 3] = bounds;
                assert!((first.x - second.x).abs() < 0.5);
                assert!((second.x - third.x).abs() < 0.5);
                assert!((first.y - second.y - 216.0).abs() < 0.5);
                assert!((second.y - third.y - 216.0).abs() < 0.5);
            } else {
                let bounds: [GlyphBounds; 3] = bounds;
                for (title, glyph) in titles.into_iter().zip(bounds) {
                    let expected = if title == "Proof C" { 86.0 } else { 72.0 };
                    assert!((glyph.x - expected).abs() < 1.5, "{title}: {}", glyph.x);
                }
            }
        }

        let (_, job) = active_collection_job(&workspace);
        let inaccessible = path.join("missing.pdf");
        assert!(
            print::write_group_pdf(
                &job,
                &workspace.project.direct_page_layout,
                &workspace.project.group_print_options,
                &inaccessible
            )
            .is_err()
        );
        assert!(!inaccessible.exists());
        assert!(matches!(
            workspace.direct_print_target(),
            Some(Target::Collection(_))
        ));
        Ok(())
    }

    #[test]
    fn research_print_uses_only_the_active_readable_pane() -> std::io::Result<()> {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
        use std::io::Cursor;

        let mut png = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(3, 2, Rgba([140, 30, 200, 255])))
            .write_to(&mut png, ImageFormat::Png)
            .map_err(std::io::Error::other)?;
        let mut workspace = Workspace::blank();
        let add_image = |workspace: &mut Workspace, title, data_base64| {
            let mut item = Item::new(title, Kind::Text);
            let id = item.id;
            item.attachments.push(scribbler::project::Attachment {
                name: "image.png".into(),
                data_base64,
            });
            let research = workspace.project.items[1].id;
            assert!(workspace.project.insert(item, research, None));
            id
        };
        let missing = add_image(&mut workspace, "Missing", String::new());
        let readable = add_image(&mut workspace, "Readable", STANDARD.encode(png.get_ref()));
        workspace.open_in_pane(Some(missing), false);
        workspace.open_in_pane(Some(readable), true);
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            assert!(workspace.media_viewer.draw(
                ui,
                workspace.project.get(missing).unwrap(),
                false
            ));
            assert!(workspace.media_viewer.draw(
                ui,
                workspace.project.get(readable).unwrap(),
                true
            ));
        });

        workspace.active_secondary = false;
        assert!(workspace.direct_print_target().is_none());
        workspace.active_secondary = true;
        let Some(Target::Research {
            item,
            job: ResearchPrintJob::Image(bytes),
        }) = workspace.direct_print_target()
        else {
            panic!("Expected the active image to print");
        };
        assert_eq!(item.id, readable);
        assert_eq!(bytes, png.get_ref());
        assert!(workspace.project.get(missing).is_some());
        assert_eq!(workspace.selected, Some(missing));
        Ok(())
    }

    #[test]
    fn page_view_margins_a03_source_precedence_and_reopen() -> Result<(), Box<dyn std::error::Error>>
    {
        use crate::page_view::paper;
        use scribbler::{
            compile::{CompileFormat, CompilePreset, CustomFormat, CustomFormatScope},
            print::{PageMargins, Paper},
        };

        let mut workspace = Workspace::blank();
        let project_margins = PageMargins {
            top: 48,
            right: 72,
            bottom: 96,
            left: 36,
        };
        let format_margins = PageMargins {
            top: 84,
            right: 67,
            bottom: 30,
            left: 47,
        };
        workspace.project.direct_page_layout = PageLayout {
            paper: Paper::Legal,
            margins: Some(project_margins),
            ..Default::default()
        };
        let project_layout = workspace.project.direct_page_layout.clone();
        let document = workspace.selected.unwrap();
        let manuscript = "First page\u{c}After the break";
        workspace.project.get_mut(document).unwrap().text = manuscript.into();

        let mut draft = PageSetup::from(&workspace.project);
        draft.layout.margins.as_mut().unwrap().left = 100;
        workspace.page_setup = Some(draft);
        let context = egui::Context::default();
        let mut frame = |events| {
            context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| workspace.page_setup_dialog(ui.ctx()),
            )
        };
        frame(vec![]);
        let cancel = frame(vec![])
            .shapes
            .into_iter()
            .find_map(|shape| match shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Cancel" => {
                    Some(text.pos + text.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .expect("Page Setup Cancel button");
        let pointer = |pressed| egui::Event::PointerButton {
            pos: cancel,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(cancel), pointer(true)]);
        frame(vec![pointer(false)]);
        assert!(workspace.page_setup.is_none());
        assert_eq!(paper(&workspace.project, true), project_layout);

        workspace.compile_settings.switch_output(CompileFormat::Pdf);
        let mut format = CustomFormat::new(
            "Asymmetric".into(),
            CompilePreset::Default,
            &workspace.compile_settings,
        );
        format.design.page_layout = PageLayout {
            paper: Paper::A4,
            landscape: true,
            margins: Some(format_margins),
            ..Default::default()
        };
        let format_layout = format.design.page_layout.clone();
        let key = workspace.compile_settings.store_custom_format(
            None,
            CustomFormatScope::Project,
            format.clone(),
        )?;
        assert!(workspace.compile_settings.select_custom_format(key));
        workspace.save_compile_settings();
        assert_eq!(paper(&workspace.project, false), project_layout);
        assert_eq!(paper(&workspace.project, true), format_layout);

        format.design.use_default_paper_size = true;
        workspace
            .compile_settings
            .store_custom_format(Some(key), key.scope, format.clone())?;
        workspace.compile_settings.normalize_custom_selection();
        workspace.save_compile_settings();
        let resolved_default = paper(&workspace.project, true);
        let mut expected_default = format_layout.clone();
        expected_default.use_system_paper_size();
        assert_eq!(resolved_default, expected_default);
        assert_eq!(resolved_default.margins(), format_margins);

        format.design.use_project_page_setup = true;
        workspace
            .compile_settings
            .store_custom_format(Some(key), key.scope, format.clone())?;
        workspace.compile_settings.normalize_custom_selection();
        workspace.save_compile_settings();
        assert_eq!(paper(&workspace.project, true), project_layout);

        format.design.use_project_page_setup = false;
        workspace
            .compile_settings
            .store_custom_format(Some(key), key.scope, format)?;
        workspace.compile_settings.normalize_custom_selection();
        workspace.save_compile_settings();
        workspace
            .compile_settings
            .switch_output(CompileFormat::Ebook);
        workspace.save_compile_settings();
        assert_eq!(paper(&workspace.project, true), expected_default);

        let mut fresh = Workspace::blank();
        fresh.project.direct_page_layout = project_layout.clone();
        fresh.compile_settings.switch_output(CompileFormat::Ebook);
        fresh.save_compile_settings();
        assert_eq!(paper(&fresh.project, true), project_layout);

        let reopen = |project: &Project| -> Result<Project, Box<dyn std::error::Error>> {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!(".page-margins-{}.scbr", Uuid::new_v4()));
            project.write(&path)?;
            let reopened = Project::read(&path);
            std::fs::remove_file(path)?;
            Ok(reopened?)
        };
        assert_eq!(paper(&reopen(&fresh.project)?, true), project_layout);
        let reopened = reopen(&workspace.project)?;
        assert_eq!(paper(&reopened, false), project_layout);
        assert_eq!(paper(&reopened, true), expected_default);
        workspace.compile_settings.switch_output(CompileFormat::Pdf);
        workspace.save_compile_settings();
        let reopened = reopen(&workspace.project)?;
        assert_eq!(paper(&reopened, true), expected_default);
        assert_eq!(reopened.get(document).unwrap().text, manuscript);

        let mut legacy = serde_json::to_value(Project::new("Legacy"))?;
        legacy["direct_page_layout"] = serde_json::json!({ "margin_points": 72 });
        let mut legacy: Project = serde_json::from_value(legacy)?;
        assert_eq!(paper(&legacy, false).margins(), PageMargins::uniform(72));
        let mut draft = PageSetup::from(&legacy);
        let mut margins = draft.layout.margins();
        margins.left = 100;
        draft.layout.margins = Some(margins);
        legacy.direct_page_layout = draft.layout;
        let legacy = reopen(&legacy)?;
        assert_eq!(
            paper(&legacy, false).margins(),
            PageMargins {
                left: 100,
                ..PageMargins::uniform(72)
            }
        );
        Ok(())
    }

    #[test]
    fn image_page_setup_draft_and_persistence() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::new("Project");
        let legacy = serde_json::to_value(&project)?;
        assert!(legacy.get("research_image_scale").is_none());
        let legacy: Project = serde_json::from_value(legacy)?;
        let mut draft = PageSetup::from(&legacy);
        assert_eq!(draft.image_scale, ImageScale::ActualSize);

        draft.image_scale = ImageScale::ScaleToFit;
        assert_eq!(project.research_image_scale, ImageScale::ActualSize);
        project.research_image_scale = draft.image_scale;
        let path = std::env::temp_dir().join(format!(
            "scribbler-image-print-{}.scbr",
            Uuid::new_v4()
        ));
        project.write(&path)?;
        let reopened = Project::read(&path);
        std::fs::remove_file(path)?;
        let reopened = reopened?;
        assert_eq!(
            PageSetup::from(&reopened).image_scale,
            ImageScale::ScaleToFit
        );
        assert_eq!(
            Project::from_template("Template", &reopened).research_image_scale,
            ImageScale::ScaleToFit
        );
        Ok(())
    }

    #[test]
    fn group_print_follows_the_active_split_and_includes_stored_outline_descendants() {
        let mut workspace = Workspace::blank();
        let mut board = Item::new("Board only", Kind::Folder);
        let board_id = board.id;
        let mut card = Item::new("Card only", Kind::Text);
        card.synopsis = Some("Complete card synopsis".into());
        board.children.push(card);
        let mut outline = Item::new("Outline only", Kind::Folder);
        let outline_id = outline.id;
        let mut folder = Item::new("Subgroup", Kind::Folder);
        folder.expanded = false;
        let mut child = Item::new("Collapsed child", Kind::Text);
        child.synopsis = Some("Complete outline synopsis".into());
        child.text = "two words".into();
        let mut label = Choice::new("Red");
        label.color = Some([255, 0, 0]);
        child.metadata.label = Some(label.id);
        workspace.project.metadata.labels.push(label);
        let field = FieldDefinition::new("Reviewed", FieldKind::Checkbox);
        child
            .metadata
            .set(&field, Some(FieldValue::Checkbox(false)));
        workspace.project.metadata.fields.push(field);
        workspace
            .project
            .targets
            .get_or_insert_with(Default::default)
            .item_goals
            .insert(
                child.id,
                Goal {
                    amount: 20,
                    unit: Unit::Words,
                },
            );
        folder.children.push(child);
        outline
            .children
            .extend([Item::new("First item", Kind::Text), folder]);
        workspace.project.add_relative(board, None).unwrap();
        workspace.project.add_relative(outline, None).unwrap();

        workspace.open_in_pane(Some(board_id), false);
        workspace.open_in_pane(Some(outline_id), true);
        workspace.secondary_cards = false;
        workspace.active_secondary = false;
        let GroupPrintJob::Board(cards) = active_group_job(&workspace) else {
            panic!("Expected board print job");
        };
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].title, "Card only");
        assert_eq!(cards[0].synopsis, "Complete card synopsis");

        workspace.active_secondary = true;
        let GroupPrintJob::Outline {
            heading, entries, ..
        } = active_group_job(&workspace)
        else {
            panic!("Expected outline print job");
        };
        assert_eq!(heading, "Outline only");
        assert_eq!(
            entries
                .iter()
                .map(|entry| (entry.title.as_str(), entry.depth))
                .collect::<Vec<_>>(),
            [("First item", 0), ("Subgroup", 0), ("Collapsed child", 1)]
        );
        let child = &entries[2];
        assert_eq!(child.synopsis, "Complete outline synopsis");
        assert_eq!(
            child.custom_fields,
            [("Reviewed".into(), "Unchecked".into())]
        );
        assert_eq!(
            (child.words, child.characters, child.word_target),
            (2, 9, Some(20))
        );
        assert_eq!(child.label.as_deref(), Some("Red"));
        assert_eq!(child.label_color, Some([255, 0, 0]));
        assert!(!workspace.project.group_print_options.outline.heading);

        workspace.continuous[1] = true;
        assert!(workspace.direct_print_target().is_none());
    }

    #[test]
    fn group_print_settings_restore_per_project_and_follow_project_templates() {
        let mut project = Project::new("Original");
        let mut draft = PageSetup::from(&project);
        draft.layout.landscape = true;
        draft.options.board.numbers = true;
        draft.options.outline.font = Some(PrintFont {
            family: "Courier".into(),
            size: 16,
        });

        // A page setup draft can be discarded before it reaches the project.
        assert!(!project.direct_page_layout.landscape);
        assert!(!project.group_print_options.board.numbers);
        project.direct_page_layout = draft.layout;
        project.group_print_options = draft.options;

        let path = std::env::temp_dir().join(format!(
            "scribbler-group-print-{}.scbr",
            Uuid::new_v4()
        ));
        project.write(&path).unwrap();
        let reopened = Project::read(&path);
        std::fs::remove_file(path).unwrap();
        let reopened = reopened.unwrap();
        let copy = Project::from_template("From template", &reopened);
        assert_eq!(copy.direct_page_layout, project.direct_page_layout);
        assert_eq!(copy.group_print_options, project.group_print_options);
        assert_eq!(reopened.direct_page_layout, project.direct_page_layout);
        assert_eq!(reopened.group_print_options, project.group_print_options);

        let unrelated = Project::new("Unrelated");
        assert_eq!(unrelated.direct_page_layout, PageLayout::default());
        assert_eq!(unrelated.group_print_options, GroupPrintOptions::default());
    }
}
