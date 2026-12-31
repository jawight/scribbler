use super::CompileRenderer;
use crate::project::{Item, Kind};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, fmt::Write as _};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkdownSyntax {
    #[default]
    MultiMarkdown,
    Pandoc,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct MarkdownMetadataRow {
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ProjectMarkdownMetadata(pub Vec<MarkdownMetadataRow>);

impl Default for ProjectMarkdownMetadata {
    fn default() -> Self {
        Self(
            [("Title", "<$projecttitle>"), ("Author", "<$author>")]
                .into_iter()
                .map(|(key, value)| MarkdownMetadataRow {
                    key: key.into(),
                    value: value.into(),
                })
                .collect(),
        )
    }
}

pub(super) fn is_metadata_document(item: &Item) -> bool {
    item.kind == Kind::Text && matches!(item.title.as_str(), "Metadata" | "Meta data" | "Meta–data")
}

impl CompileRenderer<'_> {
    pub(super) fn markdown_header(
        &mut self,
        first: &Item,
        document: Option<&Item>,
    ) -> Option<String> {
        let settings = &self.settings.markdown;
        let syntax = self.markdown.syntax;
        let project_rows = self.settings.markdown_project_metadata.0.as_slice();
        let (before, after) = settings.metadata.split_at(
            settings
                .metadata_insertion
                .unwrap_or(0)
                .min(settings.metadata.len()),
        );
        let (project_document, trailing_document) = if settings.metadata_insertion.is_some() {
            (document, None)
        } else {
            (None, document)
        };
        let mut entries = Vec::<(Option<Cow<'_, str>>, String)>::new();
        for (rows, document) in [
            (before, None),
            (project_rows, project_document),
            (after, trailing_document),
        ] {
            for row in rows {
                let key = row.key.trim();
                if key.is_empty()
                    || (syntax == MarkdownSyntax::MultiMarkdown && key.contains([':', '\r', '\n']))
                {
                    continue;
                }
                let value = self.render(first, &row.value).into_owned();
                if value.trim().is_empty() {
                    continue;
                }
                let key = if syntax == MarkdownSyntax::Pandoc {
                    let key = key.to_lowercase();
                    entries.retain(|(prior, _)| prior.as_deref() != Some(key.as_str()));
                    Cow::Owned(key)
                } else {
                    Cow::Borrowed(key)
                };
                entries.push((Some(key), value));
            }
            if let Some(document) = document {
                let authored = self.render(document, &document.text);
                if !authored.trim().is_empty() {
                    entries.push((None, authored.into_owned()));
                }
            }
        }

        if self.settings.format.is_multimarkdown_latex() {
            if self.settings.preset() == super::CompilePreset::LatexArticleMemoir {
                entries.push((Some(Cow::Borrowed("Base Header Level")), "2".into()));
            }
            if self.settings.preset() == super::CompilePreset::LatexManuscriptCourier {
                for (key, value) in [
                    ("Author Forename", &self.author.forename),
                    ("Author Surname", &self.author.surname),
                ] {
                    if !value.trim().is_empty() {
                        entries.push((Some(Cow::Borrowed(key)), value.clone()));
                    }
                }
            }
        }
        let mut header = String::new();
        for (key, value) in entries {
            let Some(key) = key else {
                if syntax == MarkdownSyntax::MultiMarkdown {
                    header.push_str(value.trim_end_matches(['\r', '\n']));
                    header.push('\n');
                } else {
                    header.push_str(&value);
                    if !value.ends_with('\n') {
                        header.push('\n');
                    }
                }
                continue;
            };
            match syntax {
                MarkdownSyntax::MultiMarkdown => {
                    let mut lines = value.lines();
                    writeln!(header, "{key}: {}", lines.next().unwrap_or_default())
                        .expect("writing to a String succeeds");
                    for line in lines {
                        writeln!(header, "    {line}").expect("writing to a String succeeds");
                    }
                }
                MarkdownSyntax::Pandoc => {
                    writeln!(header, "{}: {}", yaml_string(&key), yaml_string(&value))
                        .expect("writing to a String succeeds");
                }
            }
        }
        if header.is_empty() {
            return None;
        }
        Some(match syntax {
            MarkdownSyntax::MultiMarkdown => header.trim_end_matches('\n').to_owned(),
            MarkdownSyntax::Pandoc => format!("---\n{header}---"),
        })
    }
}

fn yaml_string(value: &str) -> String {
    serde_json::to_string(value)
        .expect("serializing a string succeeds")
        .replace('\u{85}', "\\u0085")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}
