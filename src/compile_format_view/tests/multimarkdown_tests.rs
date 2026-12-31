use super::*;
use scribbler::compile::MarkdownMetadataRow;
use std::{os::unix::fs::PermissionsExt as _, path::Path, process::Command};

const CONVERTER: &str = r#"#!/bin/sh
set -eu
test "$1 $2" = '--to html'
shift 2
case "$*" in
    '') mode=extended ;;
    --compatibility) mode=compatibility ;;
    *) exit 5 ;;
esac
/usr/bin/awk -v mode="$mode" '
    /^Title: / { title=substr($0, 8); next }
    /^CSS: / { css=substr($0, 6); next }
    /^Author: / { author=substr($0, 9); next }
    /^# / { print "<h1>" substr($0, 3) "</h1>"; next }
    /^!\[/ {
        alt=$0; sub(/^!\[/,"",alt); sub(/\].*/,"",alt)
        src=$0; sub(/^.*\]\(/,"",src); sub(/\)$/,"",src)
        print "<img src=\"" src "\" alt=\"" alt "\">"; next
    }
    NF {
        gsub(/\*\*strong\*\*/, "<strong>strong</strong>")
        if (mode == "extended") gsub(/\[\^note\]/, "<sup>1</sup>")
        print "<p>" $0 "</p>"
    }
    END {
        if (title != "") print "<!DOCTYPE html><html><head><title>" title "</title>" \
            "<meta name=\"author\" content=\"" author "\">" \
            "<link rel=\"stylesheet\" href=\"" css "\"></head><body data-mode=\"" mode "\"></body></html>"
    }' > fragment
/usr/bin/awk '
    FNR == NR { if (/^<!DOCTYPE/) frame=$0; else fragment=fragment $0 "\n"; next }
    END { if (frame != "") { sub(/<\/body>/, fragment "</body>", frame); print frame } else printf "%s", fragment }
' fragment /dev/null
"#;

fn isolated_case(case: &str, test: impl FnOnce(&Path)) {
    const FIXTURE: &str = "SCRIBBLER_MWH_FIXTURE";
    if let Some(root) = std::env::var_os(FIXTURE) {
        test(Path::new(&root));
        return;
    }
    let artifacts = Artifacts::new();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", case, "--nocapture"])
        .env(FIXTURE, &artifacts.0)
        .env("PATH", &artifacts.0)
        .output()
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn install(root: &Path, script: &str) {
    let converter = root.join("multimarkdown");
    fs::write(&converter, script).unwrap();
    fs::set_permissions(converter, fs::Permissions::from_mode(0o700)).unwrap();
}

fn fixture() -> (Workspace, [Uuid; 3]) {
    let (mut workspace, ids, _) = rich_fixture();
    workspace
        .compile_settings
        .switch_output(CompileFormat::MultiMarkdownWebPage);
    workspace
        .compile_settings
        .set_preset(CompilePreset::BasicMultiMarkdown);
    workspace
        .compile_settings
        .markdown_project_metadata
        .0
        .clear();
    workspace
        .compile_settings
        .set_item_layout(ids[0], Some(SectionLayout::Title));
    workspace
        .compile_settings
        .set_item_layout(ids[1], Some(SectionLayout::TitleAndText));
    (workspace, ids)
}

#[test]
fn mwh_t01_destination_scope_and_rendering() {
    isolated_case(
        "compile_format_view::tests::multimarkdown_tests::mwh_t01_destination_scope_and_rendering",
        |root| {
            install(root, CONVERTER);
            let (mut workspace, ids) = fixture();
            let format = CompileFormat::MultiMarkdownWebPage;
            assert_eq!(format.extension(), "html");
            assert!(CompileFormat::ALL.contains(&format));
            assert!(
                format
                    .presets()
                    .contains(&CompilePreset::BasicMultiMarkdown)
            );
            assert!(format.presets().contains(&CompilePreset::MarkdownOutline));
            workspace.project.get_mut(ids[1]).unwrap().text = "BravoBody **strong**".into();
            let path = root.join("book.html");
            workspace.compile_to(&ids[..2], &path).unwrap();
            let html = fs::read_to_string(&path).unwrap();
            assert!(html.contains("<h1>AlphaBinderTitle</h1>\n<h1>BravoBinderTitle</h1>\n<p>BravoBody <strong>strong</strong></p>"));
            assert!(!html.contains("AlphaBody"));
            assert!(!html.contains("Charlie"));

            workspace
                .compile_settings
                .set_preset(CompilePreset::MarkdownOutline);
            workspace
                .compile_settings
                .set_item_layout(ids[1], Some(SectionLayout::TitleAndSynopsis));
            workspace.compile_to(&ids[..2], &path).unwrap();
            let html = fs::read_to_string(&path).unwrap();
            assert!(html.contains("<p>BravoSynopsis</p>"));
            assert!(!html.contains("BravoBody"));

            workspace
                .compile_settings
                .switch_output(CompileFormat::Markdown);
            let source = path.with_extension("md");
            workspace.compile_to(&ids[..2], &source).unwrap();
            assert!(
                fs::read_to_string(source)
                    .unwrap()
                    .contains("BravoBody **strong**")
            );
        },
    );
}

#[test]
fn mwh_t02_metadata_and_compatibility() {
    isolated_case(
        "compile_format_view::tests::multimarkdown_tests::mwh_t02_metadata_and_compatibility",
        |root| {
            install(root, CONVERTER);
            let (mut workspace, ids) = fixture();
            workspace.project.get_mut(ids[1]).unwrap().text =
                "A citation[^note] and **strong**.".into();
            workspace.project.get_mut(ids[0]).unwrap().title = "Metadata".into();
            workspace.project.get_mut(ids[0]).unwrap().text = "Author: Authored".into();
            let settings = &mut workspace.compile_settings;
            settings
                .markdown_project_metadata
                .0
                .push(MarkdownMetadataRow {
                    key: "Title".into(),
                    value: "A distinctive title".into(),
                });
            settings.markdown.metadata.push(MarkdownMetadataRow {
                key: "CSS".into(),
                value: "print.css".into(),
            });
            let path = root.join("metadata.html");
            workspace.compile_to(&ids[..2], &path).unwrap();
            let extended = fs::read_to_string(&path).unwrap();
            assert!(extended.starts_with("<!DOCTYPE html><html><head>"));
            assert!(extended.contains("<title>A distinctive title</title>"));
            assert!(extended.contains("content=\"Authored\""));
            assert!(extended.contains("href=\"print.css\""));
            assert!(extended.contains("<body data-mode=\"extended\">"));
            assert!(extended.contains("citation<sup>1</sup> and <strong>strong</strong>"));

            workspace.compile_settings.page_layout.header = "Ignore this page header".into();
            workspace.compile_settings.page_layout.footer = "Ignore this page footer".into();
            workspace.compile_to(&ids[..2], &path).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), extended);

            let settings = &mut workspace.compile_settings;
            settings.multimarkdown_compatibility = true;
            settings.save_new_format("Compatibility").unwrap();
            let saved = serde_json::to_string(&settings).unwrap();
            *settings = serde_json::from_str(&saved).unwrap();
            settings.multimarkdown_compatibility = false;
            assert!(settings.apply_saved_format("Compatibility"));
            assert!(settings.multimarkdown_compatibility);
            workspace.compile_to(&ids[..2], &path).unwrap();
            let compatibility = fs::read_to_string(&path).unwrap();
            assert!(compatibility.contains("<body data-mode=\"compatibility\">"));
            assert!(compatibility.contains("citation[^note] and <strong>strong</strong>"));

            workspace.compile_settings.markdown.metadata.clear();
            workspace
                .compile_settings
                .markdown_project_metadata
                .0
                .clear();
            workspace.project.get_mut(ids[0]).unwrap().title = "First".into();
            workspace.compile_to(&ids[1..2], &path).unwrap();
            let fragment = fs::read_to_string(path).unwrap();
            assert!(fragment.contains("<p>A citation[^note] and <strong>strong</strong>.</p>"));
            assert!(!fragment.contains("<html"));
        },
    );
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn mwh_t03_generated_resources_and_folder_reuse() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use scribbler::rich_text::{ImageSource, RichText};

    isolated_case(
        "compile_format_view::tests::multimarkdown_tests::mwh_t03_generated_resources_and_folder_reuse",
        |root| {
            install(root, CONVERTER);
            let (mut workspace, ids) = fixture();
            let item = workspace.project.get_mut(ids[1]).unwrap();
            item.text.push_str("\n\n");
            let mut png = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgba8(2, 3)
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            let mut rich = RichText::default();
            let offset = item.text.len();
            rich.insert_image(
                &mut item.text,
                offset,
                "A diagram".into(),
                ImageSource::Embedded(STANDARD.encode(png.get_ref()).into()),
            )
            .unwrap();
            item.rich_text = Some(rich);
            let path = root.join("book.html");
            let page = workspace.prepare_multimarkdown_web_page(&ids[..2]).unwrap();
            let folder = page.folder_destination(&path).unwrap();
            let (html, _) = page.publish(&path, None).unwrap();
            assert_eq!(html, folder.join("book.html"));
            assert!(!path.exists());
            let contents = fs::read_to_string(&html).unwrap();
            let relative = contents
                .split("src=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap();
            let asset = folder.join(relative);
            assert_eq!(fs::read(&asset).unwrap(), *png.get_ref());
            let css = folder.join("print.css");
            fs::write(&css, b"p { color: navy }").unwrap();

            let item = workspace.project.get_mut(ids[1]).unwrap();
            item.text = item.text.replace("BravoBody", "NewerBody");
            let page = workspace.prepare_multimarkdown_web_page(&ids[..2]).unwrap();
            assert!(page.publish(&path, None).is_err());

            // The staged asset conflicts with a preserved directory. The staged
            // HTML must not replace the original before every asset is written.
            let backup = root.join("original.png");
            fs::rename(&asset, &backup).unwrap();
            fs::create_dir(&asset).unwrap();
            fs::write(asset.join("sentinel"), b"unrelated").unwrap();
            let error = page.publish(&path, Some(true)).unwrap_err();
            assert!(error.to_string().contains("Could not publish"));
            assert_eq!(fs::read_to_string(&html).unwrap(), contents);
            assert_eq!(fs::read(asset.join("sentinel")).unwrap(), b"unrelated");
            fs::remove_file(asset.join("sentinel")).unwrap();
            fs::remove_dir(&asset).unwrap();
            fs::rename(backup, &asset).unwrap();

            page.publish(&path, Some(true)).unwrap();
            assert_eq!(fs::read(&css).unwrap(), b"p { color: navy }");
            assert_eq!(fs::read(&asset).unwrap(), *png.get_ref());
            assert!(fs::read_to_string(&html).unwrap().contains("NewerBody"));

            let control = root.join("control.html");
            workspace.compile_to(&ids[..1], &control).unwrap();
            assert!(control.is_file());
            assert!(!control.with_extension("").exists());
        },
    );
}

#[test]
fn mwh_t04_cancellation_and_failure() {
    isolated_case(
        "compile_format_view::tests::multimarkdown_tests::mwh_t04_cancellation_and_failure",
        |root| {
            let (mut workspace, ids) = fixture();
            workspace.compile_selection = Some(ids[..2].to_vec());
            let path = root.join("book.html");
            fs::write(&path, b"existing HTML").unwrap();
            workspace.finish_compile_export(
                &ids[..2],
                None,
                |_| panic!("canceled picker confirmed replacement"),
                |_, _| panic!("canceled picker opened output"),
            );
            assert!(workspace.compile_selection.is_some());
            assert_eq!(fs::read(&path).unwrap(), b"existing HTML");

            assert!(!CompileSettings::multimarkdown_html_available());
            let error = workspace.compile_to(&ids[..2], &path).unwrap_err();
            assert!(error.to_string().contains("Install MultiMarkdown"));
            assert_eq!(fs::read(&path).unwrap(), b"existing HTML");
            workspace
                .compile_settings
                .switch_output(CompileFormat::Markdown);
            let source = path.with_extension("md");
            workspace.compile_to(&ids[..2], &source).unwrap();
            assert!(fs::read_to_string(source).unwrap().contains("BravoBody"));
            workspace
                .compile_settings
                .switch_output(CompileFormat::MultiMarkdownWebPage);

            for (script, diagnostic) in [
                (
                    "#!/bin/sh\nprintf partial\nprintf 'converter diagnostic' >&2\nexit 12\n",
                    "converter diagnostic",
                ),
                ("#!/bin/sh\nprintf partial\nexit 13\n", "exit status: 13"),
            ] {
                install(root, script);
                let error = workspace.compile_to(&ids[..2], &path).unwrap_err();
                assert!(error.to_string().contains(diagnostic));
                assert_eq!(fs::read(&path).unwrap(), b"existing HTML");
            }

            install(root, CONVERTER);
            assert!(CompileSettings::multimarkdown_html_available());
            let directory = root.join("directory.html");
            fs::create_dir(&directory).unwrap();
            fs::write(directory.join("sentinel"), b"existing directory").unwrap();
            workspace.finish_compile_export(
                &ids[..2],
                Some(directory.clone()),
                |_| true,
                |_, _| panic!("failed publication opened output"),
            );
            assert!(
                workspace
                    .problem
                    .as_deref()
                    .unwrap()
                    .contains("Could not publish the MultiMarkdown Web Page")
            );
            assert_eq!(
                fs::read(directory.join("sentinel")).unwrap(),
                b"existing directory"
            );
            assert!(workspace.compile_selection.is_some());
            workspace.finish_compile_export(&ids[..2], Some(path.clone()), |_| true, |_, _| Ok(()));
            assert!(workspace.compile_selection.is_none());
            assert!(
                fs::read_to_string(path)
                    .unwrap()
                    .contains("<p>BravoBody</p>")
            );
        },
    );
}
