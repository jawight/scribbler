use super::*;
use crate::organization::ReferenceTarget;
use std::time::Duration;

const PROJECT: &str = "00000000-0000-4000-8000-000000000101";
const DRAFT: &str = "00000000-0000-4000-8000-000000000102";
const RESEARCH: &str = "00000000-0000-4000-8000-000000000103";
const TRASH: &str = "00000000-0000-4000-8000-000000000104";
const FIRST: &str = "00000000-0000-4000-8000-000000000105";
const SECOND: &str = "00000000-0000-4000-8000-000000000106";
const FOLDER: &str = "00000000-0000-4000-8000-000000000107";
const DESKTOP_ONLY: &str = "00000000-0000-4000-8000-000000000108";
const MOBILE_ONLY: &str = "00000000-0000-4000-8000-000000000109";
const INVENTORY: &str = "00000000-0000-4000-8000-000000000110";
const EARLY: &str = "2024-12-31 17:00:00 -0700";
const LATE: &str = "2024-12-31 17:00:01 -0700";

struct Package {
    root: PathBuf,
}

impl Package {
    fn new() -> Self {
        Self {
            root: std::env::temp_dir()
                .join(format!("scribbler-divergent-{}", Uuid::new_v4()))
                .join("Divergent.scriv"),
        }
    }

    fn write(&self, member: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let file = self.root.join(member);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, bytes).unwrap();
        file
    }

    fn manifest(&self) -> PathBuf {
        self.root.join("Divergent.scrivx")
    }

    fn desktop(&self, draft: &str, research: &str) {
        self.write(
            "Divergent.scrivx",
            binder("desktop-revision", "", draft, research),
        );
    }

    fn mobile(&self, draft: &str, research: &str, inventory: &str) {
        self.write(
            "Mobile/binder.mob",
            binder(
                "mobile-revision",
                &format!("Checksums='{INVENTORY}'"),
                draft,
                research,
            ),
        );
        self.write(&format!("Mobile/Data/{INVENTORY}.checksums"), inventory);
    }

    fn source_bytes(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn collect(root: &Path, directory: &Path, result: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for entry in directory.read_dir().unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    collect(root, &path, result);
                } else {
                    let bytes = fs::read(&path).unwrap();
                    result.insert(path.strip_prefix(root).unwrap().to_owned(), bytes);
                }
            }
        }
        let mut result = BTreeMap::new();
        collect(&self.root, &self.root, &mut result);
        result
    }

    fn reopen(&self, project: &Project) -> Project {
        let destination = self.root.with_file_name("Result.scribbler");
        project.write(&destination).unwrap();
        Project::read(destination).unwrap()
    }
}

impl Drop for Package {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.root.parent().unwrap());
    }
}

fn binder(revision: &str, inventory: &str, draft: &str, research: &str) -> String {
    format!(
        "<ScrivenerProject Version='2.0' Identifier='{PROJECT}' ModID='{revision}' {inventory}>
           <Binder>
             <BinderItem UUID='{DRAFT}' Type='DraftFolder'><Children>{draft}</Children></BinderItem>
             <BinderItem UUID='{RESEARCH}' Type='ResearchFolder'><Children>{research}</Children></BinderItem>
             <BinderItem UUID='{TRASH}' Type='TrashFolder'/>
           </Binder>
         </ScrivenerProject>"
    )
}

fn text_item(identity: &str, title: &str, modified: &str) -> String {
    format!(
        "<BinderItem UUID='{identity}' Type='Text' Modified='{modified}'>
           <Title>{title}</Title>
         </BinderItem>"
    )
}

fn folder(children: &str) -> String {
    format!(
        "<BinderItem UUID='{FOLDER}' Type='Folder'><Title>Folder</Title>
           <Children>{children}</Children>
         </BinderItem>"
    )
}

fn id(value: &str) -> Uuid {
    Uuid::parse_str(value).unwrap()
}

fn child_order(project: &Project, parent: &str) -> Vec<Uuid> {
    project
        .get(id(parent))
        .unwrap()
        .children
        .iter()
        .map(|child| child.id)
        .collect()
}

#[test]
fn divergent_open_uses_mobile_placement_with_independent_field_and_cache_decisions() {
    let package = Package::new();
    package.desktop(
        &format!(
            "{}{}{}",
            text_item(FIRST, "Desktop title", EARLY),
            text_item(DESKTOP_ONLY, "Desktop only", EARLY),
            text_item(SECOND, "Cache gated", EARLY)
        ),
        &folder(""),
    );
    package.mobile(
        &text_item(SECOND, "Cache gated", EARLY),
        &folder(&format!(
            "{}{}",
            text_item(FIRST, "Newer mobile title", LATE),
            text_item(MOBILE_ONLY, "Mobile only", LATE)
        )),
        &format!(
            "{FIRST}/content.rtf=9e98d48f870ac3dca18a59754de1c6a8c5c8b405\n{FIRST}/notes.rtf\n{FIRST}/synopsis.txt\n{SECOND}/content.rtf\n{MOBILE_ONLY}/content.rtf"
        ),
    );
    package.write(
        "Mobile/structure.cache",
        format!("\t{FIRST}\n\t{SECOND}[{EARLY}]"),
    );
    package.write(
        &format!("Files/Data/{FIRST}/content.rtf"),
        br"{\rtf1 \b Mobile opening. Desktop continuation.}",
    );
    package.write(
        &format!("Files/Data/{FIRST}/notes.rtf"),
        br"{\rtf1 Research}",
    );
    package.write(&format!("Files/Data/{FIRST}/synopsis.txt"), "Outline");
    package.write(
        &format!("Mobile/Data/{FIRST}/content.rtf"),
        br"{\rtf1 mobile opening}",
    );
    package.write(
        &format!("Mobile/Data/{FIRST}/notes.rtf"),
        br"{\rtf1 Research and mobile findings}",
    );
    package.write(&format!("Mobile/Data/{FIRST}/synopsis.txt"), "outline");
    package.write(
        &format!("Files/Data/{SECOND}/content.rtf"),
        br"{\rtf1 Granite}",
    );
    package.write(
        &format!("Mobile/Data/{SECOND}/content.rtf"),
        br"{\rtf1 Cinnamon}",
    );
    package.write(
        &format!("Files/Data/{DESKTOP_ONLY}/content.rtf"),
        br"{\rtf1 Desktop unique payload}",
    );
    package.write(
        &format!("Mobile/Data/{MOBILE_ONLY}/content.rtf"),
        br"{\rtf1 Mobile unique payload}",
    );
    let source = package.source_bytes();

    for selection in [&package.root, &package.manifest()] {
        let project = open_scrivener_with_warnings(selection).unwrap().project;
        assert_eq!(child_order(&project, DRAFT), [id(SECOND)]);
        assert_eq!(
            child_order(&project, FOLDER),
            [id(FIRST), id(DESKTOP_ONLY), id(MOBILE_ONLY)]
        );
        let mixed = project.get(id(FIRST)).unwrap();
        assert_eq!(mixed.title, "Newer mobile title");
        assert_eq!(mixed.text, "Mobile opening. Desktop continuation.");
        assert_eq!(mixed.notes.as_deref(), Some("Research and mobile findings"));
        assert_eq!(mixed.synopsis.as_deref(), Some("outline"));
        assert_eq!(project.get(id(SECOND)).unwrap().text, "Cinnamon");
        assert_eq!(
            project.get(id(DESKTOP_ONLY)).unwrap().text,
            "Desktop unique payload"
        );
        assert_eq!(
            project.get(id(MOBILE_ONLY)).unwrap().text,
            "Mobile unique payload"
        );
        assert_eq!(package.reopen(&project).items, project.items);
    }
    assert_eq!(package.source_bytes(), source);
}

#[test]
fn divergent_open_keeps_newer_whole_item_and_reopens_bookmarked_conflict() {
    let package = Package::new();
    package.desktop(&text_item(FIRST, "Desktop title", LATE), &folder(""));
    package.mobile(
        "",
        &folder(&text_item(FIRST, "Mobile title", EARLY)),
        &format!("{FIRST}/content.rtf\n{FIRST}/notes.rtf\n{FIRST}/synopsis.txt"),
    );
    let early = UNIX_EPOCH + Duration::from_secs(1_735_689_600);
    for (side, body, notes, synopsis, seconds) in [
        ("Files", "Granite tower", "Research", "Outline", 1),
        (
            "Mobile",
            "Cinnamon recipe",
            "Research and a mobile finding",
            "Outline plus appendix",
            0,
        ),
    ] {
        for (filename, contents) in [
            ("content.rtf", format!(r"{{\rtf1 {body}}}")),
            ("notes.rtf", format!(r"{{\rtf1 {notes}}}")),
            ("synopsis.txt", synopsis.to_owned()),
        ] {
            let path = package.write(&format!("{side}/Data/{FIRST}/{filename}"), contents);
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(early + Duration::from_secs(seconds))
                .unwrap();
        }
    }
    let source = package.source_bytes();

    let project = open_scrivener_with_warnings(&package.manifest())
        .unwrap()
        .project;
    let reopened = package.reopen(&project);
    assert_eq!(reopened.items, project.items);
    assert!(child_order(&reopened, DRAFT).is_empty());
    assert_eq!(child_order(&reopened, FOLDER), [id(FIRST)]);
    let conflicts = reopened
        .items
        .iter()
        .find(|item| item.title == "Conflicts")
        .unwrap();
    let copy_id = conflicts
        .children
        .iter()
        .flat_map(|group| &group.children)
        .find(|item| item.title.ends_with(" (Conflicted Copy)"))
        .unwrap()
        .id;
    let shared = reopened.get(id(FIRST)).unwrap();
    let copy = reopened.get(copy_id).unwrap();
    assert_eq!(shared.title, "Desktop title");
    assert_eq!(shared.text, "Granite tower");
    assert_eq!(shared.notes.as_deref(), Some("Research"));
    assert_eq!(shared.synopsis.as_deref(), Some("Outline"));
    assert!(copy.title.ends_with(" (Conflicted Copy)"));
    assert_eq!(copy.text, "Cinnamon recipe");
    assert_eq!(copy.notes.as_deref(), Some("Research and a mobile finding"));
    assert_eq!(copy.synopsis.as_deref(), Some("Outline plus appendix"));
    let organization = reopened.organization_state.as_ref().unwrap();
    for (owner, counterpart) in [(id(FIRST), copy_id), (copy_id, id(FIRST))] {
        let targets: Vec<_> = organization
            .bookmarks_for(Some(owner))
            .map(|bookmark| &bookmark.target)
            .collect();
        assert_eq!(targets, [&ReferenceTarget::Item(counterpart)]);
    }
    assert_eq!(package.source_bytes(), source);
}

#[test]
fn divergent_open_offers_unchanged_desktop_after_invalid_transfer_or_payload() {
    let package = Package::new();
    let item = text_item(FIRST, "Desktop title", EARLY);
    package.desktop(&item, "");
    package.write(
        &format!("Files/Data/{FIRST}/content.rtf"),
        br"{\rtf1 Desktop body}",
    );
    package.write(&format!("Mobile/Data/{FIRST}/synopsis.txt"), [0xff]);

    for (entry, expected_error) in [
        (
            format!("{FIRST}/synopsis.txt=da39a3ee5e6b4b0d3255bfef95601890afd80709"),
            "failed verification",
        ),
        (
            format!("{FIRST}/synopsis.txt"),
            "could not be reconciled safely",
        ),
    ] {
        package.mobile("", &item, &entry);
        let source = package.source_bytes();
        let error = match open_scrivener_with_warnings(&package.root) {
            Err(error) => error,
            Ok(_) => panic!("divergent Open should stop before materialization"),
        };
        assert!(can_open_desktop_after_mobile_error(&error));
        assert!(error.to_string().contains(expected_error), "{error}");
        let desktop = open_scrivener_desktop_with_warnings(&package.root)
            .unwrap()
            .project;
        assert_eq!(child_order(&desktop, DRAFT), [id(FIRST)]);
        assert_eq!(desktop.get(id(FIRST)).unwrap().text, "Desktop body");
        assert!(desktop.get(id(FIRST)).unwrap().synopsis.is_none());
        assert_eq!(package.source_bytes(), source);
    }
}

#[test]
fn divergent_open_distinguishes_creation_date_from_cache_advancing_title() {
    let package = Package::new();
    let desktop = text_item(FIRST, "Original", EARLY);
    let ready = text_item(MOBILE_ONLY, "Directory missing", EARLY);
    package.desktop(&desktop, "");
    let desktop_body = br"{\rtf1 Granite}";
    let mobile_body = br"{\rtf1 Cinnamon}";
    package.write(&format!("Files/Data/{FIRST}/content.rtf"), desktop_body);
    package.write(&format!("Mobile/Data/{FIRST}/content.rtf"), mobile_body);

    for (title, cached, expect_conflict) in [
        ("Original", EARLY, false),
        ("Changed title", EARLY, true),
        ("Original", "malformed item date", true),
    ] {
        let mobile = text_item(FIRST, title, LATE)
            .replace("Type='Text'", &format!("Type='Text' Created='{LATE}'"));
        package.mobile(
            &format!("{mobile}{ready}"),
            "",
            &format!("{FIRST}/content.rtf"),
        );
        package.write("Mobile/structure.cache", format!("\t{FIRST}[{cached}]"));
        let project = open_scrivener_with_warnings(&package.root).unwrap().project;
        let shared = project.get(id(FIRST)).unwrap();
        assert_eq!(
            shared.created_at,
            Some(ItemTimestamp::Imported(LATE.to_owned()))
        );
        assert_eq!(shared.title, title);
        assert_eq!(
            project.items.iter().any(|item| item.title == "Conflicts"),
            expect_conflict,
        );
        assert!(project.get(id(MOBILE_ONLY)).is_none());
    }
}

#[test]
fn divergent_open_preserves_explicit_empty_fields_and_recovers_empty_directories() {
    let package = Package::new();
    let item = text_item(FIRST, "Empty", EARLY);
    let unready = text_item(MOBILE_ONLY, "No directory", EARLY);
    package.desktop(&item, "");
    package.mobile(
        &format!("{item}{unready}"),
        "",
        &format!("{FIRST}/content.rtf\n{FIRST}/notes.rtf\n{FIRST}/synopsis.txt"),
    );
    for field in ["content.rtf", "notes.rtf", "synopsis.txt"] {
        package.write(&format!("Mobile/Data/{FIRST}/{field}"), []);
    }
    fs::create_dir_all(package.root.join(format!("Mobile/Data/{DESKTOP_ONLY}"))).unwrap();
    fs::create_dir_all(package.root.join("Files/Data")).unwrap();
    let project = open_scrivener_with_warnings(&package.root).unwrap().project;
    let item = project.get(id(FIRST)).unwrap();
    assert!(item.text.is_empty());
    assert_eq!(item.notes.as_deref(), Some(""));
    assert_eq!(item.synopsis.as_deref(), Some(""));
    let conflicts = project
        .items
        .iter()
        .find(|item| item.title == "Conflicts")
        .unwrap();
    let recovered = &conflicts.children[0].children[0];
    assert_eq!(recovered.title, "Conflicted Document");
    assert_ne!(recovered.id, id(DESKTOP_ONLY));
    assert!(recovered.text.is_empty());
}

#[test]
fn divergent_open_preserves_card_images_with_each_whole_media_payload() {
    let package = Package::new();
    let media = |date| {
        format!(
            "<BinderItem UUID='{FIRST}' Type='Image' Modified='{date}'><Title>Image</Title>\
        <MetaData><ShowSynopsisImage>Yes</ShowSynopsisImage>\
        <IndexCardImageFileExtension>png</IndexCardImageFileExtension></MetaData></BinderItem>"
        )
    };
    package.desktop("", &media(LATE));
    package.mobile(
        "",
        &media(EARLY),
        &format!("{FIRST}/content.png\n{FIRST}/card-image.png\n{FIRST}/synopsis.txt"),
    );
    let time = UNIX_EPOCH + Duration::from_secs(1_735_689_600);
    for (side, media, card, synopsis, seconds) in [
        ("Files", "Desktop media", "Desktop card", "Granite", 1),
        ("Mobile", "Mobile media", "Mobile card", "Cinnamon", 0),
    ] {
        for (filename, bytes, offset) in [
            ("content.png", media, seconds),
            ("card-image.png", card, 200 - seconds),
            ("synopsis.txt", synopsis, seconds),
        ] {
            let path = package.write(&format!("{side}/Data/{FIRST}/{filename}"), bytes);
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(time + Duration::from_secs(offset))
                .unwrap();
        }
    }

    let source = package.source_bytes();
    let project = open_scrivener_with_warnings(&package.root).unwrap().project;
    let project = package.reopen(&project);
    let shared = project.get(id(FIRST)).unwrap();
    let conflicts = project
        .items
        .iter()
        .find(|item| item.title == "Conflicts")
        .unwrap();
    let copy = &conflicts.children[0].children[0];
    for (item, media, card) in [
        (shared, "Desktop media", "Desktop card"),
        (copy, "Mobile media", "Mobile card"),
    ] {
        assert_eq!(item.attachments.len(), 1);
        assert_eq!(item.attachments[0].name, "content.png");
        assert_eq!(
            STANDARD.decode(&item.attachments[0].data_base64).unwrap(),
            media.as_bytes()
        );
        assert!(item.show_card_image);
        let image = item.card_image.as_ref().unwrap();
        assert_eq!(image.name, "card-image.png");
        assert_eq!(
            STANDARD.decode(&image.data_base64).unwrap(),
            card.as_bytes()
        );
    }
    assert_eq!(package.source_bytes(), source);
}
