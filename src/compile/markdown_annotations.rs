use crate::rich_text::TextColor;
use std::{fmt::Write as _, ops::Range};

pub(super) struct HtmlAnnotation {
    color: TextColor,
    block: bool,
}

impl HtmlAnnotation {
    pub(super) fn new(
        text: &str,
        range: &Range<usize>,
        soft_breaks: &[usize],
        color: TextColor,
    ) -> Self {
        let body = &text[range.clone()];
        let start = range.end - body.trim_start_matches(['\r', '\n']).len();
        let end = range.start + body.trim_end_matches(['\r', '\n']).len();
        let before = text.as_bytes().get(..start).unwrap_or_default();
        let after = text.as_bytes().get(end..).unwrap_or_default();
        let starts_paragraph = before.is_empty()
            || (before.ends_with(b"\n") && soft_breaks.binary_search(&(start - 1)).is_err());
        let ends_paragraph = after.is_empty()
            || (after.starts_with(b"\n") && soft_breaks.binary_search(&end).is_err())
            || (after.starts_with(b"\r\n") && soft_breaks.binary_search(&(end + 1)).is_err());
        Self {
            color,
            block: start < end && starts_paragraph && ends_paragraph,
        }
    }

    pub(super) fn write(&self, output: &mut String, body: &str) {
        let (tag, content) = if self.block {
            ("div", body.trim_matches(['\r', '\n']))
        } else {
            ("span", body)
        };
        let leading = body.len() - body.trim_start_matches(['\r', '\n']).len();
        let end = leading + content.len();
        if self.block {
            output.push_str(&body[..leading]);
        }
        let TextColor {
            red,
            green,
            blue,
            alpha,
        } = self.color;
        write!(
            output,
            "<{tag} class=\"annotation\" style=\"color: #{red:02x}{green:02x}{blue:02x}"
        )
        .expect("writing to a String succeeds");
        if alpha != 255 {
            write!(output, "{alpha:02x}").expect("writing to a String succeeds");
        }
        output.push_str("\">");
        for ch in content.chars() {
            match ch {
                '&' => output.push_str("&amp;"),
                '<' => output.push_str("&lt;"),
                '>' => output.push_str("&gt;"),
                _ => output.push(ch),
            }
        }
        write!(output, "</{tag}>").expect("writing to a String succeeds");
        if self.block {
            output.push_str(&body[end..]);
        }
    }
}
