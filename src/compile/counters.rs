use std::{borrow::Cow, collections::BTreeMap};

#[derive(Default)]
pub(super) struct Counters {
    streams: BTreeMap<Kind, BTreeMap<String, usize>>,
    keys: Keys,
    forward: Keys,
}

type Keys = BTreeMap<(Kind, String, String), usize>;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Decimal,
    Secondary,
    RomanLower,
    RomanUpper,
    LetterLower,
    LetterUpper,
}

impl Kind {
    fn parse(tag: &str) -> Option<Self> {
        Some(match tag {
            "n" | "N" => Self::Decimal,
            "sn" => Self::Secondary,
            "r" => Self::RomanLower,
            "R" => Self::RomanUpper,
            "l" => Self::LetterLower,
            "L" => Self::LetterUpper,
            _ => return None,
        })
    }

    fn format(self, value: usize) -> String {
        match self {
            Self::Decimal | Self::Secondary => value.to_string(),
            Self::RomanLower if value <= 3999 => roman(value).to_ascii_lowercase(),
            Self::RomanUpper if value <= 3999 => roman(value),
            Self::RomanLower | Self::RomanUpper => value.to_string(),
            Self::LetterLower => letters(value, b'a'),
            Self::LetterUpper => letters(value, b'A'),
        }
    }
}

struct Count<'a> {
    kind: Kind,
    name: &'a str,
    key: Option<&'a str>,
    read: bool,
}

impl<'a> Count<'a> {
    fn parse(tag: &'a str) -> Option<Self> {
        let Some(separator) = tag.find([':', '#']) else {
            return Some(Self {
                kind: Kind::parse(tag)?,
                name: "",
                key: None,
                read: false,
            });
        };
        let (kind, suffix) = tag.split_at(separator);
        let read = suffix.starts_with('#');
        let suffix = &suffix[1..];
        let (name, key) = match suffix.split_once(':') {
            Some((name, key)) if valid_name(key) => (name, Some(key)),
            Some(_) => return None,
            None => (suffix, None),
        };
        valid_name(name).then_some(Self {
            kind: Kind::parse(kind)?,
            name,
            key,
            read,
        })
    }
}

pub(super) fn is_compound_counter(tag: &str) -> bool {
    tag.split_once([':', '#'])
        .is_some_and(|(kind, _)| Kind::parse(kind).is_some())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, ':' | '#' | '<' | '>'))
}

impl Counters {
    pub(super) fn rewind_for_output(&mut self) {
        self.forward = std::mem::take(&mut self.keys);
        self.streams.clear();
    }

    fn advance(&mut self, kind: Kind, name: &str) -> usize {
        if kind == Kind::Decimal
            && name.is_empty()
            && let Some(streams) = self.streams.get_mut(&Kind::Secondary)
        {
            streams.remove("");
        }
        let stream = self.streams.entry(kind).or_default();
        match stream.get_mut(name) {
            Some(value) => {
                *value += 1;
                *value
            }
            None => {
                stream.insert(name.to_owned(), 1);
                1
            }
        }
    }

    pub(super) fn resolve(
        &mut self,
        tag: &str,
        remainder: &str,
        escaped: bool,
    ) -> Option<Cow<'static, str>> {
        if tag == "rst" {
            let (next, _) = remainder.strip_prefix("<$")?.split_once('>')?;
            let Count {
                kind,
                name,
                read: false,
                ..
            } = Count::parse(next)?
            else {
                return None;
            };
            if !escaped && let Some(streams) = self.streams.get_mut(&kind) {
                streams.remove(name);
            }
            return Some(Cow::Borrowed(""));
        }
        if let Some(target) = tag.strip_prefix("rst_").filter(|name| valid_name(name)) {
            if !escaped {
                if let Some(kind) = Kind::parse(target)
                    && let Some(streams) = self.streams.get_mut(&kind)
                {
                    streams.remove("");
                }
                for streams in self.streams.values_mut() {
                    streams.remove(target);
                }
            }
            return Some(Cow::Borrowed(""));
        }
        let Count {
            kind,
            name,
            key,
            read,
        } = Count::parse(tag)?;
        if escaped {
            return Some(Cow::Borrowed(""));
        }
        let value = if let Some(key) = key {
            let index = (kind, name.to_owned(), key.to_owned());
            if read {
                *self.keys.get(&index).or_else(|| self.forward.get(&index))?
            } else if let Some(value) = self.keys.get(&index) {
                *value
            } else {
                let value = self.advance(kind, name);
                self.keys.insert(index, value);
                value
            }
        } else if read {
            *self.streams.get(&kind)?.get(name)?
        } else {
            self.advance(kind, name)
        };
        Some(Cow::Owned(kind.format(value)))
    }
}

pub(crate) fn roman(mut value: usize) -> String {
    let mut text = String::new();
    for (unit, symbol) in [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ] {
        for _ in 0..value / unit {
            text.push_str(symbol);
        }
        value %= unit;
    }
    text
}

fn letters(mut value: usize, first: u8) -> String {
    let mut result = Vec::new();
    while value > 0 {
        value -= 1;
        result.push(char::from(first + (value % 26) as u8));
        value /= 26;
    }
    result.into_iter().rev().collect()
}
