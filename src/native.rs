#![allow(non_snake_case)]
use crate::win::*;
#[repr(C)]
#[derive(Default)]
pub struct Message {
    pub hwnd:H,pub msg:u32,pub wp:H,pub lp:H,pub time:u32,pub pt:P,pub private:u32
}
#[repr(C)]
#[derive(Default,Copy,Clone)]
pub struct Monitor { pub size:u32,pub bounds:R,pub work:R,pub flags:u32,
    /// Effective DPI of this display. Not part of MONITORINFO: cbSize
    /// stays 40 when calling GetMonitorInfoW, this field is filled
    /// separately via GetDpiForMonitor.
    pub dpi:u32 }
#[link(name="user32")]
extern "system"{
    pub fn GetDpiForWindow(h:H)->u32;
    pub fn EnumDisplayMonitors(dc:H,r:H,f:unsafe extern "system" fn(H,H,H,H)->i32,param:H)->i32;
    fn GetMonitorInfoW(h:H,m:&mut Monitor)->i32;
    pub fn IsWindow(h:H)->i32;
    pub fn GetShellWindow()->H;
    pub fn GetDesktopWindow()->H;
    pub fn GetAsyncKeyState(k:i32)->i16;
    pub fn GetClipboardOwner()->H;
    pub fn SetCursor(c:H)->H;
    pub fn MessageBeep(k:u32)->i32;
    pub fn RegisterWindowMessageW(n:W)->u32;
    pub fn CreateIconFromResourceEx(data:*const u8,n:u32,icon:i32,v:u32,x:i32,y:i32,f:u32)->H;
    pub fn DestroyIcon(h:H)->i32;
    pub fn DestroyWindow(h:H)->i32;
    pub fn ScreenToClient(h:H,p:&mut P)->i32;
    pub fn SetWindowLongPtrW(h:H,i:i32,v:H)->H;
    pub fn GetWindowLongPtrW(h:H,i:i32)->H;
    pub fn GetFocus()->H;
    pub fn GetSysColorBrush(i:i32)->H;
}
#[link(name="gdi32")]
extern "system"{
    pub fn SaveDC(d:H)->i32;
    pub fn RestoreDC(d:H,i:i32)->i32;
    pub fn IntersectClipRect(d:H,x:i32,y:i32,r:i32,b:i32)->i32;
    pub fn CreateRectRgn(x:i32,y:i32,r:i32,b:i32)->H;
    pub fn CombineRgn(dest:H,a:H,b:H,mode:i32)->i32;
    pub fn ExtSelectClipRgn(d:H,a:H,mode:i32)->i32;
    pub fn SetDCBrushColor(d:H,c:u32)->u32;
    pub fn SetDCPenColor(d:H,c:u32)->u32;
}
#[link(name="gdiplus")]
extern "system"{
    pub fn GdiplusShutdown(t:H);
    pub fn GdipSetInterpolationMode(g:H,m:i32)->i32;
    pub fn GdipCreateBitmapFromFile(s:W,i:&mut H)->i32;
    pub fn GdipGetImageWidth(i:H,n:&mut u32)->i32;
    pub fn GdipGetImageHeight(i:H,n:&mut u32)->i32;
}
#[link(name="kernel32")]
extern "system"{pub fn CloseHandle(h:H)->i32;}
#[link(name="shcore")]
extern "system"{fn GetDpiForMonitor(m:H,kind:i32,x:*mut u32,y:*mut u32)->i32;}
#[link(name="advapi32")]
extern "system"{
    fn RegCreateKeyExW(k:H,sub:W,r:u32,class:W,opt:u32,sam:u32,sec:H,out:&mut H,disp:H)->i32;
    fn RegSetValueExW(k:H,name:W,r:u32,ty:u32,data:*const u8,cb:u32)->i32;
    fn RegDeleteValueW(k:H,name:W)->i32;
    fn RegCloseKey(k:H)->i32;
}
// HKCU\...\Run value "CopyAnything" = quoted current_exe; delete on off
// (already-absent counts as success). Demo mode never calls this.
pub unsafe fn set_launch_at_login(on:bool)->bool{
    let mut key=0;
    if RegCreateKeyExW(0x80000001,w(r"Software\Microsoft\Windows\CurrentVersion\Run").as_ptr(),0,std::ptr::null(),0,0x0002,0,&mut key,0)!=0{return false}
    let ok=if on{
        match std::env::current_exe(){
            Ok(exe)=>{let v=w(&format!("\"{}\"",exe.display()));RegSetValueExW(key,w("CopyAnything").as_ptr(),0,1,v.as_ptr() as *const u8,(v.len()*2) as u32)==0}
            Err(_)=>false
        }
    }else{matches!(RegDeleteValueW(key,w("CopyAnything").as_ptr()),0|2)};
    RegCloseKey(key);ok
}
#[link(name="shell32")]
extern "system"{
    fn ShellExecuteW(h:H,op:W,file:W,params:W,dir:W,show:i32)->H;
    pub fn SHParseDisplayName(s:W,b:H,p:&mut H,a:u32,f:H)->i32;
    pub fn SHOpenFolderAndSelectItems(p:H,n:u32,c:H,f:u32)->i32;
    pub fn SHGetKnownFolderPath(id:&u128,flags:u32,token:H,out:&mut H)->i32;
}
#[link(name="ole32")]
extern "system"{
    pub fn CoTaskMemFree(p:H);
    pub fn ReleaseStgMedium(p:&mut Medium);
}
pub unsafe fn monitors()->Vec<Monitor>{
    unsafe extern "system" fn callback(h:H,_:H,_:H,p:H)->i32{
        // cbSize must be sizeof(MONITORINFO)=40, not sizeof(Monitor)
        // (which also carries dpi past the Win32 struct).
        let mut m=Monitor{size:40,dpi:96,..Default::default()};
        if GetMonitorInfoW(h,&mut m)!=0 {
            let (mut dx,mut dy)=(0u32,0u32);
            if GetDpiForMonitor(h,0,&mut dx,&mut dy)==0&&dx>=96{m.dpi=dx;}
            (*(p as *mut Vec<Monitor>)).push(m)
        }
        1
    }
    let mut v:Vec<Monitor>=vec![];
    EnumDisplayMonitors(0,0,callback,&mut v as *mut _ as H);
    if v.is_empty(){
        let mut work=R(0,0,1024,768);
        SystemParametersInfoW(48,0,&mut work,0);
        v.push(Monitor{work,bounds:work,dpi:96,..Default::default()})
    }
    v.sort_by_key(|m|m.flags&1==0);
    v
}
/// Resolve the saved display fingerprint against the displays present
/// now (upstream stickDisplayWorkArea + scale matching). Exact work
/// area/bounds win over the saved index, so the shelf returns to the
/// chosen screen after Windows reorders displays; identical twins
/// keep the saved index. No fingerprint or no plausible match falls
/// back to the clamped saved index, and the caller keeps the
/// fingerprint so a replugged display is picked up again.
pub fn resolve_display(displays:&[Monitor],fallback:usize,work:R,bounds:R,primary:bool,dpi:u32)->usize{
    if displays.is_empty(){return 0}
    let fallback=fallback.min(displays.len()-1);
    if work==R(0,0,0,0)&&bounds==R(0,0,0,0){return fallback}
    let size=|r:R|(r.2-r.0,r.3-r.1);
    let mut best=(fallback,0i32);
    for (i,m) in displays.iter().enumerate(){
        let mut score=0;
        if m.work==work{score+=40}else if size(m.work)==size(work){score+=10}
        if m.bounds==bounds{score+=40}else if size(m.bounds)==size(bounds){score+=10}
        if (m.flags&1!=0)==primary{score+=5}
        if dpi!=0&&m.dpi==dpi{score+=5}
        if i==fallback{score+=2}
        if score>best.1{best=(i,score)}
    }
    if best.1>=20{best.0}else{fallback}
}
#[cfg(test)]
mod tests{
    use super::*;
    fn mon(work:R,bounds:R,primary:bool,dpi:u32)->Monitor{
        Monitor{size:40,bounds,work,flags:if primary{1}else{0},dpi}
    }
    #[test]
    fn display_fingerprint_survives_reorder(){
        let primary=mon(R(0,0,1920,1040),R(0,0,1920,1080),true,96);
        let left=mon(R(-1920,0,0,1040),R(-1920,0,0,1080),false,144);
        // Saved as index 1, now enumerated first: fingerprint wins.
        let displays=[left,primary];
        assert_eq!(resolve_display(&displays,1,left.work,left.bounds,false,144),0);
        // Chosen display unplugged: clamped fallback, no panic.
        assert_eq!(resolve_display(&[primary],1,left.work,left.bounds,false,144),0);
        // Legacy settings without a fingerprint keep the saved index.
        assert_eq!(resolve_display(&displays,1,R(0,0,0,0),R(0,0,0,0),false,0),1);
        // Identical twins: saved index breaks the tie.
        let twins=[primary,primary];
        assert_eq!(resolve_display(&twins,1,primary.work,primary.bounds,true,96),1);
    }
    #[test]
    fn quns_states() {
        assert!(quns_fullscreen(3, false)); // D3D fullscreen game
        assert!(quns_fullscreen(4, false)); // presentation mode
        assert!(!quns_fullscreen(2, false)); // busy is NOT fullscreen (v0.4.19)
        assert!(!quns_fullscreen(2, true)); // desktop shell focus
        assert!(!quns_fullscreen(5, false)); // accepts notifications
        assert!(!quns_fullscreen(1, false)); // not present / locked
        assert!(!quns_fullscreen(0, false));
    }
}

// ── Fullscreen detection (upstream electron/main/fullscreen.ts) ────
// SHQueryUserNotificationState: 3 QUNS_RUNNING_D3D_FULL_SCREEN,
// 4 QUNS_PRESENTATION_MODE only. QUNS_BUSY (2) fires for ordinary
// maximized/busy apps and must never hide the bar or indicator.
#[link(name="shell32")]
extern "system"{
    fn SHQueryUserNotificationState(state:*mut i32)->i32;
}
#[link(name="user32")]
extern "system"{
    fn GetClassNameW(h:H,name:*mut u16,n:i32)->i32;
    fn CreateIconIndirect(info:*const IconInfo)->H;
}
pub fn quns_fullscreen(state:i32,_desktop_shell:bool)->bool{
    matches!(state,3|4)
}
unsafe fn desktop_shell_foreground()->bool{
    let fg=GetForegroundWindow();
    if fg==0{return false}
    let mut buf=[0u16;64];
    if GetClassNameW(fg,buf.as_mut_ptr(),64)<=0{return false}
    matches!(ws(&buf).as_str(),
        "Progman"|"WorkerW"|"Shell_TrayWnd"|"Shell_SecondaryTrayWnd"
        |"ImmersiveLauncher"|"MultitaskingViewFrame")
}
/// Cached 800ms (upstream monitor interval): the probe path asks on
/// 16ms ticks near the edge, and fullscreen state never needs that
/// rate. The call itself is in-process, no process spawn.
pub unsafe fn fullscreen_active()->bool{
    thread_local!{
        static CACHE:std::cell::Cell<Option<(std::time::Instant,bool)>>=
            const{std::cell::Cell::new(None)};
    }
    CACHE.with(|c|{
        if let Some((at,v))=c.get(){
            if at.elapsed().as_millis()<800{return v}
        }
        let mut state=0i32;
        let v=SHQueryUserNotificationState(&mut state)==0
            && quns_fullscreen(state,desktop_shell_foreground());
        c.set(Some((std::time::Instant::now(),v)));
        v
    })
}

// ── Taskbar theme + tray icon (upstream electron/main/tray.ts) ─────
// SystemUsesLightTheme is authoritative for the taskbar (Windows
// "Custom" mode can split app/taskbar themes): 1 = light taskbar
// needs a dark icon, 0 = dark taskbar needs a light icon.
#[link(name="advapi32")]
extern "system"{
    fn RegOpenKeyExW(k:H,sub:W,o:u32,sam:u32,out:&mut H)->i32;
    fn RegQueryValueExW(k:H,name:W,r:H,ty:*mut u32,data:*mut u8,cb:*mut u32)->i32;
}
pub unsafe fn taskbar_light()->bool{
    let mut key=0;
    if RegOpenKeyExW(0x80000001,w(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),0,0x0001,&mut key)!=0{
        return false;
    }
    let (mut ty,mut val,mut cb)=(0u32,0u32,4u32);
    let ok=RegQueryValueExW(key,w("SystemUsesLightTheme").as_ptr(),0,&mut ty,&mut val as *mut u32 as *mut u8,&mut cb)==0;
    RegCloseKey(key);
    ok && val==1
}
/// Procedural tray icon: three stacked layers + red accent (the app
/// mark), drawn dark-on-transparent for a light taskbar and light
/// for a dark one. Cached per variant; no asset files, no decode.
#[repr(C)]
struct IconInfo{f_icon:i32,x_hot:u32,y_hot:u32,mask:H,color:H}
pub unsafe fn tray_icon(light_taskbar:bool)->H{
    thread_local!{
        static ICONS:std::cell::Cell<(H,H)>=const{std::cell::Cell::new((0,0))};
    }
    ICONS.with(|c|{
        let (dark,light)=c.get();
        let hit=if light_taskbar{dark}else{light};
        if hit!=0{return hit}
        let made=make_tray_icon(light_taskbar);
        c.set(if light_taskbar{(made,light)}else{(dark,made)});
        made
    })
}
unsafe fn make_tray_icon(light_taskbar:bool)->H{
    #[link(name="gdi32")]
    extern "system"{
        fn CreateDIBSection(dc:H,info:*const u8,usage:u32,bits:&mut H,section:H,off:u32)->H;
        fn CreateBitmap(w:i32,h:i32,planes:u32,bpp:u32,bits:H)->H;
    }
    let (w,h)=(32i32,32i32);
    let mut info=[0u8;40];
    info[0]=40;
    info[4..8].copy_from_slice(&w.to_le_bytes());
    info[8..12].copy_from_slice(&(-h).to_le_bytes());
    info[12..14].copy_from_slice(&1u16.to_le_bytes());
    info[14..16].copy_from_slice(&32u16.to_le_bytes());
    let screen=GetDC(0);
    let mut bits:H=0;
    let bmp=CreateDIBSection(screen,info.as_ptr(),0,&mut bits,0,0);
    if bmp==0{ReleaseDC(0,screen);return 0}
    std::slice::from_raw_parts_mut(bits as *mut u32,(w*h) as usize).fill(0);
    let dc=CreateCompatibleDC(screen);
    let old=SelectObject(dc,bmp);
    let ink=if light_taskbar{0x18181b}else{0xf4f4f5};
    // Back layers first, front layer last, red accent on top.
    crate::art::panel_alpha(dc,R(11,3,29,21),10,120,ink);
    crate::art::panel_alpha(dc,R(7,7,25,25),10,180,ink);
    crate::art::panel(dc,R(3,11,21,29),10,ink);
    crate::art::panel(dc,R(20,20,29,29),9,0xe5484d);
    SelectObject(dc,old);
    DeleteDC(dc);
    ReleaseDC(0,screen);
    let mask=CreateBitmap(w,h,1,1,0);
    let icon=CreateIconIndirect(&IconInfo{f_icon:1,x_hot:0,y_hot:0,mask,color:bmp});
    DeleteObject(mask);
    DeleteObject(bmp);
    icon
}
pub unsafe fn icon()->H{
    let data=include_bytes!("../assets/copy-anything.ico");
    let mut best=None;
    for e in data[6..].chunks_exact(16).take(u16::from_le_bytes([data[4],data[5]]) as usize){
        let size=u32::from_le_bytes(e[8..12].try_into().unwrap()) as usize;
        let at=u32::from_le_bytes(e[12..16].try_into().unwrap()) as usize;
        if let Some(b)=data.get(at..at+size){
            best=Some(b); if e[0]==32 {break}
        }
    }
    best.map_or(0,|b|CreateIconFromResourceEx(b.as_ptr(),b.len() as u32,1,0x30000,32,32,0))
}
/// Open an http/https link in the default browser. Anything else is
/// refused here as well as in the menu, so no other scheme reaches
/// the shell. Returns false when Windows reports an error (<= 32).
pub unsafe fn open_url(url:&str)->bool{
    if !crate::model::is_web_link(url){return false}
    ShellExecuteW(0,w("open").as_ptr(),w(url.trim()).as_ptr(),std::ptr::null(),std::ptr::null(),1)>32
}
pub unsafe fn reveal(file:&str){
    let mut item=0;
    if SHParseDisplayName(w(file).as_ptr(),0,&mut item,0,0)>=0{
        SHOpenFolderAndSelectItems(item,0,0,0); CoTaskMemFree(item);
    }
}
pub unsafe fn downloads()->Option<std::path::PathBuf>{
    let mut ptr=0;
    if SHGetKnownFolderPath(&0x7b465e92c4396491_4565_123f_374de290,0,0,&mut ptr)<0{return None}
    let p=ptr as *const u16;
    let mut n=0;
    while *p.add(n)!=0{n+=1}
    let s=ws(std::slice::from_raw_parts(p,n));
    CoTaskMemFree(ptr);
    Some(s.into())
}
pub fn xy(l:H)->P{P(l as i16 as i32,(l>>16) as i16 as i32)}
pub fn contains(r:R,p:P)->bool{p.0>=r.0 && p.0<r.2 && p.1>=r.1 && p.1<r.3}
pub fn rgb(c:u32)->u32{(c&255)<<16 | c&0xff00 | c>>16}
pub unsafe fn font(px:i32,weight:i32,name:&str)->H{font_q(px,weight,name,5)}
/// Exact-size font, rendered by GDI at that size — text is never a
/// scaled bitmap. Quality 5 = CLEARTYPE_QUALITY (subpixel, hinted)
/// for opaque surfaces; 4 = ANTIALIASED_QUALITY (grayscale) for text
/// over the translucent Glass backdrop, where ClearType fringes.
pub unsafe fn font_q(px:i32,weight:i32,name:&str,quality:i32)->H{
    CreateFontW(-px.max(1),0,0,0,weight,0,0,0,0,0,0,quality as u32,0,w(name).as_ptr())
}

// ── Synthesized UI sounds (upstream soundEffects.ts recipes) ────────
// WAVs are rendered once from rich::synth_wav and cached; PlaySoundW
// plays from memory async, so no audio device stays open while idle
// (upstream suspends its AudioContext after 2 s for the same reason).
#[link(name="winmm")]
extern "system"{
    fn PlaySoundW(name:*const u8,module:H,flags:u32)->i32;
}
thread_local!{
    static SOUNDS:std::cell::RefCell<Vec<(crate::rich::Sound,Vec<u8>)>>=
        const{std::cell::RefCell::new(Vec::new())};
}
pub unsafe fn play_sound(sound:crate::rich::Sound){
    // Upstream repeat guard: same sound no closer than 25-30 ms.
    thread_local!{
        static LAST:std::cell::Cell<Option<(crate::rich::Sound,std::time::Instant)>>=
            const{std::cell::Cell::new(None)};
    }
    let now=std::time::Instant::now();
    let gap=if sound==crate::rich::Sound::Dial{25}else{30};
    if LAST.with(|l|{
        let prev=l.get();
        l.set(Some((sound,now)));
        prev.is_some_and(|(k,at)|k==sound && now.duration_since(at).as_millis()<gap)
    }){return}
    SOUNDS.with(|cache|{
        let mut cache=cache.borrow_mut();
        let at=match cache.iter().position(|(k,_)|*k==sound){
            Some(i)=>i,
            None=>{cache.push((sound,crate::rich::synth_wav(sound)));cache.len()-1}
        };
        // SND_ASYNC | SND_MEMORY | SND_NODEFAULT. The cached buffer
        // outlives playback; a new sound simply replaces the old.
        PlaySoundW(cache[at].1.as_ptr(),0,0x1|0x4|0x2);
    });
}
