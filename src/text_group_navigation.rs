use crate::ui_language::tr;
use crate::{Kind, Workspace, egui, pane_view, script_view, selection_content::Content};
use scribbler::{project::Item, templates::NewDocument};
use uuid::Uuid;

pub(super) use scribbler::group_views::GroupViewMode as View;

const COMMANDS: [(View, egui::Key, &str, &str); 3] = [
    (View::Scrivenings, egui::Key::Num1, "Combined Editor", "⌘1"),
    (View::Corkboard, egui::Key::Num2, "Corkboard", "⌘2"),
    (View::Outline, egui::Key::Num3, "Outline", "⌘3"),
];

pub(super) fn view_label(title: &str, locked: bool) -> std::borrow::Cow<'_, str> {
    let title = tr(title);
    if locked {
        format!("{title} 🔒").into()
    } else {
        title.into()
    }
}

impl Workspace {
    fn text_group_eligible(&self, item: &Item) -> bool {
        self.preferences.treat_text_parents_as_folders && !item.children.is_empty()
    }

    pub(super) fn preferred_group_view(&self, secondary: bool) -> View {
        if self.continuous[usize::from(secondary)] {
            View::Scrivenings
        } else if if secondary {
            self.secondary_cards
        } else {
            self.cards
        } {
            View::Corkboard
        } else {
            View::Outline
        }
    }

    pub(super) fn set_preferred_group_view(&mut self, secondary: bool, view: View) {
        let pane = usize::from(secondary);
        self.prefer_document_for_text_groups[pane] = view == View::Document;
        self.continuous[pane] = view == View::Scrivenings;
        if matches!(view, View::Corkboard | View::Outline) {
            if secondary {
                self.secondary_cards = view == View::Corkboard;
            } else {
                self.cards = view == View::Corkboard;
            }
        }
    }

    pub(super) fn item_can_lock_group_view(&self, item: &Item) -> bool {
        item.kind != Kind::Text || self.text_group_eligible(item)
    }

    pub(super) fn group_view_lock_target(&self, secondary: bool) -> Option<(Uuid, bool)> {
        if self.flat_selection(secondary).is_some() {
            return None;
        }
        let location = self.pane_location(secondary)?;
        if !location.selection.is_empty() {
            return None;
        }
        if self
            .project
            .get(location.primary)
            .is_some_and(|item| self.item_can_lock_group_view(item))
        {
            return Some((location.primary, false));
        }
        self.project
            .organization_state
            .as_ref()?
            .collection(location.primary)?;
        Some((location.primary, true))
    }

    pub(super) fn locked_group_view(&self, secondary: bool) -> Option<View> {
        let (id, collection) = self.group_view_lock_target(secondary)?;
        if collection {
            self.project
                .organization_state
                .as_ref()?
                .collection(id)?
                .locked_group_view
        } else {
            self.project.get(id)?.locked_group_view
        }
    }

    fn toggle_group_view_lock(&mut self, secondary: bool) {
        let Some((id, collection)) = self.group_view_lock_target(secondary) else {
            return;
        };
        let mode = if self.locked_group_view(secondary).is_none() {
            self.editor_mode(secondary)
        } else {
            None
        };
        if collection {
            if let Some(organization) = &mut self.project.organization_state
                && organization.set_collection_view_lock(id, mode) == Ok(true)
            {
                self.edited();
            }
        } else if let Some(item) = self.project.get_mut(id) {
            item.locked_group_view = mode;
            self.explicit_text_view[usize::from(secondary)] = None;
            self.edited();
        }
    }

    pub(super) fn group_view_lock_menu(&mut self, ui: &mut egui::Ui, secondary: bool) {
        let locked = self.locked_group_view(secondary).is_some();
        if ui
            .add_enabled(
                self.group_view_lock_target(secondary).is_some(),
                egui::Button::selectable(locked, "Lock Group View Mode"),
            )
            .clicked()
        {
            self.toggle_group_view_lock(secondary);
            ui.close();
        }
    }

    pub(super) fn single_item_view(&self, item: &Item, secondary: bool) -> View {
        let pane = usize::from(secondary);
        if matches!(self.selection_content[pane], Some(Content::Single(id)) if id == item.id) {
            return View::Document;
        }
        if self.item_can_lock_group_view(item)
            && let Some(view) = item.locked_group_view
        {
            return view;
        }
        if let Some((owner, view)) = self.explicit_text_view[pane]
            && owner == item.id
        {
            return view;
        }
        if item.kind != Kind::Text
            || (self.text_group_eligible(item) && !self.prefer_document_for_text_groups[pane])
        {
            self.preferred_group_view(secondary)
        } else {
            View::Document
        }
    }

    pub(super) fn leave_text_view_for(
        &mut self,
        target: Option<&pane_view::Location>,
        secondary: bool,
    ) {
        let previous = self.pane_location(secondary);
        let pane = usize::from(secondary);
        let Some((owner, view)) = self.explicit_text_view[pane].take() else {
            return;
        };
        if !matches!(view, View::Corkboard | View::Outline)
            || !previous
                .is_some_and(|location| location.primary == owner && location.selection.is_empty())
        {
            return;
        }
        if target.is_some_and(|location| {
            location.selection.len() > 1
                || self
                    .project
                    .get(location.primary)
                    .is_some_and(|item| item.kind != Kind::Text || self.text_group_eligible(item))
        }) {
            self.set_preferred_group_view(secondary, view);
        }
    }

    pub(super) fn editor_mode(&self, secondary: bool) -> Option<View> {
        if let Some(flat) = self.flat_selection(secondary) {
            return Some(flat.view);
        }
        let location = self.pane_location(secondary)?;
        if matches!(
            self.selection_content[usize::from(secondary)],
            Some(Content::Combined(_))
        ) {
            return Some(View::Scrivenings);
        }
        if let Some(mode) = self.collection_editor_mode(secondary) {
            return Some(mode);
        }
        if location.selection.len() > 1 && !self.is_collection(location.primary) {
            return Some(self.preferred_group_view(secondary));
        }
        self.project
            .get(location.primary)
            .map(|item| self.single_item_view(item, secondary))
    }

    pub(super) fn choose_editor_view(&mut self, secondary: bool, requested: View) {
        if let Some(Content::Compilable(selection) | Content::Flat(selection)) =
            &mut self.selection_content[usize::from(secondary)]
        {
            selection.view = requested;
            return;
        }
        let Some(location) = self.pane_location(secondary) else {
            return;
        };
        if self.choose_collection_editor_mode(secondary, requested) {
            return;
        }
        if matches!(
            self.selection_content[usize::from(secondary)],
            Some(Content::Combined(_))
        ) && secondary
        {
            return;
        }
        let current = self.editor_mode(secondary);
        if !matches!(
            self.selection_content[usize::from(secondary)],
            Some(Content::Ordinary(_))
        ) {
            self.selection_content[usize::from(secondary)] = None;
        }
        if let Some((id, false)) = self.group_view_lock_target(secondary)
            && self.locked_group_view(secondary).is_some()
        {
            if let Some(item) = self.project.get_mut(id)
                && item.locked_group_view != Some(requested)
            {
                item.locked_group_view = Some(requested);
                self.edited();
            }
            self.explicit_text_view[usize::from(secondary)] = None;
            self.set_preferred_group_view(secondary, requested);
            return;
        }
        let single = location.selection.is_empty();
        let item = self.project.get(location.primary);
        if let Some(item) = item.filter(|item| single && item.kind == Kind::Text) {
            let view = if current == Some(requested)
                || (requested == View::Scrivenings && item.children.is_empty())
            {
                View::Document
            } else {
                requested
            };
            let eligible = self.text_group_eligible(item);
            self.explicit_text_view[usize::from(secondary)] = Some((location.primary, view));
            if eligible {
                self.set_preferred_group_view(secondary, view);
            }
        } else if item.is_some() {
            self.explicit_text_view[usize::from(secondary)] =
                (single && requested == View::Document).then_some((location.primary, requested));
            self.set_preferred_group_view(secondary, requested);
        }
    }

    pub(super) fn choose_editor_view_tab(&mut self, secondary: bool, view: View) {
        let folder = self
            .pane_location(secondary)
            .filter(|location| location.selection.is_empty())
            .and_then(|location| self.project.get(location.primary))
            .filter(|item| item.kind == Kind::Folder);
        if self.flat_selection(secondary).is_none()
            && self.editor_mode(secondary) == Some(view)
            && view == View::Outline
            && self.locked_group_view(secondary).is_none()
            && let Some(folder) = folder
        {
            self.explicit_text_view[usize::from(secondary)] = Some((folder.id, View::Document));
        } else {
            self.choose_editor_view(secondary, view);
        }
    }

    pub(super) fn editor_view_menu(&mut self, ui: &mut egui::Ui) {
        let secondary = self.active_secondary;
        let mode = self.editor_mode(secondary);
        let locked = self.locked_group_view(secondary);
        for (view, title, shortcut) in COMMANDS
            .map(|(view, _, title, shortcut)| (view, title, shortcut))
            .into_iter()
            .chain(
                self.group_view_lock_target(secondary)
                    .is_some_and(|(_, collection)| !collection)
                    .then_some((View::Document, "Container Text", "")),
            )
        {
            if ui
                .add_enabled(
                    mode.is_some(),
                    egui::Button::selectable(
                        mode == Some(view),
                        view_label(title, locked == Some(view)),
                    )
                    .shortcut_text(shortcut),
                )
                .clicked()
            {
                self.choose_workspace_editor_view(secondary, view);
                ui.close();
            }
        }
    }

    pub(super) fn editor_view_shortcuts(&mut self, ui: &egui::Ui) {
        let secondary = self.active_secondary;
        if self.focus.is_some() || self.editor_mode(secondary).is_none() {
            return;
        }
        for (view, key, _, _) in COMMANDS {
            if script_view::consume_exact(ui, egui::Modifiers::COMMAND, key) {
                self.choose_workspace_editor_view(secondary, view);
            }
        }
        if self.opml_focused_editor == Some(secondary)
            && let Some(owner) = self.text_corkboard_owner(secondary)
            && script_view::consume_exact(ui, egui::Modifiers::COMMAND, egui::Key::N)
        {
            self.add_text_to_corkboard(owner, NewDocument::Inherit);
        }
    }

    pub(super) fn text_corkboard_owner(&self, secondary: bool) -> Option<Uuid> {
        let location = self.pane_location(secondary)?;
        let item = self.project.get(location.primary)?;
        (location.selection.is_empty()
            && item.kind == Kind::Text
            && self.single_item_view(item, secondary) == View::Corkboard)
            .then_some(item.id)
    }

    pub(super) fn add_text_to_corkboard(&mut self, owner: Uuid, mode: NewDocument) {
        if self
            .project
            .add_text_child_from_template(owner, "Untitled Text", mode)
            .is_some()
        {
            self.dismiss_project_search();
            self.edited();
        }
    }
}

#[cfg(test)]
mod tests;
