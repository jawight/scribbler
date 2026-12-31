use super::*;
use scribbler::{
    compile::{LatexFraming, MarkdownMetadataRow},
    rich_text::{CharacterFormat, FormatChange, RichText, StyleKind},
};
use std::{
    fmt::Write as _,
    io::Cursor,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::Command,
};

const SOURCE: CompileFormat = CompileFormat::MultiMarkdownLatex;
const PDF: CompileFormat = CompileFormat::MultiMarkdownPdf;
const CATALOG: [&str; 7] = [
    "Article (Memoir)",
    "Basic MultiMarkdown",
    "Book (Memoir)",
    "Book (Tufte)",
    "Manuscript (Courier)",
    "Markdown Outline",
    "Modern (Custom LaTeX)",
];

fn isolated(name: &str, run: impl FnOnce(&Path, &Path)) {
    const ROOT: &str = "SCRIBBLER_MLT_ROOT";
    let converter = PathBuf::from(
        std::env::var_os("SCRIBBLER_TEST_MMD")
            .expect("Set SCRIBBLER_TEST_MMD to a compatible MultiMarkdown executable."),
    );
    if let Some(root) = std::env::var_os(ROOT) {
        run(Path::new(&root), &converter);
        return;
    }
    let artifacts = Artifacts::new();
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("compile_format_view::tests::multimarkdown_latex_tests::{name}"),
            "--ignored",
            "--nocapture",
        ])
        .env(ROOT, &artifacts.0)
        .env("PATH", &artifacts.0)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    println!("{stdout}");
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn install(root: &Path, converter: &Path) {
    fs::copy(converter, root.join("multimarkdown")).unwrap();
}

fn script(path: &Path, contents: &str) {
    fs::write(path, format!("#!/bin/sh\nset -eu\n{contents}")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn select(workspace: &mut Workspace, output: CompileFormat, preset: CompilePreset) {
    workspace.compile_settings.switch_output(output);
    workspace.compile_settings.set_preset(preset);
}

fn metadata(key: &str, value: &str) -> MarkdownMetadataRow {
    MarkdownMetadataRow {
        key: key.into(),
        value: value.into(),
    }
}

fn complete_workspace() -> (Workspace, [Uuid; 3], [Uuid; 3]) {
    let (mut workspace, ids, types) = rich_fixture();
    workspace.compile_settings.book_title = "Distinct Title".into();
    workspace.compile_settings.book_author = "Distinct Author".into();
    (workspace, ids, types)
}

fn publish_source(workspace: &Workspace, ids: &[Uuid], destination: &Path) -> PathBuf {
    workspace
        .prepare_multimarkdown_latex(ids)
        .unwrap()
        .publish(destination, |_| Some(true))
        .unwrap()
        .unwrap()
        .path
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

fn file_contents(folder: &Path) -> String {
    fs::read_dir(folder)
        .unwrap()
        .filter_map(|entry| {
            let path = entry.unwrap().path();
            (path
                .extension()
                .is_some_and(|extension| extension == "tex" || extension == "cls"))
            .then(|| read(&path))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
#[ignore = "requires a compatible MultiMarkdown executable via SCRIBBLER_TEST_MMD"]
fn mlt_t01_catalog_scope_and_layouts() {
    isolated("mlt_t01_catalog_scope_and_layouts", |root, converter| {
        install(root, converter);
        let (mut workspace, ids, types) = complete_workspace();
        let mut excluded = Item::new("ExcludedTitle", Kind::Text);
        excluded.included = false;
        excluded.text = "ExcludedBody".into();
        workspace
            .project
            .items
            .iter_mut()
            .find(|item| item.kind == Kind::Draft)
            .unwrap()
            .children
            .push(excluded);
        for format in [SOURCE, PDF] {
            assert!(CompileFormat::ALL.contains(&format));
            assert_eq!(
                format
                    .presets()
                    .iter()
                    .map(|preset| format.preset_name(*preset))
                    .collect::<Vec<_>>(),
                CATALOG
            );
        }
        assert!(
            !CompileFormat::Pdf
                .presets()
                .contains(&CompilePreset::LatexArticleMemoir)
        );
        assert!(
            !CompileFormat::Markdown
                .presets()
                .contains(&CompilePreset::LatexArticleMemoir)
        );
        let selected = workspace.default_compile_selection();
        for (preset, file) in [
            (CompilePreset::LatexBasic, "basic.tex"),
            (CompilePreset::LatexArticleMemoir, "article.tex"),
        ] {
            select(&mut workspace, SOURCE, preset);
            for (section, layout) in types.into_iter().zip([
                SectionLayout::Title,
                SectionLayout::TitleAndText,
                SectionLayout::Text,
            ]) {
                workspace
                    .compile_settings
                    .set_section_type_layout(section, Some(layout));
            }
            workspace.compile_settings.markdown.heading_level = Some(1);
            let compiled = read(&publish_source(&workspace, &selected, &root.join(file)));
            assert!(
                compiled.find("AlphaBinderTitle").unwrap()
                    < compiled.find("BravoBinderTitle").unwrap(),
                "{compiled}"
            );
            for forbidden in [
                "AlphaBody",
                "CharlieBinderTitle",
                "ExcludedTitle",
                "ExcludedBody",
            ] {
                assert!(!compiled.contains(forbidden), "{compiled}");
            }
            if preset == CompilePreset::LatexArticleMemoir {
                assert!(
                    compiled.contains("\\chapter{AlphaBinderTitle}"),
                    "{compiled}"
                );
            } else {
                assert!(
                    compiled.contains("\\section{AlphaBinderTitle}"),
                    "{compiled}"
                );
            }
        }
        select(&mut workspace, SOURCE, CompilePreset::LatexMarkdownOutline);
        workspace
            .compile_settings
            .set_section_type_layout(types[1], Some(SectionLayout::TitleAndSynopsis));
        let outline = read(&publish_source(&workspace, &ids, &root.join("outline.tex")));
        let second = workspace.project.get(ids[1]).unwrap();
        assert!(
            outline.contains(&second.title)
                && outline.contains(second.synopsis.as_deref().unwrap())
        );
        assert!(!outline.contains(&second.text));
        workspace.save_compile_settings();
        workspace.project =
            serde_json::from_slice(&serde_json::to_vec(&workspace.project).unwrap()).unwrap();
        workspace.open_compile();
        assert_eq!(workspace.compile_settings.format, SOURCE);
        assert_eq!(
            workspace.compile_settings.preset(),
            CompilePreset::LatexMarkdownOutline
        );
        assert_eq!(
            workspace.compile_settings.section_type_layout(types[1]),
            Some(SectionLayout::TitleAndSynopsis)
        );
    });
}

#[test]
#[ignore = "requires a compatible MultiMarkdown executable via SCRIBBLER_TEST_MMD"]
fn mlt_t02_framing_and_metadata() {
    isolated("mlt_t02_framing_and_metadata", |root, converter| {
        install(root, converter);
        let (mut workspace, ids, _) = complete_workspace();
        select(&mut workspace, SOURCE, CompilePreset::LatexArticleMemoir);
        let preview = workspace.compile_settings.multimarkdown_latex_metadata(
            &workspace.project,
            workspace.selected_compile_items(&ids),
            "Fallback",
            None,
        );
        assert!(
            preview.contains("Title: Distinct Title")
                && preview.contains("Author: Distinct Author")
        );
        assert!(preview.contains("Base Header Level: 2"));
        let class = publish_source(&workspace, &ids, &root.join("class.tex"));
        assert!(read(&class).contains("\\def\\mytitle{Distinct Title}"));
        let support = file_contents(class.parent().unwrap());
        assert!(
            support.contains("\\documentclass[article]{memoir}")
                && support.contains("\\begin{document}")
        );
        select(&mut workspace, SOURCE, CompilePreset::LatexModern);
        workspace.compile_settings.latex.framing = LatexFraming::Metadata;
        workspace.compile_settings.markdown.metadata = vec![
            metadata("lAtEx LEADER", "leader.tex"),
            metadata("latex BEGIN", "begin.tex"),
            metadata("LateX footer", "footer.tex"),
            metadata("LATEX FOOTER", "last.tex"),
        ];
        workspace.compile_settings.latex.support_directory = root.display().to_string();
        fs::write(
            root.join("leader.tex"),
            "\\documentclass{article}\n% opening marker",
        )
        .unwrap();
        fs::write(
            root.join("begin.tex"),
            "\\begin{document}\n% beginning marker",
        )
        .unwrap();
        fs::write(root.join("last.tex"), "% closing marker").unwrap();
        let custom = publish_source(&workspace, &ids, &root.join("custom.tex"));
        let tex = read(&custom);
        let frames = tex
            .lines()
            .filter_map(|line| line.strip_prefix("\\input{")?.strip_suffix('}'))
            .map(|name| read(&custom.with_file_name(name)))
            .collect::<Vec<_>>();
        assert!(frames[0].contains("opening marker") && frames[1].contains("beginning marker"));
        assert!(frames[2].contains("closing marker"));
        let input_offsets = tex
            .match_indices("\\input{")
            .map(|(offset, _)| offset)
            .collect::<Vec<_>>();
        let title_offset = tex.find("\\def\\mytitle").unwrap();
        assert!(input_offsets[0] < title_offset && title_offset < input_offsets[1]);
        println!("Duplicate framing key precedence: last noncanonical casing row wins.");
        workspace.compile_settings.markdown.metadata.clear();
        workspace
            .compile_settings
            .markdown_project_metadata
            .0
            .clear();
        let fragment = publish_source(&workspace, &ids, &root.join("fragment.tex"));
        assert_eq!(fragment, root.join("fragment.tex"));
        let tex = read(&fragment);
        assert!(!tex.contains("\\documentclass") && !tex.contains("\\end{document}"));
    });
}

#[test]
#[ignore = "requires a compatible MultiMarkdown executable via SCRIBBLER_TEST_MMD"]
fn mlt_t03_resources_and_section_semantics() {
    isolated(
        "mlt_t03_resources_and_section_semantics",
        |root, converter| {
            install(root, converter);
            let (mut workspace, ids, types) = complete_workspace();
            select(&mut workspace, SOURCE, CompilePreset::LatexModern);
            workspace.compile_settings.latex.framing = LatexFraming::Custom;
            workspace.compile_settings.latex.leader =
                "\\documentclass{samplebook}\n\\usepackage{graphicx}\n\\input{nested/start}".into();
            workspace.compile_settings.latex.begin = "\\begin{document}".into();
            workspace.compile_settings.latex.footer = "% custom end".into();
            let support = root.join("support");
            workspace.compile_settings.latex.support_directory = support.display().to_string();
            fs::create_dir_all(support.join("nested")).unwrap();
            let values = [
                ("Unnumbered Heading", "Scope Heading"),
                ("Index Term", "Readable Term"),
                ("Index Key", "Hidden Key"),
                ("Raw LaTeX", "\\textbf{Raw Content}"),
            ];
            let text = "Scope Heading\n\nVisible Readable Term between Hidden Key after.\n\n\\textbf{Raw Content}\n\n![Shown](image.png)";
            let mut rich = RichText::default();
            for (name, marker) in values {
                let style = workspace.project.formatting.save_style(
                    name,
                    StyleKind::Character,
                    CharacterFormat::default(),
                );
                let start = text.find(marker).unwrap();
                assert!(rich.apply(
                    text,
                    start..start + marker.len(),
                    FormatChange::Set(CharacterFormat {
                        named_style: Some(style),
                        ..Default::default()
                    })
                ));
            }
            let item = workspace.project.get_mut(ids[0]).unwrap();
            item.text = text.into();
            item.rich_text = Some(rich);
            workspace
                .compile_settings
                .set_section_type_layout(types[1], Some(SectionLayout::TextOnNewPage));
            let path = root.join("portable.tex");
            let folder = path.with_extension("");
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("sentinel.dat"), [0, 1, 255]).unwrap();
            let export = workspace.prepare_multimarkdown_latex(&ids).unwrap();
            let error = export.publish(&path, |_| Some(true)).err().unwrap();
            assert!(error.to_string().contains("Missing LaTeX support file"));
            fs::write(
                support.join("samplebook.cls"),
                "\\ProvidesClass{samplebook}\n\\LoadClass{article}",
            )
            .unwrap();
            fs::write(
                support.join("nested/start.tex"),
                "\\input{second}\n% first dependency",
            )
            .unwrap();
            fs::write(support.join("nested/second.tex"), "% second dependency").unwrap();
            let mut png = Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(1, 1)
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            fs::write(support.join("image.png"), png.get_ref()).unwrap();
            assert!(export.publish(&path, |_| None).unwrap().is_none());
            let published = export.publish(&path, |_| Some(true)).unwrap().unwrap();
            let compiled = read(&published.path);
            for marker in [
                "\\section*{Scope Heading}",
                "Readable Term\\index{Readable Term}",
                "\\index{Hidden Key}",
                "\\textbf{Raw Content}",
                "\\clearpage",
            ] {
                assert!(compiled.contains(marker), "{compiled}");
            }
            assert!(!compiled.contains("addcontentsline"));
            assert_eq!(compiled.matches("Hidden Key").count(), 1);
            let moved = root.join("moved");
            fs::rename(&folder, &moved).unwrap();
            assert_eq!(fs::read(moved.join("sentinel.dat")).unwrap(), [0, 1, 255]);
            assert!(moved.join("samplebook.cls").is_file());
            let support = file_contents(&moved);
            assert!(support.contains("first dependency") && support.contains("second dependency"));
            for line in support.lines() {
                if let Some(name) = line
                    .strip_prefix("\\input{")
                    .and_then(|line| line.strip_suffix('}'))
                {
                    assert!(moved.join(name).is_file(), "{line}");
                }
            }
            let mounted_image = fs::read_dir(&moved)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|path| path.extension().is_some_and(|ext| ext == "png"))
                .unwrap();
            assert_eq!(&fs::read(mounted_image).unwrap(), png.get_ref());
            assert_eq!(read(&moved.join("portable.tex")), compiled);
        },
    );
}

fn pdf_fixture() -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 72] /Resources << >> /Contents 4 0 R >>",
        "<< /Length 0 >>\nstream\nendstream",
    ];
    let mut pdf = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        writeln!(pdf, "{} 0 obj\n{object}\nendobj", index + 1).unwrap();
    }
    let xref = pdf.len();
    pdf.push_str("xref\n0 5\n0000000000 65535 f \n");
    for offset in offsets {
        writeln!(pdf, "{offset:010} 00000 n ").unwrap();
    }
    writeln!(
        pdf,
        "trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF"
    )
    .unwrap();
    pdf.into_bytes()
}

fn install_engine(root: &Path, tool: &str) {
    fs::write(root.join("fixture.pdf"), pdf_fixture()).unwrap();
    script(
        &root.join(tool),
        &format!(
            r#"
test "$*" = '-interaction=nonstopmode -halt-on-error -no-shell-escape scribbler-manuscript.tex'
test -f scribbler-manuscript.tex
test -f scribbler-latex-leader.tex
printf '%s\n' '{tool}' >> "{0}/passes"
/bin/cp scribbler-manuscript.tex "{0}/generated.tex"
/bin/cp "{0}/fixture.pdf" scribbler-manuscript.pdf
printf 'Engine log from %s\n' '{tool}' > scribbler-manuscript.log
"#,
            root.display()
        ),
    );
}

#[test]
#[ignore = "requires a compatible MultiMarkdown executable via SCRIBBLER_TEST_MMD"]
fn mlt_t04_engine_passes_and_log() {
    isolated("mlt_t04_engine_passes_and_log", |root, converter| {
        install(root, converter);
        install_engine(root, "pdflatex");
        install_engine(root, "xelatex");
        let (mut workspace, ids, _) = complete_workspace();
        workspace
            .project
            .get_mut(ids[0])
            .unwrap()
            .text
            .push_str("\n\nSee [Linked Section][remote].\n\n## Linked Section [remote]");
        workspace.compile_settings.book_forename = "DistinctForename".into();
        workspace.compile_settings.book_surname = "DistinctSurname".into();
        for (index, (preset, engine, show_log)) in [
            (CompilePreset::LatexArticleMemoir, "pdflatex", true),
            (CompilePreset::LatexManuscriptCourier, "xelatex", true),
            (CompilePreset::LatexManuscriptCourier, "pdflatex", false),
        ]
        .into_iter()
        .enumerate()
        {
            if index == 2 {
                fs::remove_file(root.join("xelatex")).unwrap();
            }
            select(&mut workspace, PDF, preset);
            workspace.compile_settings.latex.show_pdf_log = show_log;
            let path = root.join(format!("run{index}.pdf"));
            workspace.finish_compile_export(&ids, Some(path.clone()), |_| true, |_, _| Ok(()));
            assert!(workspace.problem.is_none(), "{:?}", workspace.problem);
            assert_eq!(fs::read(&path).unwrap(), pdf_fixture());
            assert_eq!(
                read(&root.join("passes")).lines().collect::<Vec<_>>(),
                [engine; 3]
            );
            fs::remove_file(root.join("passes")).unwrap();
            let tex = read(&root.join("generated.tex"));
            assert!(
                tex.contains("\\label{remote}") && tex.contains("\\autoref{remote}"),
                "{tex}"
            );
            if index > 0 {
                assert!(
                    tex.contains("DistinctForename") && tex.contains("DistinctSurname"),
                    "{tex}"
                );
            }
            assert_eq!(
                workspace.compile_pdf_log.as_deref(),
                show_log
                    .then(|| format!("Engine log from {engine}\n"))
                    .as_deref()
            );
        }
    });
}

#[test]
#[ignore = "requires a compatible MultiMarkdown executable via SCRIBBLER_TEST_MMD"]
fn mlt_t05_prerequisites_failures_and_retry() {
    isolated(
        "mlt_t05_prerequisites_failures_and_retry",
        |root, converter| {
            let (mut workspace, ids, _) = complete_workspace();
            select(&mut workspace, PDF, CompilePreset::LatexBasic);
            let path = root.join("previous.pdf");
            fs::write(&path, b"previous contents").unwrap();
            workspace.finish_compile_export(
                &ids,
                None,
                |_| panic!("chooser cancelled"),
                |_, _| panic!("chooser cancelled"),
            );
            assert_eq!(fs::read(&path).unwrap(), b"previous contents");
            let assert_failed = |workspace: &Workspace, destination: &Path, message: &str| {
                let error = workspace.compile_to(&ids, destination).unwrap_err();
                assert!(error.to_string().contains(message), "{error}");
                assert_eq!(fs::read(&path).unwrap(), b"previous contents");
            };
            assert_failed(&workspace, &path, "MultiMarkdown converter");
            install(root, converter);
            assert_failed(&workspace, &path, "Install pdfLaTeX");
            install_engine(root, "pdflatex");
            workspace.compile_settings.latex.framing = LatexFraming::Fragment;
            assert_failed(&workspace, &path, "Incomplete LaTeX document");
            workspace.compile_settings.latex.framing = LatexFraming::Preset;
            for contents in [
                "exit 1",
                "printf '%%PDF-1.4' > scribbler-manuscript.pdf\nexit 1",
            ] {
                script(&root.join("pdflatex"), contents);
                assert_failed(&workspace, &path, "typesetting failed on pass 1");
            }
            script(&root.join("pdflatex"), "exit 0");
            assert_failed(&workspace, &path, "did not produce a readable PDF");
            script(
                &root.join("pdflatex"),
                "printf '%%PDF-1.4' > scribbler-manuscript.pdf",
            );
            assert_failed(&workspace, &path, "incomplete or invalid PDF");
            install_engine(root, "pdflatex");
            assert_failed(
                &workspace,
                &root.join("missing-parent/demo.pdf"),
                "Could not publish",
            );
            workspace.compile_to(&ids, &path).unwrap();
            assert_eq!(fs::read(&path).unwrap(), pdf_fixture());
            fs::remove_file(root.join("multimarkdown")).unwrap();
            workspace
                .compile_settings
                .switch_output(CompileFormat::Markdown);
            workspace
                .compile_to(&ids, &root.join("independent.md"))
                .unwrap();
            assert!(root.join("independent.md").is_file());
            println!("Chooser cancellation exercised via finish_compile_export(None).");
        },
    );
}
