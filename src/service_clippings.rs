use std::{cell::RefCell, collections::VecDeque};

use eframe::egui;
use objc2::{MainThreadMarker, class, define_class, msg_send, rc::Retained, runtime::AnyObject};
use objc2_foundation::{NSObject, NSString};
use scribbler::{
    project::{Item, Kind},
    rich_text::{FormatChange, RichText},
};
use uuid::Uuid;

use super::Workspace;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Create,
    Text,
    Notes,
}

struct Selection {
    text: String,
    rich: Option<RichText>,
    formatted: bool,
}

struct Request {
    action: Action,
    selection: Selection,
}

pub(super) struct Prompt {
    request: Request,
    project: Uuid,
    target: Option<Uuid>,
    title: String,
    fallback: bool,
}

thread_local! {
    static PROVIDER: RefCell<Option<Retained<Provider>>> = const { RefCell::new(None) };
    static REQUESTS: RefCell<VecDeque<Result<Request, &'static str>>> = const { RefCell::new(VecDeque::new()) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = objc2::MainThreadOnly]
    struct Provider;

    impl Provider {
        #[unsafe(method(captureSelection:userData:error:))]
        fn capture(
            &self,
            pasteboard: &AnyObject,
            user_data: Option<&NSString>,
            _error: *mut *mut NSString,
        ) {
            let result = user_data
                .ok_or("Missing clipping service action.")
                .and_then(|command| decode(pasteboard, &command.to_string()));
            REQUESTS.with_borrow_mut(|queue| queue.push_back(result));
            super::project_open::request_repaint();
        }
    }
);

pub(super) fn register() {
    let mtm = MainThreadMarker::new().expect("Services are registered on the main thread");
    // SAFETY: AppKit is initialized, and the native provider remains retained
    // for the lifetime of the main thread's application run loop.
    unsafe {
        let provider: Retained<Provider> = msg_send![mtm.alloc::<Provider>(), init];
        let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![&*app, setServicesProvider: &*provider];
        PROVIDER.set(Some(provider));
    }
}

fn decode(pasteboard: &AnyObject, command: &str) -> Result<Request, &'static str> {
    let (action, format) = command
        .split_once(':')
        .ok_or("Unknown clipping service action.")?;
    let action = match action {
        "create" => Action::Create,
        "append" => Action::Text,
        "notes" => Action::Notes,
        _ => return Err("Unknown clipping service action."),
    };
    let formatted = format == "formatted";

    // SAFETY: AppKit provides the service pasteboard. Native clipboard objects
    // remain retained while their contents are read.
    let selection = unsafe {
        let rich_type = NSString::from_str("public.rtf");
        let rich_data: Option<Retained<AnyObject>> = if formatted && action != Action::Notes {
            msg_send![pasteboard, dataForType: &*rich_type]
        } else {
            None
        };
        let rich_text = rich_data.as_ref().and_then(|data| {
            let size: usize = msg_send![&**data, length];
            let bytes: *const u8 = msg_send![&**data, bytes];
            if size == 0 || bytes.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(bytes, size);
            scribbler::interchange::decode_rtf_text(bytes).ok()
        });
        let (text, rich) = if let Some(rich_text) = rich_text {
            rich_text
        } else {
            let text_type = NSString::from_str("public.utf8-plain-text");
            let text: Option<Retained<NSString>> =
                msg_send![pasteboard, stringForType: &*text_type];
            (
                text.ok_or("The service did not receive usable selected text.")?
                    .to_string(),
                None,
            )
        };
        Selection {
            text,
            rich,
            formatted,
        }
    };
    if selection.text.trim().is_empty() {
        return Err("The service did not receive usable selected text.");
    }
    Ok(Request { action, selection })
}

impl Workspace {
    pub(super) fn service_clippings(&mut self, ctx: &egui::Context) {
        if self.pending.is_some()
            || self.problem.is_some()
            || self.upgrade.is_some()
            || self.incoming_handoff.is_some()
            || self.page_setup.is_some()
            || self.clipping.is_some()
            || self.compile_selection.is_some()
            || self.show_preferences
        {
            return;
        }
        if self.service_clipping.is_none() {
            let Some(request) = REQUESTS.with_borrow_mut(VecDeque::pop_front) else {
                return;
            };
            if self.preferences.raise_clipping_window {
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            let request = match request {
                Ok(request) => request,
                Err(error) => {
                    self.problem = Some(error.into());
                    return;
                }
            };
            if self.startup {
                self.problem = Some("Open a project before using a clipping service.".into());
                return;
            }
            let target = if self.active_secondary {
                self.secondary.or(self.selected)
            } else {
                self.selected
            };
            let fallback =
                request.action == Action::Text && self.service_body_target(target).is_none();
            self.service_clipping = Some(Prompt {
                request,
                project: self.project.id,
                target,
                title: String::new(),
                fallback,
            });
        }
        let Some(mut prompt) = self.service_clipping.take() else {
            return;
        };
        if self.project.id != prompt.project {
            self.problem = Some("The target project closed before the clipping was added.".into());
            return;
        }
        if self.preferences.prompt_clipping_title || prompt.fallback {
            let mut open = true;
            let mut submit = false;
            let mut cancel = false;
            egui::Window::new("Capture Selected Text")
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    if prompt.fallback {
                        ui.label("The active document cannot accept body text. Create a clipping instead.");
                    }
                    if self.preferences.prompt_clipping_title {
                        ui.add(egui::TextEdit::singleline(&mut prompt.title).hint_text("Optional title"));
                    }
                    ui.horizontal(|ui| {
                        submit = ui.button(if prompt.request.action == Action::Create || prompt.fallback {
                            "Create Clipping"
                        } else {
                            "Append Selection"
                        }).clicked();
                        cancel = ui.button("Cancel").clicked();
                    });
                });
            if !open || cancel {
                ctx.request_repaint();
                return;
            }
            if !submit {
                self.service_clipping = Some(prompt);
                return;
            }
        }
        let action = if prompt.fallback {
            Action::Create
        } else {
            prompt.request.action
        };
        if let Err(error) = self.apply_service_clipping(
            action,
            prompt.target,
            &prompt.title,
            prompt.request.selection,
        ) {
            self.problem = Some(error.into());
        }
        ctx.request_repaint();
    }

    fn service_body_target(&self, target: Option<Uuid>) -> Option<Uuid> {
        target.filter(|id| {
            self.project.get(*id).is_some_and(|item| {
                item.kind == Kind::Text
                    && item.external_media.is_none()
                    && (item.attachments.is_empty() || !item.text.is_empty())
            })
        })
    }

    fn apply_service_clipping(
        &mut self,
        action: Action,
        target: Option<Uuid>,
        title: &str,
        selection: Selection,
    ) -> Result<(), &'static str> {
        let title = title.trim();
        match action {
            Action::Create => {
                let research = self
                    .project
                    .items
                    .iter()
                    .find(|item| item.kind == Kind::Research)
                    .ok_or("This project has no Research folder.")?;
                let mut item = Item::new(
                    if title.is_empty() {
                        dated_clipping_title()
                    } else {
                        title.to_owned()
                    },
                    Kind::Text,
                );
                item.included = false;
                item.text = selection.text;
                item.rich_text = selection.rich;
                if let Some(folder) = research
                    .children
                    .iter()
                    .find(|child| child.kind == Kind::Folder && child.title == "Clippings")
                {
                    if !self.project.insert(item, folder.id, None) {
                        return Err("The clipping could not be added.");
                    }
                } else {
                    let mut folder = Item::new("Clippings", Kind::Folder);
                    folder.included = false;
                    folder.children.push(item);
                    if !self.project.insert(folder, research.id, None) {
                        return Err("The Clippings folder could not be added.");
                    }
                }
            }
            Action::Notes => {
                let item = target
                    .and_then(|id| self.project.get_mut(id))
                    .ok_or("Select a document in the active editor before appending to notes.")?;
                let notes = item.notes.get_or_insert_with(String::new);
                append_separator(notes, title);
                notes.push_str(&selection.text);
            }
            Action::Text => {
                let Some(id) = self.service_body_target(target) else {
                    return Err("The selected document cannot accept body text.");
                };
                let in_writing = self.project.items.iter().any(|root| {
                    root.kind == Kind::Draft
                        && super::walk(&root.children)
                            .into_iter()
                            .any(|child| child.id == id)
                });
                let format = self.project.script_format.clone().unwrap_or_default();
                let mut progress = self.project.targets.take();
                let Some(item) = self.project.get_mut(id) else {
                    self.project.targets = progress;
                    return Err("The selected document cannot accept body text.");
                };
                let old = item.text.clone();
                let heading = append_separator(&mut item.text, title);
                let offset = item.text.len();
                item.text.push_str(&selection.text);
                if let Some(rich) = &mut item.rich_text {
                    rich.reconcile_edit(&old, old.len()..old.len(), &item.text[old.len()..]);
                    rich.apply(
                        &item.text,
                        old.len()..item.text.len(),
                        FormatChange::Set(Default::default()),
                    );
                }
                if let Some(rich) = selection.rich {
                    let target = item.rich_text.get_or_insert_with(Default::default);
                    for span in rich.spans() {
                        target.apply(
                            &item.text,
                            offset + span.range.start..offset + span.range.end,
                            FormatChange::Set(span.format),
                        );
                    }
                }
                if selection.formatted && !heading.is_empty() {
                    item.rich_text.get_or_insert_with(Default::default).apply(
                        &item.text,
                        heading,
                        FormatChange::Bold(true),
                    );
                }
                if let Some(script) = &mut item.script {
                    script.reconcile(&old, &item.text, false, &format);
                }
                if in_writing {
                    let previous = scribbler::progress::Document {
                        id,
                        text: &old,
                        is_in_writing: true,
                        included: item.included,
                    };
                    let updated = scribbler::progress::Document {
                        text: &item.text,
                        ..previous
                    };
                    progress
                        .get_or_insert_with(Default::default)
                        .record_edit(&previous, &updated);
                }
                self.project.targets = progress;
            }
        }
        self.edited();
        Ok(())
    }
}

fn append_separator(destination: &mut String, title: &str) -> std::ops::Range<usize> {
    if !destination.is_empty() {
        destination.push_str("\n\n");
    }
    let start = destination.len();
    if !title.is_empty() {
        destination.push_str(title);
        destination.push('\n');
    }
    start..start + title.len()
}

fn dated_clipping_title() -> String {
    std::process::Command::new("/bin/date")
        .arg("+Clipping %Y-%m-%d %H:%M")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map_or_else(|| "Clipping".into(), |title| title.trim().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> Selection {
        Selection {
            text: text.into(),
            rich: None,
            formatted: false,
        }
    }

    #[test]
    fn startup_help_clippings_a04_reuses_the_folder_after_reopen() {
        let mut workspace = Workspace::blank();
        workspace
            .apply_service_clipping(
                Action::Create,
                None,
                "First title",
                plain("A first selection"),
            )
            .unwrap();
        let folder_id = workspace.project.items[1].children[0].id;
        let path =
            std::env::temp_dir().join(format!("scribbler-clippings-{}.scbr", Uuid::new_v4()));
        workspace.project.write_new(&path).unwrap();
        workspace.project = scribbler::project::Project::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        workspace
            .apply_service_clipping(Action::Create, None, "Second title", plain("Another 🔖"))
            .unwrap();
        let folders = &workspace.project.items[1].children;
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].id, folder_id);
        assert_eq!(folders[0].title, "Clippings");
        let clips = &folders[0].children;
        assert_eq!(clips.len(), 2);
        assert_eq!(
            (&*clips[0].title, &*clips[0].text),
            ("First title", "A first selection")
        );
        assert_eq!(
            (&*clips[1].title, &*clips[1].text),
            ("Second title", "Another 🔖")
        );
    }

    #[test]
    fn startup_help_clippings_a05_routes_queued_notes_to_the_active_split() {
        let mut workspace = Workspace::blank();
        let primary = workspace.selected.unwrap();
        let second = workspace
            .project
            .add_relative(Item::new("Other", Kind::Text), Some(primary))
            .unwrap();
        workspace.secondary = Some(second);
        workspace.active_secondary = true;
        workspace.preferences.prompt_clipping_title = false;
        workspace.preferences.raise_clipping_window = false;
        workspace.project.get_mut(primary).unwrap().notes = Some("Primary note".into());
        workspace.project.get_mut(second).unwrap().notes = Some("Second note".into());
        REQUESTS.with_borrow_mut(|queue| {
            queue.push_back(Ok(Request {
                action: Action::Notes,
                selection: plain("Selection from another app"),
            }))
        });
        workspace.service_clippings(&egui::Context::default());
        assert_eq!(
            workspace.project.get(primary).unwrap().notes.as_deref(),
            Some("Primary note")
        );
        assert_eq!(
            workspace.project.get(second).unwrap().notes.as_deref(),
            Some("Second note\n\nSelection from another app")
        );
        assert!(workspace.dirty());
    }
}
