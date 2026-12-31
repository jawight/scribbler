use super::{BTreeMap, BTreeSet, Images, Path, PathBuf, fs, io};
use std::{
    hash::{DefaultHasher, Hash as _, Hasher as _},
    ops::Range,
};

#[derive(Default)]
pub(super) struct Framing {
    class: bool,
    begin: bool,
    end: bool,
}

impl Framing {
    pub(super) fn complete(&self) -> bool {
        self.class && self.begin && self.end
    }
}

pub(super) fn collect(
    source: String,
    generated: Images,
    roots: &[PathBuf],
) -> io::Result<(String, Images, Framing)> {
    let mut resources = Resources {
        roots,
        generated: generated.into_iter().collect(),
        delivered: BTreeMap::new(),
        visiting: BTreeSet::new(),
        resolved: BTreeMap::new(),
        framing: Framing::default(),
    };
    let source = resources.rewrite(&source, None)?;
    Ok((
        source,
        resources.delivered.into_iter().collect(),
        resources.framing,
    ))
}

struct Resources<'a> {
    roots: &'a [PathBuf],
    generated: BTreeMap<String, Vec<u8>>,
    delivered: BTreeMap<String, Vec<u8>>,
    visiting: BTreeSet<PathBuf>,
    resolved: BTreeMap<PathBuf, String>,
    framing: Framing,
}

impl Resources<'_> {
    fn rewrite(&mut self, text: &str, origin: Option<&Path>) -> io::Result<String> {
        let mut position = 0;
        let mut copied = 0;
        let mut rewritten = String::new();
        let bytes = text.as_bytes();
        while position < bytes.len() {
            match bytes[position] {
                b'%' => {
                    position = text[position..]
                        .find('\n')
                        .map_or(bytes.len(), |offset| position + offset)
                }
                b'\\' => {
                    position += 1;
                    let start = position;
                    while bytes.get(position).is_some_and(u8::is_ascii_alphabetic) {
                        position += 1;
                    }
                    if start == position {
                        // A control symbol consumes the following character.
                        position += text[position..].chars().next().map_or(0, char::len_utf8);
                        continue;
                    }
                    let command = &text[start..position];
                    let (extensions, optional, multiple) = match command {
                        "input" | "include" => (&["tex"][..], false, false),
                        "includegraphics" => {
                            (&["pdf", "png", "jpg", "jpeg", "eps"][..], false, false)
                        }
                        "documentclass" | "LoadClass" => (&["cls"][..], true, false),
                        "usepackage" | "RequirePackage" => (&["sty"][..], true, true),
                        "begin" | "end" => (&[][..], true, false),
                        "verb" => {
                            position = skip_verb(text, position);
                            continue;
                        }
                        _ => continue,
                    };
                    let cursor = position;
                    let Some(range) = argument(text, cursor, command) else {
                        continue;
                    };
                    // Keep TeX comments, whitespace, and optional arguments intact.
                    let value = &text[range.clone()];
                    if command == "begin" || command == "end" {
                        if matches!(
                            value,
                            "verbatim" | "verbatim*" | "Verbatim" | "lstlisting" | "minted"
                        ) && command == "begin"
                        {
                            let end = format!("\\end{{{value}}}");
                            position = text[range.end..]
                                .find(&end)
                                .map_or(bytes.len(), |offset| range.end + offset + end.len());
                            continue;
                        }
                        if value == "document" {
                            if command == "begin" {
                                self.framing.begin = true;
                            } else {
                                self.framing.end = true;
                            }
                        }
                        continue;
                    }
                    if command == "documentclass" {
                        self.framing.class = true;
                    }
                    let mut names = Vec::new();
                    let parts = if multiple {
                        value.split(',').collect::<Vec<_>>()
                    } else {
                        vec![value]
                    };
                    for name in parts {
                        let name = name.trim();
                        if name.is_empty() || name.contains(['\\', '{', '}', '#', '$']) {
                            names.push(name.to_owned());
                            continue;
                        }
                        let resolved = self.resolve(origin, name, extensions, optional)?;
                        let name = if optional || matches!(command, "include") {
                            resolved
                                .strip_suffix(&format!(".{}", extensions[0]))
                                .unwrap_or(&resolved)
                                .to_owned()
                        } else {
                            resolved
                        };
                        names.push(name);
                    }
                    rewritten.push_str(&text[copied..range.start]);
                    rewritten.push_str(&names.join(","));
                    copied = range.end;
                    position = range.end;
                    if bytes.get(position) == Some(&b'}') {
                        position += 1;
                    }
                }
                _ => position += 1,
            }
        }
        rewritten.push_str(&text[copied..]);
        Ok(rewritten)
    }

    fn resolve(
        &mut self,
        origin: Option<&Path>,
        name: &str,
        extensions: &[&str],
        installed_allowed: bool,
    ) -> io::Result<String> {
        let path = Path::new(name);
        let mut candidates = vec![path.to_owned()];
        if path.extension().is_none() {
            candidates.extend(
                extensions
                    .iter()
                    .map(|extension| path.with_extension(extension)),
            );
        }
        for candidate in &candidates {
            if let Some(key) = candidate.to_str()
                && let Some(bytes) = self.generated.remove(key)
            {
                let token = candidate.to_owned();
                self.enter(&token)?;
                let result = self.store(key.to_owned(), bytes, None);
                self.visiting.remove(&token);
                result?;
                return Ok(key.to_owned());
            }
            if candidate
                .to_str()
                .is_some_and(|name| self.delivered.contains_key(name))
            {
                return Ok(candidate.to_string_lossy().into_owned());
            }
            if self.visiting.contains(candidate) {
                return Err(cycle(candidate));
            }
        }
        let roots = origin
            .into_iter()
            .chain(self.roots.iter().map(PathBuf::as_path));
        let local = if path.is_absolute() {
            candidates.into_iter().find(|candidate| candidate.is_file())
        } else {
            roots
                .flat_map(|root| candidates.iter().map(move |candidate| root.join(candidate)))
                .find(|candidate| candidate.is_file())
        };
        let Some(local) = local else {
            // Bare class and package names can be supplied by the TeX installation.
            if installed_allowed && path.components().count() == 1 {
                return Ok(name.to_owned());
            }
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("Missing LaTeX support file: {name}"),
            ));
        };
        let local = local.canonicalize()?;
        if let Some(existing) = self.resolved.get(&local) {
            return Ok(existing.clone());
        }
        self.enter(&local)?;
        let ext = local
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("tex");
        let filename = if installed_allowed {
            local
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| io::Error::other("Invalid LaTeX support filename."))?
                .to_owned()
        } else {
            let mut hash = DefaultHasher::new();
            local.hash(&mut hash);
            let ext = if ext.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
                ext
            } else {
                "tex"
            };
            format!("scribbler-support-{:016x}.{ext}", hash.finish())
        };
        self.store(filename.clone(), fs::read(&local)?, local.parent())?;
        self.visiting.remove(&local);
        self.resolved.insert(local, filename.clone());
        Ok(filename)
    }

    fn enter(&mut self, path: &Path) -> io::Result<()> {
        if self.visiting.len() >= 128 || !self.visiting.insert(path.to_owned()) {
            return Err(cycle(path));
        }
        Ok(())
    }

    fn store(&mut self, name: String, bytes: Vec<u8>, origin: Option<&Path>) -> io::Result<()> {
        let bytes = if matches!(
            Path::new(&name)
                .extension()
                .and_then(|extension| extension.to_str()),
            Some("tex" | "cls" | "sty")
        ) {
            let contents = std::str::from_utf8(&bytes).map_err(|_| {
                io::Error::other(format!("LaTeX support file is not UTF-8: {name}"))
            })?;
            self.rewrite(contents, origin)?.into_bytes()
        } else {
            bytes
        };
        if self
            .delivered
            .get(&name)
            .is_some_and(|existing| *existing != bytes)
        {
            return Err(io::Error::other(format!(
                "LaTeX support files share a filename: {name}"
            )));
        }
        self.delivered.insert(name, bytes);
        Ok(())
    }
}

fn cycle(path: &Path) -> io::Error {
    io::Error::other(format!(
        "Cyclic or too deeply nested LaTeX support references: {}",
        path.display()
    ))
}

fn argument(text: &str, mut position: usize, command: &str) -> Option<Range<usize>> {
    let bytes = text.as_bytes();
    if bytes.get(position) == Some(&b'*') {
        position += 1;
    }
    loop {
        while bytes.get(position).is_some_and(u8::is_ascii_whitespace) {
            position += 1;
        }
        match bytes.get(position) {
            Some(b'%') => position += text[position..].find('\n')? + 1,
            Some(b'[') => position += text[position..].find(']')? + 1,
            _ => break,
        }
    }
    if bytes.get(position) == Some(&b'{') {
        let start = position + 1;
        let end = start + text[start..].find('}')?;
        Some(start..end)
    } else if command == "input" {
        let value = text[position..]
            .split(|ch: char| ch.is_whitespace() || ch == '%')
            .next()?;
        (!value.is_empty()).then_some(position..position + value.len())
    } else {
        None
    }
}

fn skip_verb(text: &str, mut position: usize) -> usize {
    if text.as_bytes().get(position) == Some(&b'*') {
        position += 1;
    }
    let Some(delimiter) = text[position..].chars().next() else {
        return position;
    };
    position += delimiter.len_utf8();
    text[position..]
        .find(delimiter)
        .map_or(position, |offset| position + offset + delimiter.len_utf8())
}
