use super::*;
use sha2::{Digest, Sha256};

pub(super) struct ConvertedDesktop {
    pub(super) import: ScrivenerImport,
    pub(super) staging: Staging,
    pub(super) items: HashMap<Uuid, StagedItem>,
}

impl ConvertedDesktop {
    pub(super) fn read(
        root: &Path,
        manifest: &Path,
        desktop: Node<'_, '_>,
        binder: Node<'_, '_>,
        state: &SourceState,
    ) -> io::Result<Self> {
        let mut payloads = legacy_open::Payloads::read(root, &root.join("Files/Docs"), binder)?;
        let mut staging = Staging::default();
        let mut items = HashMap::new();
        for node in binder
            .descendants()
            .filter(|node| node.has_tag_name("BinderItem"))
        {
            let id = Uuid::parse_str(node.attribute("UUID").expect("validated identity"))
                .expect("validated UUID");
            let mut members = payloads.comparison_members(node)?.peekable();
            if members.peek().is_none() {
                continue;
            }
            let folder = staging.create_item(Path::new(&id.to_string()).as_os_str())?;
            let mut has_media = false;
            for (source, name) in members {
                staging.inspect_member()?;
                let destination = folder.join(name);
                staging.copy_member(root, source, &destination)?;
                state.verify_copy(source, &destination)?;
                has_media |= supported_media(Path::new(name));
            }
            items.insert(
                id,
                StagedItem {
                    path: folder,
                    has_media,
                    has_payload: true,
                },
            );
        }
        payloads.use_normalized_files(&staging.root);
        let import = legacy_open::open_with_payloads(root, manifest, desktop, binder, &payloads)?;
        if let Some(warning) = import
            .warnings
            .iter()
            .find(|warning| warning.starts_with("Incomplete import"))
        {
            return Err(invalid(warning));
        }
        Ok(Self {
            import,
            staging,
            items,
        })
    }
}

// A comments-only transfer can supply a complete replacement companion for
// the verified desktop RTF. Decode it against that exact manuscript before
// allowing the normal importer to materialize the staged group.
pub(super) fn prepare_incoming_groups(
    converted: &ConvertedDesktop,
    staging: &mut Staging,
    mobile: &HashMap<Uuid, StagedItem>,
    identities: &HashMap<&str, Uuid>,
) -> io::Result<()> {
    for (id, item) in mobile {
        let content = item.path.join("content.rtf");
        let comments = item.path.join("content.comments");
        let has_body = member_exists(&staging.root, &content)?;
        let has_comments = member_exists(&staging.root, &comments)?;
        let has_styles = member_exists(&staging.root, &item.path.join("content.styles"))?;
        let annotated_desktop = converted
            .import
            .project
            .get(*id)
            .is_some_and(has_linked_notes);
        if !has_body && !has_comments && !has_styles {
            continue;
        }
        if !has_comments {
            if annotated_desktop {
                return Err(invalid(
                    "The incoming manuscript has no verified linked-note companion.",
                ));
            }
            if !has_body {
                return Err(invalid("The incoming styles have no manuscript."));
            }
            continue;
        }
        if !has_body {
            let desktop = converted.items.get(id).ok_or_else(|| {
                invalid("The incoming linked-note companion has no verified manuscript.")
            })?;
            staging.copy_member(
                &converted.staging.root,
                &desktop.path.join("content.rtf"),
                &content,
            )?;
        }
        let manuscript = read_member(&staging.root, &content)?
            .ok_or_else(|| invalid("The incoming linked-note companion has no manuscript."))?;
        let comments = read_member(&staging.root, &comments)?
            .ok_or_else(|| invalid("The incoming linked-note companion is missing."))?;
        let mut warnings = Vec::new();
        if manuscript.is_empty() {
            #[cfg(target_os = "macos")]
            if scrivener_linked_notes::LinkedNotes::read_legacy(Some(&comments), None, None)
                .has_unresolved(None)
            {
                return Err(invalid(
                    "The empty manuscript has an invalid linked-note companion.",
                ));
            }
            #[cfg(not(target_os = "macos"))]
            return Err(invalid("Linked-note reconciliation requires macOS."));
        } else {
            legacy_open::decode_rtf(
                &manuscript,
                &content,
                identities,
                Some(&comments),
                None,
                &mut warnings,
            )?;
        }
        if let Some(warning) = warnings.first() {
            return Err(invalid(warning));
        }
    }
    Ok(())
}

pub(super) fn has_linked_notes(item: &Item) -> bool {
    item.rich_text
        .as_ref()
        .is_some_and(crate::rich_text::RichText::has_linked_notes)
}

#[derive(PartialEq, Eq)]
pub(super) struct SourceState {
    members: BTreeMap<PathBuf, Option<FileState>>,
    bytes: u64,
}

#[derive(PartialEq, Eq)]
struct FileState {
    hash: [u8; 32],
    modified: std::time::SystemTime,
}

impl FileState {
    fn read(file: fs::File, metadata: fs::Metadata) -> io::Result<Self> {
        let size = metadata.len();
        let modified = metadata.modified()?;
        let mut hash = Sha256::new();
        if io::copy(&mut (&file).take(size + 1), &mut hash)? != size
            || file.metadata()?.modified()? != modified
        {
            return Err(changed());
        }
        Ok(Self {
            hash: hash.finalize().into(),
            modified,
        })
    }
}

impl SourceState {
    pub(super) fn read(root: &Path, manifest: &Path, desktop_bytes: &[u8]) -> io::Result<Self> {
        let mut state = Self {
            members: BTreeMap::new(),
            bytes: 0,
        };
        state.capture(root, manifest, false)?;
        state.verify_bytes(manifest, desktop_bytes)?;
        for member in ["Files/Docs", "Snapshots", "Mobile/Data"] {
            state.capture(root, &root.join(member), true)?;
        }
        for member in [
            "Files/version.txt",
            "Mobile/binder.mob",
            "Mobile/structure.cache",
            "Files/writing.history",
            "Settings/scriptformat.xml",
            "Settings/pagesetup.plist",
            "Settings/compile.plist",
            "Settings/compile.xml",
        ] {
            state.capture(root, &root.join(member), false)?;
        }
        Ok(state)
    }

    pub(super) fn verify_bytes(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let hash: [u8; 32] = Sha256::digest(bytes).into();
        if self
            .members
            .get(path)
            .and_then(Option::as_ref)
            .is_none_or(|file| file.hash != hash)
        {
            return Err(changed());
        }
        Ok(())
    }

    pub(super) fn verify_copy(&self, source: &Path, staged: &Path) -> io::Result<()> {
        let file = open_regular(staged)?;
        let metadata = file.metadata()?;
        if self.members.get(source).and_then(Option::as_ref)
            != Some(&FileState::read(file, metadata)?)
        {
            return Err(changed());
        }
        Ok(())
    }

    fn capture(&mut self, root: &Path, path: &Path, recurse: bool) -> io::Result<()> {
        if !member_exists(root, path)? {
            return Ok(());
        }
        if self.members.len() >= MAX_RECORDS
            || path.components().count() > root.components().count() + 16
        {
            return Err(invalid(
                "The source project exceeds the verification limit.",
            ));
        }
        if recurse && fs::symlink_metadata(path)?.is_dir() {
            self.members.insert(path.to_owned(), None);
            for entry in fs::read_dir(path)? {
                self.capture(root, &entry?.path(), true)?;
            }
        } else {
            let file = open_regular(path)?;
            let metadata = file.metadata()?;
            let size = metadata.len();
            self.bytes = self.bytes.saturating_add(size);
            if self.bytes > MAX_VERIFIED_BYTES {
                return Err(invalid(
                    "The source project exceeds the verification limit.",
                ));
            }
            self.members
                .insert(path.to_owned(), Some(FileState::read(file, metadata)?));
        }
        Ok(())
    }
}

pub(super) fn changed() -> io::Error {
    invalid("The source project changed during Open. Try opening it again.")
}

#[cfg(test)]
thread_local! {
    pub(super) static BEFORE_FRESHNESS_CHECK: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(None);
}

#[cfg(test)]
pub(super) fn before_freshness_check() {
    if let Some(hook) = BEFORE_FRESHNESS_CHECK.take() {
        hook();
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn lmr_t05_external_payload_changes_stop_presentation_and_retry_uses_current_inputs() {
    for changed_desktop in [false, true] {
        for choose_manifest in [false, true] {
            let directory =
                std::env::temp_dir().join(format!("scribbler-freshness-{}", Uuid::new_v4()));
            struct Fixture(PathBuf);
            impl Drop for Fixture {
                fn drop(&mut self) {
                    let _ = fs::remove_dir_all(&self.0);
                }
            }
            let _cleanup = Fixture(directory.clone());
            let root = directory.join("Test.scriv");
            let manifest = root.join("Test.scrivx");
            let desktop_body = root.join("Files/Docs/4.rtf");
            let identity = Uuid::new_v4();
            let draft = Uuid::new_v4();
            let research = Uuid::new_v4();
            let trash = Uuid::new_v4();
            let item = Uuid::new_v4();
            let inventory = Uuid::new_v4();
            let mobile_data = root.join("Mobile/Data");
            let mobile_body = mobile_data.join(format!("{item}/content.rtf"));
            fs::create_dir_all(desktop_body.parent().unwrap()).unwrap();
            fs::create_dir_all(mobile_body.parent().unwrap()).unwrap();
            let desktop_payload = br"{\rtf1 Desktop before.}";
            let pending_payload = br"{\rtf1 Pending before.}";
            fs::write(&desktop_body, desktop_payload).unwrap();
            fs::write(&mobile_body, pending_payload).unwrap();
            let desktop = format!(
                r#"<ScrivenerProject Version="1.5" Identifier="{identity}" ModID="shared"><Binder>
                <BinderItem UUID="{draft}" ID="1" Type="DraftFolder"><Children>
                <BinderItem UUID="{item}" ID="4" Type="Text"><Title>Witness</Title></BinderItem>
                </Children></BinderItem>
                <BinderItem UUID="{research}" ID="2" Type="ResearchFolder"/>
                <BinderItem UUID="{trash}" ID="3" Type="TrashFolder"/>
                </Binder></ScrivenerProject>"#
            );
            fs::write(&manifest, &desktop).unwrap();
            fs::write(
                root.join("Mobile/binder.mob"),
                desktop.replace(
                    r#"Version="1.5""#,
                    &format!(r#"Version="2.0" Checksums="{inventory}""#),
                ),
            )
            .unwrap();
            fs::write(
                mobile_data.join(format!("{inventory}.checksums")),
                format!("{item}/content.rtf"),
            )
            .unwrap();

            let source_before = SourceState::read(&root, &manifest, desktop.as_bytes()).unwrap();
            let writer_path = if changed_desktop {
                desktop_body.clone()
            } else {
                mobile_body.clone()
            };
            let external_payload = if changed_desktop {
                br"{\rtf1 Desktop after.}".as_slice()
            } else {
                br"{\rtf1 Pending after.}".as_slice()
            };
            let external_write = move || {
                // Preserve the original modification time so freshness requires the actual bytes.
                std::thread::spawn(move || {
                    let modified = fs::metadata(&writer_path).unwrap().modified().unwrap();
                    fs::write(&writer_path, external_payload).unwrap();
                    fs::File::open(&writer_path)
                        .unwrap()
                        .set_modified(modified)
                        .unwrap();
                })
                .join()
                .unwrap();
            };
            BEFORE_FRESHNESS_CHECK.set(Some(Box::new(external_write)));
            let selection = if choose_manifest { &manifest } else { &root };
            let Err(error) = open_scrivener_with_mobile_snapshots(selection, true) else {
                panic!("inconsistent input unexpectedly opened");
            };
            assert!(can_open_desktop_after_mobile_error(&error));
            assert!(
                error
                    .to_string()
                    .contains("source project changed during Open"),
                "{error}"
            );
            assert_eq!(
                fs::read(&desktop_body).unwrap(),
                if changed_desktop {
                    external_payload
                } else {
                    desktop_payload
                }
            );
            assert_eq!(
                fs::read(&mobile_body).unwrap(),
                if changed_desktop {
                    pending_payload
                } else {
                    external_payload
                }
            );
            let source_after = SourceState::read(&root, &manifest, desktop.as_bytes()).unwrap();
            assert_eq!(source_before.members.len(), source_after.members.len());
            let changed_member = if changed_desktop {
                &desktop_body
            } else {
                &mobile_body
            };
            for (member, before) in &source_before.members {
                assert_eq!(
                    source_after.members.get(member) == Some(before),
                    member != changed_member,
                    "{}",
                    member.display(),
                );
            }
            assert_eq!(fs::read_to_string(&manifest).unwrap(), desktop);
            let retry = open_scrivener_with_mobile_snapshots(selection, true).unwrap();
            let result = retry.project.get(item).unwrap();
            assert_eq!(
                result.text,
                if changed_desktop {
                    "Pending before."
                } else {
                    "Pending after."
                }
            );
            assert_eq!(
                result.text_snapshots[0].text,
                if changed_desktop {
                    "Desktop after."
                } else {
                    "Desktop before."
                }
            );
        }
    }
}
