use std::{io, path::PathBuf};

use url::Url;
use uuid::Uuid;

use crate::project::{Kind, Project, ProjectError};

pub const SCHEME: &str = "scribbler-rust";
pub const LABEL: &str = "Open in Scribbler";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    pub path: PathBuf,
    pub project: Uuid,
    pub item: Uuid,
}

impl Destination {
    pub fn url(&self) -> io::Result<String> {
        let location = Url::from_file_path(&self.path)
            .map_err(|_| io::Error::other("Invalid saved project location."))?;
        let mut address =
            Url::parse(&format!("{SCHEME}://proof/open")).expect("valid proof base URL");
        address
            .query_pairs_mut()
            .append_pair("location", location.as_str())
            .append_pair("project", &self.project.to_string())
            .append_pair("item", &self.item.to_string());
        Ok(address.into())
    }

    pub fn parse(address: &str) -> Option<Self> {
        let url = Url::parse(address).ok()?;
        if url.scheme() != SCHEME
            || url.host_str() != Some("proof")
            || url.path() != "/open"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
            || url.fragment().is_some()
        {
            return None;
        }
        let mut path = None;
        let mut project = None;
        let mut item = None;
        for (key, value) in url.query_pairs() {
            match key.as_ref() {
                "location" if path.is_none() => {
                    let file = Url::parse(&value).ok()?;
                    let decoded = file.to_file_path().ok()?;
                    if Url::from_file_path(&decoded).ok()?.as_str() != value {
                        return None;
                    }
                    path = Some(decoded);
                }
                "project" if project.is_none() => project = Some(Uuid::parse_str(&value).ok()?),
                "item" if item.is_none() => item = Some(Uuid::parse_str(&value).ok()?),
                _ => return None,
            }
        }
        let destination = Self {
            path: path?,
            project: project?,
            item: item?,
        };
        // Accept only our emitted shape, with no ignored fields or normalization.
        (destination.url().ok()?.as_str() == address).then_some(destination)
    }

    pub fn read_project(&self) -> Result<(Project, bool), ProjectError> {
        if self.path.canonicalize()? != self.path || !self.path.metadata()?.is_file() {
            return Err(ProjectError::Invalid(
                "the proof project location has changed",
            ));
        }
        let (project, upgrade) = Project::read_with_format(&self.path)?;
        if project.id != self.project {
            return Err(ProjectError::Invalid(
                "the project does not match the proof",
            ));
        }
        Ok((project, upgrade))
    }

    pub fn item_in(&self, project: &Project) -> Option<Uuid> {
        (project.id == self.project
            && project
                .get(self.item)
                .is_some_and(|item| matches!(item.kind, Kind::Folder | Kind::Text))
            && !project.items.iter().any(|root| {
                root.kind == Kind::Trash
                    && crate::project::find(&root.children, self.item).is_some()
            }))
        .then_some(self.item)
    }
}
