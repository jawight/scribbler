use super::{
    AuthorInfo, CompileFormat, CompilePreset, CompileSection, CompileSettings, RenderInput,
    converter,
    markdown::is_metadata_document,
    multimarkdown_html::{Images, convert_with_options, prepare_source, publish_document},
};
use crate::project::Project;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use uuid::Uuid;

mod resources;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LatexFraming {
    #[default]
    Preset,
    Fragment,
    Metadata,
    Class,
    Custom,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct LatexSettings {
    pub framing: LatexFraming,
    pub document_class: String,
    pub leader: String,
    pub begin: String,
    pub footer: String,
    pub support_directory: String,
    pub show_pdf_log: bool,
}

impl LatexSettings {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

pub struct MultiMarkdownLatex {
    source: String,
    images: Images,
    generated: Images,
    styles: Styles,
    roots: Vec<PathBuf>,
    complete: bool,
    pdf: bool,
    manuscript: bool,
    memoir: bool,
    show_pdf_log: bool,
}

impl CompileSettings {
    pub fn multimarkdown_pdf_engine_available(&self) -> bool {
        engine(self.preset() == CompilePreset::LatexManuscriptCourier).is_some()
    }

    pub fn multimarkdown_latex_metadata<'a>(
        &self,
        project: &Project,
        items: impl Iterator<Item = CompileSection<'a>>,
        title_fallback: &str,
        author_defaults: Option<&AuthorInfo>,
    ) -> String {
        let mut renderer =
            self.renderer_with_author_defaults(project, title_fallback, author_defaults);
        let sections = items.collect::<Vec<_>>();
        let Some(first) = sections.first().map(|section| section.item) else {
            return String::new();
        };
        let document = is_metadata_document(first).then_some(first);
        let body = if document.is_some() {
            &sections[1..]
        } else {
            &sections
        };
        let named_notes = renderer.named_footnotes(body);
        renderer.prepare_text_sections(body, &named_notes);
        renderer
            .markdown_header(first, document)
            .unwrap_or_default()
    }

    pub fn prepare_multimarkdown_latex<'a>(
        &self,
        project: &Project,
        items: impl Iterator<Item = CompileSection<'a>>,
        title_fallback: &str,
        author_defaults: Option<&AuthorInfo>,
    ) -> io::Result<MultiMarkdownLatex> {
        if !self.format.is_multimarkdown_latex() {
            return Err(io::Error::other(
                "Select a MultiMarkdown LaTeX destination.",
            ));
        }
        let items = items.collect::<Vec<_>>();
        let header = self.multimarkdown_latex_metadata(
            project,
            items.iter().copied(),
            title_fallback,
            author_defaults,
        );
        let mut renderer =
            self.renderer_with_author_defaults(project, title_fallback, author_defaults);
        renderer.latex_styles = Some(Styles::new(project, self));
        let (rendered, images) = prepare_source(&mut renderer, &items)?;
        let body = rendered
            .strip_prefix(&header)
            .unwrap_or(&rendered)
            .trim_start();
        let mut metadata = Metadata::parse(&header);
        let preset = self.preset();
        let manuscript = preset == CompilePreset::LatexManuscriptCourier;
        let (class, options, level) = match preset {
            CompilePreset::LatexArticleMemoir => ("memoir", "article", 2),
            CompilePreset::LatexBookMemoir => ("memoir", "", 2),
            CompilePreset::LatexBookTufte => ("tufte-book", "", 2),
            CompilePreset::LatexManuscriptCourier => ("article", "12pt", 3),
            _ => ("article", "", 3),
        };
        let preset_class = matches!(
            preset,
            CompilePreset::LatexBasic
                | CompilePreset::LatexArticleMemoir
                | CompilePreset::LatexBookMemoir
                | CompilePreset::LatexBookTufte
                | CompilePreset::LatexManuscriptCourier
        );
        let framing = match self.latex.framing {
            LatexFraming::Preset if preset_class => LatexFraming::Class,
            LatexFraming::Preset => LatexFraming::Metadata,
            framing => framing,
        };
        let mut generated = Vec::new();
        let mut complete = false;
        let mut memoir = false;
        let styles = renderer
            .latex_styles
            .take()
            .expect("LaTeX styles configured");
        match framing {
            LatexFraming::Class => {
                let configured_class = self.latex.document_class.trim();
                let class = if configured_class.is_empty() {
                    class
                } else {
                    configured_class
                };
                memoir = class == "memoir";
                framing_class(
                    &mut metadata,
                    &mut generated,
                    &styles,
                    class,
                    options,
                    manuscript,
                )?;
                complete = true;
            }
            LatexFraming::Metadata | LatexFraming::Custom => {
                let class = metadata.take("Document Class");
                let keys = ["LaTeX Leader", "LaTeX Begin", "LaTeX Footer"];
                let values = keys.map(|key| metadata.take(key));
                let custom = [&self.latex.leader, &self.latex.begin, &self.latex.footer];
                let mut has_frames = false;
                for (index, (key, value)) in keys.into_iter().zip(values).enumerate() {
                    let override_text = custom[index];
                    if framing == LatexFraming::Custom && !override_text.trim().is_empty() {
                        attach_frame(&mut metadata, &mut generated, key, override_text);
                        has_frames = true;
                    } else if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
                        if value.trim_start().starts_with(['\\', '%']) || value.contains('\n') {
                            attach_frame(&mut metadata, &mut generated, key, &value);
                        } else {
                            metadata.set(key, &value);
                        }
                        has_frames = true;
                    }
                }
                if has_frames {
                    complete = true;
                } else if let Some(class) = class.filter(|value| !value.trim().is_empty()) {
                    memoir = class.trim() == "memoir";
                    framing_class(
                        &mut metadata,
                        &mut generated,
                        &styles,
                        class.trim(),
                        "",
                        manuscript,
                    )?;
                    complete = true;
                }
            }
            LatexFraming::Fragment => {}
            LatexFraming::Preset => unreachable!(),
        }
        if !complete {
            for key in ["LaTeX Leader", "LaTeX Begin", "LaTeX Footer"] {
                metadata.take(key);
            }
        }

        let header_level = metadata.take("Base Header Level");
        metadata.set(
            "Base Header Level",
            match preset {
                CompilePreset::LatexArticleMemoir => "2",
                _ => header_level
                    .as_deref()
                    .unwrap_or(if level == 3 { "3" } else { "2" }),
            },
        );
        let source = format!("{}\n\n{body}", metadata.render());
        let project_dir = self.project_path.as_deref().and_then(Path::parent);
        let support = self.latex.support_directory.trim();
        let roots = (!support.is_empty())
            .then(|| project_dir.unwrap_or(Path::new(".")).join(support))
            .into_iter()
            .chain(project_dir.map(Path::to_owned))
            .collect();
        Ok(MultiMarkdownLatex {
            source,
            images,
            generated,
            styles,
            roots,
            complete,
            pdf: self.format == CompileFormat::MultiMarkdownPdf,
            manuscript,
            memoir,
            show_pdf_log: self.latex.show_pdf_log,
        })
    }
}

pub struct LatexPublication {
    pub path: PathBuf,
    pub warnings: Option<String>,
    pub pdf_log: Option<String>,
}

impl MultiMarkdownLatex {
    pub fn publish(
        &self,
        path: &Path,
        choose_reuse: impl FnOnce(&Path) -> Option<bool>,
    ) -> io::Result<Option<LatexPublication>> {
        self.publish_with_tools(
            path,
            converter::discover("multimarkdown").as_deref(),
            self.pdf
                .then(|| engine(self.manuscript))
                .flatten()
                .as_deref(),
            choose_reuse,
        )
    }

    fn publish_with_tools(
        &self,
        path: &Path,
        converter: Option<&Path>,
        engine: Option<&Path>,
        choose_reuse: impl FnOnce(&Path) -> Option<bool>,
    ) -> io::Result<Option<LatexPublication>> {
        let converter = converter.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Install a compatible MultiMarkdown converter and make it available on PATH.",
            )
        })?;
        let engine = if self.pdf {
            Some(engine.ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    if self.manuscript {
                        "Install XeLaTeX or pdfLaTeX to typeset the PDF."
                    } else {
                        "Install pdfLaTeX to typeset the PDF."
                    },
                )
            })?)
        } else {
            None
        };
        if self.pdf && !self.complete {
            return Err(io::Error::other(
                "Incomplete LaTeX document. Choose complete framing to typeset the PDF.",
            ));
        }
        let (output, warnings) = convert_with_options(
            converter,
            &self.source,
            if self.memoir { "memoir" } else { "latex" },
            false,
            &self.images,
            &[if self.complete { "--full" } else { "--snippet" }],
        )?;
        let output = String::from_utf8(output)
            .map_err(|_| io::Error::other("MultiMarkdown returned invalid LaTeX text."))?;
        if output.trim().is_empty() {
            return Err(io::Error::other("MultiMarkdown returned no LaTeX output."));
        }
        let mut generated = self.generated.clone();
        generated.extend(self.images.iter().cloned());
        let output = self.styles.apply(output);
        let (source, files, framing) = resources::collect(output, generated, &self.roots)?;
        if self.complete && !framing.complete() {
            return Err(io::Error::other(
                "Incomplete LaTeX document. Check the class, opening and closing material.",
            ));
        }
        let (destination, pdf_log) = if let Some(engine) = engine {
            let (pdf, log) = typeset(engine, &source, &files, self.show_pdf_log)?;
            let path = publish_document(path, None, None, &pdf, &[]).map_err(publish_error)?;
            (path, log)
        } else {
            let folder = (!files.is_empty()).then(|| path.with_extension(""));
            let preserve = if let Some(folder) = folder.as_deref().filter(|folder| folder.is_dir())
            {
                let Some(choice) = choose_reuse(folder) else {
                    return Ok(None);
                };
                Some(choice)
            } else {
                None
            };
            let path = publish_document(path, folder, preserve, source.as_bytes(), &files)
                .map_err(publish_error)?;
            (path, None)
        };
        Ok(Some(LatexPublication {
            path: destination,
            warnings,
            pdf_log,
        }))
    }
}

fn publish_error(error: io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("Could not publish MultiMarkdown LaTeX output: {error}"),
    )
}

fn engine(manuscript: bool) -> Option<PathBuf> {
    manuscript
        .then(|| converter::discover("xelatex"))
        .flatten()
        .or_else(|| converter::discover("pdflatex"))
}

fn typeset(
    engine: &Path,
    source: &str,
    files: &Images,
    show_pdf_log: bool,
) -> io::Result<(Vec<u8>, Option<String>)> {
    let staging = converter::Staging::create(&std::env::temp_dir(), "latex")?;
    for (name, bytes) in files {
        fs::write(staging.0.join(name), bytes)?;
    }
    let tex = "scribbler-manuscript.tex";
    fs::write(staging.0.join(tex), source)?;
    let pdf_path = staging.0.join("scribbler-manuscript.pdf");
    for pass in 1..=3 {
        match fs::remove_file(&pdf_path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let output = Command::new(engine)
            .current_dir(&staging.0)
            .env("openout_any", "p")
            .args([
                "-interaction=nonstopmode",
                "-halt-on-error",
                "-no-shell-escape",
                tex,
            ])
            .stdin(Stdio::null())
            .output()
            .map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!("Could not run the TeX engine: {error}"),
                )
            })?;
        if !output.status.success() {
            let diagnostics = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            let excerpt: Vec<_> = diagnostics.lines().rev().take(12).collect();
            let excerpt = excerpt.into_iter().rev().collect::<Vec<_>>().join("\n");
            return Err(io::Error::other(format!(
                "LaTeX typesetting failed on pass {pass} ({}).\n{excerpt}\n{}",
                output.status,
                stderr.trim(),
            )));
        }
    }
    let pdf = fs::read(pdf_path).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("TeX did not produce a readable PDF: {error}"),
        )
    })?;
    if !pdf.starts_with(b"%PDF-")
        || !pdf.trim_ascii_end().ends_with(b"%%EOF")
        || !pdf
            .windows(b"startxref".len())
            .any(|part| part == b"startxref")
    {
        return Err(io::Error::other(
            "TeX produced an incomplete or invalid PDF.",
        ));
    }
    let log = show_pdf_log
        .then(|| fs::read(staging.0.join("scribbler-manuscript.log")).ok())
        .flatten()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    Ok((pdf, log))
}

#[derive(Default)]
struct Metadata(Vec<(String, String)>);

impl Metadata {
    fn parse(header: &str) -> Self {
        let mut rows: Vec<(String, String)> = Vec::new();
        for line in header.lines() {
            if line.starts_with(char::is_whitespace) {
                if let Some((_, value)) = rows.last_mut() {
                    value.push('\n');
                    value.push_str(line.strip_prefix("    ").unwrap_or(line));
                }
            } else if let Some((key, value)) = line.split_once(':') {
                rows.push((key.trim().into(), value.trim().into()));
            }
        }
        Self(rows)
    }

    fn take(&mut self, key: &str) -> Option<String> {
        let value = self
            .0
            .iter()
            .rev()
            .find(|(prior, _)| prior.eq_ignore_ascii_case(key))
            .map(|(_, value)| value.clone());
        self.0.retain(|(prior, _)| !prior.eq_ignore_ascii_case(key));
        value
    }

    fn set(&mut self, key: &str, value: &str) {
        self.take(key);
        self.0.push((key.into(), value.into()));
    }

    fn render(&self) -> String {
        self.0
            .iter()
            .map(|(key, value)| format!("{key}: {}", value.replace('\n', "\n    ")))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn attach_frame(metadata: &mut Metadata, files: &mut Images, key: &str, content: &str) {
    let filename = format!(
        "scribbler-{}.tex",
        key.to_ascii_lowercase().replace(' ', "-")
    );
    metadata.set(key, &filename);
    files.push((filename, content.as_bytes().to_vec()));
}

fn framing_class(
    metadata: &mut Metadata,
    generated: &mut Images,
    styles: &Styles,
    class: &str,
    options: &str,
    manuscript: bool,
) -> io::Result<()> {
    if !class
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
    {
        return Err(io::Error::other("Enter a LaTeX document class name."));
    }
    let options = if options.is_empty() {
        String::new()
    } else {
        format!("[{options}]")
    };
    let mut leader = format!(
        "\\documentclass{options}{{{class}}}\n\\usepackage{{graphicx}}\n\\usepackage{{booktabs}}\n\\usepackage{{hyperref}}\n"
    );
    if manuscript {
        leader.push_str("\\usepackage{courier}\n\\renewcommand{\\familydefault}{\\ttdefault}\n\\linespread{1.6}\n");
    }
    if styles.has_index() {
        leader.push_str("\\usepackage{makeidx}\n\\makeindex\n");
    }
    attach_frame(metadata, generated, "LaTeX Leader", &leader);
    attach_frame(
        metadata,
        generated,
        "LaTeX Begin",
        concat!(
            "\\providecommand{\\mytitle}{}\n\\providecommand{\\myauthor}{}\n",
            "\\title{\\mytitle}\n\\author{\\myauthor}\n\\date{}\n",
            "\\begin{document}\n\\ifx\\mytitle\\empty\\else\\maketitle\\fi\n",
        ),
    );
    if styles.has_index() {
        attach_frame(metadata, generated, "LaTeX Footer", "\\printindex\n");
    } else {
        metadata.take("LaTeX Footer");
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Style {
    Heading,
    IndexTerm,
    IndexKey,
    Raw,
}

pub(super) struct Styles {
    ids: Vec<Uuid>,
    styles: BTreeMap<Uuid, Style>,
    prefix: String,
    edits: Vec<(String, Style, String)>,
}

impl Styles {
    fn new(project: &Project, settings: &CompileSettings) -> Self {
        let styles: BTreeMap<_, _> = project
            .formatting
            .styles
            .iter()
            .filter_map(|style| {
                let kind = match style.name.to_ascii_lowercase().as_str() {
                    "unnumbered heading" => Style::Heading,
                    "index term" => Style::IndexTerm,
                    "index key" => Style::IndexKey,
                    "raw latex" => Style::Raw,
                    _ if settings.markdown.raw_markup_styles.contains(&style.id) => Style::Raw,
                    _ => return None,
                };
                Some((style.id, kind))
            })
            .collect();
        Self {
            ids: styles.keys().copied().collect(),
            styles,
            prefix: format!("ScribblerLatex{}", Uuid::new_v4().simple()),
            edits: Vec::new(),
        }
    }

    pub(super) fn ids(&self) -> &[Uuid] {
        &self.ids
    }

    fn has_index(&self) -> bool {
        self.edits
            .iter()
            .any(|(_, style, _)| matches!(style, Style::IndexKey | Style::IndexTerm))
    }

    pub(super) fn mark(&mut self, input: &mut RenderInput<'_>) {
        let edits = input
            .named_styles
            .spans()
            .iter()
            .rev()
            .filter_map(|span| {
                let style = *self.styles.get(&span.format.named_style?)?;
                let original = input.text.get(span.range.clone())?;
                let text = original.trim();
                if text.is_empty() {
                    return None;
                }
                let start = span.range.start + original.len() - original.trim_start().len();
                let end = start + text.len();
                let range = if matches!(style, Style::IndexTerm) {
                    end..end
                } else {
                    start..end
                };
                let token = format!("{}N{}End", self.prefix, self.edits.len());
                self.edits.push((token.clone(), style, text.to_owned()));
                Some((range, token))
            })
            .collect::<Vec<_>>();
        for (range, token) in edits {
            input.replace_match(&range, &token, false);
        }
    }

    fn apply(&self, mut output: String) -> String {
        for (token, style, value) in &self.edits {
            let replacement = match style {
                Style::Raw => value.clone(),
                Style::Heading => format!("\\section*{{{}}}", escape_tex(value, false)),
                Style::IndexTerm | Style::IndexKey => {
                    format!("\\index{{{}}}", escape_tex(value, true))
                }
            };
            output = output.replace(token, &replacement);
        }
        output
    }
}

fn escape_tex(value: &str, index: bool) -> String {
    let mut escaped = String::new();
    for ch in value.chars() {
        match ch {
            '\\' => escaped.push_str("\\textbackslash{}"),
            '~' => escaped.push_str("\\textasciitilde{}"),
            '^' => escaped.push_str("\\textasciicircum{}"),
            '"' | '!' | '@' | '|' if index => {
                escaped.push('"');
                escaped.push(ch);
            }
            ch => {
                if "#$%&_{}".contains(ch) {
                    escaped.push('\\');
                }
                escaped.push(ch);
            }
        }
    }
    escaped
}
