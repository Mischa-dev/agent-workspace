//! A design as one HTML file, for a place that takes only one: a pull
//! request's artifact on its code host (AWD-371).
//!
//! The page the design opens with is copied as it is, with the bundle's
//! own stylesheets and scripts written into it and its pictures, fonts and
//! sounds as `data:` addresses. The copy is a snapshot: nothing in it can
//! reach the workspace, so a design that needs the workspace (the host
//! interface) isn't made into one. What can't be carried is told, never
//! dropped in silence.
//!
//! This reads HTML as a scanner, not as a browser: tags and their
//! attributes, comments, and the text of `script` and `style`. Everything
//! it doesn't change is copied byte for byte.

use std::collections::{BTreeMap, BTreeSet};

use base64::Engine as _;

use super::{BundleFile, content::SDK_PATH, manifest};

/// The most the files written into the page may come to. A file counts
/// each time it is written, so a small design that names one file over and
/// over, or whose stylesheets import each other, stops here.
const MOST_WRITTEN: usize = 16 * 1024 * 1024;
/// How deep stylesheets may import each other.
const MOST_IMPORTS: usize = 8;
/// The most things left out that are told.
const MOST_NOTES: usize = 30;

/// A design in one file, and what of it won't work there.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct SingleFile {
    pub(crate) html: String,
    /// Whether it has scripts of its own.
    pub(crate) scripts: bool,
    /// What it names that isn't in it, one line each.
    pub(crate) left_out: Vec<String>,
}

/// Why a design can't be made into one file.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// It loads the host interface, which only the workspace answers.
    NeedsWorkspace,
    /// Its entry isn't a page with text.
    NoPage,
    /// It comes to more than one file may hold.
    TooLarge,
}

/// Writes the design that opens with `entry` as one HTML file.
pub(crate) fn write(entry: &str, files: &[BundleFile]) -> Result<SingleFile, Refused> {
    let mut writer = Writer {
        files: files
            .iter()
            .map(|file| (file.path.as_str(), file.bytes.as_slice()))
            .collect(),
        left_out: BTreeSet::new(),
        scripts: false,
        needs_workspace: false,
        left: Some(MOST_WRITTEN),
        importing: Vec::new(),
    };
    let page = writer
        .files
        .get(entry)
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .ok_or(Refused::NoPage)?;
    let html = writer.page(entry, page);
    if writer.needs_workspace {
        return Err(Refused::NeedsWorkspace);
    }
    if writer.left.is_none() {
        return Err(Refused::TooLarge);
    }
    Ok(SingleFile {
        html,
        scripts: writer.scripts,
        left_out: writer.left_out.into_iter().collect(),
    })
}

/// What an address in a page or a stylesheet names.
enum Address {
    /// A file of the bundle, by its path.
    File(String),
    /// A place in the page itself, or bytes written in the address.
    Inside,
    /// Somewhere else.
    Outside,
}

struct Writer<'a> {
    files: BTreeMap<&'a str, &'a [u8]>,
    left_out: BTreeSet<String>,
    scripts: bool,
    needs_workspace: bool,
    /// How much more may be written; `None` once it was too much, and
    /// nothing is written from then on.
    left: Option<usize>,
    /// The stylesheets being written, each imported by the one before.
    importing: Vec<String>,
}

/// One attribute of a tag: its name in lower case, its value as a browser
/// reads it, and where the whole of it is in the tag.
struct Attribute {
    name: String,
    value: String,
    start: usize,
    end: usize,
}

impl<'a> Writer<'a> {
    /// Takes room for `bytes` more, or says there is none.
    fn room(&mut self, bytes: usize) -> bool {
        self.left = self.left.and_then(|left| left.checked_sub(bytes));
        self.left.is_some()
    }

    fn note(&mut self, note: String) {
        if self.left_out.len() < MOST_NOTES {
            self.left_out.insert(note);
        }
    }

    fn page(&mut self, path: &str, html: &str) -> String {
        let mut out = String::with_capacity(html.len());
        let mut rest = html;
        while let Some(at) = rest.find('<') {
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            if rest.starts_with("<!--") {
                let end = rest.find("-->").map_or(rest.len(), |end| end + 3);
                out.push_str(&rest[..end]);
                rest = &rest[end..];
                continue;
            }
            if !rest[1..].starts_with(|next: char| next.is_ascii_alphabetic()) {
                out.push('<');
                rest = &rest[1..];
                continue;
            }
            let end = tag_end(rest);
            let tag = &rest[..end];
            rest = &rest[end..];
            let name = tag[1..]
                .split(|letter: char| letter.is_ascii_whitespace() || matches!(letter, '/' | '>'))
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            // The text of these is not markup: it ends only at its own tag.
            let text = matches!(name.as_str(), "script" | "style").then(|| {
                let end = close_of(rest, &name);
                let text = &rest[..end];
                rest = &rest[end..];
                text
            });
            match (name.as_str(), text) {
                ("script", Some(text)) => self.script(path, tag, text, &mut out),
                ("style", Some(text)) => {
                    out.push_str(&self.attributes(path, &name, tag));
                    out.push_str(&style_text(&self.css(path, text, 0)));
                }
                ("link", _) => self.link(path, tag, &mut out),
                _ => out.push_str(&self.attributes(path, &name, tag)),
            }
        }
        out.push_str(rest);
        out
    }

    /// A script: the bundle's own is written into the page.
    fn script(&mut self, page: &str, tag: &str, text: &str, out: &mut String) {
        let attributes = attributes_of(tag);
        let kind = value_of(&attributes, "type").unwrap_or_default();
        // Data in a script element is not a script.
        let runs = kind.is_empty()
            || kind.eq_ignore_ascii_case("module")
            || kind.to_ascii_lowercase().contains("javascript");
        self.scripts |= runs;
        let Some(source) = value_of(&attributes, "src") else {
            out.push_str(tag);
            out.push_str(text);
            return;
        };
        match address(page, source) {
            Address::File(path) if path == SDK_PATH => {
                self.needs_workspace = true;
            }
            Address::File(path) => match self.text(&path) {
                Some(code) if !self.room(code.len()) => {}
                Some(code) => {
                    out.push_str(&without(
                        tag,
                        &attributes,
                        &["src", "integrity", "crossorigin"],
                    ));
                    // Only this could end the element early. In a string or
                    // a comment, `<\/` reads the same.
                    out.push_str(&replace_ignoring_case(code, "</script", "<\\/script"));
                }
                None => {
                    self.missing(&path);
                    out.push_str(tag);
                }
            },
            Address::Inside => out.push_str(tag),
            Address::Outside => {
                self.outside(source);
                out.push_str(tag);
            }
        }
    }

    /// A link in the head: a stylesheet of the bundle is written into the
    /// page, and an icon becomes a `data:` address.
    fn link(&mut self, page: &str, tag: &str, out: &mut String) {
        let attributes = attributes_of(tag);
        let sheet = value_of(&attributes, "rel").is_some_and(|rel| {
            rel.split_ascii_whitespace()
                .any(|word| word.eq_ignore_ascii_case("stylesheet"))
        });
        let href = value_of(&attributes, "href").unwrap_or_default();
        if sheet && let Address::File(path) = address(page, href) {
            let Some(css) = self.text(&path) else {
                self.missing(&path);
                out.push_str(tag);
                return;
            };
            let css = style_text(&self.css(&path, css, 0));
            match value_of(&attributes, "media") {
                Some(media) => {
                    out.push_str(&format!(
                        "<style media=\"{}\">",
                        media.replace('"', "&quot;")
                    ));
                }
                None => out.push_str("<style>"),
            }
            out.push_str(&css);
            out.push_str("</style>");
            return;
        }
        out.push_str(&self.attributes(page, "link", tag));
    }

    /// A tag with every address of a file in the bundle turned into its
    /// bytes.
    fn attributes(&mut self, page: &str, name: &str, tag: &str) -> String {
        let mut out = String::with_capacity(tag.len());
        let mut copied = 0;
        for attribute in attributes_of(tag) {
            let new = match attribute.name.as_str() {
                "style" => {
                    let css = self.css(page, &attribute.value, 0);
                    (css != attribute.value).then_some(css)
                }
                "srcset" => {
                    let set = self.set(page, &attribute.value);
                    (set != attribute.value).then_some(set)
                }
                "src" | "poster" | "data" => self.data(page, &attribute.value),
                "href" | "xlink:href" if matches!(name, "link" | "image") => {
                    self.data(page, &attribute.value)
                }
                // Browsers draw no part of a `data:` picture this way.
                "href" | "xlink:href" if name == "use" => {
                    if let Address::File(path) = address(page, &attribute.value) {
                        self.note(format!(
                            "the shapes used from {path}: put them in the page itself"
                        ));
                    }
                    None
                }
                // A link someone follows: it stays, and one to another page
                // of the bundle leads nowhere from here.
                "href" => {
                    if let Address::File(path) = address(page, &attribute.value) {
                        self.note(format!("the link to {path}: only the first page is copied"));
                    }
                    None
                }
                _ => None,
            };
            if let Some(new) = new {
                out.push_str(&tag[copied..attribute.start]);
                out.push_str(&format!(
                    "{}=\"{}\"",
                    attribute.name,
                    new.replace('&', "&amp;").replace('"', "&quot;")
                ));
                copied = attribute.end;
            }
        }
        out.push_str(&tag[copied..]);
        out
    }

    /// Several addresses of one picture (`a.png 1x, b.png 2x`).
    fn set(&mut self, page: &str, set: &str) -> String {
        if set.contains("data:") {
            return set.to_owned();
        }
        set.split(',')
            .map(|candidate| {
                let candidate = candidate.trim();
                let (source, size) = candidate
                    .split_once(char::is_whitespace)
                    .unwrap_or((candidate, ""));
                match self.data(page, source) {
                    Some(data) => format!("{data} {}", size.trim()).trim_end().to_owned(),
                    None => candidate.to_owned(),
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// A stylesheet with what it imports written in and its files as
    /// `data:` addresses.
    fn css(&mut self, path: &str, css: &str, depth: usize) -> String {
        if !self.room(css.len()) {
            return String::new();
        }
        let mut out = String::with_capacity(css.len());
        let mut rest = css;
        loop {
            let Some(at) = css_next(rest) else {
                out.push_str(rest);
                return out;
            };
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            if rest.starts_with("/*") {
                let end = rest.find("*/").map_or(rest.len(), |end| end + 2);
                out.push_str(&rest[..end]);
                rest = &rest[end..];
            } else if rest.starts_with('@') {
                let end = css_statement_end(rest);
                let statement = &rest[..end];
                rest = &rest[end..];
                match self.import(path, statement, depth) {
                    Some(css) => out.push_str(&css),
                    None => out.push_str(statement),
                }
            } else {
                let (source, end) = css_url(rest);
                match self.data(path, &source) {
                    Some(data) => out.push_str(&format!("url(\"{data}\")")),
                    None => out.push_str(&rest[..end]),
                }
                rest = &rest[end..];
            }
        }
    }

    /// An `@import` of a file in the bundle, as that file's own text.
    fn import(&mut self, path: &str, statement: &str, depth: usize) -> Option<String> {
        let after = statement["@import".len()..].trim_start();
        let (source, end) = if find_ignoring_case(after, "url(") == Some(0) {
            css_url(after)
        } else {
            let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            let end = after[1..].find(quote)? + 1;
            (after[1..end].to_owned(), end + 1)
        };
        let conditions = after[end..].trim().trim_end_matches(';').trim();
        match address(path, &source) {
            Address::File(file) => {
                let Some(css) = self.text(&file) else {
                    self.missing(&file);
                    return None;
                };
                if depth >= MOST_IMPORTS {
                    self.note(format!("{file}: stylesheets import each other too deep"));
                    return Some(String::new());
                }
                // A browser reads a stylesheet that imports itself once.
                if file == path || self.importing.contains(&file) {
                    self.note(format!("{file}: it imports itself"));
                    return Some(String::new());
                }
                self.importing.push(path.to_owned());
                let css = self.css(&file, css, depth + 1);
                self.importing.pop();
                Some(under(conditions, css))
            }
            Address::Inside => None,
            Address::Outside => {
                self.outside(&source);
                None
            }
        }
    }

    /// The `data:` address of a file in the bundle; `None` leaves the
    /// address as it is.
    fn data(&mut self, from: &str, source: &str) -> Option<String> {
        match address(from, source) {
            Address::File(path) => {
                let Some(bytes) = self.files.get(path.as_str()) else {
                    self.missing(&path);
                    return None;
                };
                let kind = manifest::content_type(&path)?.replace("; ", ";");
                let bytes = *bytes;
                // Base64 writes four letters for three bytes.
                if !self.room(bytes.len() / 3 * 4 + 64) {
                    return None;
                }
                // The part after `#` names a view of the picture.
                let part = source
                    .trim()
                    .find('#')
                    .map_or("", |at| &source.trim()[at..]);
                Some(format!(
                    "data:{kind};base64,{}{part}",
                    base64::engine::general_purpose::STANDARD.encode(bytes)
                ))
            }
            Address::Inside => None,
            Address::Outside => {
                self.outside(source);
                None
            }
        }
    }

    fn text(&self, path: &str) -> Option<&'a str> {
        self.files
            .get(path)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
    }

    fn missing(&mut self, path: &str) {
        self.note(format!("{path}: the design has no such file"));
    }

    fn outside(&mut self, source: &str) {
        let short = source.chars().take(120).collect::<String>();
        self.note(format!("{short}: it is on another site"));
    }
}

/// Where an address in the file `from` leads.
fn address(from: &str, source: &str) -> Address {
    let source = source.trim();
    if source.is_empty() || source.starts_with('#') {
        return Address::Inside;
    }
    if source.starts_with("//") {
        return Address::Outside;
    }
    // `data:`, `https:`, `mailto:`: a scheme comes before any slash.
    if let Some((scheme, _)) = source.split_once(':')
        && !scheme.contains(['/', '?', '#'])
    {
        return if ["data", "blob", "about", "javascript", "mailto", "tel"]
            .iter()
            .any(|inside| scheme.eq_ignore_ascii_case(inside))
        {
            Address::Inside
        } else {
            Address::Outside
        };
    }
    let path = source.split(['?', '#']).next().unwrap_or_default();
    // A bundle is served at a folder of its own, so `/x` is not its file;
    // it is read as one anyway, to say which file isn't there.
    let mut parts = if path.starts_with('/') {
        Vec::new()
    } else {
        from.split('/').collect::<Vec<_>>()
    };
    parts.pop();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    Address::File(parts.join("/"))
}

/// Where a tag that starts `text` ends: after its `>`, which a quoted
/// value can hold too.
fn tag_end(text: &str) -> usize {
    let mut quote = None;
    let mut before = ' ';
    for (at, letter) in text.char_indices() {
        match quote {
            Some(open) if open == letter => quote = None,
            Some(_) => {}
            None if letter == '>' => return at + 1,
            None if matches!(letter, '"' | '\'') && before == '=' => quote = Some(letter),
            None => {}
        }
        if !letter.is_ascii_whitespace() {
            before = letter;
        }
    }
    text.len()
}

/// Where the text of a `script` or `style` ends.
fn close_of(text: &str, name: &str) -> usize {
    find_ignoring_case(text, &format!("</{name}")).unwrap_or(text.len())
}

fn attributes_of(tag: &str) -> Vec<Attribute> {
    let bytes = tag.as_bytes();
    let mut found = Vec::new();
    let mut at = 1;
    let is_end = |byte: u8| byte.is_ascii_whitespace() || matches!(byte, b'/' | b'>');
    while at < bytes.len() && !is_end(bytes[at]) {
        at += 1;
    }
    loop {
        while at < bytes.len() && is_end(bytes[at]) {
            at += 1;
        }
        if at >= bytes.len() {
            return found;
        }
        let start = at;
        // A stray `=` starts a name, as browsers read it.
        at += 1;
        while at < bytes.len() && !is_end(bytes[at]) && bytes[at] != b'=' {
            at += 1;
        }
        let name = tag[start..at].to_ascii_lowercase();
        let mut end = at;
        let mut value = "";
        let mut next = at;
        while next < bytes.len() && bytes[next].is_ascii_whitespace() {
            next += 1;
        }
        if bytes.get(next) == Some(&b'=') {
            next += 1;
            while next < bytes.len() && bytes[next].is_ascii_whitespace() {
                next += 1;
            }
            let quote = bytes
                .get(next)
                .copied()
                .filter(|b| matches!(b, b'"' | b'\''));
            let from = if quote.is_some() { next + 1 } else { next };
            let mut to = from;
            while to < bytes.len()
                && match quote {
                    Some(quote) => bytes[to] != quote,
                    None => !bytes[to].is_ascii_whitespace() && bytes[to] != b'>',
                }
            {
                to += 1;
            }
            value = &tag[from..to];
            end = (to + usize::from(quote.is_some())).min(bytes.len());
        }
        at = end.max(at);
        found.push(Attribute {
            name,
            value: value
                .replace("&quot;", "\"")
                .replace("&#39;", "'")
                .replace("&amp;", "&"),
            start,
            end,
        });
    }
}

fn value_of<'b>(attributes: &'b [Attribute], name: &str) -> Option<&'b str> {
    attributes
        .iter()
        .find(|attribute| attribute.name == name)
        .map(|attribute| attribute.value.as_str())
}

/// A tag without the attributes named.
fn without(tag: &str, attributes: &[Attribute], names: &[&str]) -> String {
    let mut out = String::with_capacity(tag.len());
    let mut copied = 0;
    for attribute in attributes {
        if names.contains(&attribute.name.as_str()) {
            out.push_str(tag[copied..attribute.start].trim_end());
            copied = attribute.end;
        }
    }
    out.push_str(&tag[copied..]);
    out
}

/// An imported stylesheet under what its `@import` asked for: a layer,
/// then `supports(…)`, then media, in the order they are written.
fn under(conditions: &str, css: String) -> String {
    let mut rest = conditions.trim();
    let mut around = Vec::new();
    if find_ignoring_case(rest, "layer") == Some(0) {
        let after = &rest["layer".len()..];
        if after.starts_with('(') {
            let end = parenthesis_end(after);
            let name = after[1..end].trim_end_matches(')').trim();
            around.push(format!("@layer {name}"));
            rest = after[end..].trim_start();
        } else if after.is_empty() || after.starts_with(char::is_whitespace) {
            around.push("@layer".to_owned());
            rest = after.trim_start();
        }
    }
    if find_ignoring_case(rest, "supports(") == Some(0) {
        let after = &rest["supports".len()..];
        let end = parenthesis_end(after);
        // A declaration keeps its parentheses, and a condition may have them.
        around.push(format!("@supports {}", &after[..end]));
        rest = after[end..].trim_start();
    }
    if !rest.is_empty() {
        around.push(format!("@media {rest}"));
    }
    around
        .into_iter()
        .rev()
        .fold(css, |css, rule| format!("{rule} {{\n{css}\n}}"))
}

/// Where the parenthesis `text` starts with is closed.
fn parenthesis_end(text: &str) -> usize {
    let mut open = 0usize;
    for (at, letter) in text.char_indices() {
        match letter {
            '(' => open += 1,
            ')' => {
                open = open.saturating_sub(1);
                if open == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
    }
    text.len()
}

/// Text that can stand in a `style` element.
fn style_text(css: &str) -> String {
    replace_ignoring_case(css, "</style", "<\\/style")
}

/// Where the next comment, `@import` or `url(` of a stylesheet starts.
fn css_next(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let starts = |at: usize, what: &[u8]| {
        bytes
            .get(at..at + what.len())
            .is_some_and(|part| part.eq_ignore_ascii_case(what))
    };
    bytes.iter().enumerate().position(|(at, byte)| match byte {
        b'/' => starts(at, b"/*"),
        b'@' => starts(at, b"@import"),
        b'u' | b'U' => starts(at, b"url("),
        _ => false,
    })
}

/// A `url(…)` at the start of `text`: what it names, and where it ends.
fn css_url(text: &str) -> (String, usize) {
    let from = "url(".len();
    let inner = text[from..].trim_start();
    let skipped = text.len() - inner.len();
    if let Some(quote) = inner.chars().next().filter(|c| matches!(c, '"' | '\''))
        && let Some(end) = inner[1..].find(quote)
    {
        let after = skipped + end + 2;
        let close = text[after..]
            .find(')')
            .map_or(text.len(), |at| after + at + 1);
        return (inner[1..=end].to_owned(), close);
    }
    let close = text.find(')').unwrap_or(text.len());
    (
        text[from..close.max(from)].trim().to_owned(),
        (close + 1).min(text.len()),
    )
}

/// Where a statement such as `@import url("a;b.css");` ends.
fn css_statement_end(text: &str) -> usize {
    let mut quote = None;
    for (at, letter) in text.char_indices() {
        match quote {
            Some(open) if open == letter => quote = None,
            Some(_) => {}
            None if matches!(letter, '"' | '\'') => quote = Some(letter),
            None if letter == ';' => return at + 1,
            None => {}
        }
    }
    text.len()
}

/// Where `what` (ASCII) first is in `text`, in any case.
fn find_ignoring_case(text: &str, what: &str) -> Option<usize> {
    text.as_bytes()
        .windows(what.len())
        .position(|window| window.eq_ignore_ascii_case(what.as_bytes()))
}

fn replace_ignoring_case(text: &str, what: &str, with: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = find_ignoring_case(rest, what) {
        out.push_str(&rest[..at]);
        out.push_str(with);
        rest = &rest[at + what.len()..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle(files: &[(&str, &str)]) -> Vec<BundleFile> {
        files
            .iter()
            .map(|(path, text)| BundleFile::text(path, *text))
            .collect()
    }

    fn written(files: &[(&str, &str)]) -> SingleFile {
        write("index.html", &bundle(files)).expect("one file")
    }

    #[test]
    fn styles_scripts_and_pictures_are_written_into_the_page() {
        let page = written(&[
            (
                "index.html",
                "<!doctype html><LINK rel='stylesheet' href=\"css/main.css?v=2\">\n\
                 <img alt=\"a > b\" src=img/dot.svg>\
                 <div style=\"background: url('img/dot.svg')\"></div>\
                 <script defer src=\"app.js\"></script><p>1 < 2</p>",
            ),
            (
                "css/main.css",
                "@import \"base.css\";\nh1 { background: url(../img/dot.svg) }",
            ),
            ("css/base.css", "body { margin: 0 }"),
            ("img/dot.svg", "<svg/>"),
            ("app.js", "document.title = '</script>'"),
        ]);
        let dot = "data:image/svg+xml;base64,PHN2Zy8+";
        assert_eq!(
            page.html,
            format!(
                "<!doctype html><style>body {{ margin: 0 }}\n\
                 h1 {{ background: url(\"{dot}\") }}</style>\n\
                 <img alt=\"a > b\" src=\"{dot}\">\
                 <div style=\"background: url(&quot;{dot}&quot;)\"></div>\
                 <script defer>document.title = '<\\/script>'</script><p>1 < 2</p>"
            )
        );
        assert!(page.scripts);
        assert_eq!(page.left_out, Vec::<String>::new());
    }

    #[test]
    fn an_import_keeps_its_layer_and_conditions() {
        for (asked, rules) in [
            ("", "a{}"),
            (" layer(base)", "@layer base {\na{}\n}"),
            (" layer", "@layer {\na{}\n}"),
            (
                " screen and (width > 40em)",
                "@media screen and (width > 40em) {\na{}\n}",
            ),
            (
                " layer(base.reset) supports(display: grid) print",
                "@layer base.reset {\n@supports (display: grid) {\n@media print {\na{}\n}\n}\n}",
            ),
            (
                " supports(not (gap: 1px))",
                "@supports (not (gap: 1px)) {\na{}\n}",
            ),
        ] {
            let page = written(&[
                (
                    "index.html",
                    &format!("<style>@import \"base.css\"{asked};</style>"),
                ),
                ("base.css", "a{}"),
            ]);
            assert_eq!(page.html, format!("<style>{rules}</style>"), "{asked}");
            assert!(page.left_out.is_empty(), "{asked}: {:?}", page.left_out);
        }
    }

    #[test]
    fn a_view_of_a_picture_is_kept_and_shapes_from_another_file_are_told() {
        let page = written(&[
            (
                "index.html",
                "<img src=\"icons.svg#check\"><svg><use href=\"icons.svg#check\"/><use href=\"#own\"/></svg>",
            ),
            ("icons.svg", "<svg/>"),
        ]);
        assert_eq!(
            page.html,
            "<img src=\"data:image/svg+xml;base64,PHN2Zy8+#check\"><svg><use \
             href=\"icons.svg#check\"/><use href=\"#own\"/></svg>"
        );
        assert_eq!(
            page.left_out,
            ["the shapes used from icons.svg: put them in the page itself"]
        );
    }

    #[test]
    fn what_cannot_be_carried_is_told() {
        let page = written(&[(
            "index.html",
            "<link rel=stylesheet href=https://cdn.example/x.css><img src=gone.png>\
             <a href=\"more.html\">More</a><a href=\"https://example.com\">Out</a><a href=\"#top\">Up</a>\
             <script type=\"application/json\">{\"a\": \"<img src=no.png>\"}</script>\
             <!-- <img src=\"never.png\"> -->",
        )]);
        assert_eq!(
            page.left_out,
            [
                "gone.png: the design has no such file",
                "https://cdn.example/x.css: it is on another site",
                "the link to more.html: only the first page is copied",
            ]
        );
        // Data isn't a script, and nothing in it or in a comment is a tag.
        assert!(!page.scripts);
        assert!(page.html.contains("never.png") && page.html.contains("no.png"));
    }

    #[test]
    fn a_design_that_needs_the_workspace_is_refused() {
        let files = bundle(&[(
            "index.html",
            "<main></main><script src=\"_aw/host.js\"></script>",
        )]);
        assert_eq!(write("index.html", &files), Err(Refused::NeedsWorkspace));
        assert_eq!(write("other.html", &files), Err(Refused::NoPage));
    }

    #[test]
    fn broken_markup_is_copied_and_never_loops() {
        for html in [
            "<",
            "<a",
            "<a href",
            "<a href=",
            "<a href=\"x",
            "<script",
            "<script>",
            "<style>@import",
            "<!--",
            "<style>a{b:url(",
            "<style>a{b:url('x",
            "<img src='é.png",
            "<é>",
            "<img = src>",
            "<style>/*",
            "<style>@import url(;</style>",
            "<img srcset=\"a.png 1x, , b.png\">",
        ] {
            let page = written(&[("index.html", html)]);
            assert!(page.html.starts_with('<'), "{html}: {}", page.html);
        }
        // Stylesheets that import each other, or themselves, end.
        let page = written(&[
            ("index.html", "<link rel=stylesheet href=a.css>"),
            ("a.css", "@import 'b.css';"),
            ("b.css", "@import url(a.css);"),
        ]);
        assert_eq!(page.left_out, ["a.css: it imports itself"]);
    }

    /// A few bytes can ask for a great deal: each of these would come to
    /// gigabytes, and is refused after a bounded amount of work.
    #[test]
    fn a_small_design_that_writes_out_huge_is_refused() {
        let again = |line: &str| line.repeat(400);
        let sheets = bundle(&[
            ("index.html", "<link rel=stylesheet href=a.css>"),
            ("a.css", &again("@import 'b.css';")),
            ("b.css", &again("@import 'c.css';")),
            ("c.css", &again("@import 'd.css';")),
            ("d.css", "i{}"),
        ]);
        assert_eq!(write("index.html", &sheets), Err(Refused::TooLarge));
        let big = "x".repeat(1024 * 1024);
        for tag in [
            "<img src=big.txt>",
            "<script src=big.txt></script>",
            "<style>a{b:url(big.txt)}</style>",
        ] {
            let files = bundle(&[("index.html", &tag.repeat(1000)), ("big.txt", &big)]);
            assert_eq!(write("index.html", &files), Err(Refused::TooLarge), "{tag}");
        }
        // Importing itself over and over writes it once.
        let page = written(&[
            ("index.html", "<link rel=stylesheet href=a.css>"),
            ("a.css", &(again("@import 'a.css';") + "i{}")),
        ]);
        assert_eq!(page.html, "<style>i{}</style>");
        // A long stylesheet is read once through, not once for each comment.
        let long = "/**/".repeat(500_000);
        let page = written(&[
            ("index.html", "<link rel=stylesheet href=a.css>"),
            ("a.css", &long),
        ]);
        assert_eq!(page.html.len(), long.len() + "<style></style>".len());
        // What is left out is told, up to a point.
        let many = (0..500)
            .map(|n| format!("<img src=gone{n}.png>"))
            .collect::<String>();
        assert_eq!(written(&[("index.html", &many)]).left_out.len(), MOST_NOTES);
    }
}
