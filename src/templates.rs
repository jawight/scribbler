use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    interchange,
    project::{Item, Kind, Project, find, parent_of},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NewDocument {
    Inherit,
    Blank,
    Template(Uuid),
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub(crate) struct TemplateSettings {
    group: Option<Uuid>,
    defaults: BTreeMap<Uuid, Uuid>,
    shared: Option<PathBuf>,
}

impl TemplateSettings {
    pub(crate) fn remap(&mut self, old: &[Item], new: &[Item]) {
        fn collect_map(old: &[Item], new: &[Item], ids: &mut BTreeMap<Uuid, Uuid>) {
            for (old, new) in old.iter().zip(new) {
                ids.insert(old.id, new.id);
                collect_map(&old.children, &new.children, ids);
            }
        }

        let mut ids = BTreeMap::new();
        collect_map(old, new, &mut ids);
        self.group = self.group.and_then(|group| ids.get(&group).copied());
        self.defaults = std::mem::take(&mut self.defaults)
            .into_iter()
            .filter_map(|(container, template)| Some((*ids.get(&container)?, *ids.get(&template)?)))
            .collect();
    }
}

impl Project {
    pub fn template_group(&self) -> Option<Uuid> {
        let group = self.template_settings.as_ref()?.group?;
        self.is_template_group(group).then_some(group)
    }

    pub fn set_template_group(&mut self, group: Option<Uuid>) -> bool {
        if group.is_some_and(|group| !self.is_template_group(group)) {
            return false;
        }

        if let Some(group) = group {
            let settings = self.template_settings.get_or_insert_with(Default::default);
            if settings.group != Some(group) {
                settings.group = Some(group);
                settings.defaults.clear();
            }
        } else if let Some(settings) = &mut self.template_settings {
            settings.group = None;
            settings.defaults.clear();
        }
        true
    }

    pub fn document_templates(&self) -> Vec<&Item> {
        let Some(group) = self.template_group().and_then(|group| self.get(group)) else {
            return Vec::new();
        };

        fn collect<'a>(items: &'a [Item], output: &mut Vec<&'a Item>) {
            for item in items {
                output.push(item);
                collect(&item.children, output);
            }
        }

        let mut templates = Vec::new();
        collect(&group.children, &mut templates);
        templates
    }

    pub fn set_default_template(&mut self, container: Uuid, template: Option<Uuid>) -> bool {
        if !self.get(container).is_some_and(is_default_container) || self.in_trash(container) {
            return false;
        }
        if let Some(template) = template {
            if self.document_template(template).is_none() {
                return false;
            }
            self.template_settings
                .get_or_insert_with(Default::default)
                .defaults
                .insert(container, template);
        } else if let Some(settings) = &mut self.template_settings {
            settings.defaults.remove(&container);
        }
        true
    }

    /// Returns the valid assignment on this container, before inheritance.
    pub fn default_template(&self, container: Uuid) -> Option<Uuid> {
        let id = *self.template_settings.as_ref()?.defaults.get(&container)?;
        self.document_template(id).map(|item| item.id)
    }

    pub fn inherited_template(&self, container: Uuid) -> Option<Uuid> {
        if !self.get(container).is_some_and(is_default_container) || self.in_trash(container) {
            return None;
        }

        let mut ancestor = Some(container);
        while let Some(id) = ancestor {
            if let Some(template) = self.default_template(id) {
                return Some(template);
            }
            ancestor = parent_of(&self.items, id).map(|parent| parent.id);
        }
        None
    }

    /// Adds a document at the same destination and position as ordinary text creation.
    /// Calling `add_relative` with an imported item always preserves its contents.
    pub fn add_text_from_template(
        &mut self,
        selection: Option<Uuid>,
        blank_title: &str,
        mode: NewDocument,
    ) -> Option<Uuid> {
        let container = match selection {
            Some(id) if self.get(id)?.kind == Kind::Text => {
                parent_of(&self.items, id).map(|parent| parent.id)
            }
            Some(id) => Some(id),
            None => self
                .items
                .iter()
                .find(|item| item.kind == Kind::Draft)
                .map(|draft| draft.id),
        };
        let item = self.new_text_item(container, blank_title, mode)?;
        self.add_relative(item, selection)
    }

    pub fn add_text_child_from_template(
        &mut self,
        parent: Uuid,
        blank_title: &str,
        mode: NewDocument,
    ) -> Option<Uuid> {
        let item = self.new_text_item(Some(parent), blank_title, mode)?;
        let id = item.id;
        self.insert(item, parent, None).then_some(id)
    }

    fn new_text_item(
        &self,
        container: Option<Uuid>,
        blank_title: &str,
        mode: NewDocument,
    ) -> Option<Item> {
        let template = match mode {
            NewDocument::Blank => None,
            NewDocument::Template(id) => Some(self.document_template(id)?),
            NewDocument::Inherit => container
                .and_then(|id| self.inherited_template(id))
                .and_then(|id| self.document_template(id)),
        };
        Some(template.map_or_else(
            || Item::new(blank_title, Kind::Text),
            |template| {
                let mut copy = template.clone();
                copy.reidentify();
                detach_content(&mut copy);
                copy
            },
        ))
    }

    pub fn shared_template_source(&self) -> Option<&Path> {
        self.template_settings.as_ref()?.shared.as_deref()
    }

    pub fn set_shared_template_source(&mut self, source: Option<PathBuf>) -> io::Result<()> {
        if let Some(path) = source {
            let path = path.canonicalize()?;
            if !path.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Choose a template folder.",
                ));
            }
            self.template_settings
                .get_or_insert_with(Default::default)
                .shared = Some(path);
        } else if let Some(settings) = &mut self.template_settings {
            settings.shared = None;
        }
        Ok(())
    }

    pub fn shared_document_templates(&self) -> io::Result<Vec<PathBuf>> {
        let Some(folder) = self.shared_template_source() else {
            return Ok(Vec::new());
        };
        let mut paths = Vec::new();
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_file() && is_shared_text_template(&path) {
                paths.push(path);
            }
        }
        paths.sort();
        Ok(paths)
    }

    pub fn add_shared_document_template(
        &mut self,
        path: &Path,
        selection: Option<Uuid>,
    ) -> io::Result<Uuid> {
        if self
            .shared_template_source()
            .is_none_or(|folder| path.parent() != Some(folder))
            || !is_shared_text_template(path)
            || !fs::symlink_metadata(path)?.is_file()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Choose a text template from the shared folder.",
            ));
        }
        let item = interchange::import_file(path)?;
        self.add_relative(item, selection)
            .ok_or_else(|| io::Error::other("The template could not be inserted."))
    }

    fn is_template_group(&self, id: Uuid) -> bool {
        self.get(id).is_some_and(|item| item.kind == Kind::Folder) && !self.in_trash(id)
    }

    fn in_trash(&self, id: Uuid) -> bool {
        self.items
            .iter()
            .find(|item| item.kind == Kind::Trash)
            .is_some_and(|trash| find(std::slice::from_ref(trash), id).is_some())
    }

    fn document_template(&self, id: Uuid) -> Option<&Item> {
        let group = self.get(self.template_group()?)?;
        find(&group.children, id)
    }
}

fn is_default_container(item: &Item) -> bool {
    matches!(item.kind, Kind::Draft | Kind::Research | Kind::Folder)
}

fn is_shared_text_template(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["txt", "md", "markdown", "fountain", "csv", "tsv", "rtf"]
                .into_iter()
                .any(|supported| extension.eq_ignore_ascii_case(supported))
        })
}

fn detach_content(item: &mut Item) {
    item.text_snapshots.clear();
    if let Some(rich) = &mut item.rich_text {
        // Preserve formatting and content, while giving anchored objects independent IDs.
        let original = std::mem::take(rich);
        rich.append_at(0, original);
    }
    for child in &mut item.children {
        detach_content(child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rich_text::{FormatChange, RichText};

    fn fixture() -> (Project, Uuid, Uuid, Uuid) {
        let mut project = Project::new("Book");
        let draft = project.items[0].id;
        let research = project.items[1].id;
        let group = Item::new("Document Templates", Kind::Folder);
        let template_group = group.id;
        assert!(project.insert(group, research, None));

        let mut template = Item::new("Scene", Kind::Text);
        let template_id = template.id;
        template.text = "Scene prompt".into();
        template.binder_separator = true;
        template.notes = Some("Internal note".into());
        let mut rich = RichText::default();
        assert!(rich.apply(&template.text, 0..5, FormatChange::Bold(true)));
        let table = rich.insert_table(1, 1).unwrap();
        assert!(
            rich.table_mut(table)
                .unwrap()
                .set_cell(0, 0, "Independent cell")
        );
        template.rich_text = Some(rich);
        template
            .text_snapshots
            .push(template.snapshot("Draft history"));
        let mut child = Item::new("Supporting text", Kind::Text);
        child.text_snapshots.push(child.snapshot("Child history"));
        template.children.push(child);
        assert!(project.insert(template, template_group, None));

        let target = Item::new("Chapters", Kind::Folder);
        let target_id = target.id;
        assert!(project.insert(target, draft, None));
        assert!(project.set_template_group(Some(template_group)));
        assert!(project.set_default_template(draft, Some(template_id)));
        (project, draft, target_id, template_id)
    }

    #[test]
    fn inherited_template_is_persisted_and_copied_independently() {
        let (project, _, target, template) = fixture();
        let bytes = serde_json::to_vec(&project).unwrap();
        let mut reopened: Project = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(reopened.inherited_template(target), Some(template));
        let id = reopened
            .add_text_from_template(Some(target), "Untitled", NewDocument::Inherit)
            .unwrap();
        let copy = reopened.get(id).unwrap();
        let source = reopened.get(template).unwrap();
        assert_eq!(copy.text, "Scene prompt");
        assert_eq!(copy.title, "Scene");
        assert!(copy.binder_separator);
        assert_eq!(copy.notes.as_deref(), Some("Internal note"));
        assert!(copy.text_snapshots.is_empty());
        assert!(copy.children[0].text_snapshots.is_empty());
        assert_ne!(copy.id, source.id);
        assert_ne!(copy.children[0].id, source.children[0].id);
        let rich = copy.rich_text.as_ref().unwrap();
        assert!(rich.format_at(0).bold);
        assert_ne!(
            rich.tables()[0].id,
            source.rich_text.as_ref().unwrap().tables()[0].id
        );
        assert_eq!(rich.tables()[0].rows()[0][0], "Independent cell");

        reopened.get_mut(id).unwrap().text = "Edited copy".into();
        assert_eq!(reopened.get(template).unwrap().text, "Scene prompt");
        assert_eq!(reopened.get(target).unwrap().children[0].id, id);
        reopened.validate().unwrap();
    }

    #[test]
    fn blank_creation_and_import_bypass_defaults() {
        let (mut project, _, target, template) = fixture();
        let blank = project
            .add_text_from_template(Some(target), "Empty", NewDocument::Blank)
            .unwrap();
        assert_eq!(project.get(blank).unwrap().title, "Empty");
        assert!(project.get(blank).unwrap().text.is_empty());
        let mut imported = Item::new("Imported", Kind::Text);
        imported.text = "Original import".into();
        let source = project.add_relative(imported, Some(blank)).unwrap();
        assert_eq!(project.get(source).unwrap().text, "Original import");
        let copied = project
            .add_text_from_template(Some(source), "Untitled", NewDocument::Inherit)
            .unwrap();
        assert_eq!(project.get(copied).unwrap().text, "Scene prompt");
        assert_eq!(project.inherited_template(target), Some(template));
    }

    #[test]
    fn nearest_assignment_wins_and_remaps_when_copied_as_a_project() {
        let (mut project, draft, target, template) = fixture();
        let mut closer = Item::new("Alternative", Kind::Text);
        closer.text = "Local".into();
        let closer_id = closer.id;
        assert!(project.insert(closer, project.template_group().unwrap(), None));
        assert!(project.set_default_template(target, Some(closer_id)));
        assert_eq!(project.inherited_template(target), Some(closer_id));
        assert_eq!(project.inherited_template(draft), Some(template));

        let copy = Project::from_template("Independent project", &project);
        let cloned_target = copy.items[0].children[1].id;
        assert_ne!(copy.template_group(), project.template_group());
        assert_ne!(copy.inherited_template(cloned_target), Some(closer_id));
        assert_eq!(
            copy.get(copy.inherited_template(cloned_target).unwrap())
                .unwrap()
                .text,
            "Local"
        );

        assert!(project.trash(&[closer_id]));
        assert_eq!(project.inherited_template(target), Some(template));
        assert!(
            project
                .add_text_from_template(Some(target), "Untitled", NewDocument::Template(closer_id))
                .is_none()
        );
    }

    #[test]
    fn shared_text_template_is_discovered_and_explicitly_imported() {
        let folder =
            std::env::temp_dir().join(format!("scribbler-shared-template-{}", Uuid::new_v4()));
        fs::create_dir(&folder).unwrap();
        let path = folder.join("Theme.TXT");
        fs::write(&path, "Shared prompt").unwrap();
        fs::write(folder.join("Readme.pdf"), "Excluded").unwrap();

        let (mut project, _, target, _) = fixture();
        project
            .set_shared_template_source(Some(folder.clone()))
            .unwrap();
        let templates = project.shared_document_templates().unwrap();
        assert_eq!(templates, [path.canonicalize().unwrap()]);
        let id = project
            .add_shared_document_template(&templates[0], Some(target))
            .unwrap();
        assert_eq!(project.get(id).unwrap().text, "Shared prompt");
        assert!(
            project
                .add_shared_document_template(&folder.join("Readme.pdf"), Some(target))
                .is_err()
        );
        fs::remove_dir_all(folder).unwrap();
    }
}
