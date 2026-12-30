use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
#[derive(Clone, PartialEq, Debug)]
pub enum Part {
    Text(String),
    File(String),
    Png(Vec<u8>),
    /// Large PNG externalized to a sidecar blob file (see io::store):
    /// the value is the content-addressed blob name, never a path.
    /// In memory this only survives when the blob could not be read
    /// back at load; the card (note/pin/tags) is kept and re-saving
    /// preserves the reference instead of dropping the image.
    PngRef(String),
    /// Formatted companion of a Text part (CF_HTML fragment), kept so
    /// paste restores rich formatting; plain paste drops it.
    Html(String),
}
#[derive(Clone, PartialEq, Debug)]
pub struct Card {
    pub parts: Vec<Part>,
    pub pin: bool,
    pub mark: Option<(u32,u32)>,
    pub note: String,
    /// User-given name (label) shown on the card; empty = auto label.
    pub name: String,
    /// User tags, searchable and shown as chips on the card.
    pub tags: Vec<String>,
    pub at: u64,
    pub count: u32,
    /// Link display title, derived once at capture/load (upstream
    /// stores linkTitle on the item). Paint reads it as &str instead
    /// of re-parsing the HTML companion and re-deriving the offline
    /// URL label on every frame. Not persisted: decode re-derives it.
    pub title: Option<String>,
    /// Image origin (upstream ClipboardImageSource): 0 = not an image /
    /// unknown, 1 = screenshot, 2 = copied image. Drives the card badge
    /// ("Screenshot" vs "Image") instead of calling every PNG a screenshot.
    pub img_source: u8,
    /// Original image file name when the copy carried one (browser
    /// "Copy Image", file:// companion, virtual-file descriptor);
    /// empty when unknown. Searchable, shown in preview, and reused
    /// as the staged drag/save file name.
    pub img_name: String,
    /// Derived-once cache (upstream caches render/search keys per item
    /// in a WeakMap): parts never change without refresh_derived(), so
    /// paint, search and the FLIP slide read these instead of
    /// re-hashing the content and re-deriving card text every frame.
    /// Not persisted: decode re-derives them.
    pub sig: u64,
    /// Hash of note/name/tags/img_name, refreshed with the derived
    /// cache so paint_sig never re-hashes card text per frame.
    pub meta_sig: u64,
    pub preview: String,
    pub cached_label: String,
    pub code_lang: Option<&'static str>,
    pub text_chars: usize,
}
impl Card {
    pub fn new(parts: Vec<Part>) -> Self {
        let mut c = Self {
            parts,
            title: None,
            pin: false,
            mark: None,
            note: String::new(),
            name: String::new(),
            tags: Vec::new(),
            at: now(),
            count: 1,
            img_source: 0,
            img_name: String::new(),
            sig: 0,
            meta_sig: 0,
            preview: String::new(),
            cached_label: String::new(),
            code_lang: None,
            text_chars: 0,
        };
        c.refresh_derived();
        c
    }
    pub fn keep(&self) -> bool {
        self.pin || !self.note.is_empty() || !self.name.is_empty() || !self.tags.is_empty()
    }
    /// Page title captured with a link card (from its HTML companion),
    /// or the offline URL label when the page gave none. Cached in
    /// `title`; see the field note.
    pub fn link_title(&self) -> Option<&str> {
        self.title.as_deref()
    }
    fn derive_title(parts: &[Part]) -> Option<String> {
        let Some(Part::Text(url)) = parts.first() else { return None };
        if !is_web_link(url) { return None; }
        parts.iter().find_map(|p| match p {
            Part::Html(h) => crate::rich::link_title(h, url),
            _ => None,
        }).or_else(|| link_label(url))
    }
    /// Re-derive every cached field after parts change in place
    /// (extract/split/merge/plain/decode), so the cache never
    /// describes a removed part. This is the one place card content
    /// is hashed and card text is derived; paint only reads it.
    pub fn refresh_meta(&mut self) {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |b: &[u8]| {
            for &x in b { h = (h ^ x as u64).wrapping_mul(0x100_0000_01b3); }
            h = (h ^ 0xff).wrapping_mul(0x100_0000_01b3);
        };
        mix(self.note.as_bytes());
        mix(self.name.as_bytes());
        mix(self.img_name.as_bytes());
        for t in &self.tags { mix(t.as_bytes()); }
        self.meta_sig = h;
    }
    pub fn refresh_derived(&mut self) {
        self.refresh_meta();
        self.title = Self::derive_title(&self.parts);
        self.sig = content_sig(&self.parts);
        self.text_chars = match self.parts.first() {
            Some(Part::Text(t)) => t.chars().count(),
            _ => 0,
        };
        self.code_lang = match self.parts.first() {
            Some(Part::Text(t)) if self.kind() == 1 => {
                let mut n = t.len().min(2048);
                while !t.is_char_boundary(n) { n -= 1 }
                crate::rich::detect_code(&t[..n])
            }
            _ => None,
        };
        self.preview = match self.parts.first() {
            Some(Part::Text(t)) => t.chars().take(400).collect(),
            Some(Part::Html(h)) => {
                let mut n = h.len().min(8192);
                while !h.is_char_boundary(n) { n -= 1 }
                crate::rich::html_to_text(&h[..n]).chars().take(400).collect()
            }
            _ => String::new(),
        };
        self.cached_label = Self::derive_label(&self.parts);
    }
    pub fn has_html(&self) -> bool {
        self.parts.iter().any(|p| matches!(p, Part::Html(_)))
    }
    /// Parts that count as content (Html is a formatting companion,
    /// not a stack member).
    pub fn content_parts(&self) -> usize {
        self.parts.iter().filter(|p| !matches!(p, Part::Html(_))).count()
    }
    /// Plain-text version: Html companions dropped.
    pub fn plain(&self) -> Card {
        let mut c = Card {
            parts: self.parts.iter()
                .filter(|p| !matches!(p, Part::Html(_))).cloned().collect(),
            ..self.clone()
        };
        // The cache must describe the filtered parts; the link title
        // is kept as captured, as before.
        let title = c.title.clone();
        c.refresh_derived();
        c.title = title;
        c
    }
    /// Text, link and colour cards select together and merge into one
    /// joined text; image and file cards stack as parts. The two
    /// groups never mix in one selection (upstream stacks only
    /// files/images; text cards could not be combined at all).
    pub fn is_textual(&self) -> bool {
        matches!(self.kind(), 1 | 2 | 5)
    }
    pub fn kind(&self) -> usize {
        match self.parts.first() {
            Some(Part::Text(s)) if s.starts_with("https://") || s.starts_with("http://") => 2,
            Some(Part::Text(s))
                if s.starts_with('#')
                    && [4, 7, 9].contains(&s.len())
                    && s[1..].bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                5
            }
            Some(Part::Text(_)) | Some(Part::Html(_)) => 1,
            Some(Part::Png(_)) | Some(Part::PngRef(_)) => 3,
            Some(Part::File(_)) => 4,
            None => 0,
        }
    }
    fn derive_label(parts: &[Part]) -> String {
        match parts.first() {
            Some(Part::Png(p)) => {
                format!("{} × {}   ·   {} KB", dim(p, 16), dim(p, 20), p.len().div_ceil(1024))
            }
            Some(Part::PngRef(name)) => {
                format!("{} KB", blob_len(name).unwrap_or(0).div_ceil(1024))
            }
            Some(Part::Text(s)) => s
                .chars()
                .take(150)
                .collect::<String>()
                .replace(['\r', '\n'], " "),
            Some(Part::File(s)) => s.rsplit('\\').next().unwrap_or(s).to_owned(),
            Some(Part::Html(s)) => crate::rich::html_to_text(s)
                .chars().take(150).collect::<String>().replace(['\r', '\n'], " "),
            None => String::new(),
        }
    }
    /// Card label without allocating: the cached derivation, with a
    /// known image file name (set after capture) overlaid.
    pub fn label_ref(&self) -> &str {
        if !self.img_name.is_empty()
            && matches!(self.parts.first(), Some(Part::Png(_) | Part::PngRef(_)))
        {
            &self.img_name
        } else {
            &self.cached_label
        }
    }
    pub fn label(&self) -> String {
        self.label_ref().to_owned()
    }
    /// Multi-word AND search: every folded query word must appear
    /// somewhere in the note or any text/file part (words may be split
    /// across parts). An empty query matches everything.
    pub fn matches(&self, q: &str) -> bool {
        let q = fold(q);
        let mut words = q.split_whitespace().peekable();
        if words.peek().is_none() {
            return true;
        }
        let mut hay = fold(&self.note); hay.push(' '); hay.push_str(&fold(&self.name));
        hay.push(' '); hay.push_str(&fold(&self.img_name)); for t in &self.tags { hay.push(' '); hay.push_str(&fold(t)); }
        for p in &self.parts {
            if let Part::Text(s) | Part::File(s) | Part::Html(s) = p {
                hay.push(' ');
                hay.push_str(&fold(s));
            }
        }
        words.all(|w| hay.contains(w))
    }
}
pub fn dim(p: &[u8], i: usize) -> u32 {
    p.get(i..i + 4)
        .map(|b| u32::from_be_bytes(b.try_into().unwrap()))
        .unwrap_or(0)
}
/// Search folding: Arabic diacritics/tatweel dropped, hamza/alef and
/// teh-marbuta/alef-maksura variants unified, Arabic-Indic digits mapped
/// to ASCII, then lowercased. Applied to both query and haystack, so
/// "امراه" finds "امرأة" and "2026" finds "٢٠٢٦".
pub fn fold(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !matches!(c, 'ـ' | '\u{064b}'..='\u{065f}' | '\u{0670}' | '\u{200c}' | '\u{200d}')
        })
        .map(|c| match c {
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            'ى' | 'ئ' => 'ي',
            'ة' => 'ه',
            'ؤ' => 'و',
            '٠'..='٩' => char::from_digit(c as u32 - '٠' as u32, 10).unwrap(),
            '۰'..='۹' => char::from_digit(c as u32 - '۰' as u32, 10).unwrap(),
            _ => c,
        })
        .collect::<String>()
        .to_lowercase()
}
/// True only for a single http/https URL with a host and no whitespace
/// or control characters — the only thing "Open link" may hand to the
/// shell, so a copied `file:`/`ms-…:` string can never be launched.
pub fn is_web_link(s: &str) -> bool {
    let s = s.trim();
    if s.is_empty() || s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    let rest = match lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    {
        Some(r) => &s[s.len() - r.len()..],
        None => return false,
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or("");
    !host.is_empty() && (host.contains('.') || host == "localhost" || host.starts_with("localhost:"))
}
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(n) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(n);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
/// Offline link label from the URL alone (no network): the domain plus
/// a humanized last path slug, e.g.
/// `https://www.example.com/blog/hello-world_post.html` ->
/// `example.com · Hello world post`. Bare domains stay bare.
pub fn link_label(s: &str) -> Option<String> {
    if !is_web_link(s) {
        return None;
    }
    let s = s.trim();
    let rest = s.split_once("://")?.1;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host);
    let domain = host.strip_prefix("www.").unwrap_or(host).to_lowercase();
    let path = path.split(['?', '#']).next().unwrap_or("");
    if let Some(label) = known_site_label(&domain, path) {
        return Some(label);
    }
    // Last segment that carries letters (skip ids, dates, "index").
    let slug = path
        .split('/')
        .rev()
        .map(|seg| percent_decode(seg))
        .find(|seg| {
            seg.chars().filter(|c| c.is_alphabetic()).count() >= 3
                && !matches!(seg.to_ascii_lowercase().as_str(), "index" | "index.html" | "index.php")
        });
    let Some(slug) = slug else {
        return Some(domain);
    };
    let slug = slug
        .rsplit_once('.')
        .filter(|(_, ext)| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "html" | "htm" | "php" | "asp" | "aspx" | "jsp" | "shtml"
            )
        })
        .map_or(slug.as_str(), |(stem, _)| stem);
    let words: Vec<String> = slug
        .split(['-', '_', '+', '.'])
        .filter(|w| !w.is_empty())
        .map(|w| w.to_string())
        .collect();
    if words.is_empty() {
        return Some(domain);
    }
    let mut title = words.join(" ");
    if let Some(first) = title.chars().next() {
        title = first.to_uppercase().collect::<String>() + &title[first.len_utf8()..];
    }
    Some(format!("{domain} · {title}"))
}
/// Known-site labels like upstream urlPreview: "GitHub · owner/repo",
/// "YouTube · Video", "Reddit · r/rust". Offline, URL shape only.
fn known_site_label(domain: &str, path: &str) -> Option<String> {
    let segs: Vec<String> = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(percent_decode)
        .collect();
    let seg = |i: usize| segs.get(i).map(|s| s.as_str());
    let site = |name: &str, what: String| Some(format!("{name} · {what}"));
    match domain {
        "github.com" => match (seg(0), seg(1), seg(2), seg(3)) {
            (Some(o), Some(r), Some("issues"), Some(n)) => {
                site("GitHub", format!("{o}/{r} · Issue #{n}"))
            }
            (Some(o), Some(r), Some("pull"), Some(n)) => {
                site("GitHub", format!("{o}/{r} · PR #{n}"))
            }
            (Some(o), Some(r), _, _) => site("GitHub", format!("{o}/{r}")),
            (Some(o), None, _, _) => site("GitHub", o.into()),
            _ => site("GitHub", "Home".into()),
        },
        "youtube.com" | "m.youtube.com" | "music.youtube.com" => match seg(0) {
            Some("shorts") => site("YouTube", "Short".into()),
            Some("watch") => site("YouTube", "Video".into()),
            Some("playlist") => site("YouTube", "Playlist".into()),
            Some(c) if c.starts_with('@') => site("YouTube", c.into()),
            _ => site("YouTube", "Home".into()),
        },
        "youtu.be" => site("YouTube", "Video".into()),
        "x.com" | "twitter.com" => match seg(0) {
            Some(u) if seg(1) == Some("status") => site("X", format!("@{u} · Post")),
            Some(u) => site("X", format!("@{u}")),
            None => site("X", "Home".into()),
        },
        "reddit.com" | "old.reddit.com" => match (seg(0), seg(1)) {
            (Some("r"), Some(sub)) => site("Reddit", format!("r/{sub}")),
            (Some("user") | Some("u"), Some(u)) => site("Reddit", format!("u/{u}")),
            _ => site("Reddit", "Home".into()),
        },
        "stackoverflow.com" => match seg(0) {
            Some("questions") => site("Stack Overflow", "Question".into()),
            _ => site("Stack Overflow", "Home".into()),
        },
        "docs.google.com" => match seg(0) {
            Some("document") => site("Google Docs", "Document".into()),
            Some("spreadsheets") => site("Google Sheets", "Spreadsheet".into()),
            Some("presentation") => site("Google Slides", "Presentation".into()),
            Some("forms") => site("Google Forms", "Form".into()),
            _ => site("Google Docs", "Home".into()),
        },
        "drive.google.com" => site("Google Drive", "File".into()),
        "figma.com" => match seg(0) {
            Some("design") | Some("file") => site("Figma", "Design".into()),
            Some("board") => site("FigJam", "Board".into()),
            _ => site("Figma", "Home".into()),
        },
        "notion.so" | "notion.site" => site("Notion", "Page".into()),
        "instagram.com" => match seg(0) {
            Some("reel") => site("Instagram", "Reel".into()),
            Some("p") => site("Instagram", "Post".into()),
            Some(u) => site("Instagram", format!("@{u}")),
            None => site("Instagram", "Home".into()),
        },
        "tiktok.com" => match seg(0) {
            Some(u) if u.starts_with('@') && seg(1) == Some("video") => {
                site("TikTok", format!("{u} · Video"))
            }
            Some(u) if u.starts_with('@') => site("TikTok", u.into()),
            _ => site("TikTok", "Home".into()),
        },
        "twitch.tv" => match seg(0) {
            Some(u) => site("Twitch", u.into()),
            None => site("Twitch", "Home".into()),
        },
        "open.spotify.com" => match seg(0) {
            Some("track") => site("Spotify", "Track".into()),
            Some("album") => site("Spotify", "Album".into()),
            Some("playlist") => site("Spotify", "Playlist".into()),
            Some("episode") => site("Spotify", "Episode".into()),
            _ => site("Spotify", "Home".into()),
        },
        "developer.mozilla.org" => site("MDN", "Docs".into()),
        "learn.microsoft.com" => site("Microsoft Learn", "Docs".into()),
        d if d.ends_with(".wikipedia.org") => match seg(1) {
            Some(title) if seg(0) == Some("wiki") => {
                site("Wikipedia", title.replace('_', " "))
            }
            _ => site("Wikipedia", "Home".into()),
        },
        _ => None,
    }
}
pub fn private(paused: bool, excluded: bool, allowed: Option<u32>) -> bool {
    paused || excluded || allowed == Some(0)
}
pub fn merge(cards: &[Card], ix: &[usize]) -> Option<Card> {
    let textual = cards.get(*ix.first()?)?.is_textual();
    let mut c = Card::new(vec![]);
    let mut texts: Vec<String> = Vec::new();
    for &i in ix {
        let a = cards.get(i)?;
        if a.is_textual() != textual {
            return None;
        }
        if textual {
            // Join the plain text of each card in selection order;
            // rich HTML companions do not survive a join.
            let own: Vec<&str> = a.parts.iter().filter_map(|p| match p {
                Part::Text(s) => Some(s.as_str()),
                _ => None,
            }).collect();
            if own.is_empty() {
                return None;
            }
            texts.push(own.join("\r\n"));
        } else if a.parts.iter().any(|p| matches!(p, Part::Text(_) | Part::Html(_)))
            || a.parts.len() + c.parts.len() > 10
        {
            return None;
        }
        c.pin |= a.pin;
        if c.name.is_empty() { c.name = a.name.clone(); }
        for t in &a.tags { if !c.tags.contains(t) { c.tags.push(t.clone()); } }
        c.count = c.count.max(a.count);
        if !a.note.is_empty() {
            if !c.note.is_empty() {
                c.note.push_str(" • ")
            }
            c.note.push_str(&a.note)
        }
        if !textual {
            c.parts.extend_from_slice(&a.parts);
        }
    }
    if textual {
        if texts.is_empty() {
            return None;
        }
        c.parts = vec![Part::Text(texts.join("\r\n\r\n"))];
    }
    if c.parts.is_empty() {
        None
    } else {
        c.refresh_derived();
        Some(c)
    }
}
pub fn add(v: &mut Vec<Card>, mut c: Card, limit: usize) {
    if c.parts.is_empty() {
        return;
    }
    if let Some(i) = v.iter().position(|a| a.parts == c.parts) {
        c = v.remove(i);
        c.count = c.count.saturating_add(1);
        c.at = now()
    }
    v.insert(0, c);
    trim(v, limit)
}
/// Clipboard settle/coalesce/absorb (upstream ClipboardWatcher.ts).
/// Explorer delay-renders formats after a copy; each render bumps the
/// sequence number and looks like another copy of the same content.
/// Capture therefore waits for a quiet settle window, coalesces an
/// identical capture inside a short window, and absorbs an unchanged
/// file list indefinitely (closing Explorer flushes delayed formats
/// seconds later and is not a second copy). Incomplete reads (formats
/// advertised but not readable yet) retry a bounded number of times.
pub const SETTLE_MS: u32 = 220;
pub const COALESCE_MS: u64 = 500;
pub const MAX_INCOMPLETE_RETRIES: u32 = 4;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CaptureKind { Files, Text, Image, Other }
/// Identity of one capture for coalescing: kind + content hash, plus
/// the path list for file captures (single-path subset absorb below).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CaptureKey {
    pub kind: CaptureKind,
    pub hash: u64,
    pub files: Vec<String>,
}
pub fn capture_key(card: &Card) -> CaptureKey {
    let kind = if !card.parts.is_empty()
        && card.parts.iter().all(|p| matches!(p, Part::File(_)))
    {
        CaptureKind::Files
    } else if card.parts.iter().any(|p| matches!(p, Part::Text(_))) {
        CaptureKind::Text
    } else if card.parts.iter().any(|p| matches!(p, Part::Png(_) | Part::PngRef(_))) {
        CaptureKind::Image
    } else {
        CaptureKind::Other
    };
    // FNV-1a over the parts that define identity. The Html companion is
    // ignored for text: a late-rendered HTML format arriving after the
    // plain text is the same copy, not a new one.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |tag: u8, bytes: &[u8]| {
        h = (h ^ tag as u64).wrapping_mul(0x100_0000_01b3);
        for &b in bytes { h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3); }
        h = (h ^ 0xff).wrapping_mul(0x100_0000_01b3);
    };
    let mut files = Vec::new();
    for p in &card.parts {
        match (kind, p) {
            (CaptureKind::Files, Part::File(s)) => { mix(b'F', s.as_bytes()); files.push(s.clone()); }
            (CaptureKind::Text, Part::Text(s)) => mix(b'T', s.as_bytes()),
            (CaptureKind::Image, Part::Png(b)) => mix(b'P', b),
            (CaptureKind::Other, Part::Text(s)) => mix(b'T', s.as_bytes()),
            (CaptureKind::Other, Part::File(s)) => mix(b'F', s.as_bytes()),
            (CaptureKind::Other, Part::Png(b)) => mix(b'P', b),
            (CaptureKind::Image, Part::PngRef(n)) => mix(b'R', n.as_bytes()),
            (CaptureKind::Other, Part::PngRef(n)) => mix(b'R', n.as_bytes()),
            (CaptureKind::Other, Part::Html(s)) => mix(b'H', s.as_bytes()),
            _ => {}
        }
    }
    CaptureKey { kind, hash: h, files }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CaptureDecision { Insert, Absorb }
/// Decide a settled capture against the last inserted one.
/// `elapsed_ms` is bump time minus last-capture time (not settle-fire
/// time, so a bump inside the window still coalesces after settling).
/// Identical files absorb with no time limit; identical text/image
/// only inside COALESCE_MS, so a genuine re-copy still counts. A
/// single path that is a subset of the last file list also absorbs:
/// Explorer close can leave only the first path readable.
pub fn capture_decision(
    last: Option<&CaptureKey>,
    elapsed_ms: Option<u64>,
    next: &CaptureKey,
) -> CaptureDecision {
    let Some(last) = last else { return CaptureDecision::Insert };
    if last.kind == CaptureKind::Files && next.kind == CaptureKind::Files {
        if last == next
            || (next.files.len() == 1 && last.files.contains(&next.files[0]))
        {
            return CaptureDecision::Absorb;
        }
        return CaptureDecision::Insert;
    }
    if last == next && elapsed_ms.is_some_and(|ms| ms < COALESCE_MS) {
        return CaptureDecision::Absorb;
    }
    CaptureDecision::Insert
}
/// Retry an incomplete read (Ok(None): formats not readable yet, or
/// nothing usable) at most MAX_INCOMPLETE_RETRIES extra times.
pub fn should_retry_incomplete(tries: u32) -> bool {
    tries < MAX_INCOMPLETE_RETRIES
}
pub fn trim(v: &mut Vec<Card>, limit: usize) {
    let mut size = 0usize;
    let mut left = limit.saturating_sub(v.iter().filter(|c| c.keep()).count());
    v.retain(|c| {
        if c.keep() {
            return true;
        }
        let n = c
            .parts
            .iter()
            .map(|p| match p {
                Part::Png(b) => b.len(),
                Part::PngRef(n) => blob_len(n).unwrap_or(0),
                Part::Text(s) | Part::File(s) | Part::Html(s) => s.len(),
            })
            .sum::<usize>();
        if left == 0 || size + n > 96 * 1024 * 1024 {
            return false;
        }
        size += n;
        left -= 1;
        true
    })
}
/// PNG payloads at least this large live in sidecar blob files, so a
/// history save re-encrypts only metadata + small images instead of
/// every screenshot ever kept (upstream separates payloads the same
/// way). Smaller PNGs stay inline: the file remains self-contained
/// and old-format (EDR3) whenever nothing was externalized.
pub const BLOB_MIN: usize = 64 * 1024;
/// Content-addressed blob name: 128-bit fast hash + plaintext length,
/// e.g. `0123...cdef-123456`. The name is validated strictly before
/// it ever becomes a path, so a crafted history file cannot escape
/// the blob directory. Accidental collision is negligible at 128
/// bits; the payload is the user's own clipboard, not adversarial.
pub fn blob_name(b: &[u8]) -> String {
    fn mix(mut h: u64, x: u64) -> u64 {
        h ^= x.wrapping_add(0x9e37_79b9_7f4a_7c15);
        h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h ^= h >> 27;
        h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
        h ^ (h >> 31)
    }
    let (mut a, mut c) = (0xcbf2_9ce4_8422_2325u64 ^ b.len() as u64, 0x8422_2325_cbf2_9ce4u64);
    let mut chunks = b.chunks_exact(8);
    for w in &mut chunks {
        let x = u64::from_le_bytes(w.try_into().unwrap());
        a = mix(a, x);
        c = mix(c, x.rotate_left(23) ^ a);
    }
    let mut tail = [0u8; 8];
    tail[..chunks.remainder().len()].copy_from_slice(chunks.remainder());
    let x = u64::from_le_bytes(tail) ^ (b.len() as u64).rotate_left(17);
    a = mix(a, x);
    c = mix(c, x ^ a);
    format!("{a:016x}{c:016x}-{}", b.len())
}
/// Plaintext length recorded in a blob name; None when the name is
/// not exactly the shape blob_name produces.
pub fn blob_len(name: &str) -> Option<usize> {
    let (hash, len) = name.split_once('-')?;
    if hash.len() != 32 || !hash.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
        return None;
    }
    if len.is_empty() || len.len() > 9 || !len.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: usize = len.parse().ok()?;
    (n <= 96 * 1024 * 1024).then_some(n)
}
pub fn valid_blob_name(name: &str) -> bool {
    blob_len(name).is_some()
}
/// Content signature of a card's parts, hashed once at capture/load
/// (refresh_derived) and then read by paint_sig, card_id and the
/// search fingerprint. Text/file/html hash in full; PNG bytes are
/// sampled (head+tail+length) so a screenshot never hashes megabytes.
pub fn content_sig(parts: &[Part]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes { h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3); }
        h = (h ^ 0xff).wrapping_mul(0x100_0000_01b3);
    };
    for p in parts {
        match p {
            Part::Text(s) => { mix(b"T"); mix(&s.len().to_le_bytes()); mix(s.as_bytes()); }
            Part::File(s) => { mix(b"F"); mix(&s.len().to_le_bytes()); mix(s.as_bytes()); }
            Part::Html(s) => { mix(b"H"); mix(&s.len().to_le_bytes()); mix(s.as_bytes()); }
            Part::PngRef(n) => { mix(b"R"); mix(n.as_bytes()); }
            Part::Png(b) => {
                mix(b"P");
                mix(&b.len().to_le_bytes());
                mix(&b[..b.len().min(64)]);
                mix(&b[b.len().saturating_sub(64)..]);
            }
        }
    }
    h
}
/// Stable identity for one card across reorder/delete/filter, used by
/// the shelf FLIP slide. Pin/note/name/tags are excluded so toggling
/// them does not change identity. O(1): the content hash is cached.
pub fn card_id(c: &Card) -> u64 {
    let h: u64 = 0xcbf2_9ce4_8422_2325 ^ c.at.wrapping_mul(0x9e37_79b9);
    let h = (h ^ c.count as u64).wrapping_mul(0x100_0000_01b3);
    (h ^ c.sig).wrapping_mul(0x100_0000_01b3)
}
pub fn encode(v: &[Card]) -> Vec<u8> {
    encode_ext(v, &|_| None)
}
/// Encode, letting `external` claim large PNG payloads by blob name
/// (kind 5 reference instead of inline bytes). The header stays EDR3
/// when nothing is referenced, so files without large images remain
/// readable by older builds; any reference bumps it to EDR4.
pub fn encode_ext(v: &[Card], external: &dyn Fn(&[u8]) -> Option<String>) -> Vec<u8> {
    fn bytes(b: &mut Vec<u8>, s: &[u8]) {
        b.extend((s.len() as u32).to_le_bytes());
        b.extend(s)
    }
    let referenced = v.iter().any(|c| {
        c.parts.iter().any(|p| match p {
            Part::PngRef(_) => true,
            Part::Png(x) => external(x).is_some(),
            _ => false,
        })
    });
    let marked=v.iter().any(|c|c.mark.is_some());
    let mut b = if marked { b"EDR5".to_vec() } else if referenced { b"EDR4".to_vec() } else { b"EDR3".to_vec() };
    for c in v {
        b.push(c.pin.into());
        if marked{
            let (start,end)=c.mark.unwrap_or_default();
            b.extend(start.to_le_bytes());b.extend(end.to_le_bytes());
        }
        b.extend(c.at.to_le_bytes());
        b.extend(c.count.to_le_bytes());
        bytes(&mut b, c.note.as_bytes());
        bytes(&mut b, c.name.as_bytes());
        b.extend((c.tags.len() as u32).to_le_bytes());
        for t in &c.tags { bytes(&mut b, t.as_bytes()); }
        // EDR3: image source + original file name.
        b.push(c.img_source);
        bytes(&mut b, c.img_name.as_bytes());
        b.extend((c.parts.len() as u32).to_le_bytes());
        for p in &c.parts {
            match p {
                Part::Text(s) => {
                    b.push(1);
                    bytes(&mut b, s.as_bytes())
                }
                Part::File(s) => {
                    b.push(2);
                    bytes(&mut b, s.as_bytes())
                }
                Part::Png(x) => match external(x) {
                    Some(name) => {
                        b.push(5);
                        bytes(&mut b, name.as_bytes())
                    }
                    None => {
                        b.push(3);
                        bytes(&mut b, x)
                    }
                },
                Part::PngRef(name) => {
                    b.push(5);
                    bytes(&mut b, name.as_bytes())
                }
                Part::Html(s) => {
                    b.push(4);
                    bytes(&mut b, s.as_bytes())
                }
            }
        }
    }
    b
}
pub fn decode(b: &[u8]) -> Option<Vec<Card>> {
    let (v, complete) = decode_partial(b);
    complete.then_some(v)
}
/// Salvage every intact card before the first corrupt one, so one bad
/// record never costs the whole history. `complete` is false when the
/// tail was truncated/corrupt (or the header itself is unreadable).
pub fn decode_partial(mut b: &[u8]) -> (Vec<Card>, bool) {
    fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (a, r) = b.split_at_checked(n)?;
        *b = r;
        Some(a)
    }
    fn num(b: &mut &[u8]) -> Option<u32> {
        Some(u32::from_le_bytes(take(b, 4)?.try_into().ok()?))
    }
    fn bytes<'a>(b: &mut &'a [u8]) -> Option<&'a [u8]> {
        let n = num(b)?;
        take(b, n as usize)
    }
    let magic = take(&mut b, 4);
    let v5=magic==Some(&b"EDR5"[..]);
    let v3 = v5 || magic == Some(&b"EDR3"[..]) || magic == Some(&b"EDR4"[..]);
    let v2 = v3 || magic == Some(&b"EDR2"[..]);
    if !v2 && magic != Some(&b"EDR1"[..]) {
        return (vec![], false);
    }
    let mut v = vec![];
    while !b.is_empty() {
        let Some(pin) = take(&mut b, 1).map(|x| x[0] != 0) else { return (v, false) };
        let mark=if v5{
            let (Some(a),Some(z))=(num(&mut b),num(&mut b)) else{return (v,false)};
            (a<z && z<=2_000_000).then_some((a,z))
        }else{None};
        let Some(at) = take(&mut b, 8).and_then(|x| x.try_into().ok()).map(u64::from_le_bytes) else { return (v, false) };
        let Some(count) = num(&mut b) else { return (v, false) };
        let Some(note) = bytes(&mut b).and_then(|x| String::from_utf8(x.to_vec()).ok()) else { return (v, false) };
        // EDR2 adds name + tags after the note; EDR1 cards get empties.
        let (mut name, mut tags) = (String::new(), Vec::new());
        if v2 {
            let Some(n) = bytes(&mut b).and_then(|x| String::from_utf8(x.to_vec()).ok()) else { return (v, false) };
            name = n;
            let Some(nt) = num(&mut b) else { return (v, false) };
            if nt > 64 { return (v, false); }
            for _ in 0..nt {
                let Some(t) = bytes(&mut b).and_then(|x| String::from_utf8(x.to_vec()).ok()) else { return (v, false) };
                tags.push(t);
            }
        }
        // EDR3 adds image source + file name after the tags.
        let (mut img_source, mut img_name) = (0u8, String::new());
        if v3 {
            let Some(src) = take(&mut b, 1).map(|x| x[0]) else { return (v, false) };
            img_source = src.min(2);
            let Some(nm) = bytes(&mut b).and_then(|x| String::from_utf8(x.to_vec()).ok()) else { return (v, false) };
            img_name = nm;
        }
        let Some(n) = num(&mut b) else { return (v, false) };
        // An empty card (n == 0) is invalid, as is an absurd part count.
        if n == 0 || n > 10000 {
            return (v, false);
        }
        let mut parts = vec![];
        for _ in 0..n {
            let Some(k) = take(&mut b, 1).map(|x| x[0]) else { return (v, false) };
            let Some(x) = bytes(&mut b).map(|x| x.to_vec()) else { return (v, false) };
            parts.push(match k {
                1 => match String::from_utf8(x) { Ok(t) => Part::Text(t), Err(_) => return (v, false) },
                2 => match String::from_utf8(x) { Ok(t) => Part::File(t), Err(_) => return (v, false) },
                3 => Part::Png(x),
                5 => match String::from_utf8(x) {
                    Ok(t) if valid_blob_name(&t) => Part::PngRef(t),
                    _ => return (v, false),
                },
                4 => match String::from_utf8(x) { Ok(t) => Part::Html(t), Err(_) => return (v, false) },
                _ => return (v, false),
            })
        }
        let mut card = Card {
            parts,
            pin,mark,
            note,
            name,
            tags,
            at,
            count,
            title: None,
            img_source,
            img_name,
            sig: 0,
            meta_sig: 0,
            preview: String::new(),
            cached_label: String::new(),
            code_lang: None,
            text_chars: 0,
        };
        card.refresh_derived();
        v.push(card);
    }
    (v, true)
}
/// Parse the tag editor text: split on commas/semicolons/whitespace,
/// strip leading '#', drop empties and duplicates (folded), cap 12 tags
/// of 32 chars so a paste-bomb cannot bloat the history file.
pub fn parse_tags(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in text.split(|c: char| c == ',' || c == ';' || c == '،' || c.is_whitespace()) {
        let t: String = raw.trim_start_matches('#').chars().take(32).collect();
        if !t.is_empty() && !out.iter().any(|x| fold(x) == fold(&t)) {
            out.push(t);
            if out.len() >= 12 { break; }
        }
    }
    out
}

/// File kind by extension (upstream src/lib/fileKind.ts EXT_MAP +
/// KIND_INFO): (kind, tint color, English label). Folder wins over
/// any extension. Pure and allocation-free for the paint path.
pub fn file_kind(path: &str, is_dir: bool) -> (&'static str, u32, &'static str) {
    if is_dir {
        return ("folder", 0xffda44, "Folder");
    }
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    // A leading dot is a hidden-file marker, not an extension.
    let ext = name
        .rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => ("pdf", 0xef4444, "PDF"),
        "doc" | "docx" | "docm" | "odt" | "rtf" | "pages" => ("word", 0x3b9cff, "Word"),
        "xls" | "xlsx" | "xlsm" | "csv" | "ods" | "numbers" => ("excel", 0x10b981, "Excel"),
        "ppt" | "pptx" | "pptm" | "odp" | "key" => ("powerpoint", 0xff6b35, "Slides"),
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso" => ("archive", 0xf59e0b, "Archive"),
        "txt" | "md" | "markdown" | "log" => ("text", 0x94a3b8, "Text"),
        "js" | "ts" | "jsx" | "tsx" | "json" | "html" | "css" | "scss" | "py" | "java" | "c"
        | "cpp" | "cs" | "go" | "rs" | "rb" | "php" | "sh" | "yml" | "yaml" | "xml" | "sql"
        | "vue" | "svelte" => ("code", 0x818cf8, "Code"),
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "wma" => ("audio", 0xf43f5e, "Audio"),
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "flv" | "webm" | "m4v" => ("video", 0xa855f7, "Video"),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "avif" | "ico" | "tif"
        | "tiff" | "jfif" | "pjpeg" | "pjp" => ("image", 0x06b6d4, "Image"),
        "exe" | "msi" | "bat" | "cmd" | "ps1" | "apk" | "app" | "dll" | "dmg" | "pkg" | "deb"
        | "rpm" | "appx" | "msix" | "appinstaller" => ("executable", 0xf59e0b, "Installer"),
        _ => ("file", 0xcbd5e1, "File"),
    }
}

/// Local path inside a file:// URL found in `s`, if any (upstream
/// localPathFromClipboardFileUrl, minus the exists check: capture
/// keeps the name even if the source file has since moved).
fn file_url_path(s: &str) -> Option<String> {
    let lower = s.to_ascii_lowercase();
    let at = lower.find("file://")?;
    let rest = &s[at + 7..];
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>'))
        .unwrap_or(rest.len());
    let raw = percent_decode(&rest[..end]);
    if raw.is_empty() {
        return None;
    }
    // file:///C:/x -> C:\x ; file://host/share stays a UNC-ish path.
    let bytes = raw.as_bytes();
    if bytes.len() > 2 && bytes[1] == b':' {
        Some(raw.replace('/', "\\"))
    } else if bytes.len() > 2 && bytes[1] == b'/' && bytes[0].is_ascii_alphabetic() {
        Some(format!("{}:\\{}", &raw[..1], raw[2..].replace('/', "\\")))
    } else {
        Some(raw)
    }
}

/// Original image file name from the copy's text/HTML companions
/// (upstream extractClipboardImageFileName): file:// path first,
/// then a bare http(s) image URL's last segment.
pub fn image_file_name(text: &str, html: &str) -> Option<String> {
    for s in [html, text] {
        if let Some(path) = file_url_path(s) {
            let base = path.rsplit(['\\', '/']).next().unwrap_or("");
            if !base.is_empty() {
                return Some(base.chars().take(120).collect());
            }
        }
    }
    let t = text.trim();
    if is_web_link(t) {
        let path = t.split(['?', '#']).next().unwrap_or(t);
        let base = path.rsplit('/').next().unwrap_or("");
        let ext = base.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        if matches!(
            ext.as_deref(),
            Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "avif")
        ) {
            return Some(percent_decode(base).chars().take(120).collect());
        }
    }
    None
}

/// Image origin (upstream detectClipboardImageSource): 1 screenshot,
/// 2 copied image. `screenshot_format` = a snipping/screen-clip
/// clipboard format was present; `virtual_file` = FileGroupDescriptor /
/// FileContents / FileNameW companion (browser "Copy Image").
pub fn image_source(text: &str, html: &str, screenshot_format: bool, virtual_file: bool) -> u8 {
    if screenshot_format {
        return 1;
    }
    if virtual_file {
        return 2;
    }
    if file_url_path(html).is_some() || file_url_path(text).is_some() {
        return 2;
    }
    let h = html.trim_start().to_ascii_lowercase();
    if h.starts_with("<img") || is_web_link(text.trim()) {
        return 2;
    }
    let t = text.trim();
    // Snipping Tool window capture: one short line (the window title),
    // no tabs. Bare bitmap with no companions is a screenshot too.
    if t.is_empty() && html.trim().is_empty() {
        return 1;
    }
    if !t.contains('\t') && t.lines().filter(|l| !l.trim().is_empty()).count() == 1 && t.chars().count() <= 200 {
        return 1;
    }
    2
}

#[cfg(feature = "portable")]
pub fn home() -> PathBuf {
    std::env::current_exe().expect("executable path").with_file_name("Data")
}
#[cfg(not(feature = "portable"))]
pub fn home() -> PathBuf {
    PathBuf::from(
        std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| std::env::temp_dir().into_os_string()),
    )
    .join("RustDrop")
}
#[cfg(all(test, feature = "portable"))]
#[test]
fn portable_home_is_next_to_executable() {
    assert_eq!(home(), std::env::current_exe().unwrap().parent().unwrap().join("Data"));
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corrupt_tail_salvages_intact_cards() {
        let cards = vec![
            Card::new(vec![Part::Text("أ".into())]),
            Card::new(vec![Part::Text("ب".into())]),
        ];
        let mut b = encode(&cards);
        b.truncate(b.len() - 2);
        let (v, complete) = decode_partial(&b);
        assert!(!complete);
        assert_eq!(v.len(), 1);
        assert_eq!(decode(&encode(&cards)).unwrap().len(), 2);
        assert!(decode(&b).is_none());
    }
    #[test]
    fn four() {
        let c: Vec<_> = (0..11)
            .map(|x| Card::new(vec![Part::Png(vec![x])]))
            .collect();
        assert_eq!(
            merge(&c, &[3, 2, 1, 0]).unwrap().parts,
            (0..4).rev().map(|x| Part::Png(vec![x])).collect::<Vec<_>>()
        );
        assert!(merge(&c, &(0..11).collect::<Vec<_>>()).is_none());
        assert!(merge(&c, &(0..10).collect::<Vec<_>>()).is_some());
        assert_eq!(c.len(), 11)
    }
    #[test]
    fn empty_card_is_rejected_everywhere() {
        let empty = Card::new(vec![]);
        assert_eq!(empty.kind(), 0);
        assert_eq!(empty.label(), "");
        let mut v = vec![];
        add(&mut v, empty.clone(), 250);
        assert!(v.is_empty());
        assert!(decode(&encode(&[empty])).is_none());
    }
    #[test]
    fn html_companion_round_trip_and_plain() {
        let c = Card::new(vec![
            Part::Text("bold text".into()),
            Part::Html("<p><b>bold</b> text</p>".into()),
        ]);
        assert!(c.has_html());
        assert_eq!(c.content_parts(), 1);
        assert_eq!(c.kind(), 1);
        let back = decode(&encode(&[c.clone()])).unwrap();
        assert_eq!(back[0].parts, c.parts);
        assert_eq!(c.plain().parts, vec![Part::Text("bold text".into())]);
        assert!(c.matches("bold"));
    }
    #[test]
    fn arabic() {
        assert_eq!(fold("إِمْتـحان Rust"), "امتحان rust");
        assert_eq!(fold("امرأة على ٢٠٢٦"), "امراه علي 2026");
    }
    #[test]
    fn multi_word_and_search() {
        let mut c = Card::new(vec![
            Part::Text("Project Atlas design".into()),
            Part::File("C:\\docs\\امتحان-2026.pdf".into()),
        ]);
        c.note = "ملاحظات اليوم".into();
        assert!(c.matches("atlas امتحان"));
        assert!(c.matches("ملاحظات ٢٠٢٦"));
        assert!(c.matches(""));
        assert!(c.matches("   "));
        assert!(!c.matches("atlas غائب"));
        assert!(!c.matches("designx"));
    }
    #[test]
    fn link_labels() {
        assert_eq!(
            link_label("https://www.example.com/blog/hello-world_post.html?utm_source=x"),
            Some("example.com · Hello world post".into())
        );
        assert_eq!(
            link_label("https://example.org/design"),
            Some("example.org · Design".into())
        );
        assert_eq!(link_label("https://example.org/"), Some("example.org".into()));
        assert_eq!(link_label("https://example.org"), Some("example.org".into()));
        assert_eq!(
            link_label("https://sub.example.co.uk:8080/a/12345"),
            Some("sub.example.co.uk".into())
        );
        assert_eq!(
            link_label("https://example.com/%D8%A7%D9%84%D8%B3%D9%84%D8%A7%D9%85"),
            Some("example.com · السلام".into())
        );
        assert_eq!(
            link_label("https://github.com/Deepender25/Edge-Drop"),
            Some("GitHub · Deepender25/Edge-Drop".into())
        );
        assert_eq!(
            link_label("https://github.com/Deepender25/Edge-Drop/issues/12"),
            Some("GitHub · Deepender25/Edge-Drop · Issue #12".into())
        );
        assert_eq!(
            link_label("https://www.youtube.com/watch?v=abc"),
            Some("YouTube · Video".into())
        );
        assert_eq!(
            link_label("https://www.reddit.com/r/rust/comments/xyz/title/"),
            Some("Reddit · r/rust".into())
        );
        assert_eq!(
            link_label("https://ar.wikipedia.org/wiki/القاهرة"),
            Some("Wikipedia · القاهرة".into())
        );
        assert_eq!(link_label("not a link"), None);
        assert_eq!(link_label("file:///C:/Windows"), None);
        assert!(!is_web_link("javascript:alert(1)"));
        assert!(!is_web_link("https://exa mple.com/"));
        assert!(!is_web_link("https://"));
        assert!(is_web_link("HTTP://Example.COM/x"));
        let card = Card::new(vec![
            Part::Text("https://example.com/x".into()),
            Part::Html("<a href=\"https://example.com/x\">عنوان الصفحة</a>".into()),
        ]);
        assert_eq!(card.link_title().as_deref(), Some("عنوان الصفحة"));
        assert_eq!(Card::new(vec![Part::Text("نص".into())]).link_title(), None);
    }
    #[test]
    fn privacy() {
        assert!(private(false, true, None));
        assert!(private(false, false, Some(0)));
        assert!(private(true, false, None));
        assert!(!private(false, false, None))
    }
    #[test]
    fn protect() {
        let mut v = vec![];
        for i in 0..6 {
            add(&mut v, Card::new(vec![Part::Text(i.to_string())]), 250)
        }
        v[4].pin = true;
        v[5].note = "مهم".into();
        v[5].refresh_meta();
        trim(&mut v, 3);
        assert_eq!(v.len(), 3);
        assert!(v[1].pin && v[2].keep());
        add(&mut v, Card::new(vec![Part::Text("1".into())]), 3);
        assert_eq!(v[0].count, 2);
        assert!(v[0].pin);
        let b = encode(&v);
        assert_eq!(decode(&b), Some(v));
        assert!(decode(&b[..b.len() - 1]).is_none())
    }
    #[test]
    fn capture_settle_coalesce_absorb() {
        use CaptureDecision::*;
        let text = |s: &str| capture_key(&Card::new(vec![Part::Text(s.into())]));
        let files = |v: &[&str]| capture_key(&Card::new(
            v.iter().map(|s| Part::File(s.to_string())).collect()));
        let img = |b: u8| capture_key(&Card::new(vec![Part::Png(vec![b, 1, 2])]));
        // No last capture: always insert.
        assert_eq!(capture_decision(None, None, &text("a")), Insert);
        // Identical text/image coalesce only inside 500ms (bump time).
        assert_eq!(capture_decision(Some(&text("a")), Some(0), &text("a")), Absorb);
        assert_eq!(capture_decision(Some(&text("a")), Some(499), &text("a")), Absorb);
        assert_eq!(capture_decision(Some(&text("a")), Some(500), &text("a")), Insert);
        assert_eq!(capture_decision(Some(&text("a")), None, &text("a")), Insert);
        assert_eq!(capture_decision(Some(&img(1)), Some(100), &img(1)), Absorb);
        assert_eq!(capture_decision(Some(&img(1)), Some(900), &img(1)), Insert);
        // Different content inside the window still inserts.
        assert_eq!(capture_decision(Some(&text("a")), Some(10), &text("b")), Insert);
        assert_eq!(capture_decision(Some(&img(1)), Some(10), &img(2)), Insert);
        // Late HTML companion does not defeat text coalescing.
        let rich = capture_key(&Card::new(vec![
            Part::Text("a".into()), Part::Html("<b>a</b>".into())]));
        assert_eq!(rich, text("a"));
        // Unchanged file list absorbs indefinitely (Explorer close).
        let f = files(&["C:\\a.txt", "C:\\b.txt"]);
        assert_eq!(capture_decision(Some(&f), Some(60_000), &f), Absorb);
        assert_eq!(capture_decision(Some(&f), None, &f), Absorb);
        // Single-path subset absorbs; a different list inserts at once.
        assert_eq!(capture_decision(Some(&f), Some(60_000), &files(&["C:\\b.txt"])), Absorb);
        assert_eq!(capture_decision(Some(&f), Some(10), &files(&["C:\\c.txt"])), Insert);
        assert_eq!(capture_decision(Some(&f), Some(10),
            &files(&["C:\\a.txt", "C:\\c.txt"])), Insert);
        // Kind change is a new capture even inside the window.
        assert_eq!(capture_decision(Some(&f), Some(10), &text("C:\\a.txt")), Insert);
        // Incomplete reads retry exactly MAX_INCOMPLETE_RETRIES times.
        assert_eq!((SETTLE_MS, COALESCE_MS, MAX_INCOMPLETE_RETRIES), (220, 500, 4));
        for tries in 0..MAX_INCOMPLETE_RETRIES { assert!(should_retry_incomplete(tries)); }
        assert!(!should_retry_incomplete(MAX_INCOMPLETE_RETRIES));
    }
    #[test]
    fn name_tags_roundtrip_and_legacy() {
        let mut c = Card::new(vec![Part::Text("x".into())]);
        c.name = "مشروع".into();
        c.tags = parse_tags("#عمل, مهم عمل; قهوة");
        c.refresh_meta();
        assert_eq!(c.tags, vec!["عمل", "مهم", "قهوة"]);
        assert!(c.keep() && c.matches("مشروع") && c.matches("قهوه"));
        let back = decode(&encode(&[c.clone()])).unwrap();
        assert_eq!(back, vec![c]);
        // Legacy EDR1 bytes (no name/tags) still decode with empties.
        let mut b = b"EDR1".to_vec();
        b.push(0); b.extend(7u64.to_le_bytes()); b.extend(1u32.to_le_bytes());
        b.extend(0u32.to_le_bytes()); b.extend(1u32.to_le_bytes());
        b.push(1); b.extend(1u32.to_le_bytes()); b.push(b'a');
        let v = decode(&b).unwrap();
        assert_eq!(v.len(), 1);
        assert!(v[0].name.is_empty() && v[0].tags.is_empty());
        assert_eq!(v[0].img_source, 0);
        assert!(v[0].img_name.is_empty());
    }
    #[test]
    fn image_meta_and_file_kinds() {
        // EDR3 round-trip keeps source + name; name is searchable.
        let mut c = Card::new(vec![Part::Png(vec![1, 2, 3])]);
        c.img_source = 2;
        c.img_name = "cat photo.png".into();
        c.refresh_meta();
        assert_eq!(c.label(), "cat photo.png");
        assert!(c.matches("cat"));
        assert_eq!(decode(&encode(&[c.clone()])).unwrap(), vec![c]);
        // File name extraction (upstream rules).
        assert_eq!(
            image_file_name("", "<img src=\"file:///C:/pics/my%20cat.jpg\">").as_deref(),
            Some("my cat.jpg")
        );
        assert_eq!(
            image_file_name("https://cdn.example.com/a/b/pic%20one.webp?x=1", "").as_deref(),
            Some("pic one.webp")
        );
        assert_eq!(image_file_name("https://example.com/page", ""), None);
        assert_eq!(image_file_name("just text", ""), None);
        // Source detection.
        assert_eq!(image_source("", "", true, false), 1);
        assert_eq!(image_source("", "", false, true), 2);
        assert_eq!(image_source("Untitled - Paint", "", false, false), 1);
        assert_eq!(image_source("", "", false, false), 1);
        assert_eq!(image_source("https://example.com/a.png", "", false, false), 2);
        assert_eq!(image_source("", "<img src=\"x.png\">", false, false), 2);
        // File kinds (upstream EXT_MAP / KIND_INFO).
        assert_eq!(file_kind("C:\\a\\report.PDF", false), ("pdf", 0xef4444, "PDF"));
        assert_eq!(file_kind("a/b/song.flac", false).0, "audio");
        assert_eq!(file_kind("a/b/movie.mkv", false).0, "video");
        assert_eq!(file_kind("a/b/setup.msi", false).0, "executable");
        assert_eq!(file_kind("a/b/deck.pptx", false).0, "powerpoint");
        assert_eq!(file_kind("a/b/code.rs", false).0, "code");
        assert_eq!(file_kind("a/b/folder.zip", true).0, "folder");
        assert_eq!(file_kind("a/b/.gitignore", false).0, "file");
        assert_eq!(file_kind("a/b/noext", false).0, "file");
    }
    #[test]
    fn blob_names_are_strict_and_content_addressed() {
        let a = vec![7u8; BLOB_MIN];
        let mut b = a.clone();
        b[BLOB_MIN - 1] = 8;
        assert_eq!(blob_name(&a), blob_name(&a.clone()));
        assert_ne!(blob_name(&a), blob_name(&b));
        assert_eq!(blob_len(&blob_name(&a)), Some(BLOB_MIN));
        for bad in ["../evil-1", "ABCDEF0123456789abcdef0123456789-10",
                    "0123456789abcdef0123456789abcdef-", "0123456789abcdef0123456789abcdef-999999999",
                    "0123456789abcdef0123456789abcdef-1x", "", "x"] {
            assert!(!valid_blob_name(bad), "{bad}");
        }
    }
    #[test]
    fn externalized_png_round_trip_and_header_compat() {
        let big = vec![9u8; BLOB_MIN + 5];
        let cards = vec![
            Card::new(vec![Part::Png(big.clone())]),
            Card::new(vec![Part::Png(vec![1, 2, 3])]),
            Card::new(vec![Part::Text("نص".into())]),
        ];
        // Nothing externalized: old EDR3 header, bytes inline.
        let plain = encode(&cards);
        assert_eq!(&plain[..4], b"EDR3");
        assert_eq!(decode(&plain).unwrap()[0].parts, cards[0].parts);
        // Large payload claimed: EDR4, reference only, file shrinks.
        let ext = encode_ext(&cards, &|b| (b.len() >= BLOB_MIN).then(|| blob_name(b)));
        assert_eq!(&ext[..4], b"EDR4");
        assert!(ext.len() < BLOB_MIN / 2, "ext {} bytes", ext.len());
        let back = decode(&ext).unwrap();
        assert_eq!(back[0].parts, vec![Part::PngRef(blob_name(&big))]);
        assert_eq!(back[0].kind(), 3);
        assert_eq!(back[1].parts, cards[1].parts);
        // A reference re-encodes as a reference even with no claim.
        let again = encode(&back);
        assert_eq!(&again[..4], b"EDR4");
        assert_eq!(decode(&again).unwrap()[0].parts, back[0].parts);
        // Small-only history never leaves EDR3.
        let small = encode_ext(&cards[1..], &|b| (b.len() >= BLOB_MIN).then(|| blob_name(b)));
        assert_eq!(&small[..4], b"EDR3");
    }
    #[test]
    fn crafted_blob_reference_is_rejected() {
        let mut c = Card::new(vec![Part::PngRef("../../evil-10".into())]);
        c.note = "x".into();
        let good = Card::new(vec![Part::Text("ok".into())]);
        let b = encode(&[good, c]);
        let (v, complete) = decode_partial(&b);
        assert!(!complete);
        assert_eq!(v.len(), 1);
    }
    #[test]
    fn card_id_survives_pin_and_note_but_not_content() {
        let mut c = Card::new(vec![Part::Png(vec![1u8; 5000])]);
        let id = card_id(&c);
        c.pin = true;
        c.note = "ملاحظة".into();
        c.name = "اسم".into();
        assert_eq!(card_id(&c), id);
        let mut d = c.clone();
        d.parts = vec![Part::Png(vec![2u8; 5000])];
        d.refresh_derived();
        assert_ne!(card_id(&d), id);
    }
    #[test]
    fn derived_cache_matches_card_text() {
        let big = "fn main() {\n".to_string() + &"    println!(\"x\");\n".repeat(200) + "}";
        let c = Card::new(vec![Part::Text(big.clone())]);
        assert_eq!(c.text_chars, big.chars().count());
        assert_eq!(c.preview.chars().count(), 400);
        assert_eq!(c.code_lang, Some("Rust"));
        assert_eq!(c.label_ref(), c.label());
        // Same content, same signature; different content, different.
        assert_eq!(Card::new(vec![Part::Text(big.clone())]).sig, c.sig);
        assert_ne!(Card::new(vec![Part::Text(big + " ")]).sig, c.sig);
        // Html-only card: preview/label come from the stripped text.
        let h = Card::new(vec![Part::Html("<p>أهلا <b>بالعالم</b></p>".into())]);
        assert_eq!(h.preview, "أهلا بالعالم");
        assert_eq!(h.label_ref(), "أهلا بالعالم");
        // plain() re-derives for the filtered parts, keeps the title.
        let rich = Card::new(vec![
            Part::Text("https://example.org/a".into()),
            Part::Html("<a href=\"https://example.org/a\">عنوان</a>".into()),
        ]);
        let plain = rich.plain();
        assert_ne!(plain.sig, rich.sig);
        assert_eq!(plain.title, rich.title);
        assert_eq!(plain.preview, "https://example.org/a");
        // Image file name set after capture overlays the cached label.
        let mut img = Card::new(vec![Part::Png(vec![0u8; 2048])]);
        assert!(img.label_ref().ends_with("KB"));
        img.img_name = "cat photo.png".into();
        assert_eq!(img.label_ref(), "cat photo.png");
    }

}
