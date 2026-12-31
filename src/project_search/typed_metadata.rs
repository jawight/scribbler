use std::borrow::Cow;

use time::OffsetDateTime;

use crate::{
    metadata::{CustomDateTimezone, FieldDefinition, FieldKind, FieldValue, valid_date},
    project::Item,
};

use super::date_qualifiers::{CalendarMatch, parse_argument};

pub(super) fn values<'a>(
    field: &'a FieldDefinition,
    item: &'a Item,
    case_sensitive: bool,
) -> Vec<Cow<'a, str>> {
    let stored = item.metadata.custom.get(&field.id);
    match field.kind {
        FieldKind::Checkbox => checkbox_aliases(field.checked(stored), case_sensitive),
        FieldKind::List => vec![Cow::Borrowed(
            field
                .assigned_caption(stored)
                .or(field.none_caption.as_deref())
                .unwrap_or_default(),
        )],
        FieldKind::Text => vec![Cow::Borrowed(match stored {
            Some(FieldValue::Text(text)) => text,
            _ => "",
        })],
        FieldKind::Date => vec![match stored {
            // Earlier projects stored civil dates without a time.
            Some(FieldValue::Date(date)) if valid_date(date) => {
                Cow::Owned(format!("{date} 00:00:00.000"))
            }
            Some(FieldValue::Date(date)) => Cow::Borrowed(date),
            _ => Cow::Borrowed(""),
        }],
    }
}

fn checkbox_aliases(checked: bool, case_sensitive: bool) -> Vec<Cow<'static, str>> {
    let (digit, words) = if checked {
        ("1", ["On", "Yes", "True"])
    } else {
        ("0", ["Off", "No", "False"])
    };
    let mut aliases = vec![Cow::Borrowed(digit)];
    for word in words {
        aliases.push(Cow::Borrowed(word));
        if case_sensitive {
            aliases.extend([
                Cow::Owned(word.to_uppercase()),
                Cow::Owned(word.to_lowercase()),
            ]);
        }
    }
    aliases
}

pub(super) fn populated(field: &FieldDefinition, item: &Item) -> bool {
    let stored = item.metadata.custom.get(&field.id);
    match (field.kind, stored) {
        (FieldKind::Checkbox, _) => field.checked(stored),
        (FieldKind::List, _) => field.assigned_caption(stored).is_some(),
        (FieldKind::Text, Some(FieldValue::Text(text)))
        | (FieldKind::Date, Some(FieldValue::Date(text))) => !text.is_empty(),
        _ => false,
    }
}

pub(super) struct CustomDateMatch {
    local: CalendarMatch,
    utc: CalendarMatch,
}

impl CustomDateMatch {
    pub(super) fn parse(query: &str) -> Option<Self> {
        let argument = parse_argument(query)?;
        let now = OffsetDateTime::now_utc();
        Some(Self {
            local: CalendarMatch::for_timezone(&argument, CustomDateTimezone::Local, now),
            utc: CalendarMatch::for_timezone(&argument, CustomDateTimezone::Utc, now),
        })
    }

    pub(super) fn matches(&self, field: &FieldDefinition, item: &Item) -> bool {
        let Some(FieldValue::Date(stored)) = item.metadata.custom.get(&field.id) else {
            return false;
        };
        if field.kind != FieldKind::Date {
            return false;
        }
        match field.date_timezone {
            CustomDateTimezone::Local => self.local.matches_custom_date(stored),
            CustomDateTimezone::Utc => self.utc.matches_custom_date(stored),
        }
    }
}

#[cfg(test)]
mod tests;
