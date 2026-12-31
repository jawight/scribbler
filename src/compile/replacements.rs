use crate::{
    regex_search::{Bounds, Match, Pattern},
    writing::{self, DocumentFindOptions},
};

use super::{CompileSettings, RenderInput, Replacement};

const CAPTURE: &str = "$@";

pub(super) struct ReplacementRule<'a> {
    matcher: Matcher<'a>,
    template: &'a str,
}

enum Matcher<'a> {
    Literal(&'a str, DocumentFindOptions),
    Regex(Pattern),
    Delimited {
        delimiters: Vec<&'a str>,
        case_sensitive: bool,
    },
}

impl<'a> ReplacementRule<'a> {
    pub(super) fn for_settings(settings: &'a CompileSettings) -> Vec<Self> {
        settings
            .project_replacements
            .iter()
            .chain(&settings.replacements)
            .filter_map(Self::new)
            .collect()
    }

    fn new(rule: &'a Replacement) -> Option<Self> {
        if !rule.enabled || rule.find.is_empty() {
            return None;
        }

        let matcher = if rule.regular_expression {
            Matcher::Regex(Pattern::new(&rule.find, rule.case_sensitive)?)
        } else if rule.find.contains(CAPTURE) {
            let delimiters: Vec<_> = rule.find.split(CAPTURE).collect();
            if delimiters.iter().any(|part| part.is_empty()) || !rule.replace.contains(CAPTURE) {
                return None;
            }
            Matcher::Delimited {
                delimiters,
                case_sensitive: rule.case_sensitive,
            }
        } else {
            Matcher::Literal(
                &rule.find,
                DocumentFindOptions {
                    case_sensitive: rule.case_sensitive,
                    whole_word: rule.whole_word,
                },
            )
        };
        Some(Self {
            matcher,
            template: &rule.replace,
        })
    }

    pub(super) fn apply(&self, output: &mut RenderInput<'_>, keep_links: bool) {
        let text = &output.text;
        let edits = match &self.matcher {
            Matcher::Literal(pattern, options) => {
                let matches = writing::document_matches(text, pattern, 0..text.len(), *options)
                    .expect("a full string is a valid search range");
                output.replace_matches(&matches, self.template, keep_links);
                return;
            }
            Matcher::Regex(pattern) => {
                pattern.matches(text, 0..text.len(), Bounds::Scoped, self.template)
            }
            Matcher::Delimited {
                delimiters,
                case_sensitive,
            } => delimited_edits(text, delimiters, self.template, *case_sensitive),
        };
        for Match { range, replacement } in edits.into_iter().rev() {
            output.replace_match(&range, &replacement, keep_links);
        }
    }
}

fn delimited_edits(
    text: &str,
    delimiters: &[&str],
    template: &str,
    case_sensitive: bool,
) -> Vec<Match> {
    let options = DocumentFindOptions {
        case_sensitive,
        whole_word: false,
    };
    let find = |delimiter| {
        writing::document_matches(text, delimiter, 0..text.len(), options)
            .expect("a full string is a valid search range")
    };
    let (first, remaining) = delimiters.split_first().expect("at least two delimiters");
    let mut matches: Vec<_> = remaining
        .iter()
        .map(|delimiter| find(delimiter).into_iter())
        .collect();
    let mut previous_end = 0;
    let mut edits = Vec::new();

    'openings: for open in find(first) {
        if open.start < previous_end {
            continue;
        }
        let mut close = open.clone();
        let mut first_capture_end = None;
        for positions in &mut matches {
            let Some(next) = positions.find(|candidate| candidate.start >= close.end) else {
                break 'openings;
            };
            first_capture_end.get_or_insert(next.start);
            close = next;
        }
        previous_end = close.end;
        let capture = &text[open.end..first_capture_end.expect("a closing delimiter")];
        let uppercase =
            !case_sensitive && uppercase_delimiters(&text[open.clone()], &text[close.clone()]);
        let replacement = if uppercase {
            let mut result = String::new();
            for (index, literal) in template.split(CAPTURE).enumerate() {
                if index > 0 {
                    result.push_str(capture);
                }
                result.extend(literal.chars().flat_map(char::to_uppercase));
            }
            result
        } else {
            template.replace(CAPTURE, capture)
        };
        edits.push(Match {
            range: open.start..close.end,
            replacement,
        });
    }
    edits
}

fn uppercase_delimiters(open: &str, close: &str) -> bool {
    open.to_uppercase() == open && close.to_uppercase() == close
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        compile::{CompileFormat, CompileSection, CompileSectionRole, SectionLayout},
        project::{Item, Kind, Project},
    };

    fn literal(find: &str, replace: &str) -> Replacement {
        Replacement {
            find: find.into(),
            replace: replace.into(),
            ..Replacement::default()
        }
    }

    #[cfg(target_os = "macos")]
    fn regex(find: &str, replace: &str) -> Replacement {
        Replacement {
            regular_expression: true,
            ..literal(find, replace)
        }
    }

    fn compile(source: &str, settings: &CompileSettings) -> String {
        let mut project = Project::new("Compile replacements");
        let mut item = Item::new("Fixture", Kind::Text);
        item.text = source.to_owned();
        let id = item.id;
        project.items[0].children = vec![item];
        let mut settings = settings.clone();
        settings.format = CompileFormat::PlainText;
        settings.section_layouts.insert(id, SectionLayout::Text);
        let section = CompileSection {
            item: project.get(id).unwrap(),
            role: CompileSectionRole::MainText,
        };
        let result = settings
            .renderer(&project, &project.title)
            .render_sections(&[section]);
        assert_eq!(project.get(id).unwrap().text, source);
        result.join("\n")
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn compile_regex_replacements_run_in_order_skip_invalid_and_never_rescan() {
        let settings = CompileSettings {
            project_replacements: vec![
                literal("FIRST", "SECOND"),
                Replacement {
                    enabled: false,
                    ..literal("DISABLED: KEEP", "unexpected")
                },
                regex(r"(?<=INVALID: )(", "unexpected"),
                regex(r"(?<=NO-SCAN: )f", "ff"),
            ],
            replacements: vec![literal("SECOND", "THIRD")],
            ..CompileSettings::default()
        };
        let source = "ORDER: FIRST\nDISABLED: KEEP\nINVALID: KEEP\nNO-SCAN: f";
        assert_eq!(
            compile(source, &settings),
            "ORDER: THIRD\nDISABLED: KEEP\nINVALID: KEEP\nNO-SCAN: ff",
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn compile_regex_replacements_apply_unicode_templates_and_flags() {
        let settings = CompileSettings {
            replacements: vec![
                regex(r"^number: (\p{L}+)-(\d+)$", "number: $2:$1 [$0]"),
                regex(r"(?<=LITERAL-DOLLAR: )(Ice)", r"\$1/$1/\n/\t"),
                regex(r"(?<=OPTIONAL: )X(Y)?", "<$1>"),
                Replacement {
                    case_sensitive: true,
                    ..regex("(?<=CASE-PICK: )mixed", "unexpected")
                },
                Replacement {
                    whole_word: true,
                    ..regex("cat", "dog")
                },
            ],
            ..CompileSettings::default()
        };
        let source = "number: Crème-12\nNumber: Pie-9\nLITERAL-DOLLAR: Ice\nOPTIONAL: X\nCASE-PICK: MiXeD mixed\nWORD: cat bobcat cat_ cat.";
        assert_eq!(
            compile(source, &settings),
            "number: 12:Crème [number: Crème-12]\nnumber: 9:Pie [Number: Pie-9]\nLITERAL-DOLLAR: $1/Ice/n/t\nOPTIONAL: <>\nCASE-PICK: MiXeD mixed\nWORD: dog bobdog dog_ dog.",
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn compile_regex_replacements_insert_zero_width_delete_and_match_literal_dollar() {
        let mut settings = CompileSettings {
            replacements: vec![
                regex("(?-i:(?=a))", "_"),
                regex("cut", ""),
                regex("$@", "unexpected"),
            ],
            ..CompileSettings::default()
        };
        let source = "ZERO: aaa\nEMPTY: cut,cut\nDOLLAR: $@";
        assert_eq!(
            compile(source, &settings),
            "ZERO: _a_a_a\nEMPTY: ,\nDOLLAR: $@"
        );
        settings.replacements.push(regex(r"\$@", "hit"));
        assert_eq!(
            compile(source, &settings),
            "ZERO: _a_a_a\nEMPTY: ,\nDOLLAR: hit"
        );
    }

    #[test]
    fn compile_delimiter_replacements_are_literal_repeat_and_capture_to_first_close() {
        let settings = CompileSettings {
            replacements: vec![
                literal("[w]$@[/w]", "<repeat:$@~$@>"),
                literal("[n]$@[/n]", "<nested:$@>"),
                literal("a.b($@)c.d", "<$@>"),
                literal("#$@:$@#", "first:$@"),
            ],
            ..CompileSettings::default()
        };
        let source = "[w]one[/w] [w]two[/w] [w][/w]\n[w]first\nsecond[/w]\n[n]a[n]b[/n]c[/n]\na.b(a+b)c.d\n[w]a$b\\c[/w]\n#red:green#";
        assert_eq!(
            compile(source, &settings),
            "<repeat:one~one> <repeat:two~two> <repeat:~>\n<repeat:first\nsecond~first\nsecond>\n<nested:a[n]b>c[/n]\n<a+b>\n<repeat:a$b\\c~a$b\\c>\nFIRST:red",
        );
    }

    #[test]
    fn compile_delimiter_replacements_respect_case_and_skip_incomplete_rows() {
        let settings = CompileSettings {
            replacements: vec![
                Replacement {
                    case_sensitive: true,
                    ..literal("<v>$@</v>", "<default:$@>")
                },
                literal("<r>$@</r>", "<default:$@>"),
                Replacement {
                    whole_word: true,
                    ..literal("D:$@:E", "<$@>")
                },
                literal("|$@|", "<same:$@>"),
                literal("L>$@", "<$@>"),
                literal("$@<R", "<$@>"),
                literal("{x}$@{/x}", "removed"),
            ],
            ..CompileSettings::default()
        };
        let source = "<V>One</V> <v>two</v>\n<R>One</R> <r>two</r>\n|one| |two|\nD:owl:Ex\nL>one\ntwo<R\n{x}drop{/x}";
        assert_eq!(
            compile(source, &settings),
            "<V>One</V> <default:two>\n<DEFAULT:One> <default:two>\n<SAME:one> <SAME:two>\n<owl>x\nL>one\ntwo<R\n{x}drop{/x}",
        );
    }

    #[test]
    fn compile_replacement_rows_round_trip_and_project_rows_survive_format_switch() {
        let old: CompileSettings = serde_json::from_value(serde_json::json!({
            "replacements": [{
                "enabled": true,
                "find": "old",
                "replace": "new",
                "case_sensitive": false,
                "whole_word": false
            }]
        }))
        .unwrap();
        assert!(old.project_replacements.is_empty());
        assert!(!old.replacements[0].regular_expression);
        assert_eq!(compile("old", &old), "new");

        let mut settings = old;
        settings.project_replacements.push(literal("first", "old"));
        settings.save_new_format("Example").unwrap();
        settings.replacements.clear();
        settings = serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert!(settings.apply_saved_format("Example"));
        assert_eq!(compile("first", &settings), "new");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn compile_regex_replacements_remap_unicode_offsets_and_zero_width_boundaries() {
        use super::super::{BodyLink, OutputAnnotation};
        use crate::{
            organization::ReferenceTarget,
            rich_text::{AnnotationKind, IMAGE_MARKER, ImageSource, InlineImage},
        };
        use uuid::Uuid;

        let source = format!("😀a link {IMAGE_MARKER} tail");
        let anchor = source.find("link").unwrap();
        let end = anchor + "link".len();
        let image_pos = source.find(IMAGE_MARKER).unwrap();
        let image = InlineImage {
            id: Uuid::new_v4(),
            anchor: image_pos,
            name: "test.png".into(),
            source: ImageSource::Linked("test.png".into()),
            equation: None,
        };
        let mut input = RenderInput::plain(&source);
        input.links.push(BodyLink {
            range: anchor..end,
            target: ReferenceTarget::External("https://example.test".into()),
            complete: true,
        });
        input.images.push((image_pos, &image));
        input.annotations.push(OutputAnnotation {
            end,
            anchor_start: Some(anchor),
            kind: AnnotationKind::Footnote,
            body: "unchanged",
            html: None,
        });
        let replace = regex(r"(😀)a", "$1λ-long");
        ReplacementRule::new(&replace)
            .unwrap()
            .apply(&mut input, true);
        let insert = regex(r"(?=link)", "➜");
        ReplacementRule::new(&insert)
            .unwrap()
            .apply(&mut input, true);

        assert_eq!(input.text, format!("😀λ-long ➜link {IMAGE_MARKER} tail"));
        assert_eq!(&input.text[input.links[0].range.clone()], "link");
        assert_eq!(
            &input.text[input.annotations[0].anchor_start.unwrap()..input.annotations[0].end],
            "link"
        );
        assert!(input.text[input.images[0].0..].starts_with(IMAGE_MARKER));
    }
}
