use serde::{Deserialize, Serialize};
use std::borrow::Cow;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct AuthorInfo {
    pub full_name: String,
    pub forename: String,
    pub surname: String,
}

impl AuthorInfo {
    pub(super) fn effective(project: (&str, &str, &str), defaults: Option<&Self>) -> Self {
        let (full_name, forename, surname) = project;
        let full_name = nonblank(full_name)
            .or_else(|| defaults.and_then(|author| nonblank(&author.full_name)))
            .map_or_else(account_name, ToOwned::to_owned);

        let first_author = full_name.split(';').next().unwrap_or("");
        let mut names = first_author.split_whitespace();
        let first = names.next().unwrap_or("");
        let last = names.next_back().unwrap_or("");
        let use_global_parts = project.0.trim().is_empty();
        let fallback = defaults.filter(|_| use_global_parts);
        Self {
            forename: nonblank(forename)
                .or_else(|| fallback.and_then(|author| nonblank(&author.forename)))
                .unwrap_or(first)
                .to_owned(),
            surname: nonblank(surname)
                .or_else(|| fallback.and_then(|author| nonblank(&author.surname)))
                .unwrap_or(last)
                .to_owned(),
            full_name,
        }
    }

    pub(crate) fn resolve(&self, tag: &str) -> Option<Cow<'_, str>> {
        let (value, uppercase) = match tag {
            "author" | "name" | "fullname" | "username" => (&self.full_name, false),
            "AUTHOR" | "NAME" | "FULLNAME" | "USERNAME" => (&self.full_name, true),
            "forename" | "firstname" => (&self.forename, false),
            "FORENAME" | "FIRSTNAME" => (&self.forename, true),
            "surname" | "lastname" => (&self.surname, false),
            "SURNAME" | "LASTNAME" => (&self.surname, true),
            "initial" => {
                let bytes = self.forename.chars().next().map_or(0, char::len_utf8);
                return Some(Cow::Borrowed(&self.forename[..bytes]));
            }
            _ => return None,
        };
        Some(if uppercase {
            Cow::Owned(value.to_uppercase())
        } else {
            Cow::Borrowed(value)
        })
    }
}

fn nonblank(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

#[cfg(target_os = "macos")]
fn account_name() -> String {
    objc2_foundation::NSFullUserName().to_string()
}

#[cfg(not(target_os = "macos"))]
fn account_name() -> String {
    std::env::var("USER").unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_author_overrides_defaults_and_resolves_unicode_aliases() {
        let defaults = AuthorInfo {
            full_name: "Jane van Doe".into(),
            forename: "Jane".into(),
            surname: "van Doe".into(),
        };
        let inherited = AuthorInfo::effective(("", "", ""), Some(&defaults));
        assert_eq!(inherited, defaults);

        let project = AuthorInfo::effective(("Élodie Groß; Rémi Leroy", "", ""), Some(&defaults));
        assert_eq!(
            project.resolve("author").as_deref(),
            Some("Élodie Groß; Rémi Leroy")
        );
        assert_eq!(project.resolve("initial").as_deref(), Some("É"));
        assert_eq!(project.resolve("LASTNAME").as_deref(), Some("GROSS"));
        assert_eq!(project.resolve("firstname").as_deref(), Some("Élodie"));
        assert_eq!(project.resolve("unknown"), None);
    }
}
