use std::{
    collections::HashSet,
    io::{self, Read},
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use image::ImageFormat;
use plist::Value;
use scraper::{Html, Selector};
use url::Url;
use uuid::Uuid;

use crate::{
    organization::ReferenceTarget,
    project::{Item, Kind, Project, ResearchMediaKind},
    web_archive::{Archive, MAX_HTML_BYTES, browser_url, resolve},
};

use super::{
    attachment, invalid,
    web_import::{archive_resource, editable_archive, encode_archive},
};

const MAX_IMAGE_BYTES: usize = 2 * 1024 * 1024;
const MAX_RESOURCE_BYTES: usize = 12 * 1024 * 1024;
const MAX_REQUESTS: usize = 16;
const MAX_HEADERS: usize = 64 * 1024;
const MAX_REDIRECTS: usize = 5;
const MAX_DURATION: Duration = Duration::from_secs(20);

pub struct Acquisition {
    item: Item,
    original: String,
}

impl Acquisition {
    pub fn insert(self, project: &mut Project, selection: Option<Uuid>) -> io::Result<Uuid> {
        let archive = self
            .item
            .managed_media()
            .is_some_and(|(_, kind)| kind == ResearchMediaKind::WebArchive);
        if archive && selection.is_none_or(|id| project.binder_parent_is_in_draft(id)) {
            return Err(invalid("WebArchives cannot be imported into Draft."));
        }
        let id = project
            .add_relative(self.item, selection)
            .ok_or_else(|| invalid("The item could not be added."))?;
        if !archive {
            let _ = project
                .organization_state
                .get_or_insert_with(Default::default)
                .add_bookmark(
                    Some(id),
                    "Original URL",
                    ReferenceTarget::External(self.original),
                );
        }
        Ok(id)
    }
}

pub fn address(input: &str) -> io::Result<Url> {
    let input = input.trim();
    let url = Url::parse(input).map_err(|_| invalid("Enter a valid HTTP or HTTPS address."))?;
    if input.chars().any(char::is_control) || !valid_url(&url) || input.len() > 4096 {
        return Err(invalid(
            "Enter a valid HTTP or HTTPS address without credentials.",
        ));
    }
    Ok(url)
}

fn valid_url(url: &Url) -> bool {
    browser_url(url)
        && url.username().is_empty()
        && url.password().is_none()
        && url.as_str().len() <= 4096
}

pub fn acquire(
    entered: &str,
    supplied_title: &str,
    editable: bool,
    canceled: &AtomicBool,
) -> io::Result<Acquisition> {
    let original = entered.trim().to_owned();
    let bytes = acquire_preview(&original, canceled)?;
    let archive = Archive::parse(&bytes)?;
    let html = archive.main.html()?;
    let document = Html::parse_document(&html);
    let page_title = document
        .select(&Selector::parse("head title").expect("valid title selector"))
        .next()
        .map(|title| title.text().collect::<String>())
        .filter(|title| !title.trim().is_empty());
    let title = if !supplied_title.trim().is_empty() {
        supplied_title.trim()
    } else {
        page_title.as_deref().map(str::trim).unwrap_or(
            archive
                .main
                .url
                .as_ref()
                .map_or(original.as_str(), Url::as_str),
        )
    };

    let mut item = Item::new(title, Kind::Text);
    if editable {
        editable_archive(&archive, &mut item)?;
    } else {
        item.attachments
            .push(attachment(Path::new("Web Page.webarchive"), &bytes));
        item.included = false;
    }
    check_cancel(canceled)?;
    Ok(Acquisition { item, original })
}

/// Fetch a bounded static preview without inserting or staging a project item.
pub fn acquire_preview(original: &str, canceled: &AtomicBool) -> io::Result<Vec<u8>> {
    let start = address(original)?;
    let deadline = Instant::now() + MAX_DURATION;
    let (landed, page) = fetch(start, MAX_HTML_BYTES, deadline, canceled)?;
    let (mime, encoding) = content_type(page.content_type.as_deref());
    let mime = mime.to_ascii_lowercase();
    if page.body.is_empty() || !matches!(mime.as_str(), "text/html" | "application/xhtml+xml" | "")
    {
        return Err(invalid("The response does not contain an HTML page."));
    }
    let main = archive_resource(page.body, &mime, encoding, Some(&landed));
    let preview = Archive::parse(&encode_archive(main.clone(), Vec::new(), None)?)?;
    let html = preview.main.html()?;
    let document = Html::parse_document(&html);
    let origin = landed.origin();
    let base = document
        .select(&Selector::parse("head base[href]").expect("valid base selector"))
        .next()
        .and_then(|tag| resolve(Some(&landed), tag.attr("href")?))
        .unwrap_or_else(|| landed.clone());
    let images = Selector::parse("img[src]").expect("valid image selector");
    let mut seen = HashSet::new();
    let mut resources = Vec::new();
    let mut remaining = MAX_RESOURCE_BYTES;
    let mut requests = 0;
    for tag in document.select(&images) {
        check_cancel(canceled)?;
        if requests == MAX_REQUESTS || remaining == 0 || Instant::now() >= deadline {
            break;
        }
        let Some(mut url) = tag.attr("src").and_then(|src| resolve(Some(&base), src)) else {
            continue;
        };
        url.set_fragment(None);
        if !valid_url(&url) || url.origin() != origin || !seen.insert(url.clone()) {
            continue;
        }
        requests += 1;
        let Ok((_, image)) = fetch(
            url.clone(),
            remaining.min(MAX_IMAGE_BYTES),
            deadline,
            canceled,
        ) else {
            continue;
        };
        let mime = match image::guess_format(&image.body) {
            Ok(ImageFormat::Png) => "image/png",
            Ok(ImageFormat::Jpeg) => "image/jpeg",
            _ => continue,
        };
        remaining -= image.body.len();
        resources.push(Value::Dictionary(archive_resource(
            image.body,
            mime,
            None,
            Some(&url),
        )));
    }

    check_cancel(canceled)?;
    let bytes = encode_archive(main, resources, Some(original))?;
    Ok(bytes)
}

// Release checks use the same bounded HTTP transport as web imports.
#[doc(hidden)]
pub fn download_release_manifest(url: Url, canceled: &AtomicBool) -> io::Result<Vec<u8>> {
    let (_, response) = fetch(url, 1024 * 1024, Instant::now() + MAX_DURATION, canceled)?;
    if !(200..300).contains(&response.status) {
        return Err(io::Error::other("Release source returned an HTTP error."));
    }
    Ok(response.body)
}

fn content_type(header: Option<&str>) -> (&str, Option<&str>) {
    let mut fields = header.unwrap_or_default().split(';');
    let mime = fields.next().unwrap_or_default().trim();
    let encoding = fields.find_map(|field| {
        let (name, value) = field.trim().split_once('=')?;
        name.trim()
            .eq_ignore_ascii_case("charset")
            .then(|| value.trim().trim_matches('"'))
    });
    (mime, encoding)
}

fn check_cancel(canceled: &AtomicBool) -> io::Result<()> {
    if canceled.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Web page import canceled.",
        ));
    }
    Ok(())
}

struct Response {
    status: u16,
    location: Option<String>,
    content_type: Option<String>,
    body: Vec<u8>,
}

fn fetch(
    mut url: Url,
    max_body: usize,
    deadline: Instant,
    canceled: &AtomicBool,
) -> io::Result<(Url, Response)> {
    let origin = url.origin();
    for _ in 0..=MAX_REDIRECTS {
        check_cancel(canceled)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining < Duration::from_millis(10) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Web page download timed out.",
            ));
        }

        let response = download(&url, max_body, remaining)?;
        if !matches!(response.status, 301 | 302 | 303 | 307 | 308) {
            return Ok((url, response));
        }
        url = response
            .location
            .and_then(|location| url.join(&location).ok())
            .filter(|next| valid_url(next) && next.origin() == origin)
            .ok_or_else(|| {
                invalid("The web page redirect does not have a supported same-origin address.")
            })?;
    }
    Err(invalid("The web page exceeded the redirect limit."))
}

fn download(url: &Url, max_body: usize, timeout: Duration) -> io::Result<Response> {
    // Disable configuration, proxies, URL globbing and automatic protocol changes.
    let mut child = Command::new("/usr/bin/curl")
        .env_clear()
        .args([
            "-q",
            "--silent",
            "--globoff",
            "--include",
            "--proto",
            "=http,https",
            "--noproxy",
            "*",
        ])
        .args([
            "--connect-timeout",
            "4",
            "--max-time",
            &format!("{:.3}", timeout.as_secs_f64()),
        ])
        .args(["--max-filesize", &max_body.to_string(), "--", url.as_str()])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let limit = MAX_HEADERS + max_body + 1;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .expect("piped stdout")
        .take(limit as u64)
        .read_to_end(&mut bytes);
    if read.is_err() || bytes.len() == limit {
        let _ = child.kill();
    }
    let status = child.wait()?;
    read?;
    if bytes.len() == limit || status.code() == Some(63) {
        return Err(invalid("The web response exceeded the download limit."));
    }
    if !status.success() {
        return Err(io::Error::other(format!(
            "Web page download failed (curl {status})."
        )));
    }
    parse_response(&bytes, max_body)
}

fn parse_response(mut bytes: &[u8], max_body: usize) -> io::Result<Response> {
    loop {
        let split = bytes
            .windows(4)
            .position(|part| part == b"\r\n\r\n")
            .filter(|offset| *offset <= MAX_HEADERS)
            .ok_or_else(|| invalid("Could not read the HTTP response headers."))?;
        let headers = String::from_utf8_lossy(&bytes[..split]);
        let mut lines = headers.lines();
        let status = lines
            .next()
            .and_then(|line| line.strip_prefix("HTTP/"))
            .and_then(|line| line.split_ascii_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .ok_or_else(|| invalid("Could not read the HTTP response status."))?;
        bytes = &bytes[split + 4..];
        if (100..200).contains(&status) {
            continue;
        }
        if bytes.len() > max_body {
            return Err(invalid("The web response exceeded the download limit."));
        }
        let mut response = Response {
            status,
            location: None,
            content_type: None,
            body: bytes.to_vec(),
        };
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("location") {
                    response.location = Some(value.trim().to_owned());
                } else if name.eq_ignore_ascii_case("content-type") {
                    response.content_type = Some(value.trim().to_owned());
                }
            }
        }
        return Ok(response);
    }
}
