use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    ffi::{CStr, OsStr},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
};

use super::{
    Action, CLOSE_AND_RESET_LABEL, SAVE_AND_REBUILD_SEARCH_LABEL, ToolbarSection,
    adjacent_navigation::NavigationCommand,
    backup_view::BackupCommand,
    favorite_projects::{self, Favorites},
};
use crate::ui_language::tr;
use objc2::{
    MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool, ProtocolObject, Sel},
    sel,
};
use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSMenu, NSMenuDelegate, NSMenuItem};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSNotificationCenter, NSObject,
    NSObjectProtocol, NSString,
};

const CORE_EVENT: u32 = u32::from_be_bytes(*b"aevt");
const QUIT_APPLICATION: u32 = u32::from_be_bytes(*b"quit");
const OPEN_DOCUMENTS: u32 = u32::from_be_bytes(*b"odoc");
const INTERNET_EVENT: u32 = u32::from_be_bytes(*b"GURL");
const GET_URL: u32 = u32::from_be_bytes(*b"GURL");
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

thread_local! {
    static QUIT_REQUESTED: Cell<bool> = const { Cell::new(false) };
    static CLOSE_ALL_REQUESTED: Cell<bool> = const { Cell::new(false) };
    static PATHS: RefCell<VecDeque<PathBuf>> = const { RefCell::new(VecDeque::new()) };
    static PROOFS: RefCell<VecDeque<scribbler::pdf_proof::Destination>> = const { RefCell::new(VecDeque::new()) };
    static REPAINT: RefCell<Option<eframe::egui::Context>> = const { RefCell::new(None) };
    static MENU_COMMANDS: RefCell<VecDeque<MenuCommand>> = const { RefCell::new(VecDeque::new()) };
    static FAVORITE_PATHS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    static TOOLBAR_MENUS_INSTALLED: Cell<bool> = const { Cell::new(false) };
    static TOOLBAR_COMMAND: Cell<Option<(isize, ToolbarCommand)>> = const { Cell::new(None) };
    static PLAN_HISTORY: RefCell<HashMap<isize, [bool; 2]>> = RefCell::new(HashMap::new());
    static NAVIGATION: RefCell<HashMap<isize, [bool; 4]>> = RefCell::new(HashMap::new());
}

#[derive(Clone, Copy)]
pub(super) enum ToolbarCommand {
    Section(ToolbarSection),
    Save,
    SaveAndRebuildSearch,
    CloseProject,
    CloseProjectAndResetDisplay,
    Backup(BackupCommand),
    Compile,
    ExportComments,
    Find,
    Navigation(NavigationCommand),
    PlanHistory { redo: bool },
    Snapshots,
    PlayPause,
    Binder,
    Details,
    ScratchPad,
    Targets,
    Manual,
    Tutorial,
    Citations,
    Organize,
}

const TOOLBAR_ACTIONS: &[(ToolbarSection, &str, ToolbarCommand)] = &[
    (ToolbarSection::Project, "Save", ToolbarCommand::Save),
    (
        ToolbarSection::Project,
        super::comment_export_view::LABEL,
        ToolbarCommand::ExportComments,
    ),
    (
        ToolbarSection::Project,
        SAVE_AND_REBUILD_SEARCH_LABEL,
        ToolbarCommand::SaveAndRebuildSearch,
    ),
    (
        ToolbarSection::Project,
        "Compile Manuscript…",
        ToolbarCommand::Compile,
    ),
    (
        ToolbarSection::Project,
        "Close Project",
        ToolbarCommand::CloseProject,
    ),
    (
        ToolbarSection::Project,
        CLOSE_AND_RESET_LABEL,
        ToolbarCommand::CloseProjectAndResetDisplay,
    ),
    (
        ToolbarSection::Documents,
        "Organize Project…",
        ToolbarCommand::Organize,
    ),
    (
        ToolbarSection::Writing,
        "Citations…",
        ToolbarCommand::Citations,
    ),
    (
        ToolbarSection::Help,
        "Interactive Tutorial…",
        ToolbarCommand::Tutorial,
    ),
    (
        ToolbarSection::Edit,
        super::planning_view::PLAN_UNDO_LABEL,
        ToolbarCommand::PlanHistory { redo: false },
    ),
    (
        ToolbarSection::Edit,
        super::planning_view::PLAN_REDO_LABEL,
        ToolbarCommand::PlanHistory { redo: true },
    ),
    (ToolbarSection::Edit, "Find…", ToolbarCommand::Find),
    (
        ToolbarSection::Documents,
        "Snapshots Manager…",
        ToolbarCommand::Snapshots,
    ),
    (
        ToolbarSection::Playback,
        "Play / Pause",
        ToolbarCommand::PlayPause,
    ),
    (
        ToolbarSection::View,
        "Show or Hide Binder",
        ToolbarCommand::Binder,
    ),
    (
        ToolbarSection::View,
        "Show or Hide Details",
        ToolbarCommand::Details,
    ),
    (
        ToolbarSection::Window,
        "Scratch Pad",
        ToolbarCommand::ScratchPad,
    ),
    (
        ToolbarSection::Writing,
        "Writing Targets…",
        ToolbarCommand::Targets,
    ),
    (
        ToolbarSection::Help,
        "Scribbler Manual",
        ToolbarCommand::Manual,
    ),
    (
        ToolbarSection::Edit,
        NavigationCommand::Back.label(),
        ToolbarCommand::Navigation(NavigationCommand::Back),
    ),
    (
        ToolbarSection::Edit,
        NavigationCommand::Forward.label(),
        ToolbarCommand::Navigation(NavigationCommand::Forward),
    ),
    (
        ToolbarSection::Edit,
        NavigationCommand::PreviousDocument.label(),
        ToolbarCommand::Navigation(NavigationCommand::PreviousDocument),
    ),
    (
        ToolbarSection::Edit,
        NavigationCommand::NextDocument.label(),
        ToolbarCommand::Navigation(NavigationCommand::NextDocument),
    ),
];

const SECTION_TAG_START: usize = TOOLBAR_ACTIONS.len() + BackupCommand::ALL.len();

pub(super) fn toolbar_menus_installed() -> bool {
    TOOLBAR_MENUS_INSTALLED.get()
}

pub(super) fn publish_plan_history(ctx: &eframe::egui::Context, actions: Option<[bool; 2]>) {
    let Some(window) = eframe::macos_window_number(ctx) else {
        return;
    };
    PLAN_HISTORY.with_borrow_mut(|states| {
        if let Some(actions) = actions {
            states.insert(window, actions);
        } else {
            states.remove(&window);
        }
    });
}

pub(super) fn publish_navigation(ctx: &eframe::egui::Context, actions: Option<[bool; 4]>) {
    let Some(window) = eframe::macos_window_number(ctx) else {
        return;
    };
    NAVIGATION.with_borrow_mut(|states| {
        if let Some(actions) = actions {
            states.insert(window, actions);
        } else {
            states.remove(&window);
        }
    });
}

fn toolbar_action(item: &NSMenuItem) -> Option<ToolbarCommand> {
    if item.action() != Some(sel!(runScribblerToolbarCommand:)) {
        return None;
    }
    Some(TOOLBAR_ACTIONS.get(usize::try_from(item.tag()).ok()?)?.2)
}

fn plan_history_action(item: &NSMenuItem) -> Option<bool> {
    match toolbar_action(item)? {
        ToolbarCommand::PlanHistory { redo } => Some(redo),
        _ => None,
    }
}

pub(super) fn take_toolbar_command(ctx: &eframe::egui::Context) -> Option<ToolbarCommand> {
    let number = eframe::macos_window_number(ctx)?;
    let (target, command) = TOOLBAR_COMMAND.get()?;
    if target == number {
        TOOLBAR_COMMAND.set(None);
        Some(command)
    } else {
        None
    }
}

pub(super) fn take_toolbar_save(ctx: &eframe::egui::Context) -> Option<bool> {
    let number = eframe::macos_window_number(ctx)?;
    let (target, command) = TOOLBAR_COMMAND.get()?;
    if target != number {
        return None;
    }
    let rebuild_search = match command {
        ToolbarCommand::Save => false,
        ToolbarCommand::SaveAndRebuildSearch => true,
        _ => return None,
    };
    TOOLBAR_COMMAND.set(None);
    Some(rebuild_search)
}

pub(super) fn take_toolbar_close(ctx: &eframe::egui::Context) -> Option<Action> {
    let number = eframe::macos_window_number(ctx)?;
    let (target, command) = TOOLBAR_COMMAND.get()?;
    if target != number {
        return None;
    }
    let action = match command {
        ToolbarCommand::CloseProject => Action::CloseProject,
        ToolbarCommand::CloseProjectAndResetDisplay => Action::CloseProjectAndResetDisplay,
        _ => return None,
    };
    TOOLBAR_COMMAND.set(None);
    Some(action)
}

pub(super) enum MenuCommand {
    Settings,
    NewProject,
    OpenProject,
    OpenFavorite(PathBuf),
    ToggleFavorite(PathBuf),
    ClearFavorites(Option<PathBuf>),
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = objc2::MainThreadOnly]
    pub(super) struct OpenDocuments;

    unsafe impl NSObjectProtocol for OpenDocuments {}

    unsafe impl NSMenuDelegate for OpenDocuments {
        #[allow(non_snake_case)]
        #[unsafe(method(menuNeedsUpdate:))]
        fn menuNeedsUpdate(&self, menu: &NSMenu) {
            let items = menu.itemArray();
            if items.iter().any(|item| plan_history_action(&item).is_some()) {
                let state = self.active_plan_history();
                for item in items.iter().filter(|item| plan_history_action(item).is_some()) {
                    item.setHidden(state.is_none());
                }
            } else {
                self.refresh_favorites(menu);
            }
        }
    }

    impl OpenDocuments {
        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &NSMenuItem) -> Bool {
            if let Some(ToolbarCommand::Navigation(command)) = toolbar_action(item) {
                return NSApplication::sharedApplication(self.mtm())
                    .keyWindow()
                    .is_some_and(|window| {
                        NAVIGATION.with_borrow(|states| {
                            states
                                .get(&window.windowNumber())
                                .is_some_and(|actions| actions[command as usize])
                        })
                    })
                    .into();
            }
            if let Some(redo) = plan_history_action(item) {
                return self
                    .active_plan_history()
                    .is_some_and(|actions| actions[usize::from(redo)])
                    .into();
            }
            if item.action() != Some(sel!(toggleScribblerFavorite:)) {
                return Bool::YES;
            }
            let active = self.active_favorite_project();
            let pinned = active.as_ref().is_some_and(|path| {
                favorite_projects::storage()
                    .and_then(|storage| Favorites::read(&storage))
                    .is_ok_and(|favorites| favorites.contains(path))
            });
            let title = if pinned { favorite_projects::REMOVE } else { favorite_projects::ADD };
            item.setTitle(&NSString::from_str(tr(title)));
            active.is_some().into()
        }

        #[unsafe(method(toggleScribblerFavorite:))]
        fn toggle_favorite(&self, _sender: &NSMenuItem) {
            if let Some(active) = self.active_favorite_project() {
                queue_menu_command(MenuCommand::ToggleFavorite(active));
            }
        }

        #[unsafe(method(openScribblerFavorite:))]
        fn open_favorite(&self, sender: &NSMenuItem) {
            if let Ok(index) = usize::try_from(sender.tag())
                && let Some(path) = FAVORITE_PATHS.with_borrow(|paths| paths.get(index).cloned())
            {
                queue_menu_command(MenuCommand::OpenFavorite(path));
            }
        }

        #[unsafe(method(clearScribblerFavorites:))]
        fn clear_favorites(&self, _sender: &NSMenuItem) {
            queue_menu_command(MenuCommand::ClearFavorites(self.active_favorite_project()));
        }

        #[unsafe(method(runScribblerToolbarCommand:))]
        fn run_toolbar_command(&self, sender: &NSMenuItem) {
            let Ok(tag) = usize::try_from(sender.tag()) else { return };
            let command = if let Some((_, _, command)) = TOOLBAR_ACTIONS.get(tag) {
                *command
            } else if let Some(backup) = BackupCommand::ALL.get(tag - TOOLBAR_ACTIONS.len()) {
                ToolbarCommand::Backup(*backup)
            } else if let Some(section) = ToolbarSection::ALL.get(tag - SECTION_TAG_START) {
                ToolbarCommand::Section(*section)
            } else {
                return;
            };
            let app = NSApplication::sharedApplication(self.mtm());
            if let Some(window) = app.keyWindow() {
                TOOLBAR_COMMAND.set(Some((window.windowNumber(), command)));
                REPAINT.with_borrow(|repaint| {
                    if let Some(ctx) = repaint {
                        ctx.request_repaint_of(eframe::egui::ViewportId::ROOT);
                    }
                });
            }
        }

        #[unsafe(method(openScribblerSettings:))]
        fn open_settings(&self, _sender: &AnyObject) {
            queue_menu_command(MenuCommand::Settings);
        }

        #[unsafe(method(newScribblerProject:))]
        fn new_project(&self, _sender: &AnyObject) {
            queue_menu_command(MenuCommand::NewProject);
        }

        #[unsafe(method(openScribblerProject:))]
        fn open_project(&self, _sender: &AnyObject) {
            queue_menu_command(MenuCommand::OpenProject);
        }

        #[unsafe(method(closeAllScribblerProjects:))]
        fn close_all_projects(&self, _sender: &AnyObject) {
            CLOSE_ALL_REQUESTED.set(true);
            request_repaint();
        }

        #[unsafe(method(requestGuardedQuit:))]
        fn request_quit(&self, _sender: &AnyObject) {
            queue_quit();
        }

        #[unsafe(method(receiveQuitApplication:withReply:))]
        fn receive_quit(&self, _event: &NSAppleEventDescriptor, _reply: Option<&NSAppleEventDescriptor>) {
            // Apple Events can arrive while an open or save panel runs a nested
            // AppKit event loop. Let the workspace handle Quit after that loop returns.
            queue_quit();
        }

        #[unsafe(method(installOpenDocuments:))]
        fn register(&self, _notification: &NSNotification) {
            super::service_clippings::register();
            let manager = NSAppleEventManager::sharedAppleEventManager();
            // SAFETY: The selector matches the native Apple Event callback signature.
            unsafe {
                let _: () = msg_send![
                    &*manager, setEventHandler: self,
                    andSelector: sel!(receiveQuitApplication:withReply:),
                    forEventClass: CORE_EVENT,
                    andEventID: QUIT_APPLICATION
                ];
                let _: () = msg_send![
                    &*manager, setEventHandler: self,
                    andSelector: sel!(receiveOpenDocuments:withReply:),
                    forEventClass: CORE_EVENT,
                    andEventID: OPEN_DOCUMENTS
                ];
                let _: () = msg_send![
                    &*manager, setEventHandler: self,
                    andSelector: sel!(receiveProofURL:withReply:),
                    forEventClass: INTERNET_EVENT,
                    andEventID: GET_URL
                ];
                let _: () = msg_send![
                    &*manager, setEventHandler: self,
                    andSelector: sel!(replyWithActiveProjectTitle:withReply:),
                    forEventClass: super::project_automation::SUITE,
                    andEventID: super::project_automation::PROJECT_TITLE
                ];
            }
        }

        #[unsafe(method(replyWithActiveProjectTitle:withReply:))]
        fn reply_with_title(
            &self,
            _event: &NSAppleEventDescriptor,
            reply: Option<&NSAppleEventDescriptor>,
        ) {
            if let Some(reply) = reply {
                super::project_automation::reply(reply);
            }
        }

        #[unsafe(method(receiveProofURL:withReply:))]
        fn receive_proof(&self, event: &NSAppleEventDescriptor, _reply: Option<&NSAppleEventDescriptor>) {
            // SAFETY: The direct parameter is an optional Apple Event descriptor.
            let direct: Option<Retained<NSAppleEventDescriptor>> =
                unsafe { msg_send![event, paramDescriptorForKeyword: DIRECT_OBJECT] };
            if let Some(address) = direct.and_then(|descriptor| descriptor.stringValue())
                && let Some(destination) = scribbler::pdf_proof::Destination::parse(&address.to_string())
            {
                PROOFS.with_borrow_mut(|pending| pending.push_back(destination));
                request_repaint();
            }
        }

        #[unsafe(method(receiveOpenDocuments:withReply:))]
        fn receive(&self, event: &NSAppleEventDescriptor, _reply: Option<&NSAppleEventDescriptor>) {
            // SAFETY: The keyword is a four-byte AEKeyword and the selector returns
            // an optional descriptor for this event.
            let list: Option<Retained<NSAppleEventDescriptor>> =
                unsafe { msg_send![event, paramDescriptorForKeyword: DIRECT_OBJECT] };
            let Some(list) = list else {
                return;
            };
            for index in 1..=list.numberOfItems() {
                let Some(url) = list.descriptorAtIndex(index).and_then(|item| item.fileURLValue()) else {
                    continue;
                };
                if url.isFileURL() {
                    // SAFETY: NSURL returns a NUL-terminated file system path for a file URL.
                    let bytes = unsafe { CStr::from_ptr(url.fileSystemRepresentation().as_ptr()) };
                    let path = PathBuf::from(OsStr::from_bytes(bytes.to_bytes()));
                    if super::is_openable_project(&path) {
                        PATHS.with_borrow_mut(|paths| paths.push_back(path));
                    }
                }
            }
            request_repaint();
        }
    }
);

pub(super) fn install() -> Retained<OpenDocuments> {
    let mtm = MainThreadMarker::new().expect("project events are installed on the main thread");
    let target: Retained<OpenDocuments> = unsafe { msg_send![mtm.alloc::<OpenDocuments>(), init] };
    let notifications = NSNotificationCenter::defaultCenter();
    let will_launch = NSString::from_str("NSApplicationWillFinishLaunchingNotification");
    // SAFETY: The selector accepts one notification argument. main retains the
    // observer while the event loop is running.
    unsafe {
        notifications.addObserver_selector_name_object(
            &target,
            sel!(installOpenDocuments:),
            Some(&will_launch),
            None,
        );
    }
    target
}

pub(super) fn take_path() -> Option<PathBuf> {
    let (path, more) = PATHS.with_borrow_mut(|paths| (paths.pop_front(), !paths.is_empty()));
    if more {
        request_repaint();
    }
    path
}

pub(super) fn take_proof() -> Option<scribbler::pdf_proof::Destination> {
    let (proof, more) = PROOFS.with_borrow_mut(|queue| (queue.pop_front(), !queue.is_empty()));
    if more {
        request_repaint();
    }
    proof
}

pub(super) fn set_repaint_context(context: eframe::egui::Context) {
    REPAINT.set(Some(context));
}

fn queue_menu_command(command: MenuCommand) {
    MENU_COMMANDS.with_borrow_mut(|commands| commands.push_back(command));
    request_repaint();
}

pub(super) fn take_menu_command() -> Option<MenuCommand> {
    let (command, more) =
        MENU_COMMANDS.with_borrow_mut(|commands| (commands.pop_front(), !commands.is_empty()));
    if more {
        request_repaint();
    }
    command
}

pub(super) fn request_repaint() {
    REPAINT.with_borrow(|repaint| {
        if let Some(context) = repaint {
            context.request_repaint();
        }
    });
}

impl OpenDocuments {
    fn active_plan_history(&self) -> Option<[bool; 2]> {
        let window = NSApplication::sharedApplication(self.mtm()).keyWindow()?;
        PLAN_HISTORY.with_borrow(|states| states.get(&window.windowNumber()).copied())
    }

    fn active_favorite_project(&self) -> Option<PathBuf> {
        let window = NSApplication::sharedApplication(self.mtm()).keyWindow()?;
        favorite_projects::active(window.windowNumber())
    }

    fn refresh_favorites(&self, menu: &NSMenu) {
        let mtm = self.mtm();
        menu.removeAllItems();
        let paths = favorite_projects::storage()
            .and_then(|storage| Favorites::read(&storage)?.refresh(&storage));
        let paths = match paths {
            Ok(paths) => paths,
            Err(error) => {
                let item = NSMenuItem::new(mtm);
                item.setTitle(&NSString::from_str(tr("Could Not Read Favorites")));
                item.setToolTip(Some(&NSString::from_str(&error.to_string())));
                item.setEnabled(false);
                menu.addItem(&item);
                Vec::new()
            }
        };
        for (index, path) in paths.iter().enumerate() {
            let name = path.file_stem().unwrap_or(path.as_os_str()).to_string_lossy();
            let item = native_command(self, &name, "", sel!(openScribblerFavorite:));
            item.setToolTip(Some(&NSString::from_str(&path.display().to_string())));
            item.setTag(index as isize);
            menu.addItem(&item);
        }
        if !paths.is_empty() {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        let clear = native_command(
            self,
            tr(favorite_projects::CLEAR),
            "",
            sel!(clearScribblerFavorites:),
        );
        clear.setEnabled(!paths.is_empty());
        menu.addItem(&clear);
        FAVORITE_PATHS.with_borrow_mut(|current| *current = paths);
    }
}

fn native_command(target: &OpenDocuments, title: &str, key: &str, action: Sel) -> Retained<NSMenuItem> {
    // SAFETY: OpenDocuments implements these action selectors and main retains the target.
    unsafe {
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(
            target.mtm().alloc(),
            &NSString::from_str(title),
            Some(action),
            &NSString::from_str(key),
        );
        item.setTarget(Some(target));
        item
    }
}

pub(super) fn install_menu_commands(target: &OpenDocuments) {
    let mtm = target.mtm();
    let app = NSApplication::sharedApplication(mtm);
    let Some(menu) = app.mainMenu() else { return };
    let Some(application_menu) = menu.itemAtIndex(0).and_then(|item| item.submenu()) else {
        return;
    };
    let command =
        |title: &str, key: &str, action: Sel| native_command(target, tr(title), key, action);
    for index in 0..application_menu.numberOfItems() {
        if let Some(item) = application_menu.itemAtIndex(index)
            && item.action() == Some(sel!(terminate:))
        {
            // SAFETY: The target is retained by main and handles the guarded quit action.
            unsafe {
                item.setTarget(Some(target));
                item.setAction(Some(sel!(requestGuardedQuit:)));
                if tr("Quit Scribbler") != "Quit Scribbler" {
                    item.setTitle(&NSString::from_str(tr("Quit Scribbler")));
                }
            }
        }
    }
    application_menu.insertItem_atIndex(&command("Settings…", ",", sel!(openScribblerSettings:)), 1);
    use ToolbarSection::*;
    let groups: &[(&str, &[ToolbarSection])] = &[
        ("File", &[Project]),
        ("Edit", &[Edit, Navigate]),
        ("Documents", &[Documents]),
        ("View", &[View, Window, Playback]),
        ("Writing Tools", &[Writing]),
        ("Help", &[Help]),
    ];
    for (index, (label, sections)) in groups.iter().enumerate() {
        let title = NSString::from_str(tr(label));
        let item = NSMenuItem::new(mtm);
        item.setTitle(&title);
        let submenu = NSMenu::initWithTitle(mtm.alloc(), &title);
        if sections.contains(&Edit) {
            submenu.setDelegate(Some(ProtocolObject::from_ref(target)));
            let title = NSString::from_str(tr("Navigation"));
            let navigation = NSMenu::initWithTitle(mtm.alloc(), &title);
            for (tag, (_, label, action)) in TOOLBAR_ACTIONS.iter().enumerate() {
                let ToolbarCommand::Navigation(action) = action else {
                    continue;
                };
                // Display the existing shortcuts without intercepting their editor input.
                let title = format!("{}    {}", tr(label), action.shortcut());
                let entry = native_command(target, &title, "", sel!(runScribblerToolbarCommand:));
                entry.setTag(tag as isize);
                navigation.addItem(&entry);
            }
            let item = NSMenuItem::new(mtm);
            item.setTitle(&title);
            item.setSubmenu(Some(&navigation));
            submenu.addItem(&item);
        }
        if sections.contains(&Project) {
            submenu.addItem(&command("New Project…", "n", sel!(newScribblerProject:)));
            submenu.addItem(&command("Open Project…", "o", sel!(openScribblerProject:)));
            let title = NSString::from_str(tr(favorite_projects::MENU));
            let favorite_item = NSMenuItem::new(mtm);
            favorite_item.setTitle(&title);
            let favorites = NSMenu::initWithTitle(mtm.alloc(), &title);
            favorites.setAutoenablesItems(false);
            let clear = command(favorite_projects::CLEAR, "", sel!(clearScribblerFavorites:));
            clear.setEnabled(false);
            favorites.addItem(&clear);
            favorites.setDelegate(Some(ProtocolObject::from_ref(target)));
            favorite_item.setSubmenu(Some(&favorites));
            submenu.addItem(&favorite_item);
            submenu.addItem(&command(favorite_projects::ADD, "", sel!(toggleScribblerFavorite:)));
            submenu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        for section in *sections {
            for (tag, (owner, title, action)) in TOOLBAR_ACTIONS.iter().enumerate() {
                if owner == section
                    && !matches!(action, ToolbarCommand::ExportComments | ToolbarCommand::Navigation(_))
                {
                    let key = match action {
                        ToolbarCommand::Save | ToolbarCommand::SaveAndRebuildSearch => "s",
                        ToolbarCommand::CloseProject
                        | ToolbarCommand::CloseProjectAndResetDisplay => "w",
                        _ => "",
                    };
                    let entry = command(title, key, sel!(runScribblerToolbarCommand:));
                    if matches!(action, ToolbarCommand::PlanHistory { .. }) {
                        entry.setHidden(true);
                    }
                    let alternate = match action {
                        ToolbarCommand::SaveAndRebuildSearch => Some(NSEventModifierFlags::Option),
                        ToolbarCommand::CloseProjectAndResetDisplay => {
                            Some(NSEventModifierFlags::Option | NSEventModifierFlags::Shift)
                        }
                        _ => None,
                    };
                    if let Some(modifiers) = alternate {
                        entry.setKeyEquivalentModifierMask(
                            NSEventModifierFlags::Command | modifiers,
                        );
                        entry.setAlternate(true);
                    }
                    entry.setTag(tag as isize);
                    submenu.addItem(&entry);
                    if matches!(action, ToolbarCommand::CloseProject) {
                        let close_all =
                            command("Close All Projects", "w", sel!(closeAllScribblerProjects:));
                        close_all.setKeyEquivalentModifierMask(
                            NSEventModifierFlags::Command | NSEventModifierFlags::Option,
                        );
                        close_all.setAlternate(true);
                        submenu.addItem(&close_all);
                    }
                }
            }
        }
        if sections.contains(&Project) {
            let title = NSString::from_str("Export");
            let export = NSMenu::initWithTitle(mtm.alloc(), &title);
            let (tag, (_, label, _)) = TOOLBAR_ACTIONS
                .iter()
                .enumerate()
                .find(|(_, (_, _, action))| matches!(action, ToolbarCommand::ExportComments))
                .expect("comments export is registered");
            let entry = command(label, "", sel!(runScribblerToolbarCommand:));
            entry.setTag(tag as isize);
            export.addItem(&entry);
            let item = NSMenuItem::new(mtm);
            item.setTitle(&title);
            item.setSubmenu(Some(&export));
            submenu.addItem(&item);

            let title = NSString::from_str(tr("Back Up"));
            let backup = NSMenu::initWithTitle(mtm.alloc(), &title);
            for (index, action) in BackupCommand::ALL.into_iter().enumerate() {
                let entry = command(action.label(), "", sel!(runScribblerToolbarCommand:));
                entry.setTag((TOOLBAR_ACTIONS.len() + index) as isize);
                match action {
                    BackupCommand::Now => {
                        entry.setKeyEquivalentModifierMask(NSEventModifierFlags::empty());
                    }
                    BackupCommand::All => {
                        // The preceding item shares this empty key equivalent.
                        // Option swaps the actions without installing a shortcut.
                        entry.setKeyEquivalentModifierMask(NSEventModifierFlags::Option);
                        entry.setAlternate(true);
                    }
                    _ => {}
                }
                backup.addItem(&entry);
            }
            let item = NSMenuItem::new(mtm);
            item.setTitle(&title);
            item.setSubmenu(Some(&backup));
            submenu.addItem(&item);
        }
        submenu.addItem(&NSMenuItem::separatorItem(mtm));
        for (section_index, section) in ToolbarSection::ALL.into_iter().enumerate() {
            if sections.contains(&section) {
                let entry = command(
                    &format!("{} Commands…", section.label()),
                    "",
                    sel!(runScribblerToolbarCommand:),
                );
                entry.setTag((SECTION_TAG_START + section_index) as isize);
                submenu.addItem(&entry);
            }
        }
        item.setSubmenu(Some(&submenu));
        menu.insertItem_atIndex(&item, index as isize + 1);
    }
    TOOLBAR_MENUS_INSTALLED.set(true);
}

fn queue_quit() {
    QUIT_REQUESTED.set(true);
    REPAINT.with_borrow(|repaint| {
        if let Some(context) = repaint {
            context.request_repaint_of(eframe::egui::ViewportId::ROOT);
        }
    });
}

pub(super) fn take_quit() -> bool {
    QUIT_REQUESTED.replace(false)
}

pub(super) fn take_close_all() -> bool {
    CLOSE_ALL_REQUESTED.replace(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guarded_quit_requests_coalesce_until_the_workspace_takes_them() {
        assert!(!take_quit());
        queue_quit();
        queue_quit();
        assert!(take_quit());
        assert!(!take_quit());

        queue_quit();
        assert!(take_quit());
    }
}
