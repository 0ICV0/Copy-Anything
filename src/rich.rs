//! Rich clipboard payloads, code detection/highlighting, and the
//! synthesized UI sound set — pure functions, no Win32, unit-tested.
//! Behaviour mirrors upstream Edge-Drop: HTML kept only when small
//! (<= 32_768 chars) and different from the plain text; code languages
//! from `src/lib/codeDetect.ts`; sounds from `src/lib/soundEffects.ts`
//! (D-major pentatonic, touch + body + air ingredients).

// ── HTML (CF_HTML) ──────────────────────────────────────────────────

pub const MAX_HTML_CHARS: usize = 32_768;

/// Extract the fragment from a CF_HTML payload (header offsets when
/// present, fragment markers otherwise). Returns the inner HTML only.
pub fn cf_html_fragment(raw: &[u8]) -> Option<String> {
    if raw.is_empty() || raw.len() > 4_000_000 {
        return None;
    }
    let text = String::from_utf8_lossy(raw).into_owned();
    let offset = |key: &str| -> Option<usize> {
        let at = text.find(key)? + key.len();
        text[at..].trim_start().split(|c: char| !c.is_ascii_digit())
            .next()?.parse().ok()
    };
    // Fragment markers win when present (some producers zero offsets).
    if let (Some(a), Some(b)) = (text.find("<!--StartFragment-->"),
                                 text.find("<!--EndFragment-->")) {
        if a < b {
            let frag = text[a + 20..b].trim().to_string();
            return (!frag.is_empty()).then_some(frag);
        }
    }
    let slice = match (offset("StartFragment:"), offset("EndFragment:")) {
        (Some(a), Some(b)) if a < b && b <= raw.len() => {
            String::from_utf8_lossy(&raw[a..b]).into_owned()
        }
        _ => match (offset("StartHTML:"), offset("EndHTML:")) {
            (Some(a), Some(b)) if a < b && b <= raw.len() => {
                String::from_utf8_lossy(&raw[a..b]).into_owned()
            }
            _ => text,
        },
    };
    let frag = slice
        .replace("<!--StartFragment-->", "")
        .replace("<!--EndFragment-->", "");
    let frag = frag.trim().to_string();
    (!frag.is_empty()).then_some(frag)
}

/// Wrap an HTML fragment in a CF_HTML payload with correct byte offsets
/// (fixed-width fields, so the header length is known up front).
pub fn cf_html_wrap(fragment: &str) -> Vec<u8> {
    let doc = format!(
        "<html><body><!--StartFragment-->{fragment}<!--EndFragment--></body></html>"
    );
    let header = "Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\n\
                  StartFragment:0000000000\r\nEndFragment:0000000000\r\n";
    let start_html = header.len();
    let start_frag = start_html + doc.find(fragment).unwrap_or(0);
    let end_frag = start_frag + fragment.len();
    let end_html = start_html + doc.len();
    let header = format!(
        "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\n\
         StartFragment:{start_frag:010}\r\nEndFragment:{end_frag:010}\r\n"
    );
    debug_assert_eq!(header.len(), start_html);
    let mut out = header.into_bytes();
    out.extend_from_slice(doc.as_bytes());
    out
}

/// Whether captured HTML is worth keeping beside the plain text
/// (upstream rule: small, real markup, not just the text again, and
/// not a lone image tag whose text side already says everything).
pub fn keep_html(html: &str, text: &str) -> bool {
    let h = html.trim();
    if h.is_empty() || h.chars().count() > MAX_HTML_CHARS {
        return false;
    }
    if !h.contains('<') || !h.contains('>') || h == text.trim() {
        return false;
    }
    let lower = h.to_ascii_lowercase();
    if lower.starts_with("<img") && !lower.contains("</") {
        return false;
    }
    !html_to_text(h).trim().is_empty()
}

/// Page title for a copied link, from the clipboard HTML alone (no
/// network): the anchor text of `<a href="URL">Title</a>` as browsers
/// put it on the clipboard, its `title` attribute, or a `<title>` tag.
/// Rejects the URL itself and other links; scans only the head of the
/// fragment so painting a link card stays cheap.
pub fn link_title(html: &str, url: &str) -> Option<String> {
    let url = url.trim();
    if url.is_empty() { return None; }
    let mut end = html.len().min(8192);
    while end > 0 && !html.is_char_boundary(end) { end -= 1; }
    let head = &html[..end];
    let lower = head.to_ascii_lowercase();
    let clean = |s: &str| {
        let t = html_to_text(s);
        let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
        (!t.is_empty() && t != url && !crate::model::is_web_link(&t))
            .then(|| t.chars().take(120).collect::<String>())
    };
    fn attr(tag: &str, lower: &str, name: &str) -> Option<String> {
        let mut at = 0;
        while let Some(rel) = lower[at..].find(name) {
            let i = at + rel;
            if i > 0 && !lower.as_bytes()[i - 1].is_ascii_whitespace() {
                at = i + name.len(); continue;
            }
            let rest = tag[i + name.len()..].trim_start();
            if let Some(rest) = rest.strip_prefix('=') {
                let rest = rest.trim_start();
                return match rest.chars().next() {
                    Some(q @ ('"' | '\'')) =>
                        rest[1..].split(q).next().map(|s| s.to_string()),
                    _ => rest.split(|c: char| c.is_whitespace())
                        .next().map(|s| s.to_string()),
                };
            }
            at = i + name.len();
        }
        None
    }
    let mut at = 0;
    while let Some(rel) = lower[at..].find("<a") {
        let start = at + rel;
        let Some(gt) = lower[start..].find('>') else { break };
        let (tag, tag_lower) = (&head[start..start + gt], &lower[start..start + gt]);
        if let Some(href) = attr(tag, tag_lower, "href") {
            if href.replace("&amp;", "&").trim() == url {
                let inner = start + gt + 1;
                if let Some(close) = lower[inner..].find("</a") {
                    if let Some(t) = clean(&head[inner..inner + close]) {
                        return Some(t);
                    }
                }
                if let Some(t) = attr(tag, tag_lower, "title")
                    .and_then(|v| clean(&v)) {
                    return Some(t);
                }
            }
        }
        at = start + gt + 1;
    }
    if let Some(s) = lower.find("<title") {
        if let Some(gt) = lower[s..].find('>') {
            let inner = s + gt + 1;
            if let Some(close) = lower[inner..].find("</title") {
                return clean(&head[inner..inner + close]);
            }
        }
    }
    None
}

/// Minimal anchor fragment carrying a link title, kept when the full
/// clipboard HTML is too large to store beside the URL.
pub fn anchor_html(url: &str, title: &str) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;")
        .replace('>', "&gt;").replace('"', "&quot;");
    format!("<a href=\"{}\">{}</a>", esc(url.trim()), esc(title))
}

/// Plain text from HTML: block tags become line breaks, cells tabs,
/// entities decoded, script/style dropped.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let bytes = html.as_bytes();
    let mut i = 0;
    let mut skip: Option<&str> = None;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let Some(end) = html[i..].find('>') else { break };
            let tag = html[i + 1..i + end].trim().to_ascii_lowercase();
            let name: String = tag.chars()
                .skip_while(|c| *c == '/')
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect();
            if let Some(s) = skip {
                if tag.starts_with('/') && name == s {
                    skip = None;
                }
            } else if matches!(name.as_str(), "script" | "style") && !tag.starts_with('/') {
                skip = Some(if name == "script" { "script" } else { "style" });
            } else {
                match name.as_str() {
                    "br" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4"
                    | "h5" | "h6" | "blockquote" | "pre" => out.push('\n'),
                    "td" | "th" => out.push('\t'),
                    _ => {}
                }
            }
            i += end + 1;
        } else if skip.is_some() {
            i += html[i..].chars().next().map_or(1, char::len_utf8);
        } else if bytes[i] == b'&' {
            let rest = &html[i..];
            let semi = rest.find(';').filter(|&n| n <= 10);
            match semi {
                Some(n) => {
                    let ent = &rest[1..n];
                    let decoded = match ent {
                        "amp" => Some('&'), "lt" => Some('<'), "gt" => Some('>'),
                        "quot" => Some('"'), "apos" => Some('\''), "nbsp" => Some(' '),
                        _ => ent.strip_prefix('#').and_then(|d| {
                            let v = d.strip_prefix(['x', 'X'])
                                .map_or_else(|| d.parse().ok(),
                                             |h| u32::from_str_radix(h, 16).ok())?;
                            char::from_u32(v)
                        }),
                    };
                    match decoded {
                        Some(c) => { out.push(c); i += n + 1; }
                        None => { out.push('&'); i += 1; }
                    }
                }
                None => { out.push('&'); i += 1; }
            }
        } else {
            let c = html[i..].chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
        }
    }
    // Collapse blank runs; keep single newlines and tabs.
    let mut lines: Vec<String> = vec![];
    for line in out.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !line.is_empty() {
            lines.push(line);
        }
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}


// ── Screenshot intent + tabular synthesis (upstream formats.ts) ─────

const HEAVY_TEXT_CHARS: usize = 8_192;
const HEAVY_TEXT_LINES: usize = 40;

fn heavy_tabular(text: &str) -> bool {
    text.contains('\t')
        && (text.chars().count() > HEAVY_TEXT_CHARS
            || text.bytes().filter(|&b| b == b'\n').take(HEAVY_TEXT_LINES).count()
                >= HEAVY_TEXT_LINES)
}

/// Cheap prefix scan: Excel/Sheets HTML for a large range can be MBs.
fn html_rich_doc(html: &str) -> bool {
    if html.is_empty() {
        return false;
    }
    let head: String = html.chars().take(4096).collect::<String>().to_ascii_lowercase();
    [
        "<table", "<tr", "<td", "<th", "google-sheets", "data-sheets",
        "urn:schemas-microsoft-com:office:spreadsheet", "excel", "<html",
        "<body", "<p", "<pre", "<code", "<ul", "<ol", "<li",
    ]
    .iter()
    .any(|t| head.contains(t))
}

fn bare_img_tag(s: &str) -> bool {
    let t = s.trim();
    let lower = t.to_ascii_lowercase();
    lower.starts_with("<img") && lower.ends_with('>')
        && !lower[4..].contains('<')
        && lower[4..].chars().next().is_some_and(|c| c.is_whitespace() || c == '/' || c == '>')
}

/// Whether a payload carrying both an image and text means the image
/// (Snipping Tool window capture, browser "Copy Image") or the text
/// (Excel/Sheets TSV, rich documents, code). Port of upstream
/// `isScreenshotOrImageIntent`.
pub fn screenshot_intent(has_image: bool, text: &str, html: &str) -> bool {
    if !has_image {
        return false;
    }
    let text = text.trim();
    if text.is_empty() {
        return html.trim().is_empty() || html_to_text(html).trim().is_empty();
    }
    if bare_img_tag(text) || bare_img_tag(html) {
        return true;
    }
    // Browser "Copy Image" often sets the image URL as the text side.
    if text.chars().count() < 500 && crate::model::is_web_link(text) {
        return true;
    }
    false
}

pub fn screenshot_caption(text: &str, html: &str) -> bool {
    if text.contains('\t') {
        return false;
    }
    if text.lines().filter(|l| !l.trim().is_empty()).count() > 1 {
        return false;
    }
    if html_rich_doc(html) {
        return false;
    }
    // A long single line is a document, not a window title.
    text.chars().count() <= 200
}

/// Stored form of captured text (upstream `normalizeClipboardText`):
/// TSV keeps its inner spacing, only trailing newlines go; anything
/// else is trimmed.
pub fn normalize_text(raw: &str) -> String {
    if raw.contains('\t') {
        raw.trim_end_matches(['\r', '\n']).to_string()
    } else {
        raw.trim().to_string()
    }
}

/// Clipboard write-back form of a text card (upstream
/// `formatTabularDataForClipboard`): CRLF rows so Excel does not fold
/// a table into one cell, plus a synthesized HTML `<table>` when the
/// text is TSV without usable table markup, so Sheets/Word/Outlook
/// distribute cells across the grid. Heavy tables skip the HTML.
pub fn tabular_clipboard(text: &str, html: Option<&str>) -> (String, Option<String>) {
    let crlf = text.replace("\r\n", "\n").replace('\n', "\r\n");
    let small_html = html.filter(|h| h.chars().count() <= MAX_HTML_CHARS);
    if !text.contains('\t') {
        return (crlf, small_html.map(str::to_string));
    }
    if let Some(h) = small_html {
        if h.to_ascii_lowercase().contains("<table") {
            return (crlf, Some(h.to_string()));
        }
    }
    if heavy_tabular(text) {
        return (crlf, None);
    }
    let mut table = String::from(
        "<table border=\"0\" cellpadding=\"0\" cellspacing=\"0\"><tbody>",
    );
    for row in text.replace("\r\n", "\n").split('\n') {
        table.push_str("<tr>");
        for cell in row.split('\t') {
            table.push_str("<td>");
            for c in cell.chars() {
                match c {
                    '&' => table.push_str("&amp;"),
                    '<' => table.push_str("&lt;"),
                    '>' => table.push_str("&gt;"),
                    '"' => table.push_str("&quot;"),
                    '\'' => table.push_str("&#39;"),
                    _ => table.push(c),
                }
            }
            table.push_str("</td>");
        }
        table.push_str("</tr>");
    }
    table.push_str("</tbody></table>");
    (crlf, Some(table))
}

// ── Code detection (port of upstream codeDetect.ts heuristics) ─────

fn has_word(text: &str, words: &[&str]) -> bool {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
        .any(|w| words.contains(&w))
}

fn line_starts(text: &str, prefixes: &[&str]) -> bool {
    text.lines().any(|l| {
        let l = l.trim_start();
        prefixes.iter().any(|p| l.starts_with(p))
    })
}

/// Display name of the detected language, or None for plain prose.
pub fn detect_code(raw: &str) -> Option<&'static str> {
    let text = raw.trim();
    if text.chars().count() < 4 {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    // JSON
    if (text.starts_with('{') && text.ends_with('}'))
        || (text.starts_with('[') && text.ends_with(']'))
    {
        if text.contains("\":") || text.contains("\" :") || text.contains('\n') {
            return Some("JSON");
        }
    }
    let looks_script = !text.starts_with('<')
        && (line_starts(text, &["import ", "export ", "const ", "let ", "var ", "function "])
            || text.contains("=>"));
    // HTML
    if !looks_script
        && (lower.contains("<!doctype html")
            || ["<html", "<head", "<body", "<div", "<span", "<svg", "<script",
                "<style", "<button", "<input", "<table", "<form", "<ul", "<li",
                "<section", "<header", "<footer", "<template", "<p>", "<p ", "<a "]
                .iter().any(|t| lower.contains(t))
            || (text.starts_with('<') && text.ends_with('>') && text.contains("</")))
    {
        return Some("HTML");
    }
    // CSS
    if text.contains('{') && text.contains('}') && text.contains(':')
        && (["@media", "@keyframes", "@import", "@supports", ":root", ":hover",
             ":focus", "color:", "background:", "padding:", "margin:", "display:",
             "font-size:", "border:", "width:", "height:", "opacity:", "z-index:",
             "transform:", "box-shadow:", "position:"]
            .iter().any(|t| lower.contains(t)))
    {
        return Some("CSS");
    }
    // SQL
    if line_starts(&lower, &["select ", "insert into ", "update ", "delete from ",
                             "create table", "create index", "alter table",
                             "drop table", "with "])
        && has_word(&lower, &["from", "into", "set", "table", "where", "as"])
    {
        return Some("SQL");
    }
    // Bash
    if text.starts_with("#!/bin/")
        || line_starts(text, &["npm ", "pnpm ", "yarn ", "bun ", "git ", "curl ",
                               "docker ", "sudo ", "brew ", "npx ", "apt-get ",
                               "systemctl ", "cargo ", "pip ", "pip3 ", "pytest ",
                               "chmod ", "mkdir -p", "rm -rf", "grep -", "export "])
    {
        return Some("Bash");
    }
    // Python
    if line_starts(text, &["def ", "from ", "elif ", "if __name__"])
        || (has_word(text, &["print"]) && has_word(text, &["self", "elif", "None", "True", "False"]))
        || (line_starts(text, &["class "]) && text.contains("):"))
    {
        return Some("Python");
    }
    // Rust
    if text.contains("println!(") || text.contains("let mut ")
        || text.contains("use std::") || text.contains("pub struct ")
        || text.contains("pub fn ") || text.contains("impl ")
        || (has_word(text, &["fn"]) && text.contains("->") && text.contains('{'))
        || (has_word(text, &["fn", "match"]) && text.contains('{') && text.contains("::"))
    {
        return Some("Rust");
    }
    // Go
    if line_starts(text, &["package ", "func "]) || text.contains("fmt.Print")
        || text.contains("go func()")
    {
        return Some("Go");
    }
    // C / C++
    if text.contains("#include <") || text.contains("std::cout")
        || text.contains("std::vector") || text.contains("int main(")
    {
        return Some("C++");
    }
    // C#
    if text.contains("using System") || text.contains("namespace ")
        || (has_word(text, &["public", "private", "protected"])
            && has_word(text, &["class", "interface", "enum", "struct"]))
    {
        return Some("C#");
    }
    // TypeScript / JavaScript / JSX / TSX
    let ts_types = [": string", ": number", ": boolean", ": any", ": void",
                    ": unknown", "Record<", "Array<", "Promise<", "interface ",
                    "as const"].iter().any(|t| text.contains(t));
    let jsx = text.contains("className=")
        || (looks_script && text.contains('<') && text.contains("/>"))
        || text.contains("</") && looks_script;
    let js = looks_script
        || text.contains("console.log") || text.contains("console.error")
        || text.contains("async function") || text.contains("=> {")
        || text.contains("=> (") || has_word(text, &["await"]) && text.contains('(');
    if js || jsx || ts_types {
        return Some(match (jsx, ts_types) {
            (true, true) => "TSX",
            (true, false) => "JSX",
            (false, true) => "TypeScript",
            (false, false) => "JavaScript",
        });
    }
    // Generic structured block
    if text.lines().count() >= 2 {
        let mut score = 0;
        if text.contains(['{', '}', '[', ']', '(', ')', ';']) { score += 2; }
        if ["===", "!==", "=>", "&&", "||", "++", "--", "+=", "-=", "::", "->"]
            .iter().any(|t| text.contains(t)) { score += 2; }
        if text.lines().any(|l| l.starts_with("  ") || l.starts_with('\t')) { score += 2; }
        if has_word(text, &["return", "if", "else", "for", "while", "switch",
                            "case", "break", "try", "catch", "throw", "new"]) { score += 3; }
        if has_word(text, &["true", "false", "null", "undefined", "NaN"]) { score += 1; }
        if text.contains("//") || text.contains("/*") { score += 1; }
        if score >= 5 {
            return Some("Code");
        }
    }
    None
}

// ── Highlighting ────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tok {
    Plain,
    Keyword,
    Str,
    Num,
    Comment,
    Type,
    Punct,
}

const KEYWORDS: &[&str] = &[
    "fn", "let", "mut", "pub", "struct", "enum", "impl", "trait", "match", "if",
    "else", "for", "while", "loop", "return", "break", "continue", "use", "mod",
    "const", "static", "async", "await", "move", "ref", "in", "where", "type",
    "function", "var", "class", "extends", "new", "import", "from", "export",
    "default", "try", "catch", "throw", "typeof", "instanceof", "of", "this",
    "def", "elif", "lambda", "pass", "with", "as", "None", "True", "False",
    "true", "false", "null", "undefined", "void", "int", "char", "float",
    "double", "bool", "public", "private", "protected", "namespace", "using",
    "package", "go", "defer", "select", "interface", "switch", "case", "do",
    "SELECT", "FROM", "WHERE", "INSERT", "INTO", "UPDATE", "DELETE", "CREATE",
    "TABLE", "JOIN", "GROUP", "ORDER", "BY", "LIMIT", "VALUES", "SET",
];

/// Tokenize one line for coloring. Bounded work: callers cap the line.
pub fn highlight(line: &str, lang: &str) -> Vec<(String, Tok)> {
    let hash_comment = matches!(lang, "Python" | "Bash" | "YAML");
    let mut out: Vec<(String, Tok)> = vec![];
    let push = |s: &str, t: Tok, out: &mut Vec<(String, Tok)>| {
        if s.is_empty() {
            return;
        }
        if let Some(last) = out.last_mut() {
            if last.1 == t {
                last.0.push_str(s);
                return;
            }
        }
        out.push((s.to_string(), t));
    };
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let rest = &line[i..];
        let c = rest.chars().next().unwrap();
        if rest.starts_with("//") || (hash_comment && c == '#') {
            push(rest, Tok::Comment, &mut out);
            break;
        }
        if rest.starts_with("/*") {
            let end = rest.find("*/").map_or(rest.len(), |n| n + 2);
            push(&rest[..end], Tok::Comment, &mut out);
            i += end;
            continue;
        }
        if matches!(c, '"' | '\'' | '`') {
            let mut j = 1;
            while j < rest.len() {
                let ch = rest[j..].chars().next().unwrap();
                if ch == '\\' {
                    j += 1 + rest[j + 1..].chars().next().map_or(0, char::len_utf8);
                } else if ch == c {
                    j += 1;
                    break;
                } else {
                    j += ch.len_utf8();
                }
            }
            push(&rest[..j.min(rest.len())], Tok::Str, &mut out);
            i += j.min(rest.len());
            continue;
        }
        if c.is_ascii_digit() {
            let n = rest.find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '.' || ch == '_'))
                .unwrap_or(rest.len());
            push(&rest[..n], Tok::Num, &mut out);
            i += n;
            continue;
        }
        if c.is_alphabetic() || c == '_' || c == '$' {
            let n = rest.find(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$'))
                .unwrap_or(rest.len());
            let word = &rest[..n];
            let tok = if KEYWORDS.contains(&word) {
                Tok::Keyword
            } else if word.chars().next().is_some_and(char::is_uppercase) {
                Tok::Type
            } else {
                Tok::Plain
            };
            push(word, tok, &mut out);
            i += n;
            continue;
        }
        let tok = if c.is_whitespace() { Tok::Plain } else { Tok::Punct };
        push(&rest[..c.len_utf8()], tok, &mut out);
        i += c.len_utf8();
    }
    out
}

// ── Sounds (upstream soundEffects.ts recipes, synthesized to WAV) ───

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sound {
    Dial,
    Toggle(bool),
    Tap,
    Delete,
    Expand(bool),
    Card(bool),
    Retract,
    Beacon,
    ShelfOpen,
}

const D4: f64 = 293.66;
const A4: f64 = 440.0;
const D5: f64 = 587.33;
const E5: f64 = 659.26;
const FS5: f64 = 739.99;
const A5: f64 = 880.0;
const B5: f64 = 987.77;
const D6: f64 = 1174.66;
const A6: f64 = 1760.0;

struct Voice {
    at: f64, freq: f64, level: f64, decay: f64,
    glide: f64, partial_ratio: f64, partial_level: f64,
}
struct Noise {
    at: f64, level: f64, decay: f64, air: bool, from: f64, to: f64,
}

fn recipe(s: Sound) -> (f64, Vec<Voice>, Vec<Noise>) {
    let v = |at, freq, level, decay| Voice {
        at, freq, level, decay, glide: 1.0, partial_ratio: 0.0, partial_level: 0.0,
    };
    let vp = |at, freq, level, decay, ratio, pl| Voice {
        at, freq, level, decay, glide: 1.0, partial_ratio: ratio, partial_level: pl,
    };
    let touch = |at, level, decay| Noise { at, level, decay, air: false, from: 2600.0, to: 2600.0 };
    let air = |at, from, to, level, decay| Noise { at, level, decay, air: true, from, to };
    match s {
        Sound::Dial => (0.42, vec![v(0.0, A6, 0.14, 0.018)], vec![touch(0.0, 0.62, 0.009)]),
        Sound::Toggle(on) => (
            0.42,
            vec![vp(0.0, if on { B5 } else { FS5 }, 0.19, 0.05, 2.76, 0.25)],
            vec![touch(0.0, 0.36, 0.014)],
        ),
        Sound::Tap => (0.40, vec![v(0.0, A5, 0.23, 0.03)], vec![touch(0.0, 0.56, 0.012)]),
        Sound::Delete => (
            0.55,
            vec![Voice { glide: 0.8, ..v(0.0, D5, 0.16, 0.09) }],
            vec![touch(0.0, 0.27, 0.022), air(0.0, 2400.0, 500.0, 0.047, 0.12)],
        ),
        Sound::Expand(open) => {
            let (a, b) = if open { (D5, A5) } else { (A5, D5) };
            (1.42,
             vec![vp(0.0, a, 0.042, 0.06, 2.0, 0.2), vp(0.045, b, 0.042, 0.08, 2.0, 0.2)],
             vec![touch(0.0, 0.07, 0.012)])
        }
        Sound::Card(open) => {
            let (a, b) = if open { (E5, B5) } else { (B5, E5) };
            (1.39,
             vec![vp(0.0, a, 0.038, 0.07, 2.0, 0.25),
                  vp(0.05, b, 0.038, if open { 0.12 } else { 0.09 }, 2.0, 0.25)],
             vec![touch(0.0, 0.066, 0.014),
                  if open { air(0.0, 700.0, 2600.0, 0.012, 0.12) }
                  else { air(0.0, 2600.0, 700.0, 0.01, 0.10) }])
        }
        Sound::Retract => (
            0.5,
            vec![vp(0.0, A5, 0.035, 0.10, 2.0, 0.12), vp(0.05, D5, 0.035, 0.14, 2.0, 0.12)],
            vec![air(0.0, 1800.0, 500.0, 0.03, 0.16)],
        ),
        Sound::Beacon => (0.77, vec![vp(0.0, D6, 0.037, 0.20, 2.0, 0.3)], vec![]),
        Sound::ShelfOpen => (
            0.5,
            vec![vp(0.0, D5, 0.035, 0.10, 2.0, 0.12), vp(0.05, A5, 0.035, 0.14, 2.0, 0.12)],
            vec![air(0.0, 500.0, 1800.0, 0.03, 0.16)],
        ),
    }
}

/// Render a sound to a 22.05 kHz mono 16-bit WAV in memory. Short
/// (<= 0.3 s), generated once and cached by the caller; playback is
/// PlaySoundW from memory, so no audio device stays open while idle.
pub fn synth_wav(s: Sound) -> Vec<u8> {
    const RATE: u32 = 22_050;
    let (level, voices, noises) = recipe(s);
    let dur = voices.iter().map(|v| v.at + v.decay)
        .chain(noises.iter().map(|n| n.at + n.decay))
        .fold(0.05f64, f64::max) + 0.03;
    let frames = (dur * RATE as f64) as usize;
    let mut mix = vec![0f64; frames];
    // Deterministic noise (LCG) — same sound every launch, no rand dep.
    let mut seed = 0x2545_f491u32;
    let mut noise = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 9) as f64 / (1 << 23) as f64 - 1.0
    };
    let envelope = |t: f64, attack: f64, decay: f64| -> f64 {
        if t < 0.0 || t > attack + decay {
            0.0
        } else if t < attack {
            t / attack
        } else {
            (-(t - attack) / (decay / 3.0)).exp()
        }
    };
    for voice in &voices {
        for (ratio, gain, decay) in [
            (1.0, voice.level, voice.decay),
            (voice.partial_ratio, voice.level * voice.partial_level, voice.decay * 0.45),
        ] {
            if ratio == 0.0 || gain == 0.0 {
                continue;
            }
            let start = (voice.at * RATE as f64) as usize;
            let mut phase = 0.0f64;
            for i in start..frames {
                let t = (i - start) as f64 / RATE as f64;
                let env = envelope(t, 0.0015, decay);
                if env == 0.0 && t > decay {
                    break;
                }
                let glide_t = (t / (decay * 0.5)).min(1.0);
                let freq = voice.freq * ratio * voice.glide.powf(glide_t);
                phase += std::f64::consts::TAU * freq / RATE as f64;
                mix[i] += phase.sin() * gain * env;
            }
        }
    }
    for n in &noises {
        let start = (n.at * RATE as f64) as usize;
        let mut lp = 0.0f64;
        let mut hp = 0.0f64;
        for i in start..frames {
            let t = (i - start) as f64 / RATE as f64;
            let env = if n.air {
                // Swell: rise over 40% then decay (upstream air()).
                if t > n.decay { 0.0 }
                else if t < n.decay * 0.4 { t / (n.decay * 0.4) }
                else { (-(t - n.decay * 0.4) / (n.decay / 3.0)).exp() }
            } else {
                envelope(t, 0.0008, n.decay)
            };
            if env == 0.0 && t > n.decay {
                break;
            }
            let white = noise();
            let freq = n.from * (n.to / n.from).powf((t / n.decay).min(1.0));
            // One-pole lowpass tracking the sweep; touch adds a
            // highpass difference for the band-passed tick character.
            let a = (std::f64::consts::TAU * freq / RATE as f64).min(1.0);
            lp += a * (white - lp);
            let sample = if n.air {
                lp
            } else {
                let prev = hp;
                hp = lp;
                lp - prev
            };
            mix[i] += sample * n.level * env * if n.air { 2.0 } else { 1.4 };
        }
    }
    let peak = mix.iter().fold(0f64, |m, x| m.max(x.abs())) * level;
    let scale = if peak > 0.85 { 0.85 / peak } else { level };
    let mut wav = Vec::with_capacity(44 + frames * 2);
    let data_len = (frames * 2) as u32;
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for x in mix {
        let v = (x * scale).clamp(-1.0, 1.0);
        wav.extend_from_slice(&((v * i16::MAX as f64) as i16).to_le_bytes());
    }
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cf_html_round_trip() {
        let frag = "<p>مرحبا <b>بالعالم</b></p>";
        let wrapped = cf_html_wrap(frag);
        assert_eq!(cf_html_fragment(&wrapped).as_deref(), Some(frag));
        // Browser-style payload with markers and no valid offsets.
        let raw = b"Version:0.9\r\nStartHTML:0000000000\r\n<html><body><!--StartFragment--><b>x</b><!--EndFragment--></body></html>";
        assert_eq!(cf_html_fragment(raw).as_deref(), Some("<b>x</b>"));
        assert_eq!(cf_html_fragment(b""), None);
    }

    #[test]
    fn html_text_and_keep_rules() {
        assert_eq!(
            html_to_text("<p>أهلا &amp; سهلا</p><ul><li>واحد</li><li>اثنان</li></ul>"),
            "أهلا & سهلا\nواحد\nاثنان"
        );
        assert_eq!(html_to_text("<table><tr><td>a</td><td>b</td></tr></table>"), "a b");
        assert!(keep_html("<p><b>bold</b> text</p>", "bold text"));
        assert!(!keep_html("<p>same</p>", "<p>same</p>"));
        assert!(!keep_html("plain", "plain"));
        assert!(!keep_html("<img src=\"x.png\">", "x.png"));
        assert!(!keep_html(&format!("<p>{}</p>", "x".repeat(MAX_HTML_CHARS)), "x"));
    }

    #[test]
    fn link_title_from_clipboard_html() {
        let url = "https://example.com/a?x=1&y=2";
        assert_eq!(
            link_title("<a href=\"https://example.com/a?x=1&amp;y=2\">عنوان <b>الصفحة</b></a>", url).as_deref(),
            Some("عنوان الصفحة"));
        assert_eq!(link_title(&format!("<a href=\"{url}\">{url}</a>"), url), None);
        assert_eq!(link_title("<a href=\"https://other.example/\">غيره</a>", url), None);
        assert_eq!(
            link_title("<html><head><title>  عنوان &amp; أكثر </title></head></html>", url).as_deref(),
            Some("عنوان & أكثر"));
        assert_eq!(
            link_title(&format!("<a title=\"من السمة\" href='{url}'></a>"), url).as_deref(),
            Some("من السمة"));
        let kept = anchor_html(url, "أ <ب> & \"ج\"");
        assert_eq!(link_title(&kept, url).as_deref(), Some("أ <ب> & \"ج\""));
    }

    #[test]
    fn screenshot_vs_text_intent() {
        assert!(screenshot_intent(true, "", ""));
        assert!(!screenshot_intent(true, "الموضع", ""));
        assert!(!screenshot_intent(true, "Untitled - Paint", ""));
        assert!(screenshot_intent(true, "<img src=\"x.png\">", ""));
        assert!(screenshot_intent(true, "https://example.com/a.png", ""));
        assert!(!screenshot_intent(false, "title", ""));
        // Excel/Sheets: TSV or table HTML means text, bitmap ignored.
        assert!(!screenshot_intent(true, "a\tb\n1\t2", ""));
        assert!(!screenshot_intent(true, "cell", "<table><tr><td>cell</td></tr></table>"));
        assert!(!screenshot_intent(true, "line one\nline two", ""));
        assert!(!screenshot_intent(true, &"x".repeat(201), ""));
    }

    #[test]
    fn tabular_synthesis_and_crlf() {
        let (text, html) = tabular_clipboard("a\t<b>\n1\t2", None);
        assert_eq!(text, "a\t<b>\r\n1\t2");
        assert_eq!(
            html.as_deref(),
            Some("<table border=\"0\" cellpadding=\"0\" cellspacing=\"0\"><tbody><tr><td>a</td><td>&lt;b&gt;</td></tr><tr><td>1</td><td>2</td></tr></tbody></table>")
        );
        // Existing small table markup is kept as-is.
        let keep = "<table><tr><td>a</td></tr></table>";
        assert_eq!(tabular_clipboard("a\tb", Some(keep)).1.as_deref(), Some(keep));
        // Non-table wrappers (Sheets origin div) still synthesize.
        assert!(tabular_clipboard("a\tb", Some("<div>a b</div>")).1
            .is_some_and(|h| h.starts_with("<table")));
        // Heavy tables: CRLF text only, no synthesized HTML.
        let heavy = (0..50).map(|i| format!("{i}\tx")).collect::<Vec<_>>().join("\n");
        assert_eq!(tabular_clipboard(&heavy, None).1, None);
        // Plain text: CRLF, HTML passes through when small.
        assert_eq!(tabular_clipboard("a\nb", Some("<p>a</p>")),
                   ("a\r\nb".into(), Some("<p>a</p>".into())));
        assert_eq!(normalize_text("a\tb\n\n"), "a\tb");
        assert_eq!(normalize_text("  hi  "), "hi");
    }

    #[test]
    fn detects_languages() {
        assert_eq!(detect_code("fn main() { println!(\"hi\"); }"), Some("Rust"));
        assert_eq!(detect_code("def add(a, b):\n    return a + b"), Some("Python"));
        assert_eq!(detect_code("{\"name\": \"x\", \"n\": 3}"), Some("JSON"));
        assert_eq!(detect_code("<div class=\"a\">hello</div>"), Some("HTML"));
        assert_eq!(detect_code(".card { color: red; padding: 4px; }"), Some("CSS"));
        assert_eq!(detect_code("SELECT id FROM users WHERE id = 1"), Some("SQL"));
        assert_eq!(detect_code("git status --short"), Some("Bash"));
        assert_eq!(detect_code("package main\nfunc main() {}"), Some("Go"));
        assert_eq!(detect_code("#include <stdio.h>\nint main() { return 0; }"), Some("C++"));
        assert_eq!(detect_code("using System;\nclass Program {}"), Some("C#"));
        assert_eq!(detect_code("const x: number = 3;"), Some("TypeScript"));
        assert_eq!(detect_code("const el = <div className=\"a\" />;"), Some("JSX"));
        assert_eq!(detect_code("function go() { console.log(1); }"), Some("JavaScript"));
        assert_eq!(detect_code("مرحبا بالعالم، هذا نص عادي طويل"), None);
        assert_eq!(detect_code("hello world this is prose"), None);
        assert_eq!(detect_code("hi"), None);
    }

    #[test]
    fn highlights_tokens() {
        let toks = highlight("let x = \"a\"; // note", "Rust");
        assert!(toks.contains(&("let".into(), Tok::Keyword)));
        assert!(toks.contains(&("\"a\"".into(), Tok::Str)));
        assert!(toks.contains(&("// note".into(), Tok::Comment)));
        let joined: String = toks.iter().map(|t| t.0.as_str()).collect();
        assert_eq!(joined, "let x = \"a\"; // note");
        let py = highlight("x = 42 # answer", "Python");
        assert!(py.contains(&("42".into(), Tok::Num)));
        assert!(py.contains(&("# answer".into(), Tok::Comment)));
    }

    #[test]
    fn sounds_are_distinct_wavs() {
        let all = [
            Sound::Dial, Sound::Toggle(true), Sound::Toggle(false), Sound::Tap,
            Sound::Delete, Sound::Expand(true), Sound::Expand(false),
            Sound::Card(true), Sound::Card(false), Sound::Retract,
            Sound::Beacon, Sound::ShelfOpen,
        ];
        let mut seen = std::collections::HashSet::new();
        for s in all {
            let wav = synth_wav(s);
            assert_eq!(&wav[0..4], b"RIFF");
            assert_eq!(&wav[8..12], b"WAVE");
            assert!(wav.len() > 1000 && wav.len() < 20_000, "{s:?} {}", wav.len());
            // Non-silent.
            assert!(wav[44..].iter().any(|&b| b != 0));
            assert!(seen.insert(wav), "duplicate sound {s:?}");
        }
    }
}
