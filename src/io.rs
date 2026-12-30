use crate::{model::*, win::*};
use std::{
    fs,
    mem::transmute,
    path::{Path, PathBuf},
};
pub unsafe fn crypt(b: &[u8], save: bool) -> Option<Vec<u8>> {
    let mut out = Blob(0, 0);
    let input = Blob(b.len().try_into().ok()?, b.as_ptr() as H);
    let f = if save {
        CryptProtectData
    } else {
        CryptUnprotectData
    };
    if f(&input, 0, 0, 0, 0, 1, &mut out) == 0 {
        return None;
    }
    let v = std::slice::from_raw_parts(out.1 as *const u8, out.0 as usize).to_vec();
    LocalFree(out.1);
    Some(v)
}
/// Sidecar blob directory for one history file: `history.bin` ->
/// `history.blobs/`, `pending.bin` -> `pending.blobs/`. Per-file
/// directories keep garbage collection safe: storing the pending
/// journal can never delete blobs the primary history references.
fn blob_dir(path: &Path) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = name.rsplit_once('.').map_or(name.as_str(), |(a, _)| a);
    path.with_file_name(format!("{stem}.blobs"))
}
/// Write `data` to `tmp`, fsync it, then atomically replace `path`
/// (MoveFileExW REPLACE_EXISTING | WRITE_THROUGH). A crash or power
/// loss therefore leaves either the whole old file or the whole new
/// one, never a torn mix; the rename itself is flushed to disk.
fn write_atomic(tmp: &Path, path: &Path, data: &[u8]) -> bool {
    use std::io::Write;
    let ok = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        let moved = unsafe {
            MoveFileExW(w(&tmp.to_string_lossy()).as_ptr(), w(&path.to_string_lossy()).as_ptr(), 9) != 0
        };
        if moved { Ok(()) } else { Err(std::io::Error::last_os_error()) }
    })()
    .is_ok();
    if !ok {
        let _ = fs::remove_file(tmp);
    }
    ok
}
/// Blob names referenced by a card list, including references whose
/// payload could not be read back (they must survive GC and re-save).
fn referenced_blobs(cards: &[Card]) -> std::collections::HashSet<String> {
    let mut keep = std::collections::HashSet::new();
    for c in cards {
        for part in &c.parts {
            match part {
                Part::Png(b) if b.len() >= BLOB_MIN => { keep.insert(blob_name(b)); }
                Part::PngRef(n) => { keep.insert(n.clone()); }
                _ => {}
            }
        }
    }
    keep
}
/// Delete blob files nothing references anymore. Only files matching
/// our own strict naming are touched, and only after `grace_secs`
/// so a blob written by a save that crashed before its history
/// rename (or a second instance mid-save) is never pulled away.
fn gc_blobs(dir: &Path, keep: &std::collections::HashSet<String>, grace_secs: u64) {
    let Ok(list) = fs::read_dir(dir) else { return };
    for entry in list.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(stem) = name.strip_suffix(".enc") else { continue };
        if !valid_blob_name(stem) || keep.contains(stem) {
            continue;
        }
        let old_enough = entry.metadata().and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|d| d.as_secs() >= grace_secs));
        if old_enough {
            let _ = fs::remove_file(entry.path());
        }
    }
}
pub fn store(path: &Path, cards: &[Card]) -> bool {
    // 1. Externalize large PNGs first: write each missing blob
    //    (DPAPI-encrypted like the history itself, fsynced, renamed)
    //    before the history file ever points at it. Identical images
    //    share one blob; unchanged images cost one existence check.
    let dir = blob_dir(path);
    let mut seen = std::collections::HashSet::new();
    for c in cards {
        for part in &c.parts {
            let Part::Png(b) = part else { continue };
            if b.len() < BLOB_MIN {
                continue;
            }
            let name = blob_name(b);
            if !seen.insert(name.clone()) {
                continue;
            }
            let blob = dir.join(format!("{name}.enc"));
            if blob.exists() {
                continue;
            }
            if fs::create_dir_all(&dir).is_err() {
                return false;
            }
            let Some(enc) = (unsafe { crypt(b, true) }) else { return false };
            let tmp = dir.join(format!("{name}.new"));
            if !write_atomic(&tmp, &blob, &enc) {
                return false;
            }
        }
    }
    // 2. History file: metadata + small payloads only, encrypted,
    //    fsynced before the atomic replace. Previous good file is
    //    kept as .bak (also fsynced) before replacing it.
    let plain = encode_ext(cards, &|b| (b.len() >= BLOB_MIN).then(|| blob_name(b)));
    let Some(v) = (unsafe { crypt(&plain, true) }) else {
        return false;
    };
    if let Ok(prev) = fs::read(path) {
        let bak = path.with_extension("bak");
        let _ = write_atomic(&path.with_extension("bak-new"), &bak, &prev);
    }
    if !write_atomic(&path.with_extension("new"), path, &v) {
        return false;
    }
    // 3. Collect orphans, keeping everything the new file or the
    //    .bak fallback still references. If the backup cannot be
    //    decoded, skip collection entirely rather than guess.
    if dir.exists() {
        let mut keep = referenced_blobs(cards);
        let bak = path.with_extension("bak");
        let bak_ok = match fs::read(&bak) {
            Ok(raw) => match unsafe { crypt(&raw, false) } {
                Some(plain) => {
                    let (old, _) = decode_partial(&plain);
                    keep.extend(referenced_blobs(&old));
                    true
                }
                None => false,
            },
            Err(_) => true,
        };
        if bak_ok {
            gc_blobs(&dir, &keep, 120);
        }
    }
    true
}
pub fn load(path: &Path) -> Option<Vec<Card>> {
    let dir = blob_dir(path);
    let read = |p: &Path| -> Option<Vec<Card>> {
        let v = fs::read(p).ok()?;
        let plain = unsafe { crypt(&v, false) }?;
        let (mut cards, complete) = decode_partial(&plain);
        // A salvaged prefix beats an empty history; a fully unreadable
        // file falls through to the backup.
        if !complete && cards.is_empty() {
            return None;
        }
        // Resolve externalized payloads. A missing/corrupt blob keeps
        // its PngRef placeholder: the card and its note/pin survive,
        // re-saving preserves the reference, and restoring the blob
        // file heals the card on the next load.
        for c in &mut cards {
            let mut resolved_any = false;
            for part in &mut c.parts {
                let Part::PngRef(name) = part else { continue };
                if !valid_blob_name(name) {
                    continue;
                }
                let resolved = fs::read(dir.join(format!("{name}.enc")))
                    .ok()
                    .and_then(|enc| unsafe { crypt(&enc, false) })
                    .filter(|b| blob_name(b) == *name);
                if let Some(b) = resolved {
                    *part = Part::Png(b);
                    resolved_any = true;
                }
            }
            // Parts changed under the cache (ref -> bytes): re-derive
            // so label/signature describe the resolved image.
            if resolved_any {
                c.refresh_derived();
            }
        }
        Some(cards)
    };
    match fs::read(path) {
        Ok(_) => read(path).or_else(|| read(&path.with_extension("bak"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            read(&path.with_extension("bak")).or(Some(vec![]))
        }
        _ => read(&path.with_extension("bak")),
    }
}
pub unsafe fn files(h: H) -> Vec<Part> {
    let mut v = vec![];
    for i in 0..DragQueryFileW(h, u32::MAX, std::ptr::null_mut(), 0).min(10000) {
        let mut s = vec![0; 32768];
        if DragQueryFileW(h, i, s.as_mut_ptr(), 32768) > 0 {
            v.push(Part::File(ws(&s)))
        }
    }
    v
}
pub unsafe fn fmt(s: &str) -> u32 {
    RegisterClipboardFormatW(w(s).as_ptr())
}
#[link(name = "user32")]
extern "system" {
    fn EnumClipboardFormats(f: u32) -> u32;
    fn GetClipboardFormatNameW(f: u32, name: *mut u16, n: i32) -> i32;
}
/// Lowercased names of the registered formats currently advertised
/// (upstream clipboard.availableFormats()). One enumeration per
/// capture; used for privacy names, screenshot-source detection and
/// virtual-file companions, all matched case-insensitively because
/// the registering app chooses the casing.
unsafe fn format_names() -> Vec<String> {
    let mut out = Vec::new();
    let mut f = EnumClipboardFormats(0);
    while f != 0 && out.len() < 256 {
        if f >= 0xc000 {
            let mut buf = [0u16; 128];
            if GetClipboardFormatNameW(f, buf.as_mut_ptr(), 128) > 0 {
                out.push(ws(&buf).to_ascii_lowercase());
            }
        }
        f = EnumClipboardFormats(f);
    }
    out
}
unsafe fn read(eligible: &mut bool) -> Option<Card> {
    let allow = fmt("CanIncludeInClipboardHistory");
    let flag = if IsClipboardFormatAvailable(allow) != 0 {
        let b = bytes(GetClipboardData(allow))?;
        Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?))
    } else {
        None
    };
    let names = format_names();
    // Upstream IGNORED_FORMATS: password managers / transient tools
    // mark content "do not record" under any of these names.
    let ignored = names.iter().any(|n| {
        matches!(
            n.as_str(),
            "clipboardviewerignore"
                | "clipboard viewer ignore"
                | "excludeclipboardcontentfrommonitorprocessing"
                | "keepassclipformat"
                | "com.bitwarden.concealed"
                | "com.agilebits.onepassword"
        )
    });
    // CanUploadToCloudClipboard = 0 also means do not record.
    let cloud = fmt("CanUploadToCloudClipboard");
    let cloud_flag = if IsClipboardFormatAvailable(cloud) != 0 {
        bytes(GetClipboardData(cloud))
            .and_then(|b| b.get(..4).map(|x| u32::from_le_bytes(x.try_into().unwrap())))
    } else {
        None
    };
    if private(false, ignored, flag) || cloud_flag == Some(0) {
        return None;
    }
    let utf8_formats = ["UTF8_STRING", "text/plain;charset=utf-8", "text/plain; charset=utf-8"].map(|name| fmt(name));
    *eligible=[13,15,8,17,2,fmt("PNG"),fmt("HTML Format"),fmt("FileNameW")]
        .iter().chain(&utf8_formats).any(|&f|f!=0 && IsClipboardFormatAvailable(f)!=0);
    if IsClipboardFormatAvailable(15) != 0 {
        let v = files(GetClipboardData(15));
        if !v.is_empty() {
            return Some(Card::new(v));
        }
    }
    // FileNameW fallback (upstream readFileListAsync): some apps put
    // only the legacy single-path format; Explorer advertises it
    // before CF_HDROP is readable, and falling through would record
    // the preview bitmap as a screenshot card instead.
    let filenamew = fmt("FileNameW");
    if IsClipboardFormatAvailable(filenamew) != 0 {
        if let Some(b) = bytes(GetClipboardData(filenamew)) {
            let units: Vec<u16> = b
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let parts: Vec<Part> = units
                .split(|&u| u == 0)
                .map(|u| String::from_utf16_lossy(u).trim().to_string())
                .filter(|s| !s.is_empty())
                .take(100)
                .map(Part::File)
                .collect();
            if !parts.is_empty() {
                return Some(Card::new(parts));
            }
        }
        return None;
    }
    // Text/HTML are read before any bitmap: an Excel/Sheets copy also
    // carries a huge selection bitmap, and decoding it for a text card
    // stalls capture. The image side wins only on screenshot intent
    // (Snipping Tool, browser "Copy Image" — upstream formats.ts).
    let html = {
        let f = fmt("HTML Format");
        if f != 0 && IsClipboardFormatAvailable(f) != 0 {
            bytes(GetClipboardData(f))
                .and_then(|b| crate::rich::cf_html_fragment(&b))
        } else {
            None
        }
    };
    let unicode = if IsClipboardFormatAvailable(13) != 0 {
        let handle=GetClipboardData(13);
        if GlobalSize(handle)>4_000_000 {return None}
        bytes(handle)
    } else {None};
    let text = unicode.map(|b| {
        ws(&b
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect::<Vec<_>>())
    }).filter(|s|!s.is_empty()).unwrap_or_else(|| {
        utf8_formats.into_iter().find_map(|f| {
                if f == 0 || IsClipboardFormatAvailable(f) == 0 { return None; }
                let handle = GetClipboardData(f);
                if handle == 0 || GlobalSize(handle) > 4_000_000 { return None; }
                let raw = bytes(handle)?;
                let value = std::str::from_utf8(raw.split(|&b| b == 0).next()?).ok()?;
                let value = value.trim_start_matches('\u{feff}');
                (!value.is_empty()).then(|| value.to_owned())
            }).unwrap_or_default()
    });
    let png_fmt = fmt("PNG");
    // Registered image formats beyond PNG/DIB that real apps publish:
    // JFIF/JPEG (Office, browsers), GIF, BMP, and the MIME-named
    // variants. Decoded to PNG through GDI+ (image_to_png).
    let extra_fmts: Vec<u32> = ["JFIF", "JPEG", "GIF", "BMP", "image/png", "image/jpeg", "image/gif"]
        .iter()
        .map(|n| fmt(n))
        .filter(|&f| f != 0)
        .collect();
    let has_image = IsClipboardFormatAvailable(png_fmt) != 0
        || IsClipboardFormatAvailable(8) != 0
        || IsClipboardFormatAvailable(17) != 0
        || extra_fmts.iter().any(|&f| IsClipboardFormatAvailable(f) != 0);
    // Image metadata (upstream source + fileName): descriptor name
    // from a virtual-file companion wins, then file:// / image URL.
    let descriptor = fmt("FileGroupDescriptorW");
    let virtual_name = if IsClipboardFormatAvailable(descriptor) != 0 {
        bytes(GetClipboardData(descriptor))
            .map(|b| crate::drop::descriptor_names(&b))
            .and_then(|v| v.into_iter().next())
    } else {
        None
    };
    let screenshot_format = names.iter().any(|n| {
        n.contains("screenshot") || n.contains("snipping") || n.contains("screen clip") || n.contains("screenclip")
    });
    let virtual_file = virtual_name.is_some()
        || names.iter().any(|n| {
            n.contains("filegroupdescriptor") || n.contains("filecontents") || n.contains("shell idlist")
        });
    let html_ref = html.as_deref().unwrap_or("");
    let img_name = virtual_name
        .clone()
        .filter(|n| is_image_path(n))
        .or_else(|| image_file_name(&text, html_ref))
        .unwrap_or_default();
    let img_source = image_source(&text, html_ref, screenshot_format, virtual_file);
    let image = || -> Option<Card> {
        let mut found: Option<Vec<u8>> = None;
        if IsClipboardFormatAvailable(png_fmt) != 0 {
            if let Some(b) = bytes(GetClipboardData(png_fmt)) {
                if b.starts_with(b"\x89PNG\r\n\x1a\n")
                    && dim(&b, 16) > 0
                    && dim(&b, 16) as u64 * dim(&b, 20) as u64 <= 40000000
                {
                    found = Some(b);
                }
            }
        }
        if found.is_none() {
            // CF_DIB (8) and CF_DIBV5 (17): Paint/Office publish V5.
            for f in [8u32, 17] {
                if IsClipboardFormatAvailable(f) != 0 {
                    if let Some(b) = bytes(GetClipboardData(f)).and_then(|b| png(&b)) {
                        found = Some(b);
                        break;
                    }
                }
            }
        }
        if found.is_none() {
            for &f in &extra_fmts {
                if IsClipboardFormatAvailable(f) != 0 {
                    if let Some(b) = bytes(GetClipboardData(f)).and_then(|b| image_to_png(&b)) {
                        found = Some(b);
                        break;
                    }
                }
            }
        }
        found.map(|b| {
            let mut card = Card::new(vec![Part::Png(b)]);
            card.img_source = img_source;
            card.img_name = img_name.clone();
        card.refresh_meta();
            card
        })
    };
    if crate::rich::screenshot_intent(has_image, &text, html_ref)
        || (has_image && screenshot_format && crate::rich::screenshot_caption(&text, html_ref)) {
        if let Some(card) = image() {
            return Some(card);
        }
    }
    if !text.trim().is_empty() {
        let t = crate::rich::normalize_text(&text);
        let mut parts = vec![Part::Text(t.clone())];
        // A copied link carries its page title in the HTML anchor;
        // keep a minimal anchor when the full fragment is dropped
        // (too large / not worth keeping) so the title survives.
        let title = if is_web_link(&t) {
            html.as_deref().and_then(|h| crate::rich::link_title(h, &t))
        } else { None };
        if let Some(h) = html.filter(|h| crate::rich::keep_html(h, &t)) {
            parts.push(Part::Html(h));
        } else if let Some(title) = title {
            parts.push(Part::Html(crate::rich::anchor_html(&t, &title)));
        }
        return Some(Card::new(parts));
    }
    // HTML with no plain-text side: derive the text, keep formatting.
    if let Some(h) = html {
        let t = crate::rich::html_to_text(&h);
        if !t.trim().is_empty() {
            let keep = crate::rich::keep_html(&h, &t);
            let mut parts = vec![Part::Text(t)];
            if keep { parts.push(Part::Html(h)); }
            return Some(Card::new(parts));
        }
    }
    // No usable text: the image, if any, is the card.
    image()
}
pub unsafe fn capture(h: H) -> Result<(Option<Card>, bool), ()> {
    if OpenClipboard(h) == 0 {
        return Err(());
    }
    let mut eligible=false;
    let c = read(&mut eligible);
    CloseClipboard();
    Ok((c,eligible))
}
#[cfg(test)]
#[test]
#[ignore = "uses an isolated Windows clipboard"]
fn arabic_clipboard_capture_and_paste() {
    const CHILD: &str = "COPY_EVERYTHING_CLIPBOARD_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "io::arabic_clipboard_capture_and_paste", "--nocapture"])
            .env(CHILD, "1").status().unwrap();
        assert!(result.success());
        return;
    }
    #[link(name="user32")]
    extern "system" {
        fn CreateWindowStationW(name: W, flags: u32, access: u32, security: H) -> H;
        fn SetProcessWindowStation(station: H) -> i32;
        fn CreateDesktopW(name: W, device: W, mode: H, flags: u32, access: u32, security: H) -> H;
        fn SetThreadDesktop(desktop: H) -> i32;
        fn DestroyWindow(hwnd:H)->i32;
    }
    unsafe {
        // A station owns its own clipboard. Refuse to do any clipboard I/O
        // until the disposable child has switched both station and desktop.
        let name=w(&format!("CopyEverythingTest{}",std::process::id()));
        let station=CreateWindowStationW(name.as_ptr(),1,0xf037f,0);
        assert_ne!(station,0,"station creation: {}", GetLastError());
        assert_ne!(SetProcessWindowStation(station),0);
        let desktop=CreateDesktopW(w("Default").as_ptr(),std::ptr::null(),0,0,0xf01ff,0);
        assert_ne!(desktop,0);
        assert_ne!(SetThreadDesktop(desktop),0);
        let edit=CreateWindowExW(0,w("EDIT").as_ptr(),w("").as_ptr(),4,0,0,160,100,0,0,0,0);
        assert_ne!(edit,0);
        let sample="هذا النَّص ١٢٣";
        assert_ne!(OpenClipboard(edit),0);
        assert_ne!(EmptyClipboard(),0);
        let text:Vec<u8>=w(sample).into_iter().flat_map(u16::to_le_bytes).collect();
        assert_ne!(SetClipboardData(13,global(&text)),0);
        assert_ne!(CloseClipboard(),0);
        let card=capture(edit).unwrap().0.unwrap();
        assert!(matches!(&card.parts[..],[Part::Text(t)] if t==sample));
        let dir=std::env::temp_dir();
        let seq=GetClipboardSequenceNumber();
        assert_ne!(OpenClipboard(0),0);
        let busy=std::thread::scope(|scope|scope.spawn(||{
            assert_ne!(SetThreadDesktop(desktop),0);
            publish_at(edit,&card,&dir,Some(seq))
        }).join().unwrap());
        assert_ne!(CloseClipboard(),0);
        assert_eq!(busy,Err(()));
        assert_eq!(publish_at(edit,&card,&dir,Some(seq.wrapping_sub(1))),Ok(false));
        assert_eq!(publish_at(edit,&card,&dir,Some(seq)),Ok(true));
        SendMessageW(edit,0x302,0,0); // WM_PASTE
        let mut pasted=[0u16;80];
        GetWindowTextW(edit,pasted.as_mut_ptr(),pasted.len() as i32);
        assert_eq!(ws(&pasted),sample);
        // UTF-8-only selections from cross-platform editors.
        assert_ne!(OpenClipboard(edit),0);
        assert_ne!(EmptyClipboard(),0);
        assert_ne!(SetClipboardData(fmt("UTF8_STRING"),global(sample.as_bytes())),0);
        assert_ne!(CloseClipboard(),0);
        let (utf8,eligible)=capture(edit).unwrap();
        assert!(eligible);
        assert!(matches!(utf8.as_ref().map(|c|&c.parts[..]),Some([Part::Text(t)]) if t==sample));
        for marker in ["CanIncludeInClipboardHistory","CanUploadToCloudClipboard","ClipboardViewerIgnore"] {
            assert_ne!(OpenClipboard(edit),0);
            assert_ne!(EmptyClipboard(),0);
            assert_ne!(SetClipboardData(13,global(&text)),0);
            assert_ne!(SetClipboardData(fmt(marker),global(&[0;4])),0);
            assert_ne!(CloseClipboard(),0);
            assert!(matches!(capture(edit),Ok((None,false))));
        }
        for value in ["Hello", "https://example.org/", sample] {
            assert_ne!(OpenClipboard(edit),0);
            assert_ne!(EmptyClipboard(),0);
            assert_ne!(SetClipboardData(13,global(&[0,0])),0);
            assert_ne!(SetClipboardData(fmt("text/plain;charset=utf-8"),global(value.as_bytes())),0);
            assert_ne!(CloseClipboard(),0);
            let got=capture(edit).unwrap().0.unwrap();
            assert!(matches!(&got.parts[..],[Part::Text(t)] if t==value));
        }
        for with_text in [false,true] {
            assert_ne!(OpenClipboard(edit),0);
            assert_ne!(EmptyClipboard(),0);
            let html=crate::rich::cf_html_wrap("<b>Hello</b>");
            assert_ne!(SetClipboardData(fmt("HTML Format"),global(&html)),0);
            if with_text {
                assert_ne!(SetClipboardData(13,global(&text)),0);
                assert_ne!(SetClipboardData(fmt("UTF8_STRING"),global(b"other")),0);
                assert_ne!(SetClipboardData(fmt("PNG"),global(b"invalid")),0);
            }
            assert_ne!(CloseClipboard(),0);
            let got=capture(edit).unwrap().0.unwrap();
            let expected=if with_text{sample}else{"Hello"};
            assert!(matches!(got.parts.first(),Some(Part::Text(t)) if t==expected));
        }
        DestroyWindow(edit);
    }
}

pub fn dropbytes(paths: &[String]) -> Vec<u8> {
    let mut b = vec![0; 20];
    b[0] = 20;
    b[16] = 1;
    for s in paths {
        for c in w(s) {
            b.extend(c.to_le_bytes())
        }
    }
    b.extend([0, 0]);
    b
}
pub fn staged(c: &Card, dir: &Path) -> Option<Vec<String>> {
    let mut v = vec![];
    let mut folder = PathBuf::new();
    for (i, p) in c.parts.iter().enumerate() {
        if let Part::File(path) = p {
            if !Path::new(path).exists() {
                return None;
            }
            v.push(path.clone());
            continue;
        }
        if folder.as_os_str().is_empty() {
            folder = dir.join(format!(
                "EDR-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()?
                    .as_nanos()
            ));
            fs::create_dir(&folder).ok()?
        }
        let (ext, data) = match p {
            Part::Text(t) => ("txt", t.as_bytes()),
            Part::Png(b) => ("png", b.as_slice()),
            Part::Html(t) => ("html", t.as_bytes()),
            // Unresolved blob reference: no bytes to stage. Failing
            // here surfaces as the existing file-unavailable toast.
            Part::PngRef(_) => return None,
            Part::File(_) => unreachable!(),
        };
        // A copied image keeps its original file name when dragged /
        // saved out (sanitized, forced .png since the payload is PNG).
        let file_name = if matches!(p, Part::Png(_)) && !c.img_name.is_empty() {
            let clean = crate::drop::sanitize_filename(&c.img_name);
            let stem = clean.rsplit_once('.').map_or(clean.as_str(), |(s, _)| s);
            if stem.is_empty() {
                format!("CopyEverything-{}-{}.{}", c.at, i + 1, ext)
            } else {
                format!("{stem}.png")
            }
        } else {
            format!("CopyEverything-{}-{}.{}", c.at, i + 1, ext)
        };
        let path = folder.join(file_name);
        fs::write(&path, data).ok()?;
        v.push(path.to_string_lossy().into_owned())
    }
    Some(v)
}
pub fn clean(dir: &Path) {
    if let Ok(list) = fs::read_dir(dir) {
        for entry in list.flatten() {
            if entry.file_name().to_string_lossy().starts_with("EDR-")
                && entry
                    .file_type()
                    .is_ok_and(|t| t.is_dir() && !t.is_symlink())
                && entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .is_ok_and(|t| t.elapsed().is_ok_and(|d| d.as_secs() > 86400))
            {
                if let Ok(files) = fs::read_dir(entry.path()) {
                    for f in files.flatten() {
                        let s = f.file_name();
                        let s = s.to_string_lossy();
                        if s.ends_with(".png") || s.ends_with(".txt") || s.ends_with(".html") {
                            let _ = fs::remove_file(f.path());
                        }
                    }
                }
                let _ = fs::remove_dir(entry.path());
            }
        }
    }
}
#[cfg(test)]
unsafe fn publish(h: H, c: &Card, dir: &Path) -> bool {
    publish_at(h,c,dir,None)==Ok(true)
}
// Only contention is retryable. Check the sequence under the clipboard lock
// so a deferred write cannot replace a newer copy from another application.
pub unsafe fn publish_at(h: H, c: &Card, dir: &Path, expected:Option<u32>) -> Result<bool,()> {
    if c.parts.is_empty() {
        return Ok(false);
    }
    let mut extra = None;
    let mut html = None;
    let text_of = |s: &String| {
        w(s).into_iter().flat_map(u16::to_le_bytes).collect::<Vec<_>>()
    };
    let (f, b) = match &c.parts[..] {
        // TSV cards paste as a real table: CRLF rows + synthesized
        // HTML table (upstream formatTabularDataForClipboard).
        [Part::Text(s)] => {
            let (text, table) = crate::rich::tabular_clipboard(s, None);
            html = table.as_deref().map(crate::rich::cf_html_wrap);
            (13, text_of(&text))
        }
        [Part::Text(s), Part::Html(h)] | [Part::Html(h), Part::Text(s)] => {
            let (text, table) = crate::rich::tabular_clipboard(s, Some(h));
            html = table.as_deref().map(crate::rich::cf_html_wrap);
            (13, text_of(&text))
        }
        [Part::Html(h)] => {
            html = Some(crate::rich::cf_html_wrap(h));
            (13, text_of(&crate::rich::html_to_text(h)))
        }
        [Part::Png(p)] => {
            extra = dib(p);
            (fmt("PNG"), p.clone())
        }
        _ => {
            let Some(p) = staged(c, dir) else {
                return Ok(false);
            };
            (15, dropbytes(&p))
        }
    };
    let g = global(&b);
    if g == 0 {return Ok(false)}
    if OpenClipboard(h) == 0 {
        GlobalFree(g);
        return Err(());
    }
    if expected.is_some_and(|n|n!=GetClipboardSequenceNumber()){
        CloseClipboard();
        GlobalFree(g);
        return Ok(false);
    }
    let success = EmptyClipboard() != 0 && SetClipboardData(f, g) != 0;
    if !success {
        GlobalFree(g);
    } else {
        if let Some(b) = extra {
            let d = global(&b);
            if SetClipboardData(8, d) == 0 {
                GlobalFree(d);
            }
        }
        if let Some(b) = html {
            let f = fmt("HTML Format");
            let d = global(&b);
            if f == 0 || SetClipboardData(f, d) == 0 {
                GlobalFree(d);
            }
        }
        // Mark our own write so clipboard monitors (including this app's
        // listener and Windows clipboard history) do not re-capture it as a
        // fresh copy. Both formats carry a DWORD 0, set before closing the
        // clipboard so listeners only ever see the finished state.
        for name in [
            "ExcludeClipboardContentFromMonitorProcessing",
            "CanIncludeInClipboardHistory",
        ] {
            let flag = fmt(name);
            if flag != 0 {
                let d = global(&0u32.to_le_bytes());
                if d == 0 || SetClipboardData(flag, d) == 0 {
                    GlobalFree(d);
                }
            }
        }
    }
    CloseClipboard();
    Ok(success)
}
pub unsafe fn with_image(p: &[u8], mut f: impl FnMut(H)) {
    let s = stream(p);
    if s != 0 {
        let mut img = 0;
        if GdipLoadImageFromStream(s, &mut img) == 0 {
            f(img);
            GdipDisposeImage(img);
        }
        release(s)
    }
}
#[link(name = "gdiplus")]
extern "system" {
    fn GdipBitmapLockBits(img: H, r: &R, mode: u32, fmt: u32, d: &mut [H; 6]) -> i32;
    fn GdipBitmapUnlockBits(img: H, d: &mut [H; 6]) -> i32;
    fn GdipCreateBitmapFromScan0(w: i32, h: i32, stride: i32, fmt: i32, bits: H, out: &mut H) -> i32;
    fn GdipGetImageGraphicsContext(img: H, g: &mut H) -> i32;
    fn GdipGetImageWidth(img: H, w: &mut u32) -> i32;
    fn GdipGetImageHeight(img: H, h: &mut u32) -> i32;
    fn GdipSetInterpolationMode(g: H, m: i32) -> i32;
    fn GdiplusShutdown(t: H);
}
// Decoded-thumbnail cache. Canvas is rebuilt on every paint, so the cache
// lives here, keyed by the source buffer identity + byte size + target size
// (plus a cheap head/tail fingerprint so a reused allocation of the same
// length cannot alias a different image). Simple LRU: hits move to the back,
// eviction drops from the front, capped by entry count and total pixels.
struct Thumb {
    key: (usize, usize, i32, i32, u64),
    img: H,
    pixels: usize,
}
thread_local! {
    static THUMBS: std::cell::RefCell<Vec<Thumb>> = const { std::cell::RefCell::new(Vec::new()) };
}
fn fingerprint(p: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ p.len() as u64;
    let head = &p[..p.len().min(128)];
    let tail = &p[p.len().saturating_sub(128)..];
    for &b in head.iter().chain(tail) {
        h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}
/// Draw-ready thumbnail of PNG `p` scaled to exactly `cw`x`ch`, decoding the
/// PNG only on a cache miss. Returns false when the size is unreasonable or
/// decoding fails, so the caller can fall back to drawing the full image.
pub unsafe fn with_thumbnail(p: &[u8], cw: i32, ch: i32, mut f: impl FnMut(H)) -> bool {
    if cw < 1 || ch < 1 || cw > 4096 || ch > 4096 || cw as i64 * ch as i64 > 4_000_000 {
        return false;
    }
    let key = (p.as_ptr() as usize, p.len(), cw, ch, fingerprint(p));
    let hit = THUMBS.with(|c| {
        let mut v = c.borrow_mut();
        let i = v.iter().position(|t| t.key == key)?;
        let t = v.remove(i);
        let img = t.img;
        v.push(t);
        Some(img)
    });
    if let Some(img) = hit {
        f(img);
        return true;
    }
    let mut bmp = 0;
    with_image(p, |src| bmp = scale_image(src, cw, ch));
    if bmp == 0 {
        return false;
    }
    THUMBS.with(|c| {
        let mut v = c.borrow_mut();
        v.push(Thumb {
            key,
            img: bmp,
            pixels: cw as usize * ch as usize,
        });
        while v.len() > 32 || v.iter().map(|t| t.pixels).sum::<usize>() > 8_388_608 {
            let old = v.remove(0);
            GdipDisposeImage(old.img);
        }
    });
    f(bmp);
    true
}
/// Scale a decoded GDI+ image into a fresh cw x ch bitmap (0 on
/// failure). Shared by the PNG-part and image-file thumbnail caches.
unsafe fn scale_image(src: H, cw: i32, ch: i32) -> H {
    let mut bmp = 0;
    // PixelFormat32bppARGB, same format dib() locks with.
    if GdipCreateBitmapFromScan0(cw, ch, 0, 0x26200a, 0, &mut bmp) != 0 || bmp == 0 {
        return 0;
    }
    let mut g = 0;
    let ok = GdipGetImageGraphicsContext(bmp, &mut g) == 0 && {
        GdipSetInterpolationMode(g, 7);
        let drawn = GdipDrawImageRectI(g, src, 0, 0, cw, ch) == 0;
        GdipDeleteGraphics(g);
        drawn
    };
    if !ok {
        GdipDisposeImage(bmp);
        return 0;
    }
    bmp
}
/// Extensions GDI+ can decode for a file-card thumbnail. webp/ico are
/// attempted and simply negative-cached where the OS cannot decode.
pub fn is_image_path(path: &str) -> bool {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tif" | "tiff" | "ico" | "jfif"
        )
    })
}
/// Any decodable image bytes (jpg/gif/bmp/...) as a PNG card payload;
/// PNG input passes through after a dimension sanity check.
pub unsafe fn image_to_png(b: &[u8]) -> Option<Vec<u8>> {
    if b.is_empty() || b.len() > 64_000_000 {
        return None;
    }
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        let (x, y) = (dim(b, 16) as u64, dim(b, 20) as u64);
        return (x > 0 && y > 0 && x * y <= 40_000_000).then(|| b.to_vec());
    }
    let mut out = None;
    with_image(b, |img| {
        let (mut x, mut y) = (0u32, 0u32);
        if GdipGetImageWidth(img, &mut x) != 0
            || GdipGetImageHeight(img, &mut y) != 0
            || x == 0
            || y == 0
            || x as u64 * y as u64 > 40_000_000
        {
            return;
        }
        let s = stream(&[]);
        let mut g = 0;
        if s != 0
            && GdipSaveImageToStream(img, s, &0x2ef31ef80000739a11d31a04557cf406, 0) == 0
            && GetHGlobalFromStream(s, &mut g) == 0
        {
            out = bytes(g);
        }
        if s != 0 {
            release(s);
        }
    });
    out
}
// Image-file thumbnail cache: same LRU shape as THUMBS, keyed by
// path + mtime + length + box + fit, so replacing the file on disk
// invalidates its thumbnail. Failures are cached too (img == 0): a
// corrupt or oversized image must not be re-read on every paint.
struct FileThumb {
    key: (u64, i32, i32, bool),
    img: H,
    w: i32,
    h: i32,
    pixels: usize,
}
thread_local! {
    static FILE_THUMBS: std::cell::RefCell<Vec<FileThumb>> =
        const { std::cell::RefCell::new(Vec::new()) };
}
fn file_key(path: &str, meta: &fs::Metadata) -> u64 {
    let mut h = fingerprint(path.as_bytes()) ^ meta.len().wrapping_mul(0x9e37_79b9);
    if let Ok(t) = meta.modified() {
        if let Ok(d) = t.duration_since(std::time::UNIX_EPOCH) {
            h ^= d.as_nanos() as u64;
            h = h.rotate_left(13);
        }
    }
    h
}
/// Thumbnail of the image file at `path`, fitted to a `box_w` x
/// `box_h` box (cover-crop geometry when `contain` is false; the
/// callback receives the drawn size, which may exceed the box and is
/// clipped by the caller). The file is read and decoded only on a
/// cache miss. Returns false for non-images, missing/oversized files
/// and decode failures, so the caller keeps its file tile.
pub unsafe fn with_file_image(
    path: &str,
    box_w: i32,
    box_h: i32,
    contain: bool,
    mut f: impl FnMut(H, i32, i32),
) -> bool {
    if box_w < 1 || box_h < 1 || box_w > 4096 || box_h > 4096 || !is_image_path(path) {
        return false;
    }
    let Ok(meta) = fs::metadata(path) else { return false };
    if !meta.is_file() || meta.len() == 0 || meta.len() > 64_000_000 {
        return false;
    }
    let key = (file_key(path, &meta), box_w, box_h, contain);
    let hit = FILE_THUMBS.with(|c| {
        let mut v = c.borrow_mut();
        let i = v.iter().position(|t| t.key == key)?;
        let t = v.remove(i);
        let out = (t.img, t.w, t.h);
        v.push(t);
        Some(out)
    });
    if let Some((img, w, h)) = hit {
        if img == 0 {
            return false;
        }
        f(img, w, h);
        return true;
    }
    let mut made: Option<(H, i32, i32)> = None;
    if let Ok(data) = fs::read(path) {
        with_image(&data, |src| {
            let (mut x, mut y) = (0u32, 0u32);
            if GdipGetImageWidth(src, &mut x) != 0
                || GdipGetImageHeight(src, &mut y) != 0
                || x == 0
                || y == 0
                || x as u64 * y as u64 > 40_000_000
            {
                return;
            }
            let (sx, sy) = (box_w as f64 / x as f64, box_h as f64 / y as f64);
            let k = if contain { sx.min(sy) } else { sx.max(sy) };
            // Cover of a panorama would allocate an enormous bitmap;
            // 3x the box still covers it after centring + clipping.
            let cw = ((x as f64 * k).round() as i32).clamp(1, box_w * 3);
            let ch = ((y as f64 * k).round() as i32).clamp(1, box_h * 3);
            let img = scale_image(src, cw, ch);
            if img != 0 {
                made = Some((img, cw, ch));
            }
        });
    }
    let (img, w, h) = made.unwrap_or((0, 0, 0));
    FILE_THUMBS.with(|c| {
        let mut v = c.borrow_mut();
        v.push(FileThumb {
            key,
            img,
            w,
            h,
            pixels: (w.max(0) * h.max(0)) as usize,
        });
        while v.len() > 24 || v.iter().map(|t| t.pixels).sum::<usize>() > 8_388_608 {
            let old = v.remove(0);
            if old.img != 0 {
                GdipDisposeImage(old.img);
            }
        }
    });
    if img == 0 {
        return false;
    }
    f(img, w, h);
    true
}
/// Release every cached thumbnail; call before GdiplusShutdown.
pub unsafe fn clear_thumbnails() {
    THUMBS.with(|c| {
        for t in c.borrow_mut().drain(..) {
            GdipDisposeImage(t.img);
        }
    });
    FILE_THUMBS.with(|c| {
        for t in c.borrow_mut().drain(..) {
            if t.img != 0 {
                GdipDisposeImage(t.img);
            }
        }
    });
}
pub unsafe fn dib(p: &[u8]) -> Option<Vec<u8>> {
    let (x, y) = (dim(p, 16) as i32, dim(p, 20) as i32);
    if x < 1 || y < 1 || x as i64 * y as i64 > 40000000 {
        return None;
    }
    let mut v = None;
    with_image(p, |img| {
        let mut data = [0; 6];
        if GdipBitmapLockBits(img, &R(0, 0, x, y), 1, 0x26200a, &mut data) == 0 {
            let mut b = vec![0; 40];
            b[0] = 40;
            b[4..8].copy_from_slice(&x.to_le_bytes());
            b[8..12].copy_from_slice(&y.to_le_bytes());
            b[12] = 1;
            b[14] = 32;
            for row in (0..y).rev() {
                b.extend_from_slice(std::slice::from_raw_parts(
                    (data[2] as *const u8).offset(row as H * (data[1] as i32 as H)),
                    x as usize * 4,
                ))
            }
            GdipBitmapUnlockBits(img, &mut data);
            v = Some(b)
        }
    });
    v
}
pub unsafe fn object(paths: &[String]) -> H {
    let mut o = 0;
    if SHCreateDataObject(0, 0, 0, 0, &0x46000000000000c0000000000000010e, &mut o) < 0 {
        return 0;
    }
    let set: extern "system" fn(H, &Format, &Medium, i32) -> i32 = transmute(method(o, 7));
    let g = global(&dropbytes(paths));
    if g == 0 || set(o, &Format(15, 0, 1, -1, 1), &Medium(1, g, 0), 1) < 0 {
        GlobalFree(g);
        release(o);
        return 0;
    }
    o
}
/// How an OLE drag ended. A user cancel (Esc / drop on nothing) is not a
/// failure and must not be reported as one, nor counted as a success.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DragOutcome {
    Dropped,
    Cancelled,
    Failed,
}
/// Pre-staged drag files (upstream keeps 64 prepared entries):
/// hovering cards stages their files ahead of time, and the LRU
/// keeps the most recent 64 so dragging any recently-hovered card
/// never waits on writing PNG/text files. A byte cap bounds disk
/// use; evicted staging folders are removed (only folders this
/// cache created, verified by name and parent).
const STAGED_MAX_ENTRIES: usize = 64;
const STAGED_MAX_BYTES: usize = 256 * 1024 * 1024;
struct StagedEntry {
    key: u64,
    paths: Vec<String>,
    folder: Option<PathBuf>,
    bytes: usize,
}
thread_local! {
    static STAGED: std::cell::RefCell<Vec<StagedEntry>> =
        const { std::cell::RefCell::new(Vec::new()) };
}
fn card_key(c: &Card) -> u64 {
    let mut h = c.at ^ (c.parts.len() as u64).wrapping_mul(0x9e37_79b9);
    for part in &c.parts {
        h ^= match part {
            Part::Text(t) => fingerprint(t.as_bytes()),
            Part::File(f) => fingerprint(f.as_bytes()),
            Part::Png(b) => fingerprint(b),
            Part::PngRef(n) => fingerprint(n.as_bytes()),
            Part::Html(t) => fingerprint(t.as_bytes()),
        };
        h = h.rotate_left(7);
    }
    h
}
/// Insert as most-recently-used, returning evicted entries (oldest
/// first) beyond the entry/byte caps. The just-inserted entry is
/// never evicted by its own insert, even if it alone exceeds the
/// byte cap (a huge stack must still drag).
fn staged_insert(entries: &mut Vec<StagedEntry>, entry: StagedEntry) -> Vec<StagedEntry> {
    entries.retain(|e| e.key != entry.key);
    entries.push(entry);
    let mut evicted = vec![];
    while entries.len() > 1
        && (entries.len() > STAGED_MAX_ENTRIES
            || entries.iter().map(|e| e.bytes).sum::<usize>() > STAGED_MAX_BYTES)
    {
        evicted.push(entries.remove(0));
    }
    evicted
}
fn staged_evict(dir: &Path, evicted: Vec<StagedEntry>) {
    for e in evicted {
        let Some(folder) = e.folder else { continue };
        let ours = folder.parent() == Some(dir)
            && folder.file_name().is_some_and(|n| n.to_string_lossy().starts_with("EDR-"));
        if !ours {
            continue;
        }
        if let Ok(files) = fs::read_dir(&folder) {
            for f in files.flatten() {
                let name = f.file_name().to_string_lossy().into_owned();
                if name.ends_with(".png") || name.ends_with(".txt") || name.ends_with(".html") {
                    let _ = fs::remove_file(f.path());
                }
            }
        }
        let _ = fs::remove_dir(&folder);
    }
}
/// Stage a card's drag files ahead of time (hover/press), cached.
pub fn prepare(c: &Card, dir: &Path) {
    if c.parts.iter().all(|p| matches!(p, Part::File(_)))
        || c.parts.iter().any(|p| matches!(p, Part::PngRef(_)))
    {
        return;
    }
    let key = card_key(c);
    let hit = STAGED.with(|s| {
        let mut entries = s.borrow_mut();
        match entries.iter().position(|e| e.key == key) {
            Some(i) if entries[i].paths.iter().all(|p| Path::new(p).exists()) => {
                let e = entries.remove(i);
                entries.push(e);
                true
            }
            Some(i) => {
                entries.remove(i);
                false
            }
            None => false,
        }
    });
    if !hit {
        if let Some(v) = staged(c, dir) {
            let folder = v.iter().map(PathBuf::from).find(|p| {
                p.parent().is_some_and(|d| {
                    d.parent() == Some(dir)
                        && d.file_name().is_some_and(|n| n.to_string_lossy().starts_with("EDR-"))
                })
            }).and_then(|p| p.parent().map(Path::to_path_buf));
            let bytes = c.parts.iter().map(|p| match p {
                Part::Png(b) => b.len(),
                Part::Text(t) | Part::Html(t) => t.len(),
                _ => 0,
            }).sum();
            let evicted = STAGED.with(|s| {
                staged_insert(&mut s.borrow_mut(), StagedEntry { key, paths: v, folder, bytes })
            });
            staged_evict(dir, evicted);
        }
    }
}
fn staged_cached(c: &Card, dir: &Path) -> Option<Vec<String>> {
    prepare(c, dir);
    let key = card_key(c);
    STAGED.with(|s| {
        s.borrow()
            .iter()
            .find(|e| e.key == key)
            .map(|e| e.paths.clone())
    })
    .or_else(|| staged(c, dir))
}
#[repr(C)]
struct DragImage {
    size: [i32; 2],
    offset: [i32; 2],
    bitmap: H,
    color_key: u32,
}
#[link(name = "ole32")]
extern "system" {
    fn CoCreateInstance(clsid: &[u32; 4], outer: H, ctx: u32, iid: &[u32; 4], out: &mut H) -> i32;
}
#[link(name = "gdi32")]
extern "system" {
    fn CreateDIBSection(dc: H, info: *const u8, usage: u32, bits: &mut H, section: H, off: u32) -> H;
}
fn ghost_rgb(c: u32) -> u32 {
    (c & 255) << 16 | c & 0xff00 | c >> 16
}
/// Solid rounded tile for the drag ghost (GDI RoundRect; the ghost
/// DIB is color-keyed, so no alpha blending is available here).
unsafe fn ghost_tile(dc: H, r: R, color: u32) {
    let brush = CreateSolidBrush(ghost_rgb(color));
    let old = SelectObject(dc, brush);
    RoundRect(dc, r.0, r.1, r.2, r.3, 24, 24);
    SelectObject(dc, old);
    DeleteObject(brush);
}
unsafe fn ghost_text(dc: H, r: R, text: &str, size: i32, weight: i32, flags: u32) {
    let f = CreateFontW(-size, 0, 0, 0, weight, 0, 0, 0, 0, 0, 0, 6, 0, w("Segoe UI").as_ptr());
    let old_f = SelectObject(dc, f);
    SetBkMode(dc, 1);
    SetTextColor(dc, ghost_rgb(0xffffff));
    let mut rect = r;
    DrawTextW(dc, w(text).as_ptr(), -1, &mut rect, flags);
    SelectObject(dc, old_f);
    DeleteObject(f);
}
/// Attach the drag ghost (upstream shared/dragGhost.ts): one tile
/// for a single item, up to three fanned tiles plus a "+N" badge
/// for a stack. Image parts show their thumbnail; file parts show
/// a kind-colored glass tile with the extension (upstream file-kind
/// art, drawn natively — no SVG rasterizer, no per-drag allocation
/// beyond the one DIB). Best-effort: failure leaves the plain OLE
/// drag untouched.
unsafe fn attach_drag_image(o: H, c: &Card) {
    let items: Vec<&Part> = c
        .parts
        .iter()
        .filter(|p| !matches!(p, Part::Html(_)))
        .collect();
    if items.is_empty() {
        return;
    }
    let total = items.len();
    let shown = total.min(3);
    let (gw, gh) = (156i32, 124i32);
    let mut info = vec![0u8; 40];
    info[0] = 40;
    info[4..8].copy_from_slice(&gw.to_le_bytes());
    info[8..12].copy_from_slice(&(-gh).to_le_bytes());
    info[12..14].copy_from_slice(&1u16.to_le_bytes());
    info[14..16].copy_from_slice(&32u16.to_le_bytes());
    let screen = GetDC(0);
    let mut bits: H = 0;
    let bmp = CreateDIBSection(screen, info.as_ptr(), 0, &mut bits, 0, 0);
    if bmp == 0 {
        ReleaseDC(0, screen);
        return;
    }
    // Transparent background via color key magenta.
    let px = std::slice::from_raw_parts_mut(bits as *mut u32, (gw * gh) as usize);
    px.fill(0xffff_00ff);
    let dc = CreateCompatibleDC(screen);
    let old = SelectObject(dc, bmp);
    // Back-to-front fan: each deeper tile offset right/down and
    // slightly smaller (upstream spread 28 / scale 1-0.04 at 512px,
    // scaled to this ghost; rotation is not available in GDI).
    for i in (0..shown).rev() {
        let x = 6 + i as i32 * 16;
        let y = 8 + i as i32 * 7;
        let tw = 118 - i as i32 * 5;
        let th = 92 - i as i32 * 4;
        match items[i] {
            Part::Png(b) => {
                with_thumbnail(b, tw, th, |img| {
                    let mut g = 0;
                    if GdipCreateFromHDC(dc, &mut g) == 0 {
                        GdipSetInterpolationMode(g, 7);
                        GdipDrawImageRectI(g, img, x, y, tw, th);
                        GdipDeleteGraphics(g);
                    }
                });
            }
            Part::File(path) => {
                let is_dir = std::fs::metadata(path).is_ok_and(|m| m.is_dir());
                let drawn = !is_dir
                    && with_file_image(path, tw, th, false, |img, dw, dh| {
                        let mut g = 0;
                        if GdipCreateFromHDC(dc, &mut g) == 0 {
                            GdipSetInterpolationMode(g, 7);
                            GdipDrawImageRectI(g, img, x, y, dw.min(tw), dh.min(th));
                            GdipDeleteGraphics(g);
                        }
                    });
                if !drawn {
                    let (_, color, _) = file_kind(path, is_dir);
                    ghost_tile(dc, R(x, y, x + tw, y + th), color);
                    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
                    let label = if is_dir {
                        "Folder".to_string()
                    } else {
                        name.rsplit_once('.')
                            .map(|(_, e)| e.chars().take(5).collect::<String>().to_uppercase())
                            .filter(|e| !e.is_empty())
                            .unwrap_or_else(|| file_kind(path, false).2.to_string())
                    };
                    ghost_text(dc, R(x, y, x + tw, y + th), &label, 17, 700, 0x25);
                }
            }
            Part::Text(t) => {
                ghost_tile(dc, R(x, y, x + tw, y + th), 0x2a2a2e);
                let snippet: String = t.chars().take(60).collect();
                ghost_text(dc, R(x + 8, y + 8, x + tw - 8, y + th - 8), &snippet, 13, 500, 0x10 | 0x40000);
            }
            Part::PngRef(_) => {
                ghost_tile(dc, R(x, y, x + tw, y + th), 0x2a2a2e);
                ghost_text(dc, R(x, y, x + tw, y + th), "PNG", 17, 700, 0x25);
            }
            Part::Html(_) => {}
        }
    }
    if total > 1 {
        // "+N" badge (upstream: dark circle, white ring, bold count).
        let (cx, cy, r) = (gw - 24, 24, 19);
        ghost_tile(dc, R(cx - r, cy - r, cx + r, cy + r), 0xffffff);
        ghost_tile(dc, R(cx - r + 3, cy - r + 3, cx + r - 3, cy + r - 3), 0x18181b);
        ghost_text(dc, R(cx - r, cy - r, cx + r, cy + r), &format!("+{total}"), 15, 700, 0x25);
    }
    SelectObject(dc, old);
    DeleteDC(dc);
    ReleaseDC(0, screen);
    // CLSID_DragDropHelper / IID_IDragSourceHelper
    // GUID words in memory order: Data4 bytes 83 9a 00 c0 4f d9 18 d0
    // pack little-endian, not big-endian as first written (the helper
    // was never created and the drag image silently never attached).
    let clsid = [0x4657_278a, 0x11d2_411b, 0xc000_9a83, 0xd018_d94f];
    let iid = [0xde5b_f786, 0x11d2_477a, 0xc000_9a83, 0xd018_d94f];
    let mut helper: H = 0;
    if CoCreateInstance(&clsid, 0, 1, &iid, &mut helper) < 0 || helper == 0 {
        DeleteObject(bmp);
        return;
    }
    let init: extern "system" fn(H, &DragImage, H) -> i32 = transmute(method(helper, 3));
    let img = DragImage {
        size: [gw, gh],
        offset: [64, 48],
        bitmap: bmp,
        color_key: 0x00ff_00ff,
    };
    if init(helper, &img, o) < 0 {
        DeleteObject(bmp);
    }
    release(helper);
}
pub unsafe fn drag(h: H, c: &Card, dir: &Path) -> DragOutcome {
    if c.parts.is_empty() {
        return DragOutcome::Failed;
    }
    let Some(v) = staged_cached(c, dir) else {
        return DragOutcome::Failed;
    };
    let o = object(&v);
    if o == 0 {
        return DragOutcome::Failed;
    }
    attach_drag_image(o, c);
    let mut effect = 0;
    // Our own drop target must refuse this drag (see drop.rs).
    crate::drop::set_self_drag(true);
    let r = SHDoDragDrop(h, o, 0, 1, &mut effect);
    crate::drop::set_self_drag(false);
    release(o);
    // DRAGDROP_S_DROP = 0x00040100, DRAGDROP_S_CANCEL = 0x00040101.
    // Both are non-negative, so `r >= 0` alone misreads a cancel as success.
    match r {
        0x0004_0101 => DragOutcome::Cancelled,
        _ if r >= 0 && effect != 0 => DragOutcome::Dropped,
        _ if r >= 0 => DragOutcome::Cancelled,
        _ => DragOutcome::Failed,
    }
}
pub fn fake(i: u8) -> Vec<u8> {
    let mut b = vec![0; 40];
    b[0] = 40;
    b[4] = 160;
    b[8] = 100;
    b[12] = 1;
    b[14] = 32;
    for y in 0..100 {
        for x in 0..160 {
            b.extend([i.saturating_add(x), y + 60, 190, 255])
        }
    }
    unsafe { png(&b).unwrap() }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_transfer() {
        unsafe {
            OleInitialize(0);
            let mut tok = 0;
            assert_eq!(GdiplusStartup(&mut tok, &[1, 0, 0], 0), 0);
            let v: Vec<_> = (0..4)
                .map(|i| Card::new(vec![Part::Png(fake(i * 30))]))
                .collect();
            let c = merge(&v, &[0, 1, 2, 3]).unwrap();
            let dir = std::env::temp_dir();
            let paths = staged(&c, &dir).unwrap();
            assert_eq!(paths.len(), 4);
            for (i, p) in paths.iter().enumerate() {
                let b = fs::read(p).unwrap();
                assert_eq!(dim(&b, 16), 160);
                assert_eq!(dib(&b).unwrap()[40], i as u8 * 30)
            }
            let o = object(&paths);
            assert_ne!(o, 0);
            let get: extern "system" fn(H, &Format, &mut Medium) -> i32 = transmute(method(o, 3));
            let mut m = Medium(0, 0, 0);
            assert_eq!(get(o, &Format(15, 0, 1, -1, 1), &mut m), 0);
            assert_eq!(
                files(m.1),
                paths.iter().cloned().map(Part::File).collect::<Vec<_>>()
            );
            GlobalFree(m.1);
            release(o);
            let folder = Path::new(&paths[0]).parent().unwrap();
            for p in &paths {
                fs::remove_file(p).unwrap()
            }
            fs::remove_dir(folder).unwrap();
            OleUninitialize();
        }
    }
    #[test]
    fn thumbnail_cache_reuses_decoded_image_and_rejects_empty_publish() {
        unsafe {
            // Empty card is refused before the clipboard is ever opened.
            assert!(!publish(0, &Card::new(vec![]), &std::env::temp_dir()));
            assert_eq!(
                drag(0, &Card::new(vec![]), &std::env::temp_dir()),
                DragOutcome::Failed
            );
            let mut tok = 0;
            assert_eq!(GdiplusStartup(&mut tok, &[1, 0, 0], 0), 0);
            let p = fake(7);
            let mut first = 0;
            assert!(with_thumbnail(&p, 80, 50, |img| first = img));
            assert_ne!(first, 0);
            let mut second = 0;
            assert!(with_thumbnail(&p, 80, 50, |img| second = img));
            assert_eq!(first, second, "same key must hit the cache");
            let mut other_size = 0;
            assert!(with_thumbnail(&p, 40, 25, |img| other_size = img));
            assert_ne!(first, other_size);
            assert!(!with_thumbnail(&p, 0, 50, |_| {}));
            assert!(!with_thumbnail(&p, 8000, 8000, |_| {}));
            clear_thumbnails();
            GdiplusShutdown(tok);
        }
    }
    #[test]
    fn file_image_thumbnail_cache_and_negative_cache() {
        unsafe {
            let mut tok = 0;
            assert_eq!(GdiplusStartup(&mut tok, &[1, 0, 0], 0), 0);
            let dir = std::env::temp_dir().join(format!("edr-thumb-{}", std::process::id()));
            let _ = fs::create_dir_all(&dir);
            let good = dir.join("photo.png");
            fs::write(&good, fake(9)).unwrap();
            let good = good.to_string_lossy().into_owned();
            assert!(is_image_path(&good));
            assert!(!is_image_path("C:\\docs\\report.pdf"));
            let (mut first, mut dims) = (0, (0, 0));
            assert!(with_file_image(&good, 44, 60, false, |img, w, h| {
                first = img;
                dims = (w, h);
            }));
            assert_ne!(first, 0);
            // Cover of the 160x100 fake into 44x60: height fills, width overflows.
            assert_eq!(dims.1, 60);
            assert!(dims.0 > 44);
            let mut second = 0;
            assert!(with_file_image(&good, 44, 60, false, |img, _, _| second = img));
            assert_eq!(first, second, "same key must hit the cache");
            // Corrupt image and missing file: refused, and refused again
            // from the negative cache without re-reading.
            let bad = dir.join("broken.jpg");
            fs::write(&bad, b"not an image").unwrap();
            let bad = bad.to_string_lossy().into_owned();
            assert!(!with_file_image(&bad, 44, 60, false, |_, _, _| {}));
            assert!(!with_file_image(&bad, 44, 60, false, |_, _, _| {}));
            assert!(!with_file_image("C:\\nope\\missing.png", 44, 60, false, |_, _, _| {}));
            assert!(!with_file_image(&good, 0, 60, false, |_, _, _| {}));
            // image_to_png passes PNG through and rejects junk.
            let p = fake(3);
            assert_eq!(image_to_png(&p), Some(p));
            assert_eq!(image_to_png(b"junk"), None);
            clear_thumbnails();
            let _ = fs::remove_dir_all(&dir);
            GdiplusShutdown(tok);
        }
    }
    #[test]
    fn encryption() {
        unsafe {
            let b = encode(&[Card::new(vec![Part::Text("ملاحظات".into())])]);
            if let Some(en) = crypt(&b, true) {
                assert_ne!(en, b);
                assert_eq!(crypt(&en, false), Some(b))
            } else {
                panic!("DPAPI unavailable")
            }
        }
    }
    #[test]
    fn store_externalizes_large_png_and_load_resolves_it() {
        let dir = std::env::temp_dir().join(format!("edr-blobs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("history.bin");
        let big = vec![0x5au8; BLOB_MIN * 3];
        let mut card = Card::new(vec![Part::Png(big.clone())]);
        card.pin = true;
        card.note = "صورة كبيرة".into();
        let small = Card::new(vec![Part::Text("نص صغير".into())]);
        assert!(store(&path, &[card.clone(), small]));
        // History file holds references, not payloads; no tmp left.
        let raw = fs::read(&path).unwrap();
        assert!(raw.len() < BLOB_MIN, "history {} bytes", raw.len());
        assert!(!path.with_extension("new").exists());
        let blobs = blob_dir(&path);
        let blob = blobs.join(format!("{}.enc", blob_name(&big)));
        assert!(blob.exists());
        // Blob is encrypted: plaintext run must not appear verbatim.
        let enc = fs::read(&blob).unwrap();
        assert!(!enc.windows(64).any(|w| w.iter().all(|&b| b == 0x5a)));
        // Round trip restores exact bytes + metadata.
        let back = load(&path).unwrap();
        assert_eq!(back[0].parts, vec![Part::Png(big.clone())]);
        assert!(back[0].pin && back[0].note == "صورة كبيرة");
        // Second save with a different image keeps the first blob:
        // the .bak fallback still references it.
        let big2 = vec![0x6bu8; BLOB_MIN * 2];
        assert!(store(&path, &[Card::new(vec![Part::Png(big2.clone())])]));
        assert!(blob.exists(), "bak-referenced blob collected early");
        assert_eq!(load(&path).unwrap()[0].parts, vec![Part::Png(big2.clone())]);
        // GC with no grace drops only unreferenced own-named files.
        let keep: std::collections::HashSet<String> =
            [blob_name(&big2)].into_iter().collect();
        fs::write(blobs.join("keepme.txt"), b"x").unwrap();
        gc_blobs(&blobs, &keep, 0);
        assert!(!blob.exists());
        assert!(blobs.join(format!("{}.enc", blob_name(&big2))).exists());
        assert!(blobs.join("keepme.txt").exists());
        // Missing blob: card survives as a reference, re-save keeps
        // the reference, restoring the blob heals it.
        let saved = fs::read(blobs.join(format!("{}.enc", blob_name(&big2)))).unwrap();
        fs::remove_file(blobs.join(format!("{}.enc", blob_name(&big2)))).unwrap();
        let hurt = load(&path).unwrap();
        assert_eq!(hurt[0].parts, vec![Part::PngRef(blob_name(&big2))]);
        assert!(store(&path, &hurt));
        assert_eq!(load(&path).unwrap()[0].parts, vec![Part::PngRef(blob_name(&big2))]);
        fs::write(blobs.join(format!("{}.enc", blob_name(&big2))), saved).unwrap();
        assert_eq!(load(&path).unwrap()[0].parts, vec![Part::Png(big2)]);
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn staged_cache_is_lru_with_entry_and_byte_caps() {
        let entry = |key: u64, bytes: usize| StagedEntry {
            key,
            paths: vec![format!("C:\\x\\{key}.png")],
            folder: None,
            bytes,
        };
        let mut entries = vec![];
        for k in 0..(STAGED_MAX_ENTRIES as u64 + 5) {
            let evicted = staged_insert(&mut entries, entry(k, 10));
            assert!(evicted.len() <= 1);
        }
        assert_eq!(entries.len(), STAGED_MAX_ENTRIES);
        assert_eq!(entries[0].key, 5);
        // Re-inserting an existing key refreshes it instead of duplicating.
        staged_insert(&mut entries, entry(5, 10));
        assert_eq!(entries.len(), STAGED_MAX_ENTRIES);
        assert_eq!(entries.last().unwrap().key, 5);
        // Byte cap evicts oldest; a single oversized entry survives.
        let mut big = vec![];
        staged_insert(&mut big, entry(1, STAGED_MAX_BYTES));
        let evicted = staged_insert(&mut big, entry(2, 1));
        assert_eq!(evicted.len(), 1);
        assert_eq!(big[0].key, 2);
        let mut huge = vec![];
        assert!(staged_insert(&mut huge, entry(9, STAGED_MAX_BYTES * 2)).is_empty());
        assert_eq!(huge.len(), 1);
    }

}
