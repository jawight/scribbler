//! Houses real scene documents independently of the projected Timeline hierarchy.

use super::{Item, Kind, Project};
use uuid::Uuid;

impl Project {
    /// The storage root for Timeline-owned documents, created on first use.
    pub fn timeline_root(&self) -> Option<&Item> {
        self.items.iter().find(|item| item.kind == Kind::Timeline)
    }

    /// Adds a normal editable document outside Draft.
    pub fn create_timeline_document(&mut self, title: String, synopsis: String) -> Uuid {
        let mut document = Item::new(title, Kind::Text);
        document.synopsis = synopsis_value(synopsis);
        let id = document.id;
        let root = self.ensure_timeline_root();
        self.get_mut(root)
            .expect("Timeline root was ensured")
            .children
            .push(document);
        id
    }

    /// Looks up a live text document. Trashed documents retain their IDs and links.
    pub fn scene_document(&self, id: Uuid) -> Option<&Item> {
        self.get(id)
            .filter(|item| item.kind == Kind::Text && self.can_trash(&[id]))
    }

    /// Changes shared scene metadata without changing manuscript content.
    pub fn update_scene_document(&mut self, id: Uuid, title: String, synopsis: String) -> bool {
        if self.scene_document(id).is_none() || title.trim().is_empty() {
            return false;
        }
        let item = self.get_mut(id).expect("scene document was checked");
        let synopsis = synopsis_value(synopsis);
        if item.title != title {
            item.title = title;
            item.mark_modified();
        }
        if item.synopsis != synopsis {
            item.synopsis = synopsis;
            item.mark_synopsis_modified();
        }
        true
    }

    pub fn owns_timeline_document(&self, id: Uuid) -> bool {
        self.timeline_root()
            .is_some_and(|root| root.children.iter().any(|child| child.id == id))
    }

    /// Counts placements from every book and the series or standalone timeline.
    pub fn scene_document_placement_count(&self, id: Uuid) -> usize {
        self.planning_timelines()
            .flat_map(|(_, timeline)| timeline.scenes.iter())
            .filter(|scene| scene.manuscript == Some(id))
            .count()
    }

    /// Promotes a Timeline-owned document into the manuscript at the end of Draft.
    pub fn move_timeline_document_to_draft(&mut self, id: Uuid) -> bool {
        let Some(draft) = self.items.iter().find(|item| item.kind == Kind::Draft) else {
            return false;
        };
        self.owns_timeline_document(id) && self.file_items(&[id], draft.id)
    }

    /// Reverses a promotion while the document is still a direct Draft child.
    pub fn return_timeline_document_from_draft(&mut self, id: Uuid) -> bool {
        self.return_from_root(id, Kind::Draft)
    }

    /// Restores a trashed scene document without changing its identity or body.
    pub fn restore_timeline_document(&mut self, id: Uuid) -> bool {
        self.return_from_root(id, Kind::Trash)
    }

    fn return_from_root(&mut self, id: Uuid, source: Kind) -> bool {
        let source_contains_document = self.items.iter().any(|root| {
            root.kind == source
                && root
                    .children
                    .iter()
                    .any(|item| item.id == id && item.kind == Kind::Text)
        });
        if !source_contains_document {
            return false;
        }
        let timeline = self.ensure_timeline_root();
        self.file_items(&[id], timeline)
    }

    fn ensure_timeline_root(&mut self) -> Uuid {
        if let Some(root) = self.timeline_root() {
            return root.id;
        }
        let root = Item::new("Timeline", Kind::Timeline);
        let id = root.id;
        let index = self.items.iter().position(|item| item.kind == Kind::Trash);
        self.items.insert(index.unwrap_or(self.items.len()), root);
        id
    }
}

fn synopsis_value(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        compile::{CompileFormat, CompileSection, CompileSectionRole, CompileSettings},
        planning::{Book, DropPosition, Scene, Series, Timeline, Unit},
    };

    fn compile_draft(project: &Project) -> String {
        let draft = project
            .items
            .iter()
            .find(|item| item.kind == Kind::Draft)
            .unwrap();
        let sections: Vec<_> = draft
            .children
            .iter()
            .filter(|item| item.included && item.is_compile_document())
            .map(|item| CompileSection {
                item,
                role: CompileSectionRole::MainText,
            })
            .collect();
        let mut settings = CompileSettings::default();
        settings.format = CompileFormat::PlainText;
        settings
            .renderer(project, "Test")
            .render_sections(&sections)
            .concat()
    }

    fn place(timeline: &mut Timeline, document: Uuid) -> Uuid {
        let mut scene = Scene::new(timeline.units[0].id, timeline.plotlines[0].id);
        scene.title = "Scene".into();
        scene.manuscript = Some(document);
        let id = scene.id;
        timeline.scenes.push(scene);
        id
    }

    #[test]
    fn scene_documents_are_shared_without_changing_draft_order() {
        let mut project = Project::new("Book");
        let original = &mut project.items[0].children[0];
        let original_id = original.id;
        original.text = "Original prose".into();
        assert!(project.timeline_root().is_none());
        let original_compile = compile_draft(&project);

        let document = project.create_timeline_document("Scene draft".into(), "Plan".into());
        project.get_mut(document).unwrap().text = "Scene body".into();
        let mut series_timeline = Timeline::new();
        series_timeline.units.push(Unit::default());
        let placement = place(&mut series_timeline, document);
        let mut book = Book::new("One".into());
        let book_timeline = book.timeline.insert(Timeline::new());
        place(book_timeline, document);
        place(book_timeline, original_id);
        assert!(series_timeline.move_scene(
            placement,
            series_timeline.units[1].id,
            series_timeline.plotlines[0].id,
            DropPosition::End,
        ));
        project.timeline = Some(series_timeline);
        project.story_series = Some(Series {
            title: "Series".into(),
            books: vec![book],
            manuscript_book: None,
        });

        assert_eq!(project.scene_document_placement_count(document), 2);
        assert!(!project.owns_timeline_document(original_id));
        assert!(project.owns_timeline_document(document));
        assert_eq!(compile_draft(&project), original_compile);
        assert!(project.update_scene_document(
            document,
            "Shared title".into(),
            "Shared synopsis".into()
        ));
        let shared = project.scene_document(document).unwrap();
        assert_eq!(shared.title, "Shared title");
        assert_eq!(shared.synopsis.as_deref(), Some("Shared synopsis"));
        assert_eq!(shared.text, "Scene body");

        assert!(project.move_timeline_document_to_draft(document));
        assert!(!project.owns_timeline_document(document));
        assert_eq!(project.scene_document_placement_count(document), 2);
        let compiled = compile_draft(&project);
        assert!(compiled.find("Original prose").unwrap() < compiled.find("Scene body").unwrap());
        assert!(project.return_timeline_document_from_draft(document));
        assert_eq!(compile_draft(&project), original_compile);
    }

    #[test]
    fn trash_and_reopen_preserve_scene_document_for_restore() {
        let mut project = Project::new("Book");
        let id = project.create_timeline_document("Scene".into(), "Detail".into());
        project.get_mut(id).unwrap().text = "Words to preserve".into();
        let retained = project.create_timeline_document("Retained".into(), String::new());
        let root = project.timeline_root().unwrap().id;
        let mut timeline = Timeline::new();
        place(&mut timeline, id);
        place(&mut timeline, retained);
        project.timeline = Some(timeline);
        assert!(project.trash(&[id]));
        assert!(project.scene_document(id).is_none());
        assert_eq!(project.scene_document_placement_count(id), 1);
        let path =
            std::env::temp_dir().join(format!("scribbler-timeline-{}.scbr", Uuid::new_v4()));
        project.write_new_verified(&path).unwrap();
        let mut reopened = Project::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(reopened.scene_document(id).is_none());
        assert_eq!(reopened.timeline_root().unwrap().id, root);
        assert!(reopened.owns_timeline_document(retained));
        assert!(reopened.restore_timeline_document(id));
        assert!(reopened.owns_timeline_document(id));
        assert_eq!(
            reopened.scene_document(id).unwrap().text,
            "Words to preserve"
        );
        assert!(!reopened.restore_timeline_document(id));
    }
}
