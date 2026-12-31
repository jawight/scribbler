use crate::{ToolbarIcon, ui_language::tr};
use std::ops::Range;

use eframe::egui;
use scribbler::{
    metadata::StoryType,
    organization::ReferenceTarget,
    project::{Item, Kind, Project},
    rich_text::{RichText, TextLink},
};
use uuid::Uuid;

use crate::{Workspace, rich_view, walk};

pub(super) enum Command {
    Set(Range<usize>, ReferenceTarget),
    Remove(Range<usize>),
    Open(TextLink),
    OpenStoryReference(Uuid),
    RevealStoryReference(Uuid),
    CreateStoryReference(Range<usize>, String, StoryType),
}

#[derive(Default)]
pub(super) struct Targets {
    documents: Vec<(Uuid, String)>,
    story: Vec<(Uuid, String, StoryType)>,
}

pub(super) struct Toolbar<'a> {
    pub(super) targets: &'a Targets,
    pub(super) command: &'a mut Option<Command>,
}

pub(super) fn menu(
    ui: &mut egui::Ui,
    body: egui::Id,
    item: &Item,
    targets: &Targets,
) -> Option<Command> {
    let address_draft = body.with("link address");
    ui.push_id(body, |ui| {
        crate::editor_icon_menu(ui, ToolbarIcon::LinkHorizontal, "Text Links", |ui| {
            let mut command = None;
            ui.menu_button(tr("Browse Story References"), |ui| {
                let search_id = body.with("story reference search");
                let mut query = ui
                    .ctx()
                    .data_mut(|data| data.get_temp::<String>(search_id))
                    .unwrap_or_default();
                ui.add(
                    egui::TextEdit::singleline(&mut query).hint_text(tr("Search story references")),
                );
                let search = query.trim().to_lowercase();
                ui.ctx().data_mut(|data| data.insert_temp(search_id, query));
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .show(ui, |ui| {
                        let mut found = false;
                        for (id, title, kind) in &targets.story {
                            if title.to_lowercase().contains(&search) {
                                found = true;
                                ui.push_id(id, |ui| {
                                    if ui
                                        .button(format!("{} · {}", title, tr(kind.name())))
                                        .clicked()
                                    {
                                        command = Some(Command::OpenStoryReference(*id));
                                        ui.close();
                                    }
                                    if ui.small_button(tr("Reveal in Binder")).clicked() {
                                        command = Some(Command::RevealStoryReference(*id));
                                        ui.close();
                                    }
                                });
                            }
                        }
                        if !found {
                            ui.label(tr("No matching story references."));
                        }
                    });
            });
            if let Some(selection) = rich_view::selected_bytes(ui.ctx(), body, &item.text) {
                ui.menu_button(tr("Create and Link Story Reference"), |ui| {
                    let title_id =
                        body.with(("new story reference title", &item.text[selection.clone()]));
                    let mut title = ui
                        .ctx()
                        .data_mut(|data| data.get_temp::<String>(title_id))
                        .unwrap_or_else(|| {
                            item.text[selection.clone()]
                                .split_whitespace()
                                .collect::<Vec<_>>()
                                .join(" ")
                        });
                    ui.add(egui::TextEdit::singleline(&mut title).hint_text(tr("Title")));
                    for kind in StoryType::ALL {
                        if ui
                            .add_enabled(
                                !title.trim().is_empty(),
                                egui::Button::new(tr(kind.name())),
                            )
                            .clicked()
                        {
                            command = Some(Command::CreateStoryReference(
                                selection.clone(),
                                title.trim().to_owned(),
                                kind,
                            ));
                            ui.close();
                        }
                    }
                    ui.ctx().data_mut(|data| {
                        if command.is_some() {
                            data.remove::<String>(title_id);
                        } else {
                            data.insert_temp(title_id, title);
                        }
                    });
                });
                ui.menu_button("Link Selection to Document", |ui| {
                    let selected_text = &item.text[selection.clone()];
                    egui::ScrollArea::vertical()
                        .max_height(260.0)
                        .show(ui, |ui| {
                            for (id, title) in ranked_targets(selected_text, &targets.documents) {
                                ui.push_id(id, |ui| {
                                    if ui.button(title).clicked() {
                                        command = Some(Command::Set(
                                            selection.clone(),
                                            ReferenceTarget::Item(*id),
                                        ));
                                        ui.close();
                                    }
                                });
                            }
                        });
                });
                let mut address = ui
                    .ctx()
                    .data_mut(|data| data.get_temp::<String>(address_draft))
                    .unwrap_or_default();
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut address).hint_text("https://"));
                    if ui.button("Link Selection").clicked() {
                        command = Some(Command::Set(
                            selection,
                            ReferenceTarget::External(address.trim().to_owned()),
                        ));
                        ui.close();
                    }
                });
                ui.ctx()
                    .data_mut(|data| data.insert_temp(address_draft, address));
            } else {
                ui.label("Select text to add a link.");
            }
            for link in item.rich_text.iter().flat_map(|rich| rich.links()) {
                let Some(label) = item.text.get(link.range.clone()) else {
                    continue;
                };
                ui.push_id(link.range.start, |ui| {
                    ui.horizontal(|ui| {
                        let label: String = label
                            .lines()
                            .next()
                            .unwrap_or_default()
                            .chars()
                            .take(50)
                            .collect();
                        if ui
                            .link(if label.is_empty() {
                                "Open Link"
                            } else {
                                &label
                            })
                            .clicked()
                        {
                            command = Some(Command::Open(link.clone()));
                            ui.close();
                        }
                        if ToolbarIcon::Trash.action(ui, "Remove", true).clicked() {
                            command = Some(Command::Remove(link.range.clone()));
                            ui.close();
                        }
                    });
                });
            }
            command
        })
        .inner
        .flatten()
    })
    .inner
}

fn ranked_targets<'a>(selection: &str, targets: &'a [(Uuid, String)]) -> Vec<&'a (Uuid, String)> {
    let normalize = |text: &str| {
        text.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let mut ranked: Vec<_> = targets.iter().collect();
    let query = normalize(selection);
    if query.is_empty() {
        return ranked;
    }

    // Bound the edit-distance calculation even when the selection spans a manuscript.
    const FUZZY_LIMIT: usize = 128;
    let query_chars: Vec<_> = query.chars().take(FUZZY_LIMIT).collect();
    ranked.sort_by_cached_key(|(_, title)| {
        let title = normalize(title);
        if title == query {
            return (0, 0);
        }
        if title.contains(&query) {
            return (1, title.chars().count() - query_chars.len());
        }
        let title_chars: Vec<_> = title.chars().take(FUZZY_LIMIT).collect();
        let distance = edit_distance(&query_chars, &title_chars);
        (
            2,
            distance * 1024 / query_chars.len().max(title_chars.len()),
        )
    });
    ranked
}

fn edit_distance(query: &[char], title: &[char]) -> usize {
    let mut row: Vec<_> = (0..=title.len()).collect();
    for (i, query_char) in query.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, title_char) in title.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] =
                (diagonal + usize::from(query_char != title_char)).min(1 + above.min(row[j]));
            diagonal = above;
        }
    }
    row[title.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_link_targets_rank_exact_partial_and_typo_matches() {
        let targets = [
            "Helena",
            "Roshar",
            "Roshar notes",
            "Roshar archive",
            "ROSHAR",
        ]
        .map(|title| (Uuid::new_v4(), title.to_owned()));
        let ranked = |query| {
            ranked_targets(query, &targets)
                .into_iter()
                .map(|(_, title)| title.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ranked(" Roshar "),
            [
                "Roshar",
                "ROSHAR",
                "Roshar notes",
                "Roshar archive",
                "Helena"
            ]
        );
        assert_eq!(&ranked("Rsohar")[..2], ["Roshar", "ROSHAR"]);
        assert_eq!(ranked("   ")[0], "Helena");
    }
}

pub(super) struct StoryReferenceCreation {
    parent: Uuid,
    source: Uuid,
    source_text: String,
    document: Item,
    before: Option<RichText>,
    after: RichText,
}

impl StoryReferenceCreation {
    pub(super) fn can_apply(&self, project: &Project, redo: bool) -> bool {
        let Some(source) = project.get(self.source) else {
            return false;
        };
        let Some(parent) = project.get(self.parent) else {
            return false;
        };
        if source.text != self.source_text {
            return false;
        }
        if redo {
            source.rich_text == self.before
                && !project.item_is_trashed(self.parent)
                && project.get(self.document.id).is_none()
        } else {
            source.rich_text.as_ref() == Some(&self.after)
                && parent.children.iter().any(|item| item == &self.document)
                && !has_other_references(project, self.document.id, self.source)
        }
    }

    pub(super) fn apply(&self, project: &mut Project, redo: bool) -> bool {
        if !self.can_apply(project, redo) {
            return false;
        }
        if redo {
            if !project.insert(self.document.clone(), self.parent, None) {
                return false;
            }
        } else if let Some(parent) = project.get_mut(self.parent) {
            parent.children.retain(|item| item.id != self.document.id);
        }
        if let Some(source) = project.get_mut(self.source) {
            source.rich_text = if redo {
                Some(self.after.clone())
            } else {
                self.before.clone()
            };
            source.mark_body_modified();
        }
        true
    }
}

fn links_to(rich: &RichText, id: Uuid) -> bool {
    let target = ReferenceTarget::Item(id);
    rich.links().iter().any(|link| link.target == target)
        || rich
            .annotations()
            .iter()
            .any(|note| note.body_links().iter().any(|link| link.target == target))
}

fn document_links_to(item: &Item, id: Uuid) -> bool {
    item.note_links()
        .iter()
        .any(|link| link.target == ReferenceTarget::Item(id))
        || item
            .rich_text
            .as_ref()
            .is_some_and(|rich| links_to(rich, id))
}

fn has_other_references(project: &Project, id: Uuid, source: Uuid) -> bool {
    let documents = walk(&project.items);
    documents.iter().any(|item| {
        (item.id != source && document_links_to(item, id))
            || item.note_links().iter().any(|link| link.target == ReferenceTarget::Item(id))
            || item.text_snapshots.iter().any(|snapshot| {
                snapshot.rich_text.as_ref().is_some_and(|rich| links_to(rich, id))
            })
    }) || project.planning_timelines().any(|(_, timeline)| {
        timeline.scenes.iter().any(|scene| {
            scene.manuscript == Some(id) || scene.reference_documents.contains(&id)
        })
    }) || project.maps.iter().any(|map| {
        map.background == id || map.pins.iter().any(|pin| {
            pin.links.iter().any(|link| {
                matches!(link.target, scribbler::maps::MapTarget::Document(target) | scribbler::maps::MapTarget::Image(target) if target == id)
            })
        })
    }) || project.organization_state.as_ref().is_some_and(|organization| {
        use scribbler::organization::CollectionKind;
        organization.collections().iter().any(|collection| {
            matches!(&collection.kind, CollectionKind::Standard { items } if items.contains(&id))
        }) || organization.item_keywords(id).next().is_some()
            || std::iter::once(None).chain(documents.iter().map(|item| Some(item.id))).any(|owner| {
                organization.bookmarks_for(owner).any(|bookmark| {
                    owner == Some(id) || bookmark.target == ReferenceTarget::Item(id)
                })
            })
    })
}

fn live_documents(project: &Project) -> impl Iterator<Item = &Item> {
    project
        .items
        .iter()
        .filter(|root| root.kind != Kind::Trash)
        .flat_map(|root| walk(std::slice::from_ref(root)))
}

fn document_backlinks(project: &Project, id: Uuid) -> Vec<&Item> {
    live_documents(project)
        .filter(|item| item.id != id && document_links_to(item, id))
        .collect()
}

impl Workspace {
    pub(super) fn text_links(
        &mut self,
        ui: &mut egui::Ui,
        document: Uuid,
        secondary: bool,
    ) -> bool {
        let Some(item) = self.project.get(document) else {
            return false;
        };
        let body = egui::Id::new(("body", document, secondary));
        let targets = self.text_link_targets(ui.ctx(), document);
        let command = menu(ui, body, item, &targets);
        self.apply_text_link_command(ui, document, secondary, command)
    }

    pub(super) fn text_link_targets(&self, ctx: &egui::Context, document: Uuid) -> Targets {
        let mut targets = Targets::default();
        if egui::Popup::is_any_open(ctx) {
            for target in live_documents(&self.project) {
                if target.id == document {
                    continue;
                }
                targets.documents.push((target.id, target.title.clone()));
                if let Some(kind) = target.metadata.story_type {
                    targets.story.push((target.id, target.title.clone(), kind));
                }
            }
        }
        targets
    }

    pub(super) fn apply_text_link_command(
        &mut self,
        ui: &mut egui::Ui,
        document: Uuid,
        secondary: bool,
        command: Option<Command>,
    ) -> bool {
        let body = egui::Id::new(("body", document, secondary));
        match command {
            Some(Command::Set(range, target)) => {
                let Some(item) = self.project.get_mut(document) else {
                    return false;
                };
                if let Err(error) = TextLink::validate_target(&item.text, &range, &target) {
                    self.problem = Some(error.to_string());
                    return false;
                }
                if item
                    .rich_text
                    .get_or_insert_with(Default::default)
                    .set_link(&item.text, range, target)
                {
                    item.mark_body_modified();
                    ui.ctx()
                        .data_mut(|data| data.remove::<String>(body.with("link address")));
                    ui.ctx().memory_mut(|memory| memory.request_focus(body));
                    self.edited();
                }
            }
            Some(Command::Remove(range)) => {
                if let Some(item) = self.project.get_mut(document)
                    && let Some(rich) = &mut item.rich_text
                    && rich.remove_link(&range)
                {
                    item.mark_body_modified();
                    self.edited();
                }
            }
            Some(Command::OpenStoryReference(id)) => {
                self.open_binder_document_beside(id, secondary);
                ui.ctx().memory_mut(|memory| memory.request_focus(body));
            }
            Some(Command::RevealStoryReference(id)) => {
                self.reveal_reference_in_binder(ui.ctx(), ui.ctx().viewport_id(), Some(id));
                ui.ctx().memory_mut(|memory| memory.request_focus(body));
            }
            Some(Command::CreateStoryReference(range, title, kind)) => {
                if let Some(id) = self.create_linked_story_reference(document, range, &title, kind)
                {
                    self.reveal_reference_in_binder(ui.ctx(), ui.ctx().viewport_id(), Some(id));
                    self.open_binder_document_beside(id, secondary);
                    ui.ctx().memory_mut(|memory| memory.request_focus(body));
                }
            }
            Some(Command::Open(link)) => {
                return self.open_text_link(ui.ctx(), document, link, secondary);
            }
            None => {}
        }
        false
    }

    pub(super) fn inspector_document_backlinks(&mut self, ui: &mut egui::Ui, id: Uuid) {
        let incoming = document_backlinks(&self.project, id);
        if incoming.is_empty() {
            return;
        }
        let mut open = None;
        ui.collapsing(tr("Referenced by"), |ui| {
            for item in incoming {
                ui.push_id(item.id, |ui| {
                    if ui.link(&item.title).clicked() {
                        open = Some(item.id);
                    }
                });
            }
        });
        if let Some(source) = open {
            self.open_binder_document_beside(source, self.active_secondary);
        }
    }

    pub(super) fn open_binder_document_beside(&mut self, id: Uuid, secondary: bool) {
        if self.project.get(id).is_some() && !self.project.item_is_trashed(id) {
            self.copyholders
                .load(secondary, id, self.secondary.is_some(), self.stacked);
        }
    }

    fn create_linked_story_reference(
        &mut self,
        source: Uuid,
        range: Range<usize>,
        title: &str,
        kind: StoryType,
    ) -> Option<Uuid> {
        let title = title.trim();
        if title.is_empty() || self.project.item_is_trashed(source) {
            return None;
        }
        let research = self
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Research)?;
        let parent = research
            .children
            .iter()
            .find(|item| item.kind == Kind::Folder && item.title == "Story Reference")
            .unwrap_or(research)
            .id;
        let item = self.project.get(source)?;
        let mut document = Item::new(title, Kind::Text);
        document.metadata.story_type = Some(kind);
        document.included = false;
        let id = document.id;
        let target = ReferenceTarget::Item(id);
        TextLink::validate_target(&item.text, &range, &target).ok()?;
        let before = item.rich_text.clone();
        let mut after = before.clone().unwrap_or_default();
        if !after.set_link(&item.text, range, target) {
            return None;
        }
        let change = StoryReferenceCreation {
            parent,
            source,
            source_text: item.text.clone(),
            document,
            before,
            after,
        };
        if !change.apply(&mut self.project, true) {
            return None;
        }
        self.binder_undo
            .push(crate::ProjectEdit::StoryReference(Box::new(change)));
        self.binder_redo.clear();
        self.refresh_project_search(true);
        self.edited();
        Some(id)
    }

    pub(super) fn open_text_link(
        &mut self,
        ctx: &egui::Context,
        document: Uuid,
        link: TextLink,
        secondary: bool,
    ) -> bool {
        if link.proof_reference {
            self.follow_proof_link(ctx, document, link.target, secondary)
        } else {
            self.open_editor_link(ctx, link.target, secondary)
        }
    }

    pub(super) fn follow_proof_link(
        &mut self,
        ctx: &egui::Context,
        document: Uuid,
        target: ReferenceTarget,
        secondary: bool,
    ) -> bool {
        if self.secondary.is_some()
            && self.focus.is_none()
            && let ReferenceTarget::Item(id) = target
            && self.project.get(id).is_some()
        {
            self.open_in_pane(Some(id), !secondary);
            if secondary {
                self.editor_lock.binder_target = Some(true);
                self.select_detached_binder_row(document, egui::Modifiers::NONE, &[]);
            }
            return true;
        }
        self.open_editor_link(ctx, target, secondary)
    }

    pub(super) fn open_editor_link(
        &mut self,
        ctx: &egui::Context,
        target: ReferenceTarget,
        secondary: bool,
    ) -> bool {
        match target {
            ReferenceTarget::Item(target) => {
                if self.project.get(target).is_some() && !self.project.item_is_trashed(target) {
                    self.open_in_pane(Some(target), secondary);
                    return true;
                }
                self.problem = Some("The linked item has been removed.".into());
            }
            target @ ReferenceTarget::External(_) => {
                if let Err(error) = target.validate() {
                    self.problem = Some(error.to_string());
                } else if let ReferenceTarget::External(address) = target {
                    ctx.open_url(egui::OpenUrl::new_tab(address));
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod story_reference_tests {
    use super::*;

    #[test]
    fn creates_one_binder_reference_and_undoes_document_and_link_together() {
        let mut workspace = Workspace::blank();
        let source = workspace.project.items[0].children[0].id;
        workspace.project.get_mut(source).unwrap().text = "Mira sails.".into();

        assert!(
            workspace
                .create_linked_story_reference(source, 0..4, "  ", StoryType::Person)
                .is_none()
        );
        assert!(
            workspace
                .create_linked_story_reference(source, 0..999, "Mira", StoryType::Person)
                .is_none()
        );
        assert!(workspace.project.get(source).unwrap().rich_text.is_none());
        let ctx = egui::Context::default();
        workspace.open_in_pane(Some(source), false);
        let _ = ctx.run_ui(Default::default(), |ui| {
            workspace.apply_text_link_command(
                ui,
                source,
                false,
                Some(Command::CreateStoryReference(
                    0..4,
                    "Mira".into(),
                    StoryType::Person,
                )),
            );
        });
        let id = workspace.project.items[1].children[0].id;
        assert_eq!(workspace.selected, Some(source));
        assert_eq!(workspace.binder_reveal_selection, Some(id));
        assert_eq!(workspace.copyholders.navigation_item(false), Some(id));
        assert!(ctx.memory(|memory| memory.has_focus(egui::Id::new(("body", source, false)))));
        assert_eq!(workspace.project.items[1].children[0].id, id);
        assert_eq!(
            workspace.project.get(id).unwrap().metadata.story_type,
            Some(StoryType::Person)
        );
        assert_eq!(document_backlinks(&workspace.project, id)[0].id, source);
        assert!(!workspace.default_compile_selection().contains(&id));

        workspace.replay_binder_history(false);
        assert!(workspace.project.get(id).is_none());
        assert!(workspace.project.get(source).unwrap().rich_text.is_none());
        workspace.replay_binder_history(true);
        assert_eq!(workspace.project.items[1].children[0].id, id);
        assert_eq!(document_backlinks(&workspace.project, id)[0].id, source);
    }

    #[test]
    fn linked_reference_routes_share_the_binder_item_after_move_and_reopen() {
        let mut workspace = Workspace::blank();
        let source = workspace.project.items[0].children[0].id;
        workspace.project.get_mut(source).unwrap().text = "Mira sails.".into();
        let id = workspace
            .create_linked_story_reference(source, 0..4, "Mira", StoryType::Person)
            .unwrap();
        let ctx = egui::Context::default();
        let body = egui::Id::new(("body", source, false));
        workspace.open_in_pane(Some(source), false);
        let _ = ctx.run_ui(Default::default(), |ui| {
            workspace.apply_text_link_command(
                ui,
                source,
                false,
                Some(Command::OpenStoryReference(id)),
            );
        });
        assert_eq!(workspace.selected, Some(source));
        assert_eq!(workspace.copyholders.navigation_item(false), Some(id));
        assert!(ctx.memory(|memory| memory.has_focus(body)));

        let research = workspace.project.items[1].id;
        let category = Item::new("Characters", Kind::Folder);
        let category_id = category.id;
        assert!(workspace.project.insert(category, research, None));
        assert!(workspace.project.file_items(&[id], category_id));
        assert!(
            workspace
                .project
                .insert(Item::new("Mira", Kind::Text), research, None)
        );
        let entry = workspace.project.get_mut(id).unwrap();
        entry.title = "Mira Sedge".into();
        entry.text = "Navigator".into();
        let path =
            std::env::temp_dir().join(format!("story-reference-{}.scbr", Uuid::new_v4()));
        workspace.project.write_new_verified(&path).unwrap();
        let project = Project::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();

        workspace.project = project;
        let link = workspace
            .project
            .get(source)
            .unwrap()
            .rich_text
            .as_ref()
            .unwrap()
            .links()[0]
            .clone();
        assert_eq!(link.target, ReferenceTarget::Item(id));
        assert_eq!(document_backlinks(&workspace.project, id)[0].id, source);
        assert!(workspace.open_text_link(&ctx, source, link.clone(), false));
        assert_eq!(workspace.selected, Some(id));
        assert_eq!(workspace.project.get(id).unwrap().text, "Navigator");
        workspace.project.get_mut(id).unwrap().text = "Cartographer".into();
        assert_eq!(workspace.copyholders.navigation_item(false), Some(id));
        assert_eq!(workspace.project.get(id).unwrap().text, "Cartographer");

        assert!(workspace.project.trash(&[id]));
        assert!(!workspace.open_text_link(&ctx, source, link.clone(), false));
        assert!(workspace.project.file_items(&[id], category_id));
        assert!(workspace.open_text_link(&ctx, source, link, false));
    }
}
