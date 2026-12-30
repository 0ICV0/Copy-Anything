//! OLE drop target: dragging text, links, web images or files from
//! another app onto the edge bar / shelf. The closed bar is a thin
//! window region, so DragEnter is what opens the shelf mid-drag;
//! DragLeave closes it again when the drag leaves without dropping.
//! Extraction mirrors clipboard capture (io::read): files win, then
//! virtual files (browser image / Outlook attachment), then an image
//! when the payload means the image, then text/HTML/link.
//! Callbacks only post messages to the shelf window, so the App
//! RefCell is never borrowed re-entrantly (our own SHDoDragDrop pumps
//! messages on this same thread). No polling anywhere: DragOver
//! reuses the accept decision cached at DragEnter.
use crate::{io, model::*, win::*};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
};

pub const DROP_ENTER: u32 = 0x8004;
pub const DROP_LEAVE: u32 = 0x8005;
pub const DROP_DATA: u32 = 0x8006;
pub const DROP_OVER: u32 = 0x8007;

const TYMED_HGLOBAL: u32 = 1;
const TYMED_ISTREAM: u32 = 4;
const DROPEFFECT_NONE: u32 = 0;
const DROPEFFECT_COPY: u32 = 1;
const E_NOINTERFACE: i32 = -2147467262; // 0x80004002

#[link(name = "ole32")]
extern "system" {
    fn RegisterDragDrop(h: H, target: H) -> i32;
    fn RevokeDragDrop(h: H) -> i32;
    fn ReleaseStgMedium(m: &mut Medium);
}

/// True while this app is the drag source (io::drag). Dropping our own
/// staged files back onto the shelf must not insert duplicates, so the
/// target refuses its own drag entirely.
static SELF_DRAG: AtomicBool = AtomicBool::new(false);
pub fn set_self_drag(on: bool) {
    SELF_DRAG.store(on, Ordering::Relaxed);
}

#[repr(C)]
struct Vtbl {
    query_interface: unsafe extern "system" fn(H, *const [u8; 16], *mut H) -> i32,
    add_ref: unsafe extern "system" fn(H) -> u32,
    release: unsafe extern "system" fn(H) -> u32,
    drag_enter: unsafe extern "system" fn(H, H, u32, i64, *mut u32) -> i32,
    drag_over: unsafe extern "system" fn(H, u32, i64, *mut u32) -> i32,
    drag_leave: unsafe extern "system" fn(H) -> i32,
    drop: unsafe extern "system" fn(H, H, u32, i64, *mut u32) -> i32,
}
#[repr(C)]
struct Target {
    vtbl: *const Vtbl,
    refs: AtomicU32,
    hwnd: H,
    /// Transfers dir: virtual non-image files land here as real files.
    dir: PathBuf,
    accepted: AtomicBool,
    entered: AtomicBool,
}
static VTBL: Vtbl = Vtbl {
    query_interface,
    add_ref,
    release,
    drag_enter,
    drag_over,
    drag_leave,
    drop: drop_cb,
};

/// Register the drop target on the shelf window. Returns the target
/// pointer (release it via `unregister`) or 0 when OLE refused, in
/// which case the caller falls back to WM_DROPFILES.
pub unsafe fn register(hwnd: H, dir: PathBuf) -> H {
    let target = Box::into_raw(Box::new(Target {
        vtbl: &VTBL,
        refs: AtomicU32::new(1),
        hwnd,
        dir,
        accepted: AtomicBool::new(false),
        entered: AtomicBool::new(false),
    })) as H;
    if RegisterDragDrop(hwnd, target) < 0 {
        release(target);
        return 0;
    }
    target
}
pub unsafe fn unregister(hwnd: H, target: H) {
    if target != 0 {
        RevokeDragDrop(hwnd);
        release(target);
    }
}

unsafe extern "system" fn query_interface(this: H, iid: *const [u8; 16], out: *mut H) -> i32 {
    // IID_IUnknown and IID_IDropTarget, in memory byte order.
    const UNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];
    const DROP_TARGET: [u8; 16] = [0x22, 1, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];
    if iid.is_null() || out.is_null() {
        return E_NOINTERFACE;
    }
    if *iid == UNKNOWN || *iid == DROP_TARGET {
        *out = this;
        add_ref(this);
        0
    } else {
        *out = 0;
        E_NOINTERFACE
    }
}
unsafe extern "system" fn add_ref(this: H) -> u32 {
    (*(this as *const Target)).refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn release(this: H) -> u32 {
    let refs = (*(this as *const Target)).refs.fetch_sub(1, Ordering::Relaxed) - 1;
    if refs == 0 {
        drop(Box::from_raw(this as *mut Target));
    }
    refs
}
unsafe fn set_effect(effect: *mut u32, accepted: bool) {
    if !effect.is_null() {
        // Copy only, never move: the source must not delete its data.
        *effect = if accepted { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
    }
}
unsafe extern "system" fn drag_enter(
    this: H,
    data: H,
    _keys: u32,
    _pt: i64,
    effect: *mut u32,
) -> i32 {
    let t = &*(this as *const Target);
    let accepted = !SELF_DRAG.load(Ordering::Relaxed) && data != 0 && acceptable(data);
    t.accepted.store(accepted, Ordering::Relaxed);
    if accepted && !t.entered.swap(true, Ordering::Relaxed) {
        PostMessageW(t.hwnd, DROP_ENTER, _pt as H, 0);
    }
    set_effect(effect, accepted);
    0
}
unsafe extern "system" fn drag_over(this: H, _keys: u32, _pt: i64, effect: *mut u32) -> i32 {
    // Cached decision from DragEnter: no format queries per mouse
    // move. The point still rides along so the shelf can light the
    // drop zone / target card under the cursor.
    let t = &*(this as *const Target);
    if t.accepted.load(Ordering::Relaxed) {
        PostMessageW(t.hwnd, DROP_OVER, _pt as H, 0);
    }
    set_effect(effect, t.accepted.load(Ordering::Relaxed));
    0
}
unsafe extern "system" fn drag_leave(this: H) -> i32 {
    let t = &*(this as *const Target);
    t.accepted.store(false, Ordering::Relaxed);
    if t.entered.swap(false, Ordering::Relaxed) {
        PostMessageW(t.hwnd, DROP_LEAVE, 0, 0);
    }
    0
}
unsafe extern "system" fn drop_cb(this: H, data: H, _keys: u32, _pt: i64, effect: *mut u32) -> i32 {
    let t = &*(this as *const Target);
    t.accepted.store(false, Ordering::Relaxed);
    t.entered.store(false, Ordering::Relaxed);
    if SELF_DRAG.load(Ordering::Relaxed) || data == 0 {
        set_effect(effect, false);
        return 0;
    }
    // The data object is only valid during this call: extract now,
    // hand the finished cards to the window by message.
    let cards = extract(data, &t.dir);
    if cards.is_empty() {
        PostMessageW(t.hwnd, DROP_LEAVE, 0, 0);
        set_effect(effect, false);
        return 0;
    }
    let ptr = Box::into_raw(Box::new(cards)) as H;
    if PostMessageW(t.hwnd, DROP_DATA, ptr, _pt as H) == 0 {
        drop(Box::from_raw(ptr as *mut Vec<Card>));
        set_effect(effect, false);
    } else {
        set_effect(effect, true);
    }
    0
}

// ── IDataObject access ──────────────────────────────────────────────
unsafe fn query(data: H, format: u32, tymed: u32) -> bool {
    if format == 0 {
        return false;
    }
    let f: extern "system" fn(H, &Format) -> i32 = std::mem::transmute(method(data, 5));
    f(data, &Format(format as u16, 0, 1, -1, tymed)) >= 0
}
unsafe fn get(data: H, format: u32, tymed: u32, lindex: i32) -> Option<Medium> {
    if format == 0 {
        return None;
    }
    let f: extern "system" fn(H, &Format, &mut Medium) -> i32 =
        std::mem::transmute(method(data, 3));
    let mut m = Medium(0, 0, 0);
    if f(data, &Format(format as u16, 0, 1, lindex, tymed), &mut m) < 0 {
        return None;
    }
    Some(m)
}
unsafe fn get_bytes(data: H, format: u32, tymed: u32, lindex: i32) -> Option<Vec<u8>> {
    let mut m = get(data, format, tymed, lindex)?;
    let out = match m.0 {
        TYMED_HGLOBAL => bytes(m.1),
        TYMED_ISTREAM => read_stream(m.1),
        _ => None,
    };
    ReleaseStgMedium(&mut m);
    out
}
unsafe fn read_stream(s: H) -> Option<Vec<u8>> {
    if s == 0 {
        return None;
    }
    let read: extern "system" fn(H, *mut u8, u32, *mut u32) -> i32 =
        std::mem::transmute(method(s, 3));
    let mut out = Vec::new();
    let mut buf = [0u8; 65536];
    loop {
        let mut n = 0u32;
        let hr = read(s, buf.as_mut_ptr(), buf.len() as u32, &mut n);
        if n > 0 {
            out.extend_from_slice(&buf[..n as usize]);
            if out.len() > 64_000_000 {
                return None;
            }
        }
        // S_OK with a full buffer may have more; S_FALSE / short read ends.
        if hr != 0 || (n as usize) < buf.len() {
            break;
        }
    }
    Some(out)
}
fn utf16_text(b: &[u8]) -> String {
    ws(&b
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect::<Vec<_>>())
}
unsafe fn get_text(data: H, format: u32) -> Option<String> {
    let b = get_bytes(data, format, TYMED_HGLOBAL, -1)?;
    if b.len() > 4_000_000 {
        return None;
    }
    Some(utf16_text(&b))
}

/// Formats we can turn into a card, cheapest check first.
unsafe fn acceptable(data: H) -> bool {
    query(data, 15, TYMED_HGLOBAL) // CF_HDROP
        || query(data, 13, TYMED_HGLOBAL) // CF_UNICODETEXT
        || query(data, io::fmt("FileGroupDescriptorW"), TYMED_HGLOBAL)
        || query(data, io::fmt("UniformResourceLocatorW"), TYMED_HGLOBAL)
        || query(data, io::fmt("UniformResourceLocator"), TYMED_HGLOBAL)
        || query(data, io::fmt("PNG"), TYMED_HGLOBAL)
        || query(data, 8, TYMED_HGLOBAL) // CF_DIB
        || query(data, 17, TYMED_HGLOBAL) // CF_DIBV5
        || query(data, io::fmt("JFIF"), TYMED_HGLOBAL)
        || query(data, io::fmt("image/png"), TYMED_HGLOBAL)
        || query(data, io::fmt("image/jpeg"), TYMED_HGLOBAL)
        || query(data, io::fmt("HTML Format"), TYMED_HGLOBAL)
        || query(data, io::fmt("text/uri-list"), TYMED_HGLOBAL)
        || query(data, io::fmt("text/html"), TYMED_HGLOBAL)
}

unsafe fn extract(data: H, dir: &Path) -> Vec<Card> {
    // 1. Real files (Explorer).
    if let Some(mut m) = get(data, 15, TYMED_HGLOBAL, -1) {
        let parts = if m.0 == TYMED_HGLOBAL { io::files(m.1) } else { vec![] };
        ReleaseStgMedium(&mut m);
        if !parts.is_empty() {
            return chunk_cards(parts);
        }
    }
    // Text side first: it decides whether virtual files / an image
    // mean the payload or are just companions of rich text.
    let text = get_text(data, 13).unwrap_or_default();
    let html = get_bytes(data, io::fmt("HTML Format"), TYMED_HGLOBAL, -1)
        .and_then(|b| crate::rich::cf_html_fragment(&b))
        .or_else(|| {
            get_bytes(data, io::fmt("text/html"), TYMED_HGLOBAL, -1)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
        });
    let url = get_text(data, io::fmt("UniformResourceLocatorW"))
        .or_else(|| {
            get_bytes(data, io::fmt("UniformResourceLocator"), TYMED_HGLOBAL, -1)
                .map(|b| String::from_utf8_lossy(&b).trim_end_matches('\0').to_string())
        })
        .map(|u| u.trim().to_string())
        .filter(|u| is_web_link(u));
    // 2. Virtual files (browser image, Outlook attachment). A lone
    // .txt/.html/.url descriptor beside real text is the text in a
    // file costume; the text card below is the better capture.
    let names = get_bytes(data, io::fmt("FileGroupDescriptorW"), TYMED_HGLOBAL, -1)
        .map(|b| descriptor_names(&b))
        .unwrap_or_default();
    if !names.is_empty() && !text_costume(&names, &text) {
        let cards = virtual_cards(data, &names, dir);
        if !cards.is_empty() {
            return cards;
        }
    }
    // 3. Image, when the payload means the image (same intent rule as
    // clipboard capture: bare URL / lone <img> / no text).
    let probe = if text.trim().is_empty() {
        url.as_deref().unwrap_or("")
    } else {
        &text
    };
    let image = image_card(data, probe, html.as_deref().unwrap_or(""));
    if image.is_some()
        && crate::rich::screenshot_intent(true, probe, html.as_deref().unwrap_or(""))
    {
        return vec![image.unwrap()];
    }
    // 4. text/uri-list (Firefox, VS Code, Linux-born apps).
    if text.trim().is_empty() && url.is_none() {
        if let Some(b) = get_bytes(data, io::fmt("text/uri-list"), TYMED_HGLOBAL, -1) {
            let parts = parse_uri_list(&String::from_utf8_lossy(&b));
            if !parts.is_empty() {
                return chunk_cards(parts);
            }
        }
    }
    // 5. Text / link / HTML.
    if let Some(card) = text_card(&text, html.as_deref(), url.as_deref()) {
        return vec![card];
    }
    // 6. Image with no usable text side, then a bare <img>/<a> target.
    if let Some(card) = image {
        return vec![card];
    }
    if let Some(h) = html.as_deref() {
        if let Some(link) = html_link(h) {
            return vec![Card::new(vec![Part::Text(link)])];
        }
    }
    vec![]
}

fn chunk_cards(parts: Vec<Part>) -> Vec<Card> {
    // Same grouping as a WM_DROPFILES drop: cards of up to 10 parts,
    // inserted in reverse so the first chunk ends up on top.
    parts
        .chunks(10)
        .rev()
        .map(|slice| Card::new(slice.to_vec()))
        .collect()
}

unsafe fn image_card(data: H, text: &str, html: &str) -> Option<Card> {
    let mut found: Option<Vec<u8>> = None;
    if let Some(b) = get_bytes(data, io::fmt("PNG"), TYMED_HGLOBAL, -1) {
        if b.starts_with(b"\x89PNG\r\n\x1a\n")
            && dim(&b, 16) as u64 * dim(&b, 20) as u64 <= 40_000_000
            && dim(&b, 16) > 0
        {
            found = Some(b);
        }
    }
    if found.is_none() {
        for format in [8u32, 17] {
            // CF_DIB, CF_DIBV5
            if let Some(b) = get_bytes(data, format, TYMED_HGLOBAL, -1).and_then(|b| png(&b)) {
                found = Some(b);
                break;
            }
        }
    }
    if found.is_none() {
        // Registered encoded-image formats (browser/Office drags).
        for name in ["JFIF", "JPEG", "GIF", "BMP", "image/png", "image/jpeg", "image/gif"] {
            if let Some(b) =
                get_bytes(data, io::fmt(name), TYMED_HGLOBAL, -1).and_then(|b| io::image_to_png(&b))
            {
                found = Some(b);
                break;
            }
        }
    }
    found.map(|b| {
        let mut card = Card::new(vec![Part::Png(b)]);
        card.img_source = image_source(text, html, false, false);
        card.img_name = image_file_name(text, html).unwrap_or_default();
        card.refresh_meta();
        card
    })
}

unsafe fn virtual_cards(data: H, names: &[String], dir: &Path) -> Vec<Card> {
    let contents = io::fmt("FileContents");
    let mut parts = Vec::new();
    let mut img_name = String::new();
    for (i, name) in names.iter().take(100).enumerate() {
        let Some(b) = get_bytes(
            data,
            contents,
            TYMED_ISTREAM | TYMED_HGLOBAL,
            i as i32,
        ) else {
            continue;
        };
        if b.is_empty() || b.len() > 64_000_000 {
            continue;
        }
        if io::is_image_path(name) {
            if let Some(p) = io::image_to_png(&b) {
                // Descriptor name is the original file name; a stack
                // of virtual images keeps the first name/source.
                if img_name.is_empty() {
                    img_name = name.rsplit(['\\', '/']).next().unwrap_or(name).to_string();
                }
                parts.push(Part::Png(p));
                continue;
            }
        }
        // Not an image (or undecodable): keep the real file so the
        // card can paste/reveal it like an Explorer drop.
        if let Some(path) = save_virtual(dir, name, &b) {
            parts.push(Part::File(path));
        }
    }
    let mut cards = chunk_cards(parts);
    if !img_name.is_empty() {
        for card in &mut cards {
            if card.parts.iter().any(|p| matches!(p, Part::Png(_))) {
                card.img_source = 2;
                if card.img_name.is_empty() {
                    card.img_name = img_name.clone();
        card.refresh_meta();
                }
            }
        }
    }
    cards
}

fn save_virtual(dir: &Path, name: &str, b: &[u8]) -> Option<String> {
    let _ = fs::create_dir_all(dir);
    let clean = sanitize_filename(name);
    let (stem, ext) = match clean.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (clean.clone(), String::new()),
    };
    for n in 0..1000 {
        let file = if n == 0 {
            clean.clone()
        } else {
            format!("{stem} ({n}){ext}")
        };
        let path = dir.join(&file);
        if !path.exists() && fs::write(&path, b).is_ok() {
            return Some(path.to_string_lossy().into_owned());
        }
    }
    None
}

/// Text/link card from the drop's text side, mirroring clipboard
/// capture: link title from the HTML anchor, HTML kept only when it
/// adds formatting, URL format wins over a non-URL text side (the
/// text is then the page title).
pub fn text_card(text: &str, html: Option<&str>, url: Option<&str>) -> Option<Card> {
    let text = crate::rich::normalize_text(text);
    if let Some(url) = url {
        if text.is_empty() || text == url {
            let mut parts = vec![Part::Text(url.to_string())];
            if let Some(title) = html.and_then(|h| crate::rich::link_title(h, url)) {
                parts.push(Part::Html(crate::rich::anchor_html(url, &title)));
            }
            return Some(Card::new(parts));
        }
        if !is_web_link(&text) {
            // Dragged link: text side is the title, URL format the href.
            return Some(Card::new(vec![
                Part::Text(url.to_string()),
                Part::Html(crate::rich::anchor_html(url, text.trim())),
            ]));
        }
    }
    if !text.trim().is_empty() {
        let mut parts = vec![Part::Text(text.clone())];
        let title = if is_web_link(&text) {
            html.and_then(|h| crate::rich::link_title(h, &text))
        } else {
            None
        };
        if let Some(h) = html.filter(|h| crate::rich::keep_html(h, &text)) {
            parts.push(Part::Html(h.to_string()));
        } else if let Some(title) = title {
            parts.push(Part::Html(crate::rich::anchor_html(&text, &title)));
        }
        return Some(Card::new(parts));
    }
    if let Some(h) = html {
        let t = crate::rich::html_to_text(h);
        if !t.trim().is_empty() && crate::rich::keep_html(h, &t) {
            return Some(Card::new(vec![Part::Text(t), Part::Html(h.to_string())]));
        }
    }
    None
}

// ── Pure parsing helpers (unit-tested) ──────────────────────────────
/// FILEGROUPDESCRIPTORW: u32 count, then 592-byte FILEDESCRIPTORW
/// records with cFileName (260 UTF-16) at offset 72.
pub fn descriptor_names(b: &[u8]) -> Vec<String> {
    if b.len() < 4 {
        return vec![];
    }
    let count = u32::from_le_bytes(b[..4].try_into().unwrap()) as usize;
    let mut out = Vec::new();
    for i in 0..count.min(1000) {
        let at = 4 + i * 592 + 72;
        let Some(raw) = b.get(at..at + 520) else { break };
        let units: Vec<u16> = raw
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let name = ws(&units);
        if !name.trim().is_empty() {
            out.push(name);
        }
    }
    out
}
fn text_costume(names: &[String], text: &str) -> bool {
    !text.trim().is_empty()
        && names.iter().all(|n| {
            let lower = n.to_ascii_lowercase();
            [".txt", ".html", ".htm", ".url", ".webloc"]
                .iter()
                .any(|e| lower.ends_with(e))
        })
}
pub fn sanitize_filename(name: &str) -> String {
    let base = name.rsplit(['\\', '/']).next().unwrap_or(name);
    let mut out: String = base
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    out = out.trim().trim_end_matches(['.', ' ']).to_string();
    if out.is_empty() {
        out = "dropped-file".into();
    }
    // Keep the name comfortably below MAX_PATH with room for " (n)".
    if out.chars().count() > 120 {
        let ext = out
            .rsplit_once('.')
            .filter(|(s, _)| !s.is_empty())
            .map(|(_, e)| format!(".{e}"))
            .unwrap_or_default();
        let keep = 120 - ext.chars().count();
        out = out.chars().take(keep).collect::<String>() + &ext;
    }
    out
}
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
/// text/uri-list: one URI per line, '#' comments. file:// becomes a
/// file part, http(s) a link part, anything else is dropped.
pub fn parse_uri_list(raw: &str) -> Vec<Part> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("file://") {
            let decoded = percent_decode(rest);
            let path = if let Some(local) = decoded.strip_prefix('/') {
                // file:///C:/x -> C:\x (a leading slash before a drive)
                if local.len() > 2 && local.as_bytes()[1] == b':' {
                    local.replace('/', "\\")
                } else {
                    decoded.replace('/', "\\")
                }
            } else {
                // file://host/share -> \\host\share
                format!("\\\\{}", decoded.replace('/', "\\"))
            };
            out.push(Part::File(path));
        } else if is_web_link(line) {
            out.push(Part::Text(line.to_string()));
        }
    }
    out
}
/// First <img src> or <a href> web target in an HTML fragment, for a
/// drop that carries markup but no pixels and no text.
pub fn html_link(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    for (tag, attr) in [("<img", "src"), ("<a", "href")] {
        let mut at = 0;
        while let Some(rel) = lower[at..].find(tag) {
            let start = at + rel;
            let Some(gt) = lower[start..].find('>') else { break };
            let chunk = &html[start..start + gt];
            let chunk_lower = &lower[start..start + gt];
            if let Some(i) = chunk_lower.find(attr) {
                let rest = chunk[i + attr.len()..].trim_start();
                if let Some(rest) = rest.strip_prefix('=') {
                    let rest = rest.trim_start();
                    let value = match rest.chars().next() {
                        Some(q @ ('"' | '\'')) => rest[1..].split(q).next().unwrap_or(""),
                        _ => rest.split(|c: char| c.is_whitespace()).next().unwrap_or(""),
                    };
                    let value = value.replace("&amp;", "&");
                    if is_web_link(value.trim()) {
                        return Some(value.trim().to_string());
                    }
                }
            }
            at = start + gt + 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn descriptor_and_filename_parsing() {
        let mut b = 2u32.to_le_bytes().to_vec();
        for name in ["photo 1.jpg", "تقرير.pdf"] {
            let mut rec = vec![0u8; 592];
            for (i, u) in name.encode_utf16().enumerate() {
                rec[72 + i * 2..74 + i * 2].copy_from_slice(&u.to_le_bytes());
            }
            b.extend(rec);
        }
        assert_eq!(descriptor_names(&b), ["photo 1.jpg", "تقرير.pdf"]);
        assert!(descriptor_names(&[1, 0]).is_empty());
        assert_eq!(sanitize_filename("..\\evil:name?.png"), "evil_name_.png");
        assert_eq!(sanitize_filename(""), "dropped-file");
        assert_eq!(sanitize_filename("a/b/c.txt"), "c.txt");
    }
    #[test]
    fn uri_list_becomes_file_and_link_parts() {
        let parts = parse_uri_list(
            "# comment\r\nfile:///C:/Users/x/My%20Photo.jpg\r\nfile://nas/share/a.txt\nhttps://example.org/x\nftp://nope\n",
        );
        assert_eq!(
            parts,
            [
                Part::File("C:\\Users\\x\\My Photo.jpg".into()),
                Part::File("\\\\nas\\share\\a.txt".into()),
                Part::Text("https://example.org/x".into()),
            ]
        );
    }
    #[test]
    fn text_card_link_title_and_costume_rules() {
        // Dragged link: URL format + title as the text side.
        let c = text_card("عنوان الصفحة", None, Some("https://example.org/a")).unwrap();
        assert_eq!(c.parts[0], Part::Text("https://example.org/a".into()));
        assert_eq!(c.link_title(), Some("عنوان الصفحة"));
        // Bare URL with an HTML anchor keeps the page title.
        let c = text_card(
            "https://example.org/a",
            Some("<a href=\"https://example.org/a\">Page Title</a>"),
            None,
        )
        .unwrap();
        assert_eq!(c.link_title(), Some("Page Title"));
        // Plain text stays plain; empty payload is no card.
        assert_eq!(
            text_card("hello", None, None).unwrap().parts,
            [Part::Text("hello".into())]
        );
        assert!(text_card("  ", None, None).is_none());
        assert!(text_costume(&["note.txt".into()], "real text"));
        assert!(!text_costume(&["photo.jpg".into()], "https://x.org/p.jpg"));
        assert!(!text_costume(&["note.txt".into()], ""));
    }
    #[test]
    fn ole_extract_from_real_data_objects() {
        unsafe {
            OleInitialize(0);
            let dir = std::env::temp_dir();
            // Files: the same data object shape Explorer hands over.
            let paths = vec!["C:\\pics\\a.jpg".to_string(), "C:\\docs\\b.pdf".to_string()];
            let o = io::object(&paths);
            assert_ne!(o, 0);
            assert!(acceptable(o));
            let cards = extract(o, &dir);
            assert_eq!(cards.len(), 1);
            assert_eq!(
                cards[0].parts,
                [Part::File(paths[0].clone()), Part::File(paths[1].clone())]
            );
            release(o);
            // Dragged link: URL format + title as the text side.
            let mut o = 0;
            assert!(
                SHCreateDataObject(0, 0, 0, 0, &0x46000000000000c0000000000000010e, &mut o) >= 0
            );
            let set: extern "system" fn(H, &Format, &Medium, i32) -> i32 =
                std::mem::transmute(method(o, 7));
            let put = |format: u32, text: &str| {
                let b: Vec<u8> = w(text).into_iter().flat_map(u16::to_le_bytes).collect();
                let g = global(&b);
                assert!(set(o, &Format(format as u16, 0, 1, -1, 1), &Medium(1, g, 0), 1) >= 0);
            };
            put(io::fmt("UniformResourceLocatorW"), "https://example.org/story");
            put(13, "عنوان القصة");
            assert!(acceptable(o));
            let cards = extract(o, &dir);
            assert_eq!(cards.len(), 1);
            assert_eq!(cards[0].parts[0], Part::Text("https://example.org/story".into()));
            assert_eq!(cards[0].link_title(), Some("عنوان القصة"));
            release(o);
            // Plain text only.
            let mut o = 0;
            assert!(
                SHCreateDataObject(0, 0, 0, 0, &0x46000000000000c0000000000000010e, &mut o) >= 0
            );
            let set: extern "system" fn(H, &Format, &Medium, i32) -> i32 =
                std::mem::transmute(method(o, 7));
            let b: Vec<u8> = w("نص مسحوب").into_iter().flat_map(u16::to_le_bytes).collect();
            let g = global(&b);
            assert!(set(o, &Format(13, 0, 1, -1, 1), &Medium(1, g, 0), 1) >= 0);
            let cards = extract(o, &dir);
            assert_eq!(cards[0].parts, [Part::Text("نص مسحوب".into())]);
            release(o);
            // COM identity: IDropTarget + IUnknown yes, anything else no.
            let target = Box::into_raw(Box::new(Target {
                vtbl: &VTBL,
                refs: AtomicU32::new(1),
                hwnd: 0,
                dir: dir.clone(),
                accepted: AtomicBool::new(false),
                entered: AtomicBool::new(false),
            })) as H;
            let mut out = 0;
            let iid: [u8; 16] = [0x22, 1, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];
            assert_eq!(query_interface(target, &iid, &mut out), 0);
            assert_eq!(out, target);
            assert_eq!(release(target), 1);
            let bogus = [7u8; 16];
            assert_eq!(query_interface(target, &bogus, &mut out), E_NOINTERFACE);
            assert_eq!(out, 0);
            assert_eq!(release(target), 0);
            OleUninitialize();
        }
    }
    #[test]
    fn html_link_finds_img_then_anchor() {
        assert_eq!(
            html_link("<img src=\"https://cdn.example.org/a.png?w=1&amp;h=2\">").as_deref(),
            Some("https://cdn.example.org/a.png?w=1&h=2")
        );
        assert_eq!(
            html_link("<a href='https://example.org/x'>x</a>").as_deref(),
            Some("https://example.org/x")
        );
        assert_eq!(html_link("<p>no links</p>"), None);
    }
}
