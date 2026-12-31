//! Offline WebArchive decoding. Resource URLs are lookup keys, never file or network inputs.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Cursor, Read},
    path::Path,
};

use encoding_rs::Encoding;
use plist::{
    Dictionary, Value,
    stream::{Event, Reader},
};
use url::Url;

pub(crate) const MAX_BYTES: usize = 25 * 1024 * 1024;
pub(crate) const MAX_HTML_BYTES: usize = 4 * 1024 * 1024;

pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    if !fs::metadata(path)?.is_file() {
        return Err(invalid("Choose a regular WebArchive file."));
    }
    read_file(File::open(path)?)
}

pub(crate) fn read_file(file: File) -> io::Result<Vec<u8>> {
    if !file.metadata()?.is_file() {
        return Err(invalid("Choose a regular WebArchive file."));
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    check_size(&bytes)?;
    Ok(bytes)
}

fn check_size(bytes: &[u8]) -> io::Result<()> {
    if bytes.len() > MAX_BYTES {
        return Err(invalid("WebArchive exceeds the 25 MB limit."));
    }
    Ok(())
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[derive(Debug)]
pub struct Resource {
    pub url: Option<Url>,
    mime: String,
    pub bytes: Vec<u8>,
    encoding: Option<String>,
}

impl Resource {
    fn decode(mut dict: Dictionary) -> Option<Self> {
        let bytes = dict.remove("WebResourceData")?.into_data()?;
        let mime = dict
            .get("WebResourceMIMEType")
            .and_then(Value::as_string)
            .and_then(|mime| mime.split(';').next())
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let url = dict
            .get("WebResourceURL")
            .and_then(Value::as_string)
            .and_then(|url| Url::parse(url).ok());
        let encoding = dict
            .remove("WebResourceTextEncodingName")
            .and_then(Value::into_string);
        Some(Self {
            url,
            mime,
            bytes,
            encoding,
        })
    }

    pub fn html(&self) -> io::Result<std::borrow::Cow<'_, str>> {
        if self.bytes.is_empty()
            || !matches!(
                self.mime.as_str(),
                "text/html" | "application/xhtml+xml" | ""
            )
        {
            return Err(invalid("WebArchive page has no HTML content."));
        }
        if self.bytes.len() > MAX_HTML_BYTES {
            return Err(invalid("Archived HTML exceeds the 4 MB limit."));
        }
        let encoding = match self.encoding.as_deref().filter(|label| !label.is_empty()) {
            Some(label) => Encoding::for_label(label.as_bytes())
                .ok_or_else(|| invalid("Unsupported archived page encoding."))?,
            None => encoding_rs::UTF_8,
        };
        let (text, _, malformed) = encoding.decode(&self.bytes);
        if malformed {
            return Err(invalid("Could not decode archived HTML."));
        }
        Ok(text)
    }
}

#[derive(Debug)]
pub struct Archive {
    pub main: Resource,
    original_url: Option<String>,
    resources: HashMap<Url, Resource>,
}

impl Archive {
    pub fn local_html(url: Url, bytes: Vec<u8>) -> Self {
        Self {
            main: Resource {
                url: Some(url),
                mime: "text/html".into(),
                bytes,
                encoding: None,
            },
            original_url: None,
            resources: HashMap::new(),
        }
    }

    pub fn parse(bytes: &[u8]) -> io::Result<Self> {
        check_size(bytes)?;
        // Bound expanded plist data as well as the input. Binary plists can reuse object references.
        let mut depth = 0_usize;
        let mut expanded = 0_usize;
        let mut limited = false;
        let events = Reader::new(Cursor::new(bytes))
            .enumerate()
            .take_while(|(index, event)| {
                match event {
                    Ok(Event::StartArray(_) | Event::StartDictionary(_)) => depth += 1,
                    Ok(Event::EndCollection) => depth = depth.saturating_sub(1),
                    Ok(Event::Data(data)) => expanded += data.len(),
                    Ok(Event::String(text)) => expanded += text.len(),
                    _ => {}
                }
                limited = *index >= 100_000 || depth > 64 || expanded > MAX_BYTES;
                !limited
            })
            .map(|(_, event)| event);
        let root = Value::from_events(events);
        if limited {
            return Err(invalid("WebArchive exceeds the property list limits."));
        }
        let mut root = root
            .map_err(io::Error::other)?
            .into_dictionary()
            .ok_or_else(|| invalid("WebArchive must contain a property list dictionary."))?;
        let main = root
            .remove("WebMainResource")
            .and_then(Value::into_dictionary)
            .and_then(Resource::decode)
            .ok_or_else(|| invalid("WebArchive is missing its main resource."))?;
        main.html()?;
        let mut resources = HashMap::new();
        if let Some(Value::Array(records)) = root.remove("WebSubresources") {
            for record in records {
                if let Some(resource) = record.into_dictionary().and_then(Resource::decode)
                    && let Some(url) = &resource.url
                {
                    resources.entry(key(url)).or_insert(resource);
                }
            }
        }
        let original_url = root
            .remove("ScribblerOriginalURL")
            .and_then(Value::into_string)
            .filter(|address| {
                address.len() <= 4096
                    && Url::parse(address).is_ok_and(|url| {
                        browser_url(&url) && url.username().is_empty() && url.password().is_none()
                    })
            });
        Ok(Self {
            main,
            original_url,
            resources,
        })
    }

    pub fn original_url(&self) -> Option<&str> {
        self.original_url
            .as_deref()
            .or_else(|| self.main.url.as_ref().map(Url::as_str))
    }

    pub fn resource(&self, url: &Url) -> Option<&Resource> {
        if self
            .main
            .url
            .as_ref()
            .is_some_and(|main| key(main) == key(url))
        {
            Some(&self.main)
        } else {
            self.resources.get(&key(url))
        }
    }
}

fn key(url: &Url) -> Url {
    let mut url = url.clone();
    url.set_fragment(None);
    url
}

pub fn resolve(base: Option<&Url>, reference: &str) -> Option<Url> {
    if reference.trim().is_empty() {
        return None;
    }
    base.and_then(|base| base.join(reference).ok())
        .or_else(|| Url::parse(reference).ok())
}

pub fn browser_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https") && url.host().is_some()
}
