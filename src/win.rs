#![allow(non_snake_case, dead_code)]
pub type H = isize;
pub type W = *const u16;
pub fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn ws(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|&n| n == 0).unwrap_or(s.len())])
}
#[repr(C)]
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct R(pub i32, pub i32, pub i32, pub i32);
#[repr(C)]
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub struct P(pub i32, pub i32);
#[repr(C)]
pub struct WC(
    pub u32,
    pub unsafe extern "system" fn(H, u32, H, H) -> H,
    pub i32,
    pub i32,
    pub H,
    pub H,
    pub H,
    pub H,
    pub W,
    pub W,
);
#[repr(C)]
#[derive(Default, Clone, Copy)]
/// SYSTEM_POWER_STATUS: ACLineStatus 0=offline(battery) 1=online
/// 255=unknown; SystemStatusFlag bit0 = battery saver on.
pub struct PowerStatus(pub u8, pub u8, pub u8, pub u8, pub u32, pub u32);
#[repr(C)]
pub struct Blob(pub u32, pub H);
#[repr(C)]
pub struct Tray {
    pub size: u32,
    pub hwnd: H,
    pub id: u32,
    pub flags: u32,
    pub msg: u32,
    pub icon: H,
    pub tip: [u16; 128],
    pub rest: [u8; 680],
}
#[repr(C)]
pub struct Format(pub u16, pub H, pub u32, pub i32, pub u32);
#[repr(C)]
pub struct Medium(pub u32, pub H, pub H);
#[link(name = "kernel32")]
extern "system" { pub fn GetUserDefaultLocaleName(name: *mut u16, size: i32) -> i32; pub fn GetSystemPowerStatus(s: *mut PowerStatus) -> i32; }
/// Map a BCP-47 locale ("ar-EG", "zh-Hant-TW") to a LANG index; unknown -> English (6).
pub fn map_locale(loc:&str)->usize{
    let l=loc.to_ascii_lowercase();
    if l.starts_with("zh"){return if l.contains("tw")||l.contains("hk")||l.contains("mo")||l.contains("hant"){30}else{29}}
    if l.starts_with("nb")||l.starts_with("nn")||l.starts_with("no"){return 19}
    const CODES:[&str;31]=["ar","bn","cs","da","de","el","en","es","fa","fi","fr","he","hi","hu","id","it","ja","ko","nl","no","pl","pt","ro","ru","sv","th","tr","uk","vi","zh-cn","zh-tw"];
    let base=l.split('-').next().unwrap_or("");
    CODES.iter().position(|c|*c==base).unwrap_or(6)
}
/// System UI language as LANG index. One call at startup / on pick only.
pub fn system_lang()->usize{
    let mut buf=[0u16;85];
    let n=unsafe{GetUserDefaultLocaleName(buf.as_mut_ptr(),buf.len() as i32)};
    if n<=1{return 6}
    map_locale(&ws(&buf))
}
#[link(name = "user32")]
extern "system" {
    pub fn RegisterClassW(c: &WC) -> u16;
    pub fn CreateWindowExW(
        ex: u32,
        c: W,
        n: W,
        s: u32,
        x: i32,
        y: i32,
        b: i32,
        h: i32,
        parent: H,
        m: H,
        i: H,
        p: H,
    ) -> H;
    pub fn SetProcessDpiAwarenessContext(ctx: H) -> i32;
    pub fn IsZoomed(h: H) -> i32;
    pub fn LoadCursorW(i: H, n: H) -> H;
    pub fn LoadImageW(i: H, n: W, t: u32, x: i32, y: i32, f: u32) -> H;
    pub fn ShowWindow(h: H, c: i32) -> i32; pub fn IsWindowVisible(h: H) -> i32;
    pub fn SetWindowPos(h: H, a: H, x: i32, y: i32, b: i32, d: i32, f: u32) -> i32;
    pub fn GetMessageW(m: H, h: H, a: u32, b: u32) -> i32;
    pub fn TranslateMessage(m: H) -> i32;
    pub fn DispatchMessageW(m: H) -> H;
    pub fn PostQuitMessage(c: i32);
    pub fn DefWindowProcW(h: H, m: u32, a: H, b: H) -> H;
    pub fn SendMessageW(h: H, m: u32, a: H, b: H) -> H;
    pub fn PostMessageW(h: H, m: u32, a: H, b: H) -> i32;
    pub fn GetWindowTextW(h: H, t: *mut u16, n: i32) -> i32;
    pub fn SetWindowTextW(h: H, t: W) -> i32;
    pub fn SetTimer(h: H, id: H, n: u32, p: H) -> H;
    pub fn KillTimer(h: H, id: H) -> i32;
    pub fn InvalidateRect(h: H, r: H, erase: i32) -> i32;
    pub fn BeginPaint(h: H, p: H) -> H;
    pub fn GetUpdateRect(h: H, r: &mut R, erase: i32) -> i32;
    pub fn EndPaint(h: H, p: H) -> i32;
    pub fn GetDC(h: H) -> H;
    pub fn ReleaseDC(h: H, d: H) -> i32;
    pub fn DrawTextW(d: H, t: W, n: i32, r: &mut R, f: u32) -> i32;
    pub fn FillRect(d: H, r: &R, b: H) -> i32;
    pub fn GetCursorPos(p: &mut P) -> i32;
    pub fn GetWindowRect(h: H, r: &mut R) -> i32;
    pub fn GetClientRect(h: H, r: &mut R) -> i32;
    pub fn SystemParametersInfoW(a: u32, b: u32, p: &mut R, f: u32) -> i32;
    pub fn SetFocus(h: H) -> H;
    pub fn SetForegroundWindow(h: H) -> i32;
    pub fn GetForegroundWindow() -> H;
    pub fn GetKeyState(k: i32) -> i16;
    pub fn SetCapture(h: H) -> H;
    pub fn ReleaseCapture() -> i32;
    pub fn SetWindowRgn(h: H, r: H, b: i32) -> i32;
    pub fn SetLayeredWindowAttributes(h: H, key: u32, alpha: u8, flags: u32) -> i32;
    pub fn CreatePopupMenu() -> H;
    pub fn AppendMenuW(m: H, f: u32, id: H, s: W) -> i32;
    pub fn TrackPopupMenu(m: H, f: u32, x: i32, y: i32, r: i32, h: H, p: H) -> i32;
    pub fn DestroyMenu(m: H) -> i32;
    pub fn RegisterHotKey(h: H, id: i32, m: u32, k: u32) -> i32;
    pub fn UnregisterHotKey(h: H, id: i32) -> i32;
    pub fn AddClipboardFormatListener(h: H) -> i32;
    pub fn RemoveClipboardFormatListener(h: H) -> i32;
    pub fn OpenClipboard(h: H) -> i32;
    pub fn CloseClipboard() -> i32;
    pub fn EmptyClipboard() -> i32;
    pub fn GetClipboardSequenceNumber() -> u32;
    pub fn GetClipboardData(f: u32) -> H;
    pub fn SetClipboardData(f: u32, h: H) -> H;
    pub fn IsClipboardFormatAvailable(f: u32) -> i32;
    pub fn RegisterClipboardFormatW(s: W) -> u32;
    pub fn MessageBoxW(h: H, t: W, c: W, f: u32) -> i32;
    pub fn keybd_event(k: u8, s: u8, f: u32, e: H);
}
#[link(name = "gdi32")]
extern "system" {
    pub fn CreateSolidBrush(c: u32) -> H;
    pub fn SetTextColor(d: H, c: u32) -> u32;
    pub fn SetBkMode(d: H, m: i32) -> i32;
    pub fn SetBkColor(d: H, c: u32) -> u32;
    pub fn GetTextExtentPoint32W(d: H, t: W, n: i32, size: &mut P) -> i32;
    pub fn CreateFontW(
        h: i32,
        b: i32,
        e: i32,
        o: i32,
        w: i32,
        i: u32,
        u: u32,
        s: u32,
        c: u32,
        op: u32,
        cp: u32,
        q: u32,
        p: u32,
        n: W,
    ) -> H;
    pub fn GetStockObject(i: i32) -> H;
    pub fn SelectObject(d: H, o: H) -> H;
    pub fn DeleteObject(o: H) -> i32;
    pub fn CreateCompatibleDC(d: H) -> H;
    pub fn CreateCompatibleBitmap(d: H, w: i32, h: i32) -> H;
    pub fn DeleteDC(d: H) -> i32;
    pub fn BitBlt(d: H, x: i32, y: i32, w: i32, h: i32, s: H, a: i32, b: i32, r: u32) -> i32;
    pub fn SelectClipRgn(d: H, r: H) -> i32;
    pub fn RoundRect(d: H, x: i32, y: i32, r: i32, b: i32, a: i32, c: i32) -> i32;
    pub fn CreateRoundRectRgn(x: i32, y: i32, r: i32, b: i32, a: i32, c: i32) -> H;
    pub fn CreatePolygonRgn(pts: *const P, n: i32, mode: i32) -> H;
}
#[link(name = "kernel32")]
extern "system" {
    pub fn GlobalAlloc(f: u32, n: usize) -> H;
    pub fn GlobalLock(h: H) -> H;
    pub fn GlobalSize(h: H) -> usize;
    pub fn GlobalUnlock(h: H) -> i32;
    pub fn GlobalFree(h: H) -> H;
    pub fn LocalFree(h: H) -> H;
    pub fn GetModuleHandleW(n: H) -> H;
    pub fn MoveFileExW(a: W, b: W, f: u32) -> i32;
    pub fn CreateMutexW(a: H, b: i32, n: W) -> H;
    pub fn GetLastError() -> u32;
}
#[link(name = "crypt32")]
extern "system" {
    pub fn CryptProtectData(a: &Blob, b: H, c: H, d: H, e: H, f: u32, g: &mut Blob) -> i32;
    pub fn CryptUnprotectData(a: &Blob, b: H, c: H, d: H, e: H, f: u32, g: &mut Blob) -> i32;
}
#[link(name = "shell32")]
extern "system" {
    pub fn Shell_NotifyIconW(m: u32, t: &Tray) -> i32;
    pub fn DragAcceptFiles(h: H, a: i32);
    pub fn DragFinish(h: H);
    pub fn DragQueryFileW(h: H, i: u32, b: *mut u16, n: u32) -> u32;
    pub fn SHCreateDataObject(p: H, n: u32, c: H, o: H, id: &u128, d: &mut H) -> i32;
    pub fn SHDoDragDrop(h: H, d: H, s: H, f: u32, r: &mut u32) -> i32;
}
#[link(name = "ole32")]
extern "system" {
    pub fn OleInitialize(a: H) -> i32;
    pub fn OleUninitialize();
    pub fn CreateStreamOnHGlobal(g: H, f: i32, s: &mut H) -> i32;
    pub fn GetHGlobalFromStream(s: H, g: &mut H) -> i32;
}
#[link(name = "gdiplus")]
extern "system" {
    pub fn GdiplusStartup(t: &mut H, i: &[H; 3], o: H) -> i32;
    pub fn GdipCreateBitmapFromGdiDib(info: H, bits: H, out: &mut H) -> i32;
    pub fn GdipLoadImageFromStream(s: H, i: &mut H) -> i32;
    pub fn GdipSaveImageToStream(i: H, s: H, id: &u128, p: H) -> i32;
    pub fn GdipDisposeImage(i: H) -> i32;
    pub fn GdipCreateFromHDC(d: H, g: &mut H) -> i32;
    pub fn GdipDrawImageRectI(g: H, i: H, x: i32, y: i32, b: i32, h: i32) -> i32;
    pub fn GdipDeleteGraphics(g: H) -> i32;
}
pub unsafe fn method(o: H, n: usize) -> H {
    *(*(o as *const *const H)).add(n)
}
pub unsafe fn release(o: H) {
    let f: extern "system" fn(H) -> u32 = std::mem::transmute(method(o, 2));
    f(o);
}
pub unsafe fn bytes(g: H) -> Option<Vec<u8>> {
    let n = GlobalSize(g);
    if n == 0 || n > 100_000_000 {
        return None;
    }
    let p = GlobalLock(g);
    if p == 0 {
        return None;
    }
    let v = std::slice::from_raw_parts(p as *const u8, n).to_vec();
    GlobalUnlock(g);
    Some(v)
}
pub unsafe fn global(b: &[u8]) -> H {
    let g = GlobalAlloc(0x42, b.len());
    let p = GlobalLock(g);
    if p == 0 {
        GlobalFree(g);
        return 0;
    }
    std::ptr::copy_nonoverlapping(b.as_ptr(), p as *mut u8, b.len());
    GlobalUnlock(g);
    g
}
pub unsafe fn stream(b: &[u8]) -> H {
    let mut s = 0;
    let g = if b.is_empty() { 0 } else { global(b) };
    if CreateStreamOnHGlobal(g, 1, &mut s) < 0 {
        GlobalFree(g);
        return 0;
    }
    s
}
pub unsafe fn png(b: &[u8]) -> Option<Vec<u8>> {
    if b.len() < 40 {
        return None;
    }
    let num = |i| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize;
    let (hdr, x, y, depth, c) = (
        num(0),
        num(4),
        (num(8) as i32).unsigned_abs() as usize,
        u16::from_le_bytes([b[14], b[15]]) as usize,
        num(16),
    );
    if !matches!(hdr, 40 | 108 | 124)
        || !matches!(depth, 24 | 32)
        || !matches!(c, 0 | 3)
        || num(32) != 0
        || x == 0
        || y == 0
        || x > 24000
        || y > 24000
    {
        return None;
    }
    let offset = hdr + if hdr == 40 && c == 3 { 12 } else { 0 };
    if offset + (x * depth).div_ceil(32) * 4 * y > b.len() {
        return None;
    }
    let mut img = 0;
    let ptr = b.as_ptr() as H;
    if GdipCreateBitmapFromGdiDib(ptr, ptr + offset as H, &mut img) != 0 {
        return None;
    }
    let s = stream(&[]);
    let mut g = 0;
    let out = if s != 0
        && GdipSaveImageToStream(img, s, &0x2ef31ef80000739a11d31a04557cf406, 0) == 0
        && GetHGlobalFromStream(s, &mut g) == 0
    {
        bytes(g)
    } else {
        None
    };
    if s != 0 {
        release(s)
    }
    GdipDisposeImage(img);
    out
}
