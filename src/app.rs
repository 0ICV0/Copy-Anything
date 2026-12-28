//! Native shelf host. Only the normal mode registers a clipboard listener.
use crate::{canvas::Canvas,io,labels::NAMES,model::*,native::*,prefs::*,shelf::*,ui::{age_label,push_recent,spring_step,union_rect,Action,GlassMenu,MenuRow,Ui,View},win::*};
use std::{cell::RefCell,fs,path::{Path,PathBuf},time::Instant};
use Action::*;

#[link(name="user32")]
extern "system" {fn FindWindowW(class:W,title:W)->H;fn MonitorFromPoint(pt:P,flags:u32)->H;}
#[link(name="shcore")]
extern "system" {fn GetDpiForMonitor(m:H,kind:i32,x:*mut u32,y:*mut u32)->i32;}
const REOPEN:u32=0x8003;
const TRAY:u32=0x8001;
const PROBE:H=1;
const FRAME:H=2;
const CAPTURE:H=3;
const TOAST:H=4;
const SAVE:H=5;
const CLEAN:H=6;
const INDICATOR:H=7;
const REFRESH:H=8;
const TRACK:H=9;
const COPIED:H=10;
const SCROLL:H=11;
const POLL:H=12;
const ANIM:H=13;
/// Internal dispatch key for the blade spring tick; never armed as a
/// timer — the single FRAME clock drives it (see frame_tick).
const SPRING:H=14;
const DROP_RETRY:H=15;
const RETRY:u32=0x8002;
const NOACT:u32=0x08000000;
const POPUP:u32=0x80000000;
const EDGE_CLASS:&str="RustDrop.Shelf.1";
thread_local!{static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
thread_local!{
    /// Dropped cards that arrived while APP was borrowed (modal menu /
    /// own drag pumping messages); drained by the DROP_RETRY timer so
    /// a drop is never lost or leaked.
    static PENDING_DROP:RefCell<Option<H>>=const{RefCell::new(None)};
}
fn diag(path:&Path,msg:&str){use std::io::Write;let f=path.join("diag.log");if std::fs::metadata(&f).map(|m|m.len()>262144).unwrap_or(false){let _=std::fs::remove_file(&f);}if let Ok(mut o)=std::fs::OpenOptions::new().create(true).append(true).open(f){let _=writeln!(o,"{} {msg}",now());}}
fn indicator_icon(edge:usize,dpi:i32,r:R)->(R,i32){
    let unit=|n:i32|(n*dpi+48)/96;
    let (cx,cy)=match edge{0=>(unit(25),r.3/2),1=>(r.2-unit(25),r.3/2),_=>(r.2/2,unit(25))};
    let half=unit(15);
    (R(cx-half,cy-half,cx+half,cy+half),unit(26))
}

fn should_capture(seq:u32,seen:u32,owner_is_self:bool,pause:bool,demo:bool)->bool{!demo&&!pause&&seq!=seen&&!owner_is_self}

/// Close hysteresis (upstream useEdgeHover): for the 270px blade the panel
/// is clearly inside at depth <=255 and only starts closing beyond 290.
/// Generalized to any panel depth: keep-open at depth-15, start-close at
/// depth+20; the 35px dead band between neither starts nor cancels the
/// grace timer, so hovering on the boundary cannot flicker it.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Hysteresis{Inside,DeadBand,Outside}
fn hysteresis(depth:f64,along_out:f64,panel_depth:f64)->Hysteresis{
    if depth>panel_depth+20.||along_out>20.{Hysteresis::Outside}
    else if depth<=panel_depth-15.&&along_out<=0.{Hysteresis::Inside}
    else{Hysteresis::DeadBand}
}
/// Edge-bar swell target: grows as the cursor (or a drag, proxied by a
/// held mouse button) approaches the bar, full swell on contact.
fn bar_swell_target(dist:f64,dragging:bool)->f64{
    if dragging&&dist<96.{1.}else{(1.-dist/64.).clamp(0.,1.)}
}
/// Content veil alpha behind the blade shape: content dims first on
/// close and fades in behind the growing shape on open (upstream Panel).
fn veil_alpha(progress:f64)->u32{((1.-progress.clamp(0.,1.))*170.) as u32}
/// Blade shape animation state: (last frame, opening, progress, velocity).
type Anim=(Instant,bool,f64,f64);

// A stock edit control handles a few clipboard commands synchronously, before
// the application message loop. Prevent those routes in the isolated demo too.
#[link(name="comctl32")]
extern "system"{
    fn SetWindowSubclass(h:H,proc:unsafe extern "system" fn(H,u32,H,H,usize,usize)->H,id:usize,data:usize)->i32;
    fn DefSubclassProc(h:H,m:u32,a:H,b:H)->H;
}
unsafe extern "system" fn isolated_edit(h:H,m:u32,a:H,b:H,_:usize,_:usize)->H{
    if matches!(m,0x7b|0x300..=0x302) || (m==0x102 && matches!(a,3|22|24)){return 0}
    DefSubclassProc(h,m,a,b)
}
struct App {
    h:H,edit:H,edit_font:H,icon:H,taskbar:u32,
    prefs:Prefs,s:Shelf,u:Ui,path:PathBuf,dir:PathBuf,dirty:bool,locked:bool,recovered:bool,
    monitor:Monitor,displays:Vec<Monitor>,rect:R,dpi:i32,
    showing:bool,held:bool,armed:bool,beacon:bool,target:H,
    inside:Option<Instant>,left:Option<Instant>,anim:Option<Anim>,pending_beacon:bool,closed_at:Option<Instant>,
    // Closed edge bar: visible thin strip, swell 0..1 on approach.
    bar:bool,swell:f64,shape:f64,
    // Dirty-rect redraw: pending logical rect, force flag, last paint sig.
    dirty_rect:Option<R>,force_paint:bool,last_sig:u64,anim_last:Option<Instant>,
    press:Option<(Action,P)>,dragging:bool,seen:u32,retries:u32,registered:bool,beacon_at:Option<Instant>,beacon_rect:R,
    // Clipboard settle/coalesce/absorb (model::capture_decision):
    // last inserted capture + when, latest sequence-bump time, and
    // incomplete-read retries for the pending settle. Timers only;
    // idle cost is zero.
    last_key:Option<CaptureKey>,last_at:Option<Instant>,bump_at:Option<Instant>,incomplete:u32,settling:bool,
    // Perf caches: current PROBE interval (0 = no timer), last applied
    // panel geometry (window rect, region rect, edge, dpi) and beacon
    // geometry (rect, progress milli, edge, dpi, thickness). Unchanged
    // geometry skips SetWindowRgn/SetWindowPos and the repaint.
    probe_ms:u32,pos_cache:Option<(R,R,usize,i32,Option<R>)>,beacon_cache:Option<(R,i32,usize,i32,usize)>,
    // One 16ms frame clock (FRAME) drives blade spring, ui anims,
    // smooth scroll, press tracking, fast probe and beacon phases.
    frame_on:bool,anim_active:bool,scroll_active:bool,track_active:bool,beacon_hold:bool,
    // In-panel glass menu: what the open menu acts on, and the last
    // mouse position (menu anchor) in logical panel coordinates.
    pending_menu:Option<PendingMenu>,mouse_pt:P,
    // OLE drop target (drop.rs): registration handle, whether the
    // current external drag opened the shelf (so DragLeave closes it
    // again), and whether a drag is hovering (probe must not auto-hide
    // the shelf from under an in-progress drag).
    drop_target:H,drop_opened:bool,drop_hover:bool,
}
/// What an open glass menu will act on when a row is picked.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum PendingMenu{Card(usize,Option<usize>),Clear,Font,Lang,Edit(usize,usize)}
/// Upstream CardMenu icon per row id.
fn menu_icon(id:usize)->&'static str{
    match id{1=>"clipboard",2=>"copy",3=>"textT",4|18=>"link",5..=7=>"palette",
        8=>"files",9=>"folderOpen",10=>"downloadSimple",11=>"stack",12=>"arrowsClockwise",
        13=>"arrowsOutSimple",14=>"pushPin",15|16=>"clipboardText",17=>"x",_=>""}
}
fn glass_rows(items:Vec<(usize,String,bool)>)->Vec<MenuRow>{
    items.into_iter().map(|(id,label,on)|{
        if id==0{MenuRow::sep()}else{
            let mut r=MenuRow::new(id,label,menu_icon(id));r.on=on;r.danger=id==17;r
        }
    }).collect()
}
// An unreadable primary file must never be overwritten. A second encrypted
// journal holds only new captures until the primary can be decrypted again.
fn recover(path:&Path)->(Vec<Card>,bool,bool){
    let pending=path.join("pending.bin");
    let original=io::load(&path.join("history.bin"));
    let mut extra=io::load(&pending).unwrap_or_default();
    let Some(mut history)=original else{return (extra,true,false)};
    let recovered=!extra.is_empty();
    if recovered {
        history.retain(|c| !extra.iter().any(|e| e.parts==c.parts));
        extra.append(&mut history);
        return (extra,false,true)
    }
    (history,false,false)
}
fn demo_image(index:usize)->Vec<u8>{
    // Synthetic desktop scenes, each with a distinct landscape and window.
    let (width,height)=(480i32,270i32);
    let mut bitmap=vec![0u8;40];
    bitmap[0]=40;
    bitmap[4..8].copy_from_slice(&width.to_le_bytes());
    bitmap[8..12].copy_from_slice(&height.to_le_bytes());
    bitmap[12]=1;bitmap[14]=32;
    let (sky,light,rock,water)=[
        (0x343477,0xffb477,0x49365c,0x9c6682),
        (0x125978,0xa9e8cf,0x124857,0x279c9c),
        (0x782960,0xff9070,0x45234b,0xad465b),
        (0x253361,0x8a9ee6,0x252043,0x53569a)
    ][index];
    let blend=|a:i32,b:i32,t:i32|{
        let mut c=0;
        for n in [0,8,16]{c|=((((a>>n)&255)*(255-t)+((b>>n)&255)*t)/255)<<n}
        c
    };
    let i=index as i32;
    for y in (0..height).rev(){
        for x in 0..width{
            let sx=320-i*51;let sy=89+i*12;
            let mut c=blend(sky,light,(y*255/182).min(255));
            if (x-sx).pow(2)+(y-sy).pow(2)<31*31 {c=0xffedbf}
            for j in 0..3{
                let wave=(((x+i*57+j*84) as f64)/(42.+j as f64*9.)).sin()*24.;
                let ridge=(x-222+j*62-i*48).abs()/6+wave as i32+94+j*34;
                if y>ridge{c=blend(rock,light,95-j*43)}
            }
            if y>=204{
                c=blend(water,rock,(y-204)*2);
                let ripple=(x*31+y*97+x*y/13)%61;
                if (x-sx).abs()<ripple && y%5<2 {c=blend(c,light,128)}
            }
            if y<15 {c=blend(c,0x12121b,190)}
            if y==7 && (12..=41).contains(&x) && (x-12)%10<5{c=0xf6f1ea}
            if y>245 && (173..307).contains(&x) {c=blend(c,0x111222,100)}
            if y>249 && y<263 && (180..300).contains(&x) && (x-180)%20<13{
                c=[0x8189fd,0xfe906f,0xffce70,0x71dcc5,0x92c9fa,0xeaecfc][((x-180)/20) as usize]
            }
            bitmap.extend([c as u8,(c>>8) as u8,(c>>16) as u8,255]);
        }
    }
    unsafe{png(&bitmap).unwrap_or_else(||io::fake(index as u8*54))}
}
fn sample()->Vec<Card>{
    let mut cards:Vec<_>=(0..4).map(|i|Card::new(vec![Part::Png(demo_image(i))])).collect();
    cards.push(Card::new(vec![Part::Text("ملاحظات اليوم  ·  Project Atlas 2026".into())]));
    cards.push(Card::new(vec![Part::Text("#8B5CF6".into())]));
    cards.push(Card::new(vec![Part::Text("https://example.org/design?utm_source=demo".into())]));
    cards.push(Card::new(vec![Part::Text("fn main() {\n    println!(\"مرحبا\");\n}".into())]));
    cards.push(Card::new(vec![Part::Text("نص منسّق للتجربة".into()),
        Part::Html("<p>نص <b>منسّق</b> للتجربة</p>".into())]));
    cards
}
fn geometry(p:&Prefs,m:Monitor,dpi:i32,view:View)->R{
    let R(x,y,b,h)=m.work;
    let (sw,sh)=(b-x,h-y);
    let px=|i:i32|i*dpi/96;
    let top=p.edge==2;
    let (width,height)=match view {
        View::Main if top=>((sw-px(60)).max(px(320)).min(px(1080)),px(320)),
        View::Main=>(px(270), (sh*p.height as i32/100).max(px(340))),
        View::Preview(_) if top=>(px(480),px(620)),
        View::Preview(_)=>(px(722),(sh*p.height as i32/100).max(px(340))),
        View::Settings(_) if top=>((sw-px(60)).max(px(320)).min(px(1080)),px(320)),
        View::Settings(_)=>(px(292),px(590)),
        View::Tour(_)=>(px(380),px(480)),
        View::WhatsNew=>(px(340),px(520)),
        View::Emoji(_)=>(px(316),px(420)),
    };
    let (width,height)=(width.min(sw),height.min(sh));
    let left=match p.edge{0=>x,1=>b-width,_=>x+(sw-width)*p.align_h as i32/100};
    let up=if top{y}else{y+(sh-height)*p.align as i32/100};
    R(left,up,left+width,up+height)
}
fn zone(r:R,p:&Prefs)->R{
    let R(x,y,b,h)=r;
    // Original: 3px bar, length 25% of screen; panel is 50% of screen,
    // so zone% is of the screen, not of the panel. Thickness floor 6px
    // physical so the strip stays pointable at any DPI.
    let thick=(p.thickness as i32).max(6);
    if p.edge==2{
        let want=if p.zone<35{275}else if p.zone<55{400}else{575};
        let len=want.min(b-x);
        let a=x+(b-x-len)*p.trigger as i32/2;
        R(a,y,a+len,y+thick)
    }else{
        let len=((h-y)*p.zone as i32*2/100).min(h-y);
        let a=y+(h-y-len)*p.trigger as i32/2;
        let l=if p.edge==0{x}else{b-thick};
        R(l,a,l+thick,a+len)
    }
}
unsafe fn key(k:i32)->bool{GetAsyncKeyState(k)<0}
/// Allocation-free Action signature for paint_sig (no format!/Debug).
fn action_sig(a:Action)->u64{
    let (disc,payload):(u64,u64)=match a{
        Idle=>(0,0),Close=>(1,0),Back=>(2,0),Settings=>(3,0),Search=>(4,0),
        Reset=>(5,0),Clear=>(6,0),Filter(k)=>(7,k as u64),Emoji(k)=>(8,k as u64),
        Body(i)=>(9,i as u64),Piece(i,j)=>(10,(i as u64)<<20|j as u64),
        Select(i)=>(11,i as u64),Stack=>(12,0),Deselect=>(13,0),SelectAll=>(14,0),
        Preview(i)=>(15,i as u64),Copy(i)=>(16,i as u64),Pin(i)=>(17,i as u64),
        Menu(i)=>(18,i as u64),Remove(i)=>(19,i as u64),Split(i)=>(20,i as u64),
        SaveNote=>(21,0),CancelNote=>(22,0),Category(k)=>(23,k as u64),
        Symbol(i)=>(24,i as u64),SkinTone(k)=>(25,k as u64),EmojiSearch=>(26,0),
        ClearRecents=>(27,0),Tab(k)=>(28,k as u64),Guide=>(29,0),
        Pick(k,i)=>(30,(k.len() as u64)<<20|i as u64),Slide(k)=>(31,k.len() as u64),
        Setting(k)=>(32,k.len() as u64),Collapse=>(33,0),Top=>(34,0),
        Next=>(35,0),Prev=>(36,0),Skip=>(37,0),
        MenuItem(i)=>(38,i as u64),ColorFormat(i)=>(39,i as u64),Batch(b)=>(40,b as u64),Tag(i,j)=>(41,(i as u64)<<20|j as u64),BatchDelete=>(42,0),
    };
    // String payloads (Pick/Slide/Setting keys) are &'static str from a
    // fixed set; length+discriminant plus the key bytes keep them apart.
    let mut h=disc.wrapping_mul(0x100000001b3)^payload;
    if let Pick(k,_)|Slide(k)|Setting(k)=a{
        for b in k.bytes(){h^=b as u64;h=h.wrapping_mul(0x100000001b3);}
    }
    h
}
unsafe fn popup(h:H,items:&[(usize,String,bool)],rtl:bool)->usize{
    let mut pt=P::default();GetCursorPos(&mut pt);
    let menu=CreatePopupMenu();
    if menu==0{return 0}
    for (id,label,on) in items {
        AppendMenuW(menu,if *id==0{0x800}else if *on{8}else{0},*id as H,w(label).as_ptr());
    }
    SetForegroundWindow(h);
    let id=TrackPopupMenu(menu,0x182|if rtl{0x8000}else{0},pt.0,pt.1,0,h,0);
    DestroyMenu(menu);PostMessageW(h,0,0,0);
    id as usize
}
impl App{
    unsafe fn new(h:H,icon:H,demo:bool)->Self{
        let dpi=GetDpiForWindow(h).max(96) as i32;
        let path=if demo{std::env::current_exe().unwrap_or_default().parent().unwrap_or(Path::new(".")).join("RustDropDemo")}else{home()};
        let dir=path.join("Transfers");
        let mut prefs=Prefs::default();
        let mut locked=false;
        let mut recovered=false;
        let mut s=Shelf::default();
        let mut view=View::Main;
        if demo{s.cards=sample()}else{
            let _=fs::create_dir_all(&dir);io::clean(&dir);
            match fs::read_to_string(path.join("settings")){
                Ok(raw)=>if let Some(p)=Prefs::parse(&raw){prefs=p}else{prefs.pause=true},
                Err(e) if e.kind()==std::io::ErrorKind::NotFound=>view=View::Tour(0),
                Err(_)=>prefs.pause=true,
            }
            (s.cards,locked,recovered)=recover(&path);
            if prefs.forget{s.cards.retain(|c|c.keep());s.touch()}
            if prefs.expiry>0{s.prune(prefs.expiry as u64,false,now())}
            trim(&mut s.cards,prefs.limit);
        }
        if prefs.lang_system{prefs.lang=system_lang();}
        let displays=monitors();
        // Fingerprint first, saved index only as fallback/tiebreak:
        // the shelf returns to the chosen display after a reboot or
        // replug reorders them (upstream stickDisplayWorkArea).
        prefs.monitor=resolve_display(&displays,prefs.monitor,
            R(prefs.display_work[0],prefs.display_work[1],prefs.display_work[2],prefs.display_work[3]),
            R(prefs.display_bounds[0],prefs.display_bounds[1],prefs.display_bounds[2],prefs.display_bounds[3]),
            prefs.display_primary,prefs.display_dpi);
        let monitor=displays[prefs.monitor];
        if prefs.display_fingerprint_empty(){
            prefs.remember_display(monitor.work,monitor.bounds,monitor.flags&1!=0,monitor.dpi);
        }
        // Welcome tour once per tour version (upstream
        // onboardingVersion), not only on a missing settings file.
        if !demo&&prefs.onboarding<1{view=View::Tour(0);}
        let mut edit=CreateWindowExW(0,w("EDIT").as_ptr(),w("").as_ptr(),0x40000080,0,0,0,0,h,100,GetModuleHandleW(0),0);
        if demo && SetWindowSubclass(edit,isolated_edit,1,0)==0{
            // Fail closed if Windows could not isolate the native edit box.
            DestroyWindow(edit);edit=0;
        }
        let edit_font=font(14*dpi/96,400,crate::fonts::face(prefs.font_id));
        SendMessageW(edit,0x30,edit_font,0);
        SendMessageW(edit,0xc5,512,0);
        let mut u=Ui{demo,view,blocked:locked,..Ui::default()};
        if !demo{
            // Emoji recents + skin tone, plain text beside settings.
            if let Ok(raw)=fs::read_to_string(path.join("emoji-prefs")){
                let mut lines=raw.lines();
                if let Some(tone)=lines.next().and_then(|l|l.strip_prefix("tone=")).and_then(|v|v.parse::<usize>().ok()){
                    u.emoji_tone=tone.min(5);
                }
                u.emoji_recents=lines.filter(|l|!l.is_empty()&&l.len()<80).take(77).map(|l|l.to_string()).collect();
            }
        }
        Self{h,edit,edit_font,icon,taskbar:RegisterWindowMessageW(w("TaskbarCreated").as_ptr()),
            prefs,s,u,path,dir,dirty:recovered,locked,recovered,monitor,displays,rect:R::default(),dpi,showing:false,held:false,
            armed:true,beacon:false,target:0,inside:None,left:None,anim:None,pending_beacon:false,closed_at:None,press:None,dragging:false,seen:0,retries:0,registered:false,beacon_at:None,beacon_rect:R(0,0,0,0),
            last_key:None,last_at:None,bump_at:None,incomplete:0,settling:false,
            bar:false,swell:0.,shape:0.,dirty_rect:None,force_paint:true,last_sig:0,anim_last:None,
            probe_ms:0,pos_cache:None,beacon_cache:None,frame_on:false,anim_active:false,scroll_active:false,track_active:false,beacon_hold:false,pending_menu:None,mouse_pt:P(24,120),drop_target:0,drop_opened:false,drop_hover:false}
    }
    unsafe fn start(&mut self){
        self.tray(0);
        if !self.u.demo{
            if self.prefs.launch{set_launch_at_login(true);}
            self.register();
            if !self.registered{
                let orig=self.prefs.mods;
                self.prefs.mods=3;self.register();
                if !self.registered{self.prefs.mods=orig}
            }
            self.seen=GetClipboardSequenceNumber();
            let listener=AddClipboardFormatListener(self.h);diag(&self.path,&format!("start listener={listener} pause={} beacon={}",self.prefs.pause,self.prefs.beacon));
            // Clipboard listener is primary; POLL is only a 60s fallback
            // for a lost WM_CLIPBOARDUPDATE, not the main path.
            SetTimer(self.h,POLL,if listener==0{500}else{60000},0);
            // OLE drop target accepts text/links/images/files and
            // opens the shelf on DragEnter; WM_DROPFILES stays only
            // as the fallback when OLE registration is refused.
            self.drop_target=crate::drop::register(self.h,self.dir.clone());
            if self.drop_target==0{DragAcceptFiles(self.h,1);}
            if self.prefs.expiry>0{SetTimer(self.h,CLEAN,600000,0);}
            if self.dirty || self.prefs.forget || self.prefs.expiry>0{self.changed()}
        }
        self.layout();
        self.open(true);
    }
    unsafe fn register(&mut self){
        if self.u.demo{return}
        if self.registered{UnregisterHotKey(self.h,1);}
        self.registered=RegisterHotKey(self.h,1,0x4000|self.prefs.mods,self.prefs.key)!=0;
    }
    unsafe fn tray(&self,mode:u32){
        let mut data:Tray=std::mem::zeroed();
        data.size=std::mem::size_of::<Tray>() as u32;
        data.hwnd=self.h;data.id=1;data.flags=7;data.msg=TRAY;
        // Dark mark on a light taskbar, light mark on a dark one
        // (upstream tray.ts); falls back to the app icon.
        let variant=tray_icon(taskbar_light());
        data.icon=if variant!=0{variant}else{self.icon};
        let brand="Copy Anything";
        SetWindowTextW(self.h,w(brand).as_ptr());
        let mut title=if self.u.demo{format!("{brand} · Demo")}else{format!("{brand}  ·  {}",self.prefs.shortcut())};
        if !self.registered && !self.u.demo{title=brand.into()}
        if self.prefs.pause{title.push_str("  ⏸")}
        for (d,c) in data.tip.iter_mut().zip(title.encode_utf16()){*d=c}
        Shell_NotifyIconW(mode,&data);
    }
    unsafe fn redraw(&mut self){
        // Full invalidation only: paint() skips the frame entirely
        // when the state signature is unchanged. Callers whose change
        // is not captured by the signature use redraw_force().
        self.dirty_rect=None;
        InvalidateRect(self.h,0,0);
    }
    /// Explicit force path: geometry/settings/card mutations and the
    /// periodic age-label refresh, where the signature cannot see
    /// everything that changed (DPI, file sizes on disk, card age).
    unsafe fn redraw_force(&mut self){
        self.force_paint=true;
        self.redraw();
    }
    /// Invalidate only a logical rect (dirty-rect redraw).
    unsafe fn redraw_rect(&mut self,r:R){
        if self.force_paint{return}
        self.dirty_rect=union_rect(self.dirty_rect,r);
        let px=|n:i32|n*self.dpi/96;
        let phys=R(px(r.0),px(r.1),px(r.2),px(r.3));
        InvalidateRect(self.h,&phys as *const R as H,0);
    }
    unsafe fn redraw_action(&mut self,old:Action,new:Action){
        let mut dirty:Option<R>=None;
        for a in [old,new]{
            if let Some((r,_))=self.u.hits.iter().find(|(_,x)|*x==a){
                dirty=union_rect(dirty,R(r.0-4,r.1-8,r.2+4,r.3+6));
            }
        }
        match dirty{Some(r)=>self.redraw_rect(r),None=>self.redraw()}
    }
    unsafe fn start_anim(&mut self){
        if self.prefs.motion{
            if self.anim_last.is_none(){self.anim_last=Some(Instant::now());}
            self.anim_active=true;self.ensure_frame();
        }else{
            self.u.snap_anims();self.anim_last=None;self.anim_active=false;self.redraw();
        }
    }
    unsafe fn save_emoji_prefs(&self){
        if self.u.demo{return}
        let mut raw=format!("tone={}\n",self.u.emoji_tone);
        for g in &self.u.emoji_recents{raw.push_str(g);raw.push('\n');}
        let _=fs::write(self.path.join("emoji-prefs"),raw);
    }
    unsafe fn changed(&mut self){
        if self.prefs.motion{self.u.arm_flip();}
        self.redraw_force();
        if !self.u.demo{self.dirty=true;SetTimer(self.h,SAVE,320,0);}
    }
    unsafe fn flush(&mut self){
        if self.u.demo || !self.dirty{return}
        let name=if self.locked{"pending.bin"}else{"history.bin"};
        if self.locked && self.path.join(name).exists() && io::load(&self.path.join(name)).is_none(){self.u.blocked=true;return}
        if io::store(&self.path.join(name),&self.s.cards){
            self.dirty=false;self.u.blocked=self.locked;
            if self.recovered && !self.locked {
                self.recovered=fs::remove_file(self.path.join("pending.bin")).is_err();
            }
        }
        else{self.u.blocked=true}
        self.redraw()
    }
    /// Re-enumerate displays and re-resolve the chosen one by
    /// fingerprint; the fingerprint itself is kept when the chosen
    /// display is absent so replugging restores it.
    unsafe fn refresh_displays(&mut self){
        self.displays=monitors();
        self.prefs.monitor=resolve_display(&self.displays,self.prefs.monitor,
            R(self.prefs.display_work[0],self.prefs.display_work[1],self.prefs.display_work[2],self.prefs.display_work[3]),
            R(self.prefs.display_bounds[0],self.prefs.display_bounds[1],self.prefs.display_bounds[2],self.prefs.display_bounds[3]),
            self.prefs.display_primary,self.prefs.display_dpi);
        self.monitor=self.displays[self.prefs.monitor];
        if self.prefs.display_fingerprint_empty(){
            let m=self.monitor;
            self.prefs.remember_display(m.work,m.bounds,m.flags&1!=0,m.dpi);
        }
    }
    unsafe fn prefs_save(&mut self){
        if !self.u.demo && !self.prefs.save(&self.path.join("settings")){
            self.toast(self.prefs.t("ca.couldNotSaveSettings"));
        }
    }
    unsafe fn sound(&self,sound:crate::rich::Sound){
        if self.prefs.sound && !self.u.demo{play_sound(sound);}
    }
    unsafe fn toast(&mut self,msg:&str){
        if self.u.toast.is_empty()||self.u.toast_out{self.u.toast_t=0.;self.u.toast_v=0.;}
        self.u.toast=msg.into();self.u.toast_out=false;
        SetTimer(self.h,TOAST,1700,0);self.start_anim();
        let (w,h)=(self.u.width,self.u.height);
        self.redraw_rect(R(0,h-64,w,h));
    }
    // The copied check-mark always expires on its own timer, whether or
    // not a toast happens to be showing at the same time.
    unsafe fn mark_copied(&mut self,index:Option<usize>){
        self.u.copied=index;
        if index.is_some(){SetTimer(self.h,COPIED,1700,0);}else{KillTimer(self.h,COPIED);}
    }
    unsafe fn refresh_font(&mut self){
 let next=font(14*self.dpi/96,400,crate::fonts::face(self.prefs.font_id));
 if next!=0{SendMessageW(self.edit,0x30,next,1);DeleteObject(self.edit_font);self.edit_font=next;}
 }
 unsafe fn layout(&mut self){
        // DPI follows the selected monitor, not wherever the window last was.
        let b=self.monitor.bounds;
        let m=MonitorFromPoint(P((b.0+b.2)/2,(b.1+b.3)/2),2);
        let (mut dx,mut dy)=(0u32,0u32);
        if m!=0 && GetDpiForMonitor(m,0,&mut dx,&mut dy)==0 && dx>=96{self.dpi=dx as i32;}
        self.rect=geometry(&self.prefs,self.monitor,self.dpi,self.u.view);
        let R(x,y,b,h)=self.rect;
        self.u.width=(b-x)*96/self.dpi;self.u.height=(h-y)*96/self.dpi;
        let progress=if self.bar&&!self.showing&&self.anim.is_none(){0.}else if self.showing||self.anim.is_some(){self.shape}else{1.};
        self.position(progress);
        self.redraw_force()
    }
    /// Blade rect in logical client coords at a shape progress, for
    /// dirty-rect invalidation and bar painting.
    fn blade_rect(&self,progress:f64)->R{
        let p=progress.clamp(0.,1.);
        let bar=(self.prefs.thickness as f64).max(3.);
        let (w,h)=(self.u.width as f64,self.u.height as f64);
        let z=zone(self.rect,&self.prefs);
        let (a0,a1,len)=if self.prefs.edge==2{
            ((z.0-self.rect.0) as f64*96./self.dpi as f64,(z.2-self.rect.0) as f64*96./self.dpi as f64,w)
        }else{
            ((z.1-self.rect.1) as f64*96./self.dpi as f64,(z.3-self.rect.1) as f64*96./self.dpi as f64,h)
        };
        // Closed bar swells on approach: +10px thick, +14% long (upstream
        // EdgeDragCue), only while fully closed.
        let swell=if p<0.001{self.swell}else{0.};
        let depth=bar+10.*swell+((if self.prefs.edge==2{h}else{w})-bar)*p;
        let grow=(a1-a0)*0.07*swell;
        let start=(a0-grow)*(1.-p);
        let end=a1+grow+(len-a1-grow)*p;
        let (d,a,b)=(depth.round() as i32,start.round() as i32,end.round() as i32);
        match self.prefs.edge{
            0=>R(0,a,d,b),
            1=>R(self.u.width-d,a,self.u.width,b),
            _=>R(a,0,b,d),
        }
    }
    unsafe fn position(&mut self,progress:f64){
        self.shape=progress;
        let R(x,y,b,h)=self.rect;
        let (width,height)=(b-x,h-y);
        if width<=0||height<=0{return}
        // The window stays anchored at the panel rect; the region is the
        // blade growing out of the edge bar (upstream clip-path), so at
        // progress 0 only the thin visible edge bar remains and spring
        // overshoot is clipped by the window instead of sliding past it.
        let logical=self.blade_rect(progress);
        let px=|n:i32|n*self.dpi/96;
        let r=R(px(logical.0),px(logical.1),px(logical.2),px(logical.3));
        // Unchanged window+region: skip SetWindowRgn/SetWindowPos.
        let fly=match self.u.view{
            View::Preview(i) if self.prefs.edge!=2 && self.u.width>=552 && progress>=0.999=>
                Some(crate::ui::flyout(&self.s,i,self.u.width,self.u.height,&self.prefs)),
            _=>None,
        };
        let key=(self.rect,r,self.prefs.edge,self.dpi,fly);
        if self.pos_cache==Some(key){return}
        self.pos_cache=Some(key);self.beacon_cache=None;
        let d=(48*self.dpi/96).min(r.2-r.0).min(r.3-r.1).max(2);
        let rounded=CreateRoundRectRgn(r.0,r.1,r.2+1,r.3+1,d,d);
        // Square off the screen-edge side; round only the inner corners
        // and the bar's tapered ends.
        let strip=24*self.dpi/96;
        let square=match self.prefs.edge{
            0=>CreateRectRgn(r.0,r.1,(r.0+strip).min(r.2),r.3),
            1=>CreateRectRgn((r.2-strip).max(r.0),r.1,r.2,r.3),
            _=>CreateRectRgn(r.0,r.1,r.2,(r.1+strip).min(r.3)),
        };
        CombineRgn(rounded,rounded,square,2);DeleteObject(square);
        if let Some(f)=fly{
            let sx=if self.prefs.edge==1{width-px(270)}else{0};
            let shelf=CreateRectRgn(sx,0,sx+px(270),height);
            CombineRgn(rounded,rounded,shelf,1);DeleteObject(shelf);
            let inner=CreateRoundRectRgn(sx,0,sx+px(270)+1,height+1,d,d);
            CombineRgn(rounded,rounded,inner,1);DeleteObject(inner);
            let strip=if sx==0{0}else{width-px(24)};
            let flat=CreateRectRgn(strip,0,strip+px(24),height);
            CombineRgn(rounded,rounded,flat,2);DeleteObject(flat);
            let pop=CreateRoundRectRgn(px(f.0),px(f.1),px(f.2)+1,px(f.3)+1,px(36),px(36));
            CombineRgn(rounded,rounded,pop,2);DeleteObject(pop);
        }
        if SetWindowRgn(self.h,rounded,1)==0{DeleteObject(rounded);}
        SetWindowPos(self.h,-1,x,y,width,height,0x10);
    }
    /// Closed state: the thin edge bar stays visible (never a full hide),
    /// except over a fullscreen app when protection is on.
    unsafe fn show_bar(&mut self){
        self.bar=true;self.showing=false;self.swell=0.;
        self.rect=geometry(&self.prefs,self.monitor,self.dpi,View::Main);
        let R(x,y,b,h)=self.rect;
        self.u.width=(b-x)*96/self.dpi;self.u.height=(h-y)*96/self.dpi;
        self.position(0.);
        if self.prefs.fullscreen&&self.is_fullscreen(){ShowWindow(self.h,0);}
        else{ShowWindow(self.h,4);}
        self.redraw();self.probe_timer();
    }
    /// Arm PROBE at `ms` (0 = off), skipping SetTimer when the
    /// interval is unchanged so the periodic timer is not reset
    /// (and no syscall is made) on every probe tick.
    unsafe fn set_probe(&mut self,ms:u32){
        if self.probe_ms==ms{return}
        self.probe_ms=ms;
        // 16ms probing rides the frame clock; slower tiers keep PROBE.
        if ms==16{KillTimer(self.h,PROBE);self.ensure_frame();}
        else if ms==0{KillTimer(self.h,PROBE);}
        else{SetTimer(self.h,PROBE,ms,0);}
    }
    unsafe fn probe_timer(&mut self){
        if self.showing{self.set_probe(55);}
        else if self.prefs.hover||self.bar{self.set_probe(16);}
        else{self.set_probe(0);}
    }
    unsafe fn animate(&mut self,opening:bool){
        // Real damped spring (upstream flyout: stiffness 500, damping 32,
        // mass 0.5), carrying velocity across direction changes.
        let (x,v)=self.anim.map_or((self.shape,0.),|(_,_,x,v)|(x,v));
        self.anim=None;
        if self.prefs.motion{
            self.anim=Some((Instant::now(),opening,x,v));
            self.position(x);
            self.ensure_frame();
        }else{
            let target=if opening{1.}else{0.};
            self.position(target);
            if opening{self.bar=false;}else{self.show_bar();}
        }
    }
    unsafe fn remember_target(&mut self){
        let fg=GetForegroundWindow();
        if fg!=0 && fg!=self.h{self.target=fg}
    }
    unsafe fn open(&mut self,held:bool){
        if !self.showing{self.sound(crate::rich::Sound::ShelfOpen);}
        self.remember_target();
        self.beacon=false;self.pending_beacon=false;self.beacon_hold=false;KillTimer(self.h,INDICATOR);
        self.bar=false;self.swell=0.;self.u.view_t=1.;self.u.view_v=0.;
        if self.prefs.motion{self.u.rebound();}
        self.showing=true;self.held=held;self.left=None;self.inside=None;
        self.layout();self.animate(true);self.redraw();ShowWindow(self.h,4);self.probe_timer();
        if self.prefs.motion{self.start_anim();}
        SetTimer(self.h,REFRESH,30000,0);
    }
    unsafe fn hide(&mut self){
        if !self.showing{return}
        self.sound(crate::rich::Sound::Retract);
        self.end_edit();
        self.showing=false;self.held=false;self.armed=false;self.closed_at=Some(Instant::now());self.inside=None;
        self.s.selected.clear();self.s.query.clear();self.s.filter=0;
        if self.u.view==View::Main && self.u.scroll>0{self.u.prev=self.u.scroll}
        self.pending_menu=None;self.u.go(View::Main);
        self.animate(false);self.probe_timer();KillTimer(self.h,REFRESH);
        if crate::uia::listening(){crate::uia::publish(self.h,Vec::new(),crate::uia::ScrollInfo::NONE);}
    }
    unsafe fn navigate(&mut self,v:View){
        self.end_edit();self.pending_menu=None;self.u.go(v);self.held=true;
        if !self.showing {self.open(true)}else{self.layout()}
        self.start_anim();
    }
    unsafe fn is_fullscreen(&self)->bool{
        // Upstream SHQueryUserNotificationState (D3D games,
        // presentation mode) plus the borderless-cover check, which
        // catches fullscreen video QUNS sometimes reports as normal.
        if fullscreen_active(){return true}
        let fg=GetForegroundWindow();let mut r=R::default();
        if fg==0 || fg==self.h || fg==GetDesktopWindow() || fg==GetShellWindow() || GetWindowRect(fg,&mut r)==0{return false}
        let b=self.monitor.bounds;
        r.0<=b.0 && r.1<=b.1 && r.2>=b.2 && r.3>=b.3
    }
    unsafe fn copy_feedback(&mut self,saved:bool){
        if self.u.demo || !self.prefs.beacon || self.prefs.pause ||
           (self.prefs.fullscreen && self.is_fullscreen()){return}
        self.display_feedback(saved,false);
    }
    unsafe fn display_feedback(&mut self,saved:bool,preview:bool){
        // Show in a separate click-through window even while the panel is
        // visible or moving. Leave the configured trigger and bar untouched.
        let mut area=self.monitor.work;
        if self.showing{
            let gap=4*self.dpi/96;
            match self.prefs.edge{
                0=>area.0=self.rect.2+gap,
                1=>area.2=self.rect.0-gap,
                _=>area.1=self.rect.3+gap,
            }
            let min=108*self.dpi/96;
            if area.2-area.0<min||area.3-area.1<min{area=self.monitor.work;}
        }
        if crate::feedback::show(area,self.prefs.edge,self.dpi,self.prefs.style,self.prefs.motion,saved){
            if saved && !preview{self.sound(crate::rich::Sound::Beacon);}
        }else if saved && !preview{self.flash()}
    }
    unsafe fn flash(&mut self){
        if self.beacon{
            KillTimer(self.h,INDICATOR);
            self.beacon_at=Some(Instant::now());
            self.beacon_hold=false;
            self.beacon_pos(if self.prefs.motion{0.72}else{1.});
            self.ensure_frame();return
        } if self.prefs.fullscreen && self.is_fullscreen(){diag(&self.path,"flash suppressed fullscreen");return}
        if self.showing{
            // The shelf and the edge indicator share a single HWND.
            // A visible shelf must acknowledge a copy immediately, not poll indefinitely.
            self.pending_beacon=false;KillTimer(self.h,INDICATOR);
            self.toast(self.prefs.t("toast.copiedToClipboard"));
            self.redraw_force();return
        }
        if self.anim.is_some(){self.pending_beacon=true;SetTimer(self.h,INDICATOR,300,0);return}
        let r=zone(geometry(&self.prefs,self.monitor,self.dpi,View::Main),&self.prefs);
        let d=52*self.dpi/96;let half=56*self.dpi/96;
        let (x,y,b,h)=match self.prefs.edge{
            0=>(r.0,(r.1+r.3)/2-half,r.0+d,(r.1+r.3)/2+half),
            1=>(r.2-d,(r.1+r.3)/2-half,r.2,(r.1+r.3)/2+half),
            _=>((r.0+r.2)/2-half,r.1,(r.0+r.2)/2+half,r.1+d)
        };
        self.sound(crate::rich::Sound::Beacon);
        self.bar=false;self.beacon_cache=None;self.beacon=true;self.beacon_at=Some(Instant::now());self.beacon_rect=R(x,y,b,h);diag(&self.path,&format!("flash show rect={x},{y},{b},{h} edge={}",self.prefs.edge));
        
        self.beacon_pos(if self.prefs.motion{0.35}else{1.});
        self.beacon_hold=false;self.ensure_frame();self.redraw();
    }
    unsafe fn beacon_pos(&mut self,progress:f64){
        // Hold phase (progress pinned at 1) and any repeated frame:
        // geometry unchanged, so no region/pos update and no repaint.
        let key=(self.beacon_rect,(progress*1000.).round() as i32,self.prefs.edge,self.dpi,self.prefs.thickness);
        if self.beacon_cache==Some(key){return}
        self.beacon_cache=Some(key);self.pos_cache=None;
        // Liquid tab (upstream copyIndicatorShape): Gaussian-softened box,
        // depth 48, half-length ~52, grows out of the edge bar itself.
        // Window stays anchored; only the region morphs with the spring.
        let R(x,y,b,h)=self.beacon_rect;
        let (w,hh)=((b-x) as f64,(h-y) as f64);
        let p=progress.clamp(0.,1.04);
        let bar=(self.prefs.thickness as f64).max(3.);
        let depth=(bar+(48.-bar)*p)*self.dpi as f64/96.;
        let half=52.*(0.62+0.38*p.min(1.))*self.dpi as f64/96.;
        let erf=|v:f64|{let t=1./(1.+0.3275911*v.abs());let y=1.-((((1.061405429*t-1.453152027)*t+1.421413741)*t-0.284496736)*t+0.254829592)*t*(-v*v).exp();if v<0.{-y}else{y}};
        let mut pts:Vec<P>=vec![];
        for i in 0..=48{
            let along=-half+2.*half*i as f64/48.;
            let yn=along*96./self.dpi as f64;
            let boxv=0.5*(erf((30.-yn)/10.)+erf((30.+yn)/10.))/erf(3.);
            let d=(bar+(48.*p-bar)*boxv)*self.dpi as f64/96.;
            let pt=match self.prefs.edge{
                0=>P(d.round() as i32,(hh/2.+along).round() as i32),
                1=>P((w-d).round() as i32,(hh/2.+along).round() as i32),
                _=>P((w/2.+along).round() as i32,d.round() as i32),
            };
            pts.push(pt);
        }
        match self.prefs.edge{
            0=>{pts.push(P(0,hh as i32));pts.push(P(0,0));}
            1=>{pts.push(P(w as i32,hh as i32));pts.push(P(w as i32,0));}
            _=>{pts.push(P(w as i32,0));pts.push(P(0,0));}
        }
        SetWindowRgn(self.h,CreatePolygonRgn(pts.as_ptr(),pts.len() as i32,1),1);
        let _=depth;
        SetWindowPos(self.h,-1,x,y,b-x,h-y,0x50);
        // The growing region exposes pixels even when the shelf signature is identical.
        self.redraw_force();
    }
    unsafe fn probe(&mut self){
        if self.dragging || self.press.is_some() || self.drop_hover{return}
        let mut pt=P::default();if GetCursorPos(&mut pt)==0{return}
        if self.showing{
            // Hysteresis: depth from the docked edge and overshoot along
            // it, in logical px. Dead band pauses the grace timer.
            let logical=|n:i32|n as f64*96./self.dpi as f64;
            let (depth,along_out,panel_depth)=match self.prefs.edge{
                0=>(logical(pt.0-self.rect.0),logical((self.rect.1-pt.1).max(pt.1-self.rect.3).max(0)),self.u.width as f64),
                1=>(logical(self.rect.2-pt.0),logical((self.rect.1-pt.1).max(pt.1-self.rect.3).max(0)),self.u.width as f64),
                _=>(logical(pt.1-self.rect.1),logical((self.rect.0-pt.0).max(pt.0-self.rect.2).max(0)),self.u.height as f64),
            };
            match hysteresis(depth,along_out,panel_depth){
                Hysteresis::Inside=>{
                    self.left=None;if self.u.view==View::Main && !self.u.editing && !self.u.demo{self.held=false}
                    // Synthesize hover for a stationary cursor (panel opened under it).
                    let local=P((pt.0-self.rect.0)*96/self.dpi,(pt.1-self.rect.1)*96/self.dpi);
                    let a=self.u.hit(local);
                    if self.u.hover!=a{
                        let old=self.u.hover;self.u.hover=a;
                        self.u.lift_card=match a{Body(i)|Select(i)|Preview(i)|Copy(i)|Pin(i)|Menu(i)=>Some(i),_=>None};
            if let Body(i)=a{self.u.focus=Some(i);}
                        self.redraw_action(old,a);self.start_anim();
                    }
                }
                Hysteresis::DeadBand=>{
                    // Neither start nor cancel: shift the grace start
                    // forward by one probe tick so time in the band is free.
                    if let Some(t)=self.left{self.left=Some(t+std::time::Duration::from_millis(55));}
                }
                Hysteresis::Outside=>{
                    if self.u.hover!=Idle{
                        let old=self.u.hover;self.u.hover=Idle;self.u.lift_card=None;
                        self.redraw_action(old,Idle);self.start_anim();
                    }
                    if !self.held && !self.u.editing && self.prefs.hover && self.left.get_or_insert_with(Instant::now).elapsed().as_millis()>=250{self.hide()}
                }
            }
        }else if !self.beacon{
            let r=geometry(&self.prefs,self.monitor,self.dpi,View::Main);
            let z=zone(r,&self.prefs);
            // Edge-bar swell on approach (a held button proxies a drag
            // from another app; OLE drag-enter is not hooked).
            if self.bar{
                if self.prefs.fullscreen&&self.is_fullscreen(){
                    ShowWindow(self.h,0);
                }else{
                    if IsWindowVisible(self.h)==0{ShowWindow(self.h,4);}
                    let dx=(z.0-pt.0).max(pt.0-z.2).max(0) as f64*96./self.dpi as f64;
                    let dy=(z.1-pt.1).max(pt.1-z.3).max(0) as f64*96./self.dpi as f64;
                    let dist=(dx*dx+dy*dy).sqrt();
                    let target=bar_swell_target(dist,key(1));
                    if (self.swell-target).abs()>0.01{
                        self.swell+=(target-self.swell)*0.35;
                        if (self.swell-target).abs()<=0.01{self.swell=target;}
                        self.position(0.);self.redraw();
                    }
                }
            }
            if self.prefs.hover{
                // Distance-tiered polling: far 250ms, approaching 60ms,
                // near/inside (or swelling) 16ms. set_probe skips the
                // SetTimer call while the tier is unchanged.
                let dx=(z.0-pt.0).max(pt.0-z.2).max(0) as f64*96./self.dpi as f64;
                let dy=(z.1-pt.1).max(pt.1-z.3).max(0) as f64*96./self.dpi as f64;
                let dist=(dx*dx+dy*dy).sqrt();
                self.set_probe(if self.swell>=0.01||dist<=96.{16}else if dist<=240.{60}else{1000});
                if !contains(z,pt){
                    self.inside=None;self.armed=true;self.closed_at=None;
                    if self.prefs.hint && (match self.prefs.edge{0=>pt.0==r.0,1=>pt.0==r.2-1,_=>pt.1==r.1}){self.flash()}
                }else if (self.armed || self.closed_at.is_some_and(|t|t.elapsed().as_millis()>=600)) && self.inside.get_or_insert_with(Instant::now).elapsed().as_millis()>=40+self.prefs.delay as u128 &&
                    !(self.prefs.fullscreen && self.is_fullscreen()){self.open(false)}
            }else if self.bar{
                self.set_probe(if self.swell>0.01{16}else{200});
            }
        }
    }
    unsafe fn begin_edit(&mut self,note:Option<usize>){self.begin_edit_kind(note,0)}
    unsafe fn begin_edit_kind(&mut self,note:Option<usize>,kind:usize){
        if self.edit==0{return}
        self.remember_target();self.u.note=note;self.u.edit_kind=kind;self.u.editing=true;self.held=true;
        let owned;let s=if let Some(i)=note{match kind{1=>&self.s.cards[i].name,2=>{owned=self.s.cards[i].tags.join(", ");&owned}_=>&self.s.cards[i].note}}else if self.u.emoji_edit{&self.u.emoji_query}else{&self.s.query};
        let style=GetWindowLongPtrW(self.edit,-16);
        SetWindowLongPtrW(self.edit,-16,(style & !3)|if self.prefs.rtl(){2}else{0});
        SetWindowTextW(self.edit,w(s).as_ptr());
        let R(a,b,c,d)=self.u.edit_rect(&self.prefs);
        let px=|n:i32|n*self.dpi/96;
        SetWindowPos(self.edit,0,px(a),px(b),px(c-a),px(d-b),0x50);
        SetForegroundWindow(self.h);SetFocus(self.edit);SendMessageW(self.edit,0xb1,0,-1);
        self.redraw();
    }
    unsafe fn end_edit(&mut self){
        if !self.u.editing && !self.u.recording{return}
        self.u.editing=false;self.u.note=None;self.u.emoji_edit=false;self.u.recording=false;ShowWindow(self.edit,0);
        if GetForegroundWindow()==self.h && IsWindow(self.target)!=0{SetForegroundWindow(self.target);}
        self.redraw()
    }
    unsafe fn edit_text(&self)->String{
        let mut b=[0u16;514];GetWindowTextW(self.edit,b.as_mut_ptr(),514);ws(&b)
    }
    /// A sequence bump (WM_CLIPBOARDUPDATE / POLL fallback / drag
    /// end): (re)start the 220ms settle window instead of reading at
    /// once. Explorer delay-renders formats after a copy and bumps
    /// the sequence per render; reading inside the bump forces the
    /// next render and looks like many copies. Every bump resets the
    /// timer, so capture runs once the clipboard is quiet. No
    /// OpenClipboard here, and no polling: one timer per bump.
    unsafe fn schedule_capture(&mut self){
        let seq=GetClipboardSequenceNumber();
        if !should_capture(seq,self.seen,GetClipboardOwner()==self.h,self.prefs.pause,self.u.demo){return}
        if !self.settling{self.incomplete=0;}
        self.settling=true;self.bump_at=Some(Instant::now());
        SetTimer(self.h,CAPTURE,SETTLE_MS,0);
    }
    /// Settle window expired (or a retry timer fired): read once and
    /// apply the coalesce/absorb decision. Absorbed captures update
    /// seen + last_at only — no insert, so add() cannot bump the hit
    /// count, and no beacon re-flash.
    unsafe fn capture(&mut self){
        KillTimer(self.h,CAPTURE);
        let seq=GetClipboardSequenceNumber();
        if !should_capture(seq,self.seen,GetClipboardOwner()==self.h,self.prefs.pause,self.u.demo){
            self.settling=false;self.bump_at=None;return
        }
        diag(&self.path,&format!("capture seq={seq} seen={}",self.seen));
        if self.u.note.is_some() || self.press.is_some() || self.dragging{
            SetTimer(self.h,CAPTURE,120,0);return
        }
        match io::capture(self.h){
            Ok((Some(card),_))=>{
                self.seen=seq;self.retries=0;self.incomplete=0;self.settling=false;
                let key=capture_key(&card);
                let bump=self.bump_at.unwrap_or_else(Instant::now);
                let elapsed=self.last_at.map(|t|bump.saturating_duration_since(t).as_millis() as u64);
                self.bump_at=None;
                if capture_decision(self.last_key.as_ref(),elapsed,&key)==CaptureDecision::Absorb{
                    // Extend the window from this absorb, like
                    // upstream; keep the full file list as last_key.
                    self.last_at=Some(Instant::now());
                    diag(&self.path,"capture absorbed");self.copy_feedback(true);return
                }
                self.last_key=Some(key);self.last_at=Some(Instant::now());
                self.insert(card);self.mark_copied(Some(0));
                diag(&self.path,"captured");self.copy_feedback(true);
            }
            Ok((None,_)) if should_retry_incomplete(self.incomplete)=>{
                // Formats advertised but not readable yet (Explorer
                // delay-render): retry after another settle window,
                // at most MAX_INCOMPLETE_RETRIES times. seen stays
                // unset so the retry is not filtered out.
                self.incomplete+=1;self.settling=true;
                diag(&self.path,&format!("capture incomplete retry {}",self.incomplete));
                SetTimer(self.h,CAPTURE,SETTLE_MS,0);
            }
            Ok((None,eligible))=>{
                // Still nothing usable (empty/private/oversized):
                // absorb this sequence so POLL does not re-read it
                // every minute. Only eligible formats get an amber notice.
                self.seen=seq;self.retries=0;self.incomplete=0;
                self.settling=false;self.bump_at=None;
                if eligible{self.copy_feedback(false);}
                diag(&self.path,if eligible{"capture unavailable"}else{"capture skipped"});
            }
            Err(()) if self.retries<8=>{self.retries+=1;self.settling=true;SetTimer(self.h,CAPTURE,35,0);}
            _=>{self.retries=0;self.settling=false;self.bump_at=None;}
        }
    }
    unsafe fn insert(&mut self,c:Card){
        if matches!(self.u.view,View::Preview(_)){self.navigate(View::Main)}
        self.s.insert(c,self.prefs.limit);self.u.hits.clear();self.u.hover=Idle;
        if self.s.selected.is_empty(){self.u.scroll=0}
        self.changed()
    }
    unsafe fn send(&mut self,card:Card,paste:bool){
        self.end_edit();
        if self.u.demo{
            self.toast(self.prefs.t("ca.demoIsolated").into());return
        }
        if !io::publish(self.h,&card,&self.dir){
            self.mark_copied(None);
            self.toast(self.prefs.t("ca.copyFailed"));return
        }
        self.seen=GetClipboardSequenceNumber();
        self.last_key=None;self.last_at=None;
        self.copy_feedback(true);
        self.sound(crate::rich::Sound::Tap);
        if self.prefs.promote{
            if let Some(i)=self.s.cards.iter().position(|c|c.parts==card.parts){
                if !self.s.cards[i].pin && !matches!(self.u.view,View::Preview(_)){
                    let mut c=self.s.cards.remove(i);c.at=now();self.s.cards.insert(0,c);self.s.touch();
                    self.s.selected.clear();self.u.scroll=0;self.changed();
                }
            }
        }
        // Rebind the check-mark after promote may have moved the card to
        // the top; a preset index from the Copy action would point at the
        // wrong card. Derived text (clean link, colour) matches no card
        // and clears the mark instead of leaving a stale one.
        self.mark_copied(self.s.cards.iter().position(|c|c.parts==card.parts));
        if !paste{
            self.toast(self.prefs.t("toast.copiedToClipboard"));return
        }
        let fg=GetForegroundWindow();
        if fg==self.h && IsWindow(self.target)!=0{SetForegroundWindow(self.target);}
        if self.target==0 || self.target==self.h || GetForegroundWindow()!=self.target || key(18) || key(16) || key(91) || key(92){
            self.toast(self.prefs.t("toast.pasteFallback"));return
        }
        let ctrl=key(17);
        if !ctrl{keybd_event(17,0,0,0)}
        keybd_event(86,0,0,0);keybd_event(86,0,2,0);
        if !ctrl{keybd_event(17,0,2,0)}
        self.hide();
        // Feedback started when the copy succeeded, independent of paste.
    }
    unsafe fn text(&mut self,s:String,paste:bool){self.send(Card::new(vec![Part::Text(s)]),paste)}
    unsafe fn drag(&mut self,a:Action){
        let c=match a{
            Body(i)=>self.s.payload(i),
            Piece(i,j)=>self.s.cards.get(i).and_then(|c|c.parts.get(j)).map(|p|Card::new(vec![p.clone()])),
            Stack=>merge(&self.s.cards,&self.s.selected),
            _=>None,
        };
        let Some(c)=c else{return};
        self.dragging=true;
        let _=fs::create_dir_all(&self.dir);
        let outcome=io::drag(self.h,&c,&self.dir);
        self.dragging=false;
        // A cancelled drag is the user's choice, not an error to toast.
        if outcome==io::DragOutcome::Failed{self.toast(self.prefs.t("toast.fileUnavailable"))}
        if !self.u.demo && !self.prefs.pause{PostMessageW(self.h,RETRY,0,0);}
    }
    unsafe fn choose(&mut self,items:&[(usize,String,bool)])->usize{
        self.remember_target();
        let id=popup(self.h,items,self.prefs.rtl());
        if !self.u.editing && GetForegroundWindow()==self.h && IsWindow(self.target)!=0{SetForegroundWindow(self.target);}
        if !self.u.demo && !self.prefs.pause{PostMessageW(self.h,RETRY,0,0);}
        id
    }
    /// Open the in-panel glass menu at the last mouse position.
    /// The tray menu stays native (upstream does the same); every
    /// in-panel menu (card, clear, font, language) is glass.
    unsafe fn open_menu(&mut self,rows:Vec<MenuRow>,pending:PendingMenu){
        self.remember_target();
        let focus=rows.iter().position(|r|r.on).unwrap_or(0);
        let mut menu=GlassMenu{rows,x:self.mouse_pt.0,y:self.mouse_pt.1,t:0.,scroll:0,focus};
        if focus>0{menu.move_focus(0,self.u.height);}
        self.u.menu=Some(menu);
        self.pending_menu=Some(pending);
        self.start_anim();self.redraw();
    }
    unsafe fn close_menu(&mut self){
        if self.u.menu.take().is_some(){self.pending_menu=None;self.redraw();}
    }
    unsafe fn menu_pick(&mut self,idx:usize){
        let Some(menu)=self.u.menu.take() else{return};
        let pending=self.pending_menu.take();
        let Some(row)=menu.rows.get(idx) else{self.redraw();return};
        let id=row.id;
        if id==0{self.redraw();return}
        match pending{
            Some(PendingMenu::Card(i,part))=>self.card_menu_pick(i,part,id),
            Some(PendingMenu::Edit(_,_))=>{if id==91{self.save_edit()}else{self.end_edit()}},
            Some(PendingMenu::Clear)=>{
                let items=["item.clearLast1h","item.clearLast6h","item.clearLast24h","item.clearAll"].map(|k|self.prefs.t(k));
                if (1..=4).contains(&id) && MessageBoxW(self.h,w(items[id-1]).as_ptr(),w(self.prefs.t("item.clearAllConfirm")).as_ptr(),0x124)==6{
                    if id==4{self.s.cards.retain(|c|c.keep());self.s.selected.clear();self.s.touch();}
                    else{self.s.prune([1,6,24][id-1],true,now());}
                    self.u.scroll=0;self.changed()
                }
            }
            Some(PendingMenu::Font)=>{self.prefs.font_id=id-1;self.after_setting_pick();}
            Some(PendingMenu::Lang)=>{if id==NAMES.len()+1{self.prefs.lang_system=true;self.prefs.lang=system_lang();}else{self.prefs.lang_system=false;self.prefs.lang=id-1;}self.after_setting_pick();}
            None=>{}
        }
        self.start_anim();self.redraw();
    }
    unsafe fn after_setting_pick(&mut self){
        self.refresh_font();self.prefs_save();self.tray(1);self.probe_timer();self.layout();
        self.sound(crate::rich::Sound::Tap);
    }
    /// Name/tags/note editor inside the glass menu: title row, the
    /// native edit box laid over the menu, save/cancel rows below.
    unsafe fn edit_in_menu(&mut self,i:usize,kind:usize){
        let p=&self.prefs;
        let title=match kind{1=>p.t("ca.cardName"),2=>p.t("ca.tagsHint"),_=>p.t("menu.note")};
        let rows=glass_rows(vec![(90,title.into(),false),(91,p.t("menu.save").into(),false),(92,p.t("menu.cancel").into(),false)]);
        self.open_menu(rows,PendingMenu::Edit(i,kind));
        self.begin_edit_kind(Some(i),kind);
        if let Some(m)=&self.u.menu{
            let r=m.rect(self.u.width,self.u.height);
            let px=|n:i32|n*self.dpi/96;
            SetWindowPos(self.edit,0,px(r.0+12),px(r.1+38),px(r.2-r.0-24),px(30),0x50);
        }
        self.redraw();
    }
    unsafe fn save_edit(&mut self){
        if let Some(i)=self.u.note{
            let t=self.edit_text();
            match self.u.edit_kind{
                1=>self.s.cards[i].name=t.trim().chars().take(64).collect(),
                2=>self.s.cards[i].tags=parse_tags(&t),
                _=>self.s.cards[i].note=t.trim().into(),
            }
            self.s.touch();
            self.changed();
        }
        self.end_edit();
    }
    unsafe fn tray_menu(&mut self){
        // Refresh displays first: a monitor may have been plugged or
        // unplugged since launch, and the picker must show reality.
        self.refresh_displays();
        let p=&self.prefs;
        let mut items=vec![
            (1,format!("{}   {}",p.t("tray.showClipboard"),p.shortcut()),false),
            (2,p.l(6).into(),false),(3,p.t("tray.incognito").into(),p.pause),
            (4,p.t("tray.hoverTrigger").into(),p.hover),(5,p.t("tray.tour").into(),false),
            (0,String::new(),false),(6,p.t("position.leftEdge").into(),p.edge==0),
            (7,p.t("position.rightEdge").into(),p.edge==1),(8,p.t("position.topEdge").into(),p.edge==2),
        ];
        if self.displays.len()>1{
            items.push((0,String::new(),false));
            for (i,m) in self.displays.iter().enumerate(){
                let primary=if m.flags&1!=0{p.t("ca.primary")}else{""};
                items.push((20+i,format!("{} {} · {}×{}{}",
                    p.t("position.displayTitle"),i+1,m.bounds.2-m.bounds.0,m.bounds.3-m.bounds.1,primary),
                    p.monitor==i));
            }
        }
        items.push((0,String::new(),false));
        items.push((9,p.t("tray.quit").into(),false));
        match self.choose(&items){
            1=>self.navigate(View::Main),2=>self.navigate(View::Settings(0)),
            3=>self.setting("behaviour.incognitoTitle",false),4=>self.setting("behaviour.hoverActivationTitle",false),
            5=>self.navigate(View::Tour(0)),
            n@6..=8=>{self.prefs.edge=n-6;self.prefs_save();self.layout()},
            n@20..=83 if n-20<self.displays.len()=>{
                self.prefs.monitor=n-20;
                self.monitor=self.displays[self.prefs.monitor];
                let m=self.monitor;
                self.prefs.remember_display(m.work,m.bounds,m.flags&1!=0,m.dpi);
                self.prefs_save();self.layout();
            },
            9=>PostQuitMessage(0),_=>{}
        }
    }
    unsafe fn clear_menu(&mut self){
        let items=["item.clearLast1h","item.clearLast6h","item.clearLast24h","item.clearAll"].map(|k|self.prefs.t(k));
        let rows=items.iter().enumerate().map(|(i,&s)|{
            let mut r=MenuRow::new(i+1,s.into(),"x");r.danger=i==3;r
        }).collect();
        self.open_menu(rows,PendingMenu::Clear);
    }
    unsafe fn menu(&mut self,i:usize,part:Option<usize>){
        let Some(c)=self.s.cards.get(i) else{return};
        let p=&self.prefs;
        let mut items=vec![(1,p.t("menu.paste").into(),false),(2,p.l(8).into(),false)];
        if c.kind()==1 || c.kind()==2{items.push((3,p.t("menu.pastePlain").into(),false))}
        if c.kind()==2{items.push((4,p.t("menu.copyCleanLink").into(),false))}
        let link=match part.and_then(|j|c.parts.get(j)).or_else(||c.parts.first()){
            Some(Part::Text(t)) if is_web_link(t)=>true,_=>false};
        if link{items.push((18,p.t("ca.openLink").into(),false))}
        if c.kind()==5{for (j,t) in ["HEX","RGB","HSL"].iter().enumerate(){items.push((5+j,format!("{} {t}",p.t("menu.copyAs")),false))}}
        if c.kind()==4{
            items.push((8,p.t("menu.copyPaths").into(),false));
            items.push((9,p.t("menu.showInFolder").into(),false));
        }
        if c.kind()==3{items.push((10,p.t("menu.saveToDownloads").into(),false))}
        items.push((0,String::new(),false));
        if matches!(c.kind(),3|4){
            items.push((11,p.t(if self.s.selected.contains(&i){"flyout.deselectItem"}else{"flyout.selectItem"}).into(),false));
        }
        if c.content_parts()>1{items.push((12,p.t("item.ungroup").into(),false))}
        items.extend([(13,p.t("menu.preview").into(),false),(14,p.l(if c.pin{11}else{10}).into(),false),
            (15,p.t(if c.note.is_empty(){"menu.addNote"}else{"menu.editNote"}).into(),false)]);
        if !c.note.is_empty(){items.push((16,p.t("menu.removeNote").into(),false))}
        items.push((19,p.t(if c.name.is_empty(){"ca.nameCard"}else{"ca.editName"}).into(),false));
        items.push((20,p.t(if c.tags.is_empty(){"ca.addTags"}else{"ca.editTags"}).into(),false));
        items.push((17,p.l(12).into(),false));
        self.open_menu(glass_rows(items),PendingMenu::Card(i,part));
    }
    unsafe fn card_menu_pick(&mut self,i:usize,part:Option<usize>,id:usize){
        if id==0 || i>=self.s.cards.len(){return}
        let c=&self.s.cards[i];
        let card=if let Some(j)=part{Card::new(vec![c.parts[j].clone()])}else{c.clone()};
        match id {
            1..=3=>self.send(if id==3{card.plain()}else{card},id!=2),
            4=>if let Some(Part::Text(t))=card.parts.first(){self.text(clean_link(t),false)},
            5..=7=>if let Some(Part::Text(t))=card.parts.first(){if let Some(v)=colors(t){self.text(v[id-5].clone(),false)}},
            8=>self.text(card.parts.iter().filter_map(|p|if let Part::File(s)=p{Some(s.as_str())}else{None}).collect::<Vec<_>>().join("\r\n"),false),
            9=>if let Some(Part::File(path))=card.parts.first(){if !self.u.demo{reveal(path)}},
            10=>self.export(&card),
            11=>self.act(Select(i)),
            12=>{self.s.extract(i,part);self.navigate(View::Main);self.changed()},
            13=>self.act(Preview(i)),14=>self.act(Pin(i)),15=>self.begin_edit(Some(i)),
            16=>{self.s.cards[i].note.clear();self.s.touch();self.changed()},17=>self.act(Remove(i)),19=>self.edit_in_menu(i,1),20=>self.edit_in_menu(i,2),
            18=>if let Some(Part::Text(t))=card.parts.first(){
                if self.u.demo{self.toast(self.prefs.t("ca.demoLink").into())}
                else if !open_url(t){self.toast(self.prefs.t("ca.couldNotOpenLink"))}
            },_=>{}
        }
    }
    unsafe fn export(&mut self,c:&Card){
        use std::io::Write;
        let dir=if self.u.demo{let _=fs::create_dir_all(&self.dir);Some(self.dir.clone())}else{downloads()};
        let mut saved=0;
        if let Some(dir)=dir{
            for (i,p) in c.parts.iter().enumerate(){
                if let Part::Png(b)=p{
                    let path=dir.join(format!("CopyAnything-{}-{}.png",now(),i+1));
                    if fs::OpenOptions::new().write(true).create_new(true).open(path).and_then(|mut f|f.write_all(b)).is_ok(){saved+=1}
                }
            }
        }
        if saved==c.parts.len(){self.toast(&self.prefs.t("toast.savedToDownloads").replace("{name}",&self.prefs.count("images",saved)))}
        else{self.toast(self.prefs.t("toast.saveImagesFailed"))}
    }
    unsafe fn setting(&mut self,k:&str,back:bool){
        if k=="font"{
            let rows=crate::fonts::available().iter().map(|&i|{
                let mut r=MenuRow::new(i+1,format!("{} · أبجد Aa",crate::fonts::name(i,self.prefs.lang==0)),"textT");
                r.on=crate::fonts::chosen(self.prefs.font_id)==i;r
            }).collect();
            self.open_menu(rows,PendingMenu::Font);return
        }
        if k=="groups.language"{
            let mut rows=vec![{let mut r=MenuRow::new(NAMES.len()+1,self.prefs.t("behaviour.systemDefault").into(),"");r.on=self.prefs.lang_system;r}];
            rows.extend(NAMES.iter().enumerate().map(|(i,&n)|{
                let mut r=MenuRow::new(i+1,n.into(),"");r.on=!self.prefs.lang_system&&self.prefs.lang==i;r
            }));
            self.open_menu(rows,PendingMenu::Lang);return
        }
        let p=&mut self.prefs;
        let step=|value:usize,max:usize|if back{(value+max-1)%max}else{(value+1)%max};
        match k {
            "behaviour.incognitoTitle"=>{p.pause=!p.pause;if !self.u.demo{self.seen=GetClipboardSequenceNumber();KillTimer(self.h,CAPTURE);self.settling=false;self.bump_at=None;self.incomplete=0;}},
            "behaviour.hoverActivationTitle"=>p.hover=!p.hover,
            "behaviour.hoverDelayTitle"=>p.delay=step(p.delay/50,21)*50,
            "behaviour.toggleHotkeyTitle"=>{self.u.recording=true;self.remember_target();SetForegroundWindow(self.h);SetFocus(self.h);self.redraw();return}
            "behaviour.fullscreenProtectionTitle"=>p.fullscreen=!p.fullscreen,
            "launch"=>{p.launch=!p.launch;if !self.u.demo && !set_launch_at_login(p.launch){p.launch=!p.launch}},
            "behaviour.movePastedToTopTitle"=>p.promote=!p.promote,
            "behaviour.clearUnpinnedTitle"=>p.forget=!p.forget,
            "behaviour.capacityTitle"=>{cycle(&mut p.limit,&[25,50,100,250,500,1000],back);trim(&mut self.s.cards,p.limit);self.s.selected.clear();self.changed()},
            "behaviour.autoDeleteTitle"=>cycle(&mut p.expiry,&[0,1,6,24,72,168,720],back),
            "position.edgePlacementTitle"=>p.edge=step(p.edge,3),
            "groups.displayMonitor"=>{p.monitor=step(p.monitor,self.displays.len());self.monitor=self.displays[p.monitor];
                let m=self.monitor;p.remember_display(m.work,m.bounds,m.flags&1!=0,m.dpi)},
            "groups.alignment"=>if p.edge==2{p.align_h=step(p.align_h/5,21)*5}else{p.align=step(p.align/5,21)*5},
            "groups.triggerPosition"=>p.trigger=step(p.trigger,3),
            "groups.panelHeight"=>cycle(&mut p.height,&[35,40,50,60,70,80,90,100],back),
            "groups.hoverZoneLength"=>cycle(&mut p.zone,&[10,25,50,75,100],back),
            "groups.triggerThickness"=>cycle(&mut p.thickness,&[1,2,3,5,8,12],back),
            "position.edgeLocationHintTitle"=>p.hint=!p.hint,
            "appearance.cardViewTitle"=>p.compact=!p.compact,
            "groups.textSize"=>cycle(&mut p.scale,&[85,100,110,125],back),
            "groups.copyBeacon"=>p.beacon=!p.beacon,
            "groups.beaconStyle"=>p.style=step(p.style,4),
            "behaviour.soundEffectsTitle"=>p.sound=!p.sound,
            "motion"=>p.motion=!p.motion,
            "theme"=>p.theme=step(p.theme,5),
            "tray.tour"=>{self.navigate(View::Tour(0));return}
            "whatsnew"=>{self.prefs.seen_version=version_code();self.prefs_save();
                self.navigate(View::WhatsNew);return}
            "tray.quit"=>{PostQuitMessage(0);return}
            _=>{}
        }
        if !self.u.demo{
            if self.prefs.expiry>0{SetTimer(self.h,CLEAN,600000,0);}else{KillTimer(self.h,CLEAN);}
        }
        self.refresh_font();self.prefs_save();self.tray(1);self.probe_timer();self.layout();
        if matches!(k,"groups.copyBeacon"|"groups.beaconStyle"){
            if self.prefs.beacon{self.display_feedback(true,true)}else{crate::feedback::close()}
        }
        // Distinct synthesized sounds (upstream): toggle on/off pitch,
        // plain tap for the rest. Turning sound off stays silent.
        if k=="behaviour.soundEffectsTitle"{self.sound(crate::rich::Sound::Toggle(self.prefs.sound));}
        else{self.sound(crate::rich::Sound::Tap);}
    }
    unsafe fn act(&mut self,a:Action){
        if self.u.editing && self.u.note.is_none() && a!=Search && a!=EmojiSearch{self.end_edit()}
        match a{
            Close=>{if self.u.demo{PostQuitMessage(0)}else{self.hide()}},
            Back|Skip=>{if matches!(self.u.view,View::Preview(_)){self.sound(crate::rich::Sound::Card(false));}
                if matches!(self.u.view,View::Tour(_)){self.prefs.onboarding=1;self.prefs_save()}
                self.navigate(View::Main)},
            Settings=>self.navigate(View::Settings(0)),Tab(k)=>self.navigate(View::Settings(k)),
            Search=>{self.u.emoji_edit=false;self.begin_edit(None)},
            EmojiSearch=>{self.u.emoji_edit=true;self.begin_edit(None)},
            Reset=>{self.s.query.clear();self.u.scroll=0;if self.prefs.motion{self.u.arm_flip();}}
            Clear=>self.clear_menu(),
            Filter(k)=>{
                self.sound(crate::rich::Sound::Tap);self.u.focus=None;
                self.u.filter_scroll[self.s.filter.min(5)]=self.u.scroll;self.s.filter=if self.s.filter==k{0}else{k};self.u.scroll=self.u.filter_scroll[self.s.filter.min(5)];self.u.scroll_target=self.u.scroll as f64;self.s.selected.clear();
                self.u.filter_target=self.s.filter as f64;if self.prefs.motion{self.u.arm_flip();}self.start_anim();
            },
            Emoji(k)=>self.navigate(View::Emoji(if k==0&&self.u.emoji_recents.is_empty(){1}else{k})),
            Category(k)=>self.navigate(View::Emoji(k)),
            SkinTone(k)=>{self.u.emoji_tone=k.min(5);self.save_emoji_prefs()},
            ClearRecents=>{self.u.emoji_recents.clear();self.save_emoji_prefs()},
            Symbol(i)=>if let Some(glyph)=self.u.emoji_items.get(i).cloned(){
                push_recent(&mut self.u.emoji_recents,&glyph);
                self.save_emoji_prefs();
                self.text(glyph,true);
            },
            Body(i) if i<self.s.cards.len()=>{
                if (key(17) || key(16)) && matches!(self.s.cards[i].kind(),3|4){self.act(Select(i))}
                else if matches!(self.u.view,View::Preview(j) if j!=i){self.sound(crate::rich::Sound::Card(true));self.navigate(View::Preview(i))}
                else if self.s.cards[i].content_parts()>1 && self.u.view==View::Main{self.sound(crate::rich::Sound::Card(true));self.navigate(View::Preview(i))}
                else if let Some(c)=self.s.payload(i){self.send(c,true)}
            }
            Piece(i,j)=>if let Some(p)=self.s.cards.get(i).and_then(|c|c.parts.get(j)){self.send(Card::new(vec![p.clone()]),true)},
            Select(i)=>if !self.s.toggle(i){self.toast(self.prefs.t("toast.mergeImagesFull"))},
            SelectAll=>{
                for i in self.s.visible(){
                    if !self.s.selected.contains(&i) && matches!(self.s.cards[i].kind(),3|4) && !self.s.toggle(i){break}
                }
            }
            Stack=>{
                if self.s.stack(){self.u.scroll=0;self.s.filter=0;self.s.query.clear();self.changed()}
                else{self.toast(self.prefs.t("ca.selectTwo"))}
            }
            Deselect=>self.s.selected.clear(),
            Preview(i) if self.u.view==View::Preview(i)=>self.act(Back),
            Preview(i)=>{self.sound(crate::rich::Sound::Card(true));self.navigate(View::Preview(i))},
            Copy(i)=>match self.s.payload(i){Some(c)=>{self.mark_copied(Some(i));self.send(c,false)}None=>self.mark_copied(None)},
            Pin(i)=>if let Some(c)=self.s.cards.get_mut(i){c.pin=!c.pin;let pin=c.pin;self.sound(crate::rich::Sound::Toggle(pin));self.s.collapsed=false;self.changed();
                self.toast(self.prefs.t(if pin{"toast.itemPinned"}else{"toast.itemUnpinned"}))},
            Menu(i)=>self.menu(i,None),
            MenuItem(idx)=>self.menu_pick(idx),
            ColorFormat(k)=>if let View::Preview(i)=self.u.view{
                if let Some(Part::Text(t))=self.s.cards.get(i).and_then(|c|c.parts.first()){
                    if let Some(v)=colors(t){self.mark_copied(Some(i));self.text(v[k.min(2)].clone(),false);}
                }
            },
            Batch(paste)=>{
                if let Some(&i)=self.s.selected.first(){
                    if let Some(c)=self.s.payload(i){
                        if !paste{self.mark_copied(Some(i));}
                        self.send(c,paste);
                    }
                }
            }
            BatchDelete=>{
                if !self.s.selected.is_empty(){
                    self.sound(crate::rich::Sound::Delete);
                    let mut ids=self.s.selected.clone();ids.sort_unstable();ids.dedup();
                    for i in ids.into_iter().rev(){if i<self.s.cards.len(){self.s.cards.remove(i);}}
                    self.s.selected.clear();self.s.touch();self.u.focus=None;self.changed();
                }
            }
            Tag(i,j)=>if let Some(t)=self.s.cards.get(i).and_then(|c|c.tags.get(j)).cloned(){self.s.query=t;self.u.scroll=0;self.navigate(View::Main);self.redraw()},
            Remove(i) if i<self.s.cards.len()=>{self.sound(crate::rich::Sound::Delete);if self.prefs.motion{if let Some((r,_))=self.u.hits.iter().find(|(_,x)|*x==Body(i)){let r=*r;self.u.burst(r);self.start_anim();}}self.s.cards.remove(i);self.s.selected.clear();self.s.touch();self.u.focus=None;self.navigate(View::Main);self.changed()},
            Split(i)=>{self.s.extract(i,None);self.navigate(View::Main);self.changed()},
            SaveNote=>self.save_edit(),
            CancelNote=>self.end_edit(),
            Setting(k)=>self.setting(k,false),
            Guide=>self.navigate(View::Tour(0)),
            Pick(k,i)=>{
              match k{
              "position.edgePlacementTitle"=>self.prefs.edge=[0,2,1][i],
              "groups.panelHeight"=>self.prefs.height=[35,50,80][i],
              "groups.triggerPosition"=>self.prefs.trigger=i,
              "groups.beaconStyle"=>self.prefs.style=i.min(3),
              "appearance.cardViewTitle"=>self.prefs.compact=i==1,
              _=>return
              }
              self.prefs_save();self.layout();self.probe_timer();self.tray(1);
              if k=="groups.beaconStyle" && self.prefs.beacon{self.display_feedback(true,true)}
            }
            Slide(_)=>{},
            Collapse=>{self.u.focus=None;self.sound(crate::rich::Sound::Expand(!self.s.collapsed));self.s.collapsed=!self.s.collapsed;self.u.scroll=0;if self.prefs.motion{self.u.arm_flip();}}
            Top=>{std::mem::swap(&mut self.u.prev,&mut self.u.scroll);self.u.scroll=self.u.scroll.min(self.u.max)}
            Next|Prev=>if let View::Tour(i)=self.u.view{
                if a==Next && i==7{self.act(Skip)}
                else{self.navigate(View::Tour(if a==Next{i+1}else{i.saturating_sub(1)}))}
            }
            _=>{}
        }
        self.start_anim();
        self.redraw()
    }
    /// Move keyboard focus by `step` visible cards (clamped at both
    /// ends) and scroll just enough to reveal the focused card.
    unsafe fn move_focus(&mut self,step:i32){
        let ids=self.s.visible();
        if ids.is_empty(){self.u.focus=None;return}
        let pos=self.u.focus.and_then(|f|ids.iter().position(|&i|i==f));
        let next=match pos{
            Some(p)=>(p as i32+step).clamp(0,ids.len() as i32-1) as usize,
            None=>if step<0{ids.len()-1}else{0},
        };
        self.focus_at(next);
    }
    unsafe fn focus_at(&mut self,pos:usize){
        let ids=self.s.visible();
        if ids.is_empty(){self.u.focus=None;return}
        let pos=pos.min(ids.len()-1);
        self.u.focus=Some(ids[pos]);
        self.sound(crate::rich::Sound::Dial);
        // Reveal: same card geometry as ui::main (heights/gaps).
        let top=self.prefs.edge==2;
        let start=if self.s.selected.is_empty(){113}else{125};
        let mut offset=0;
        let mut last_pin=false;
        for (n,&i) in ids.iter().enumerate(){
            let c=&self.s.cards[i];
            if last_pin && !c.pin && !top{offset+=28;}
            last_pin=c.pin;
            let ch=if top{220}else if self.prefs.compact{70}
                else if c.kind()==3{174}else if c.kind()==4{108}else{96}
                +if c.note.is_empty(){0}else{22};
            if n==pos{
                let room=if top{self.u.width-24}else{self.u.height-start};
                if offset<self.u.scroll{self.u.scroll=offset;}
                else if offset+ch>self.u.scroll+room{self.u.scroll=offset+ch-room;}
                self.u.scroll=self.u.scroll.clamp(0,self.u.max.max(offset));
                self.u.scroll_target=self.u.scroll as f64;
                break;
            }
            offset+=if top{228}else{ch+if self.prefs.compact{6}else{8}};
        }
        self.redraw();
    }
    unsafe fn keyboard(&mut self,k:u32)->bool{
        if self.u.menu.is_some(){
            match k{
                27=>{self.close_menu();return true}
                40|38=>{
                    if let Some(m)=&mut self.u.menu{m.move_focus(if k==40{1}else{-1},self.u.height);}
                    self.redraw();return true
                }
                13|32=>{
                    let idx=self.u.menu.as_ref().map_or(0,|m|m.focus);
                    self.menu_pick(idx);return true
                }
                _=>return true,
            }
        }
        if k==27{
            if self.u.editing || self.u.recording{self.end_edit()}
            else if self.u.view!=View::Main{self.act(Back)}else{self.hide()}
            return true
        }
        if self.u.recording{
            let mods=key(18) as u32+2*key(17) as u32+4*key(16) as u32+8*(key(91)||key(92)) as u32;
            if crate::prefs::valid_hotkey(mods,k){
                let prev=(self.prefs.mods,self.prefs.key);
                self.prefs.key=k;self.prefs.mods=mods;self.register();
                if !self.u.demo && !self.registered{
                    (self.prefs.mods,self.prefs.key)=prev;self.register();
                    self.toast(self.prefs.t("ca.shortcutUnavailable"))
                }
                self.end_edit();self.prefs_save();self.tray(1);
            }
            return true
        }
        if k==13 && self.u.editing{
            if self.u.note.is_some(){self.act(SaveNote)}
            else if self.u.emoji_edit{
                self.u.emoji_query=self.edit_text();self.end_edit();
                if !self.u.emoji_items.is_empty(){self.act(Symbol(0))}
            }
            else if let Some(&i)=self.s.visible().first(){self.end_edit();self.act(Body(i))}
            return true
        }
        if self.u.view==View::Main && !self.u.editing && !self.u.recording{
            // Focused-card keyboard navigation: arrows/Tab move the
            // ring (clamped, upstream SegmentedControl style), Enter
            // pastes, Ctrl+C copies, Delete removes, Home/End/Page jump.
            let top=self.prefs.edge==2;
            let step=match k{
                40 if !top=>Some(1),38 if !top=>Some(-1),
                39 if top=>Some(1),37 if top=>Some(-1),
                9=>Some(if key(16){-1}else{1}),
                34=>Some(5),33=>Some(-5),
                _=>None,
            };
            if let Some(step)=step{self.move_focus(step);return true}
            match k{
                70 if key(17)=>{self.act(Search);return true}
                36=>{self.focus_at(0);return true}
                35=>{self.focus_at(usize::MAX);return true}
                13=>{
                    if let Some(i)=self.u.focus.filter(|&i|i<self.s.cards.len()){
                        self.act(Body(i));return true
                    }
                }
                67 if key(17)=>{
                    if let Some(i)=self.u.focus.filter(|&i|i<self.s.cards.len()){
                        self.act(Copy(i));return true
                    }
                }
                46=>{
                    if let Some(i)=self.u.focus.filter(|&i|i<self.s.cards.len()){
                        self.act(Remove(i));return true
                    }
                }
                49..=57=>{
                    if let Some(&i)=self.s.visible().get((k-49) as usize){self.u.focus=Some(i);self.act(Body(i));return true}
                }
                _=>{}
            }
        }
        self.u.demo && (key(17) && matches!(k,67|86|88|45) || key(16)&&matches!(k,45|46))
    }
    unsafe fn slide(&mut self,k:&str,x:i32){
        let p=&mut self.prefs;
        let (width,dx)=if p.edge==2 && matches!(self.u.view,View::Settings(_)){
            let tab=if let View::Settings(t)=self.u.view{t}else{0};
            let idx=SECTIONS[tab].iter().position(|&n|n==k).unwrap_or(0) as i32;
            let card_x=14+idx*274-self.u.scroll;
            (236,(x-card_x-14).clamp(0,236))
        }else{
            let width=(self.u.width-54).max(1);
            (width,(if p.rtl(){self.u.width-x}else{x}-27).clamp(0,width))
        };
        let value=|n:i32|((dx*n+width/2)/width) as usize;
        let before=match k{
            "groups.alignment"=>if p.edge==2{p.align_h}else{p.align},
            "groups.hoverZoneLength"=>p.zone,
            "groups.triggerThickness"=>p.thickness,
            "groups.textSize"=>p.scale,
            "behaviour.hoverDelayTitle"=>p.delay,
            _=>return
        };
        match k{
            "groups.alignment"=>if p.edge==2{p.align_h=value(100)}else{p.align=value(100)},
            "groups.hoverZoneLength"=>p.zone=5+value(95),
            "groups.triggerThickness"=>p.thickness=1+value(19),
            "groups.textSize"=>p.scale=80+value(45),
            "behaviour.hoverDelayTitle"=>p.delay=50*value(20),
            _=>return
        }
        let after=match k{
            "groups.alignment"=>if p.edge==2{p.align_h}else{p.align},
            "groups.hoverZoneLength"=>p.zone,
            "groups.triggerThickness"=>p.thickness,
            "groups.textSize"=>p.scale,
            _=>p.delay
        };
        // WakeSlider: fill tracks the pointer 1:1, spring drives the
        // bar wake; one dial tick per detent (value step), never a
        // tick or a full relayout for pointer moves that change
        // nothing (1000Hz mice coalesce to real changes only).
        let pct=dx as f64*100./width as f64;
        self.u.wake_to(match k{
            "groups.alignment"=>"groups.alignment",
            "groups.hoverZoneLength"=>"groups.hoverZoneLength",
            "groups.triggerThickness"=>"groups.triggerThickness",
            "groups.textSize"=>"groups.textSize",
            _=>"behaviour.hoverDelayTitle"
        },pct);
        if after==before{self.start_anim();return}
        self.sound(crate::rich::Sound::Dial);
        self.layout();self.probe_timer();self.start_anim();
    }
    unsafe fn mouse_move(&mut self,point:P){
        if let Some((Slide(k),_))=self.press{self.slide(k,point.0);return}
        let a=self.u.hit(point);
        if let MenuItem(idx)=a{
            if let Some(m)=&mut self.u.menu{if m.focus!=idx{m.focus=idx;}}
        }
        if self.u.hover!=a{
            let old=self.u.hover;self.u.hover=a;
            self.u.lift_card=match a{Body(i)|Select(i)|Preview(i)|Copy(i)|Pin(i)|Menu(i)=>Some(i),_=>None};
            self.redraw_action(old,a);self.start_anim();
            // Pre-stage drag files while hovering a card.
            if let Body(i)=a{if let Some(c)=self.s.cards.get(i){io::prepare(c,&self.dir);}}
        }
        SetCursor(LoadCursorW(0,if a!=Idle{32649}else{32512}));
        if let Some((down,origin))=self.press{
            if (point.0-origin.0).abs().max((point.1-origin.1).abs())<5{return}
            if !matches!(down,Body(_)|Piece(_,_)|Stack){return}
            let inside=contains(R(0,0,self.u.width,self.u.height),point);
            // Start an OS drag on the first deliberate movement of a stack or
            // multi-selection. A single card can also be moved onto a neighbour.
            let immediate=matches!(down,Body(i) if self.s.cards.get(i).is_some_and(|c|
                c.parts.len()>1 || self.s.selected.len()>1 && self.s.selected.contains(&i)));
            if inside && !immediate && matches!(down,Body(i) if self.s.cards.get(i).is_some_and(|c|matches!(c.kind(),3|4))){
                if let Body(i)=down{if self.u.drag!=Some(i){self.u.drag=Some(i);self.redraw()}}
                if point.1<120 || point.1>self.u.height-24{
                    self.u.scroll=(self.u.scroll+if point.1<120{-8}else{8}).clamp(0,self.u.max);
                    self.redraw();
                }
                return
            }
            self.press=None;self.u.drag=None;self.track_active=false;ReleaseCapture();
            if key(1){self.drag(down)}
        }
    }
    unsafe fn mouse_up(&mut self,point:P){
        self.track_active=false;let press=self.press.take();self.u.pressed=None;let drag=self.u.drag.take();ReleaseCapture();self.start_anim();
        let a=self.u.hit(point);
        if self.u.menu.is_some() && !matches!(a,MenuItem(_)){
            self.close_menu();return
        }
        if let Some(i)=drag{
            self.redraw();
            if let Body(j)|Select(j)|Menu(j)|Copy(j)|Preview(j)|Pin(j)=a{
                if i!=j{
                    let prev=self.s.selected.clone();
                    if !self.s.selected.contains(&i){self.s.selected=vec![i]}
                    if !self.s.selected.contains(&j){self.s.selected.push(j)}
                    if self.s.stack(){self.u.scroll=0;self.changed()}
                    else{self.s.selected=prev;self.toast(self.prefs.t("toast.mergeIncompatible"))}
                }
            }
        }else if let Some((down,_))=press{
            if let Slide(k)=down{self.slide(k,point.0);self.prefs_save();self.layout();self.probe_timer();}else if a==down{self.act(a)}
        }
    }
    unsafe fn ensure_frame(&mut self){
        if !self.frame_on{self.frame_on=true;SetTimer(self.h,FRAME,16,0);}
    }
    fn needs_frame(&self)->bool{
        self.anim.is_some()||self.anim_active||self.scroll_active||self.track_active
            ||self.probe_ms==16||(self.beacon&&!self.beacon_hold)
    }
    /// The single 16ms frame clock. Every per-frame subsystem used to
    /// own a 16ms timer (spring, ui anims, scroll, press tracking,
    /// fast probe, beacon); now they tick together here, in a fixed
    /// order, and the clock stops itself when nothing needs a frame.
    /// Slower cadences (probe tiers, beacon hold, toast, save) keep
    /// their own timers.
    unsafe fn frame_tick(&mut self){
        if self.probe_ms==16{self.probe();}
        if self.anim.is_some(){self.timer(SPRING);}
        if self.anim_active{self.timer(ANIM);}
        if self.scroll_active{self.timer(SCROLL);}
        if self.track_active{self.timer(TRACK);}
        if self.beacon&&!self.beacon_hold{self.timer(INDICATOR);}
        if !self.needs_frame(){self.frame_on=false;KillTimer(self.h,FRAME);}
    }
    unsafe fn timer(&mut self,n:H){
        match n {
            PROBE=>self.probe(),
            DROP_RETRY=>{
                if let Some(ptr)=PENDING_DROP.with(|c|c.borrow_mut().take()){
                    self.message(crate::drop::DROP_DATA,ptr,0);
                }
            }
            TRACK=>{
                // WS_EX_NOACTIVATE can restrict capture outside our client area.
                // Poll only while the button is down so a fast crossing still starts OLE.
                if self.press.is_none(){self.track_active=false;return}
                let mut pt=P::default();
                if GetCursorPos(&mut pt)!=0 && ScreenToClient(self.h,&mut pt)!=0{
                    let pos=P(pt.0*96/self.dpi,pt.1*96/self.dpi);
                    if key(1){self.mouse_move(pos)}
                    else if !contains(R(0,0,self.u.width,self.u.height),pos){
                        self.press=None;self.u.drag=None;self.track_active=false;ReleaseCapture();
                    }
                }
            }
            FRAME=>self.frame_tick(),
            SPRING=>if let Some((time,opening,x,v))=self.anim{
                // Damped spring 500/32 (mass 0.5), velocity carried over.
                let dt=time.elapsed().as_secs_f64().clamp(0.001,0.05);
                let (mut nx,mut nv)=(x,v);
                let target=if opening{1.}else{0.};
                spring_step(&mut nx,&mut nv,target,500.,32.,0.5,dt);
                let settled=(nx-target).abs()<0.001&&nv.abs()<0.01;
                if settled{nx=target;nv=0.;}
                self.anim=Some((Instant::now(),opening,nx,nv));
                let old_blade=self.blade_rect(self.shape);
                self.position(nx);
                let new_blade=self.blade_rect(nx);
                if let Some(r)=union_rect(Some(old_blade),new_blade){
                    self.redraw_rect(R(r.0-2,r.1-2,r.2+2,r.3+2));
                }
                if settled{
                    self.anim=None;
                    if opening{self.bar=false;self.redraw_force();}
                    else{self.show_bar();}
                }
            }
            ANIM=>{
                let now=Instant::now();
                let dt=self.anim_last.map_or(0.016,|t|now.duration_since(t).as_secs_f64());
                self.anim_last=Some(now);
                let active=self.u.tick(dt);
                match self.u.dirty.take(){
                    Some(r)=>self.redraw_rect(r),
                    None=>if active{self.redraw()},
                }
                if !active{self.anim_active=false;self.anim_last=None;}
            }
            CAPTURE=>self.capture(),
            TOAST=>{KillTimer(self.h,TOAST);self.u.toast_out=true;self.start_anim()}
            COPIED=>{KillTimer(self.h,COPIED);self.u.copied=None;let (w,h)=(self.u.width,self.u.height);self.redraw_rect(R(0,h-64,w,h))}
            SAVE=>{KillTimer(self.h,SAVE);self.flush()}
            CLEAN=>{
                // Expiry off: no cleanup scan at all (timer is also
                // disarmed when the setting turns off).
                if self.prefs.expiry==0{KillTimer(self.h,CLEAN);if self.dirty{self.flush()}return}
                if self.u.editing || self.press.is_some(){return}
                if self.prefs.expiry!=0 && self.s.cards.iter().any(|c|!c.keep() && now().saturating_sub(c.at)>=self.prefs.expiry as u64*3600){
                    if matches!(self.u.view,View::Preview(_)){self.navigate(View::Main)}
                    self.s.prune(self.prefs.expiry as u64,false,now());self.changed()
                }
                io::clean(&self.dir);
                if self.dirty{self.flush()}
            }
            INDICATOR=>{
                if self.pending_beacon{KillTimer(self.h,INDICATOR);self.pending_beacon=false;if self.prefs.beacon{self.flash();}}
                else if self.beacon{
                    let t=self.beacon_at.map_or(9999,|s|s.elapsed().as_millis());
                    if !self.prefs.motion&&t<1100{self.beacon_pos(1.);self.beacon_hold=true;SetTimer(self.h,INDICATOR,(1100-t) as u32,0);}
                    else if t<444{let u=t as f64/444.;let c=1.9;self.beacon_pos(1.+(c+1.)*(u-1.).powi(3)+c*(u-1.).powi(2));}
                    else if t<1100{self.beacon_pos(1.);self.beacon_hold=true;SetTimer(self.h,INDICATOR,(1100-t) as u32,0);}
                    else if t<1449{KillTimer(self.h,INDICATOR);self.beacon_hold=false;let u=(t.saturating_sub(1160) as f64/289.).clamp(0.,1.);self.beacon_pos(if self.prefs.motion{1.-u*u*u*(u*(u*6.-15.)+10.)}else{0.});}
                    else{KillTimer(self.h,INDICATOR);self.beacon=false;self.beacon_hold=false;self.beacon_at=None;if !self.showing{self.show_bar();}}
                    // Hold timer fired into the exit phase: hand the
                    // beacon back to the frame clock.
                    if self.beacon&&!self.beacon_hold{self.ensure_frame();}
                }else{KillTimer(self.h,INDICATOR);}
            }
            SCROLL=>{
                let cur=self.u.scroll as f64;
                let next=cur+(self.u.scroll_target-cur)*0.28;
                if (self.u.scroll_target-next).abs()<0.6{
                    self.u.scroll=self.u.scroll_target.round() as i32;self.scroll_active=false;
                }else{self.u.scroll=next.round() as i32;}
                self.u.scroll=self.u.scroll.clamp(0,self.u.max);
                let (w,h)=(self.u.width,self.u.height);self.redraw_rect(R(0,85,w,h));
            }
            POLL=>{if !self.u.demo&&!self.prefs.pause&&GetClipboardSequenceNumber()!=self.seen&&GetClipboardOwner()!=self.h{diag(&self.path,"poll seq changed");self.schedule_capture();}}
            // Age labels and on-disk file sizes change with time alone.
            REFRESH=>self.redraw_force(),_=>{}
        }
    }

    /// UIA snapshot: one element per visible hit (cards as list
    /// items, everything else by role), named in the UI language.
    /// Built only while a UIA client listens, after each paint.
    fn uia_elems(&self)->Vec<crate::uia::Elem>{
        let p=&self.prefs;
        let card_name=|i:usize|->(String,String,String){
            let Some(c)=self.s.cards.get(i) else{return (String::new(),String::new(),String::new())};
            let name=if !c.name.is_empty(){c.name.clone()}
                else{c.label().chars().take(90).collect::<String>().trim().to_string()};
            let name=if name.is_empty(){p.t("ca.card").into()}else{name};
            let kind=p.t(match c.kind(){2=>"item.linkItem",3=>"item.imageItem",4=>"item.fileItem",5=>"filters.colors",_=>"item.textItem"});
            let mut status=Vec::new();
            if c.pin{status.push(p.t("ca.pinned"))}
            if self.s.selected.contains(&i){status.push(p.t("ca.selected"))}
            (name,format!("{kind} · {}",age_label(p,c.at)),status.join(" · "))
        };
        let body_total=self.u.hits.iter().filter(|(r,a)|matches!(a,Body(_))&&r.2>r.0&&r.3>r.1&&r.0<self.u.width&&r.1<self.u.height).count() as i32;
        let mut body_seen=0i32;
        let mut out=Vec::with_capacity(self.u.hits.len());
        for (hit,(r,a)) in self.u.hits.iter().enumerate(){
            if r.2<=0||r.3<=0||r.0>=self.u.width||r.1>=self.u.height||r.2<=r.0||r.3<=r.1{continue}
            let (name,id,kind,status,help):(String,String,i32,String,String)=match *a{
                Idle=>continue,
                Close=>(p.t("header.close").into(),"close".into(),50000,String::new(),String::new()),
                Back=>(p.t("onboarding.back").into(),"back".into(),50000,String::new(),String::new()),
                Settings=>(p.t("header.settings").into(),"settings".into(),50000,String::new(),String::new()),
                Search=>(p.t("header.searchPlaceholder").into(),"search".into(),50004,String::new(),String::new()),
                EmojiSearch=>(p.t("ca.searchEmoji").into(),"emojiSearch".into(),50004,String::new(),String::new()),
                Reset=>(p.t("item.clear").into(),"resetSearch".into(),50000,String::new(),String::new()),
                Clear=>(p.t("item.clear").into(),"clear".into(),50000,String::new(),String::new()),
                Filter(k)=>{
                    let key=["filters.all","filters.text","filters.links","filters.images","filters.files","filters.colors"][k.min(5)];
                    (p.t(key).into(),format!("filter{k}"),50013,
                     if self.s.filter==k{p.t("ca.selected").into()}else{String::new()},String::new())
                }
                Emoji(k)=>(p.t("emoji.open").into(),format!("emoji{k}"),50000,String::new(),String::new()),
                Category(k)=>{
                    let name=if k==0{p.t("ca.recents").into()}
                        else{p.t(&format!("emoji.{}",crate::ui::EMOJI[k.min(8)].0)).into()};
                    (name,format!("emojiCategory{k}"),50013,String::new(),String::new())
                }
                SkinTone(k)=>(format!("{} {}",p.t("ca.skinTone"),k),format!("skinTone{k}"),50013,
                    if self.u.emoji_tone==k{p.t("ca.selected").into()}else{String::new()},String::new()),
                Symbol(i)=>(self.u.emoji_items.get(i).cloned().unwrap_or_default(),format!("symbol{i}"),50000,String::new(),String::new()),
                ClearRecents=>(p.t("ca.clearRecents").into(),"clearRecents".into(),50000,String::new(),String::new()),
                Body(i)=>{let (n,h,st)=card_name(i);(n,format!("card{i}"),50007,st,h)}
                Piece(i,j)=>{let (n,h,st)=card_name(i);(n,format!("card{i}Piece{j}"),50007,st,h)}
                Select(i)=>{let (n,_,st)=card_name(i);(n,format!("select{i}"),50002,st,p.t("flyout.selectItem").into())}
                Preview(i)=>{let (n,_,_)=card_name(i);(n,format!("preview{i}"),50000,String::new(),p.t("menu.preview").into())}
                Copy(i)=>(p.t("item.copy").into(),format!("copy{i}"),50000,String::new(),card_name(i).0),
                Pin(i)=>{
                    let pinned=self.s.cards.get(i).is_some_and(|c|c.pin);
                    (p.t(if pinned{"item.unpin"}else{"item.pin"}).into(),format!("pin{i}"),50000,
                     if pinned{p.t("ca.pinned").into()}else{String::new()},card_name(i).0)
                }
                Menu(i)=>(p.t("ca.card").into(),format!("menu{i}"),50000,String::new(),card_name(i).0),
                Remove(i)=>(p.t("item.delete").into(),format!("remove{i}"),50000,String::new(),card_name(i).0),
                Split(i)=>(p.t("item.ungroup").into(),format!("split{i}"),50000,String::new(),card_name(i).0),
                Tag(i,j)=>(self.s.cards.get(i).and_then(|c|c.tags.get(j)).cloned().unwrap_or_default(),
                    format!("tag{i}_{j}"),50000,String::new(),p.t("ca.tags").into()),
                Stack=>(p.t("ca.stack").into(),"stack".into(),50000,String::new(),String::new()),
                Deselect=>(p.t("flyout.deselectAll").into(),"deselect".into(),50000,String::new(),String::new()),
                SelectAll=>(p.t("flyout.selectAll").into(),"selectAll".into(),50000,String::new(),String::new()),
                Batch(paste)=>(p.t(if paste{"flyout.pasteSelected"}else{"flyout.copySelected"}).into(),
                    if paste{"batchPaste".into()}else{"batchCopy".into()},50000,String::new(),String::new()),
                BatchDelete=>(p.t("item.delete").into(),"batchDelete".into(),50000,String::new(),String::new()),
                SaveNote=>(p.t("menu.save").into(),"saveNote".into(),50000,String::new(),String::new()),
                CancelNote=>(p.t("menu.cancel").into(),"cancelNote".into(),50000,String::new(),String::new()),
                Tab(k)=>{
                    let key=["tabs.behaviour","tabs.position","tabs.appearance"][k.min(2)];
                    (p.t(key).into(),format!("tab{k}"),50019,String::new(),String::new())
                }
                Guide=>(p.t("tray.tour").into(),"guide".into(),50000,String::new(),String::new()),
                Setting(k)=>(p.t(k).into(),format!("setting:{k}"),50000,p.value(k),String::new()),
                Slide(k)=>(p.t(k).into(),format!("slider:{k}"),50015,String::new(),p.value(k)),
                Pick(k,i)=>(p.t(k).into(),format!("pick:{k}:{i}"),50013,String::new(),String::new()),
                Collapse=>(p.t(if self.s.collapsed{"item.expandPinned"}else{"item.collapsePinned"}).into(),
                    "collapsePinned".into(),50000,String::new(),String::new()),
                Top=>(p.t("item.scrollToTop").into(),"scrollTop".into(),50000,String::new(),String::new()),
                Next=>(p.t("onboarding.next").into(),"next".into(),50000,String::new(),String::new()),
                Prev=>(p.t("onboarding.back").into(),"prev".into(),50000,String::new(),String::new()),
                Skip=>(p.t("onboarding.skip").into(),"skip".into(),50000,String::new(),String::new()),
                MenuItem(idx)=>{
                    let row=self.u.menu.as_ref().and_then(|m|m.rows.get(idx));
                    match row{Some(r) if r.id!=0=>(r.label.clone(),format!("menuItem{}",r.id),50011,
                        if r.on{p.t("ca.selected").into()}else{String::new()},String::new()),
                        _=>continue}
                }
                ColorFormat(k)=>(["HEX","RGB","HSL"][k.min(2)].into(),format!("colorFormat{k}"),50000,
                    String::new(),p.t("menu.copyAs").into()),
            };
            if name.is_empty(){continue}
            let toggle=match *a{
                Select(i)=>Some(self.s.selected.contains(&i)),
                Pin(i)=>Some(self.s.cards.get(i).is_some_and(|c|c.pin)),
                Filter(k)=>Some(self.s.filter==k),
                SkinTone(k)=>Some(self.u.emoji_tone==k),
                Category(k)=>Some(matches!(self.u.view,View::Emoji(v) if v==k)),
                Tab(k)=>Some(matches!(self.u.view,View::Settings(v) if v==k)),
                Pick(k,i)=>Some(match k{
                    "position.edgePlacementTitle"=>p.edge==[0,2,1][i.min(2)],
                    "groups.panelHeight"=>p.height==[35,50,80][i.min(2)],
                    "appearance.cardViewTitle"=>p.compact==(i==1),
                    "groups.triggerPosition"=>p.trigger==i,
                    "groups.beaconStyle"=>p.style==i,
                    "theme"=>p.theme==i,
                    _=>false}),
                Setting(k)=>match k{
                    "behaviour.incognitoTitle"=>Some(p.pause),
                    "behaviour.hoverActivationTitle"=>Some(p.hover),
                    "behaviour.fullscreenProtectionTitle"=>Some(p.fullscreen),
                    "launch"=>Some(p.launch),
                    "behaviour.movePastedToTopTitle"=>Some(p.promote),
                    "behaviour.clearUnpinnedTitle"=>Some(p.forget),
                    "position.edgeLocationHintTitle"=>Some(p.hint),
                    "appearance.cardViewTitle"=>Some(p.compact),
                    "groups.copyBeacon"=>Some(p.beacon),
                    "behaviour.soundEffectsTitle"=>Some(p.sound),
                    "motion"=>Some(p.motion),
                    _=>None},
                MenuItem(idx)=>self.u.menu.as_ref().and_then(|m|m.rows.get(idx)).map(|r|r.on),
                _=>None};
            let range=match *a{
                Slide(k)=>Some(match k{
                    "groups.alignment"=>[0.,100.,if p.edge==2{p.align_h}else{p.align} as f64,5.,10.],
                    "groups.hoverZoneLength"=>[5.,100.,p.zone as f64,5.,10.],
                    "groups.triggerThickness"=>[1.,20.,p.thickness as f64,1.,2.],
                    "groups.textSize"=>[80.,125.,p.scale as f64,5.,10.],
                    _=>[0.,1000.,p.delay as f64,50.,100.]}),
                _=>None};
            let focused=match *a{
                Body(i)=>self.u.focus==Some(i),
                Search=>self.u.editing&&!self.u.emoji_edit&&self.u.note.is_none(),
                EmojiSearch=>self.u.editing&&self.u.emoji_edit,
                MenuItem(idx)=>self.u.menu.as_ref().is_some_and(|m|m.focus==idx),
                _=>false};
            let kind=if toggle.is_some()&&kind==50000{50002}else{kind};
            let value=match *a{
                Search=>Some(self.s.query.clone()),
                EmojiSearch=>Some(self.u.emoji_query.clone()),
                _=>None};
            let selected=match *a{
                Body(i)|Piece(i,_)|Select(i) if self.s.cards.get(i).is_some_and(|c|matches!(c.kind(),3|4))
                    =>Some(self.s.selected.contains(&i)),
                Filter(k)=>Some(self.s.filter==k),
                SkinTone(k)=>Some(self.u.emoji_tone==k),
                Category(k)=>Some(matches!(self.u.view,View::Emoji(v) if v==k)),
                Tab(k)=>Some(matches!(self.u.view,View::Settings(v) if v==k)),
                Pick(..)=>toggle,
                MenuItem(idx)=>self.u.menu.as_ref().and_then(|m|m.rows.get(idx)).map(|r|r.on),
                _=>None};
            let pos=match *a{
                Body(_)=>{body_seen+=1;Some((body_seen,body_total.max(body_seen)))}
                Filter(k)=>Some((k as i32+1,6)),
                Tab(k)=>Some((k as i32+1,3)),
                Category(k)=>Some((k as i32+1,9)),
                SkinTone(k)=>Some((k as i32+1,6)),
                MenuItem(idx)=>self.u.menu.as_ref().map(|m|(idx as i32+1,m.rows.len() as i32)),
                _=>None};
            let expand=match *a{
                Collapse=>Some(!self.s.collapsed),
                _=>None};
            let text=match *a{
                Body(i)|Piece(i,_)=>self.s.cards.get(i).map(|c|{
                    let full=c.label();
                    if full.is_empty(){name.clone()}else{full.chars().take(4000).collect()}
                }),
                Search=>Some(self.s.query.clone()),
                EmojiSearch=>Some(self.u.emoji_query.clone()),
                _=>None};
            let scroll_item=matches!(*a,Body(_)|Piece(..));
            let px=|n:i32|n*self.dpi/96;
            out.push(crate::uia::Elem{name,id,kind,hit,status,help,toggle,range,focused,value,selected,pos,expand,text,scroll_item,
                rect:[self.rect.0+px(r.0),self.rect.1+px(r.1),self.rect.0+px(r.2),self.rect.1+px(r.3)]});
        }
        out
    }
    fn paint_sig(&self)->u64{
        // Cheap state signature: an unchanged frame is skipped
        // entirely. Pure integer hashing — no format!/allocation.
        // Covers everything paint reads that redraw() callers can
        // change; geometry/card mutations use redraw_force() anyway.
        let mut hash:u64=0xcbf29ce484222325;
        let mut mix=|v:u64|{hash^=v;hash=hash.wrapping_mul(0x100000001b3);};
        mix(self.u.width as u64);mix(self.u.height as u64);
        mix(match self.u.view{View::Main=>1,View::Settings(k)=>10+k as u64,View::Preview(k)=>100+k as u64,View::Emoji(k)=>200+k as u64,View::Tour(k)=>300+k as u64,View::WhatsNew=>400});
        mix(self.u.scroll as u64);mix((self.u.scroll_target*10.) as u64);
        mix(self.u.max as u64);mix(self.u.prev as u64);
        mix(self.s.filter as u64);mix(self.s.collapsed as u64);
        mix(self.s.cards.len() as u64);
        for &i in &self.s.selected{mix(i as u64+1);}
        mix(self.u.copied.map_or(0,|i|i as u64+1));
        mix(self.u.focus.map_or(0,|i|i as u64+1));
        mix(self.u.note.map_or(0,|i|i as u64+1));
        let p=&self.prefs;
        for v in [p.font_id,p.lang,p.edge,p.monitor,p.align,p.align_h,p.trigger,p.height,
                  p.zone,p.thickness,p.delay,p.style,p.scale,p.limit,p.expiry,
                  p.theme,p.onboarding,p.seen_version]{mix(v as u64);}
        for v in [p.hover,p.pause,p.fullscreen,p.promote,p.forget,p.motion,
                  p.compact,p.beacon,p.hint,p.sound,p.launch]{mix(v as u64);}
        mix(p.mods as u64);mix(p.key as u64);
        mix((self.shape*1000.) as u64);mix((self.swell*100.) as u64);
        mix((self.u.view_t*1000.) as u64);mix((self.u.toast_t*1000.) as u64);mix((self.u.open_t*1000.) as u64);
        mix(self.u.toast_out as u64);
        mix((self.u.filter_x*100.) as u64);mix((self.u.cat_x*100.) as u64);
        mix(self.u.flip_sig());mix(self.u.flip_armed as u64);
        mix((self.u.lift*100.) as u64);mix(self.u.lift_card.map_or(0,|i|i as u64+1));
        mix((self.u.press_amt*100.) as u64);mix((self.u.hover_amt*100.) as u64);
        mix(self.u.emoji_tone as u64);mix(self.u.emoji_items.len() as u64);
        for g in &self.u.emoji_recents{for c in g.bytes(){mix(c as u64);}}
        for c in self.s.query.bytes().chain(self.u.toast.bytes()).chain(self.u.emoji_query.bytes()){mix(c as u64);}
        for c in &self.s.cards{
            mix(c.at);mix(c.count as u64);mix(c.pin as u64);mix(c.kind() as u64);
            for b in c.note.bytes(){mix(b as u64);}for b in c.name.bytes(){mix(b as u64);}for t in &c.tags{for b in t.bytes(){mix(b as u64);}}
            for part in &c.parts{
                match part{
                    Part::Text(t)=>{mix(1);mix(t.len() as u64);
                        for b in t.bytes().take(16).chain(t.bytes().rev().take(16)){mix(b as u64);}}
                    Part::File(t)=>{mix(2);mix(t.len() as u64);
                        for b in t.bytes().take(16).chain(t.bytes().rev().take(16)){mix(b as u64);}}
                    Part::Png(b)=>{mix(3);mix(b.len() as u64);
                        for &x in b.iter().take(8).chain(b.iter().rev().take(8)){mix(x as u64);}}
                    Part::PngRef(n)=>{mix(5);for b in n.bytes(){mix(b as u64);}}
                    Part::Html(t)=>{mix(4);mix(t.len() as u64);
                        for b in t.bytes().take(16).chain(t.bytes().rev().take(16)){mix(b as u64);}}
                }
            }
        }
        if let Some(m)=&self.u.menu{
            mix(0x6d656e75);mix(m.rows.len() as u64);mix((m.t*1000.) as u64);
            mix(m.scroll as u64);mix(m.focus as u64);mix(m.x as u64);mix(m.y as u64);
            for r in &m.rows{mix(r.id as u64);mix(r.on as u64);mix(r.danger as u64);
                for b in r.label.bytes(){mix(b as u64);}}
        }
        if matches!(self.u.view,View::Tour(_)){mix((self.u.tour_phase*1000.) as u64);}
        mix(action_sig(self.u.hover));
        mix(self.u.pressed.map_or(0,action_sig));
        mix(self.u.drag.map_or(0,|i|i as u64+1));
        mix(self.bar as u64);mix(self.beacon as u64);mix(self.showing as u64);
        mix(self.u.editing as u64);mix(self.u.blocked as u64);
        mix(self.u.recording as u64);mix(self.u.demo as u64);
        hash
    }
    unsafe fn paint(&mut self){
        let mut update=R::default();
        if GetUpdateRect(self.h,&mut update,0)==0{return}
        let sig=self.paint_sig();
        let mut ps=[0isize;12];let ptr=ps.as_mut_ptr() as H;
        let dc=BeginPaint(self.h,ptr);let mut r=R::default();GetClientRect(self.h,&mut r);
        // Skip the frame when nothing changed since the last paint.
        if dc!=0 && r.2>0 && r.3>0 && (self.anim.is_some()||self.force_paint||sig!=self.last_sig){
            let mut g=Canvas::new(dc,r.2,r.3,if self.beacon{96}else{self.dpi});
            g.blit=update;g.clip_phys(update);
            g.scale=self.prefs.scale;g.set_theme(self.prefs.theme);
            if self.beacon{
                g.round(R(0,0,r.2,r.3),0,0x000000);
                let (ir,size)=indicator_icon(self.prefs.edge,self.dpi,r);
                if self.prefs.style==0{g.image(ir,include_bytes!("../assets/copy-anything-icon.png"),8,true);}
                else{g.glyph(ir,["clipboard","check","copy","sparkle"][self.prefs.style],size,0xffffff)}
            }
            else if self.bar&&!self.showing&&self.anim.is_none(){
                // Closed edge bar: slim black pill, lightening as it swells.
                g.round(R(0,0,self.u.width,self.u.height),0,0x000000);
                let bar=self.blade_rect(0.);
                let shade=(self.swell*51.) as u32;
                let color=(shade<<16)|(shade<<8)|shade;
                let radius=(bar.2-bar.0).min(bar.3-bar.1)/2;
                g.round_raw(bar,radius,color);
            }
            else{
                let old=self.u.scroll;
                self.u.paint(&mut g,&self.prefs,&self.s);
                // Content veil behind the blade shape while it moves.
                let alpha=veil_alpha(self.shape);
                if alpha>0&&self.anim.is_some(){g.fade_rect(R(0,0,self.u.width,self.u.height),0,alpha,0);}
                if old!=self.u.scroll{self.redraw_force()}
                if self.showing&&crate::uia::listening(){
                    let elems=self.uia_elems();
                    // Top dock scrolls horizontally, side docks
                    // vertically; the other axis reports NoScroll.
                    let top=self.prefs.edge==2;
                    let visible=if top{self.u.width}else{self.u.height};
                    let pct=crate::uia::scroll_pct(self.u.scroll,self.u.max);
                    let view=crate::uia::view_pct(visible,self.u.max);
                    let scroll=if top{
                        crate::uia::ScrollInfo{h_pct:pct,v_pct:-1.,h_view:view,v_view:100.}
                    }else{
                        crate::uia::ScrollInfo{h_pct:-1.,v_pct:pct,h_view:100.,v_view:view}
                    };
                    crate::uia::publish(self.h,elems,scroll);
                }
            }
            self.last_sig=sig;
        }
        self.force_paint=false;self.dirty_rect=None;
        EndPaint(self.h,ptr);
    }
    unsafe fn message(&mut self,msg:u32,a:H,b:H)->Option<H>{
        let P(x,y)=xy(b);
        let pt=P(x*96/self.dpi,y*96/self.dpi);
        match msg{
            crate::uia::REFRESH_MSG=>self.redraw_force(),
            crate::uia::RANGE_MSG=>{
                if let Some((hit,gen,v))=crate::uia::take_range(){
                    if gen==crate::uia::generation(){
                        if let Some(&(_,Slide(k)))=self.u.hits.get(hit){
                            let p=&mut self.prefs;
                            match k{
                                "groups.alignment"=>if p.edge==2{p.align_h=v as usize}else{p.align=v as usize},
                                "groups.hoverZoneLength"=>p.zone=v as usize,
                                "groups.triggerThickness"=>p.thickness=v as usize,
                                "groups.textSize"=>p.scale=v as usize,
                                _=>p.delay=v as usize,
                            }
                            self.prefs_save();self.layout();self.probe_timer();self.redraw();
                        }
                    }
                }
            }
            crate::uia::VALUE_MSG=>{
                if let Some((hit,gen,v))=crate::uia::take_value(){
                    if gen==crate::uia::generation(){
                        match self.u.hits.get(hit){
                            Some(&(_,Search))=>{
                                self.s.query=v.clone();self.u.scroll=0;self.u.scroll_target=0.;
                                if self.u.editing&&!self.u.emoji_edit&&self.u.note.is_none(){
                                    SetWindowTextW(self.edit,w(&v).as_ptr());
                                }
                                self.redraw();
                            }
                            Some(&(_,EmojiSearch))=>{
                                self.u.emoji_query=v.clone();self.u.scroll=0;self.u.scroll_target=0.;
                                if self.u.editing&&self.u.emoji_edit{
                                    SetWindowTextW(self.edit,w(&v).as_ptr());
                                }
                                self.redraw();
                            }
                            _=>{}
                        }
                    }
                }
            }
            crate::uia::SELECT_MSG=>{
                if let Some((hit,gen,mode))=crate::uia::take_select(){
                    if gen==crate::uia::generation(){
                        if let Some(&(_,a))=self.u.hits.get(hit){
                            match a{
                                Body(i)|Piece(i,_)|Select(i)=>{
                                    if mode==2{self.s.selected.retain(|&n|n!=i);self.redraw()}
                                    else if mode==0{
                                        // Select only this card, if it can be selected.
                                        let ok=self.s.cards.get(i).is_some_and(|c|matches!(c.kind(),3|4)&&c.parts.len()<=10);
                                        if ok&&self.s.selected!=vec![i]{self.s.selected=vec![i];self.redraw()}
                                    }else if !self.s.selected.contains(&i){
                                        if !self.s.toggle(i){self.toast(self.prefs.t("toast.mergeImagesFull"))}
                                        self.redraw();
                                    }
                                }
                                Filter(k)=>if mode!=2&&self.s.filter!=k{self.act(a)},
                                Tab(k)=>if mode!=2&&self.u.view!=View::Settings(k){self.act(a)},
                                Category(k)=>if mode!=2&&self.u.view!=View::Emoji(k){self.act(a)},
                                SkinTone(k)=>if mode!=2&&self.u.emoji_tone!=k{self.act(a)},
                                MenuItem(idx)=>if mode!=2&&self.u.menu.as_ref().and_then(|m|m.rows.get(idx)).is_some_and(|r|!r.on){self.act(a)},
                                Pick(..)=>if mode!=2{self.act(a)},
                                _=>{}
                            }
                        }
                    }
                }
            }
            crate::uia::SCROLL_MSG=>{
                if b as u64==crate::uia::generation(){
                    if let Some((h,v))=crate::uia::take_scroll(){
                        let pct=if self.prefs.edge==2{h}else{v};
                        if pct>=0.&&self.u.max>0{
                            self.u.scroll_target=(pct/100.*self.u.max as f64).clamp(0.,self.u.max as f64);
                            if self.prefs.motion{self.scroll_active=true;self.ensure_frame();}
                            else{self.u.scroll=self.u.scroll_target.round() as i32;}
                            self.redraw();
                        }
                    }
                }
            }
            crate::uia::EXPAND_MSG=>{
                if let Some((hit,gen,mode))=crate::uia::take_expand(){
                    if gen==crate::uia::generation(){
                        if let Some(&(_,Collapse))=self.u.hits.get(hit){
                            // Expand asks for expanded pinned cards,
                            // Collapse for collapsed; only act on a
                            // real change.
                            if (mode==1)==self.s.collapsed{self.act(Collapse)}
                        }
                    }
                }
            }
            crate::uia::WINDOW_MSG=>{
                if b as u64==crate::uia::generation(){self.act(Close)}
            }
            crate::uia::SCROLL_ITEM_MSG=>{
                if b as u64==crate::uia::generation(){
                    if let Some(&(_,a))=self.u.hits.get(a as usize){
                        let card=match a{Body(i)|Piece(i,_)=>Some(i),_=>None};
                        if let Some(i)=card{
                            let ids=self.s.visible();
                            if let Some(pos)=ids.iter().position(|&n|n==i){
                                self.focus_at(pos);
                            }
                        }
                    }
                }
            }
            crate::uia::INVOKE_MSG|crate::uia::FOCUS_MSG=>{
                // Stale snapshot generation: the element set changed
                // since the client read it; drop instead of acting on
                // a different card/button.
                if b as u64==crate::uia::generation(){
                    if let Some(&(_,a))=self.u.hits.get(a as usize){
                        if msg==crate::uia::INVOKE_MSG{self.remember_target();self.act(a)}
                        else{match a{
                            Body(i)=>{self.u.focus=Some(i);self.redraw()}
                            MenuItem(idx)=>{if let Some(m)=&mut self.u.menu{m.focus=idx}self.redraw()}
                            Search|EmojiSearch=>self.act(a),
                            _=>{}
                        }}
                    }
                }
            }
            0xf=>self.paint(),0x14=>return Some(1),
            0x21=>return Some(if self.u.editing{1}else{3}),
            0x133=>{let t=Canvas::palette_for(self.prefs.theme);SetTextColor(a,rgb(t[5]));SetBkColor(a,rgb(t[3]));SetDCBrushColor(a,rgb(t[3]));return Some(GetStockObject(18))}
            0x111 if b==self.edit && (a>>16)==0x300 && self.u.editing && self.u.note.is_none()=>{
                if self.u.emoji_edit{self.u.emoji_query=self.edit_text();}
                else{self.s.query=self.edit_text();}
                self.u.scroll=0;
                let (w,h)=(self.u.width,self.u.height);self.redraw_rect(R(0,40,w,h));
            }
            0x113=>self.timer(a),
            REOPEN=>self.open(true),
            0x312=>if self.showing{self.hide()}else{self.open(true)},
            0x31d|RETRY=>self.schedule_capture(),
            0x200=>if self.beacon{self.open(false)}
                else if self.bar&&!self.showing{
                    if self.swell<1.{self.swell=1.;self.position(0.);self.redraw();}
                }else{self.mouse_pt=pt;self.mouse_move(pt)},
            0x201=>{
                self.mouse_pt=pt;
                if self.beacon{self.open(false);return Some(0)}
                if self.bar&&!self.showing{self.open(true);return Some(0)}
                self.remember_target();self.press=Some((self.u.hit(pt),pt));self.u.pressed=self.press.map(|p|p.0);
                if let Some(a)=self.u.pressed{self.redraw_action(a,a);}
                self.start_anim();SetCapture(self.h);if let Some((Slide(k),_))=self.press{self.slide(k,pt.0)}
                self.track_active=true;self.ensure_frame();
            }
            0x202=>self.mouse_up(pt),
            0x215=>{self.press=None;self.u.drag=None;self.u.pressed=None;self.track_active=false;self.start_anim();self.redraw()}
            0x205=>{self.mouse_pt=pt;match self.u.hit(pt){
                Body(i)|Select(i)|Menu(i)|Copy(i)|Pin(i)|Preview(i)=>self.menu(i,None),
                Piece(i,j)=>self.menu(i,Some(j)),Setting(k)=>self.setting(k,true),
                _=>{self.close_menu();self.tray_menu()},
            }}
            0x20a|0x20e=>{
                if self.u.menu.is_some(){
                    let dy=(a>>16) as i16 as i32;
                    if let Some(m)=&mut self.u.menu{
                        m.scroll=(m.scroll-dy*32/120).clamp(0,m.max_scroll(self.u.height));
                    }
                    self.redraw();return Some(0)
                }
                let dy=(a>>16) as i16 as i32;
                let diff=if msg==0x20e{dy}else{-dy};
                if self.prefs.motion{
                    if (self.u.scroll_target-self.u.scroll as f64).abs()>400.{self.u.scroll_target=self.u.scroll as f64;}
                    self.u.scroll_target=(self.u.scroll_target+diff as f64*0.6).clamp(0.,self.u.max as f64);
                    self.scroll_active=true;self.ensure_frame();
                }else{
                    self.u.scroll=(self.u.scroll+diff*3/5).clamp(0,self.u.max);
                    self.u.scroll_target=self.u.scroll as f64;
                }
                self.u.hover=Idle;self.u.lift_card=None;
                let (w,h)=(self.u.width,self.u.height);self.redraw_rect(R(0,85,w,h));
            }
            0x233=>{
                if !self.u.demo && !self.prefs.pause && self.u.note.is_none() && self.press.is_none(){
                    let was_bar=self.bar&&!self.showing;
                    let files=io::files(a);
                    for slice in files.chunks(10).rev(){self.insert(Card::new(slice.to_vec()))}
                    // Dropped onto the closed edge bar: open to show it.
                    if was_bar{self.open(true);}
                }
                DragFinish(a);
            }
            crate::drop::DROP_ENTER=>{
                // External drag reached the edge bar / shelf: open so
                // there is somewhere to drop. Paused/demo/editing
                // shelves stay shut, mirroring the drop guard below.
                if !self.u.demo && !self.prefs.pause && self.u.note.is_none(){
                    self.drop_hover=true;
                    if !self.showing{self.drop_opened=true;self.open(true);}
                }
            }
            crate::drop::DROP_LEAVE=>{
                self.drop_hover=false;
                // Left without dropping: close only what the drag opened.
                if self.drop_opened{self.drop_opened=false;if self.showing{self.hide();}}
            }
            crate::drop::DROP_DATA=>{
                self.drop_hover=false;
                let cards=*Box::from_raw(a as *mut Vec<Card>);
                let was_opened=self.drop_opened;self.drop_opened=false;
                if !self.u.demo && !self.prefs.pause && self.u.note.is_none() && self.press.is_none(){
                    for card in cards{self.insert(card);}
                    if !self.showing{self.open(true);}
                }else if was_opened && self.showing{self.hide();}
            }
            TRAY=>match b as u32{
                0x202=>if self.showing{self.hide()}else{self.open(true)},
                0x205=>self.tray_menu(),_=>{}
            }
            0x7e|0x1a=>{
                self.refresh_displays();self.layout();
                // Theme change may flip the taskbar light/dark:
                // re-issue the tray icon in the matching variant.
                if msg==0x1a{self.tray(1);}
            }
            0x10=>if self.u.demo{PostQuitMessage(0)}else{self.hide()},
            2=>PostQuitMessage(0),
            0x11=>{self.flush();return Some(1)}
            n if n!=0 && n==self.taskbar=>self.tray(0),
            _=>return None
        }
        Some(0)
    }
}
unsafe extern "system" fn wndproc(h:H,msg:u32,a:H,b:H)->H{
    if msg==0x3d{if let Some(r)=unsafe{crate::uia::get_object(h,a,b)}{return r}}
    let ret=APP.with(|cell|{
        let Ok(mut guard)=cell.try_borrow_mut() else{
            // A native menu or shell drag can pump messages. Defer clipboard reads.
            if msg==0x31d{SetTimer(h,CAPTURE,SETTLE_MS,0);return Some(0)}
            if msg==crate::drop::DROP_DATA{
                PENDING_DROP.with(|c|{
                    if let Some(old)=c.borrow_mut().replace(a){
                        drop(Box::from_raw(old as *mut Vec<Card>));
                    }
                });
                SetTimer(h,DROP_RETRY,100,0);return Some(0)
            }
            if msg==0x14{return Some(1)}
            return None
        };
        guard.as_mut().and_then(|app|app.message(msg,a,b))
    });
    ret.unwrap_or_else(||DefWindowProcW(h,msg,a,b))
}
pub unsafe fn run(){
    let demo=std::env::args_os().any(|s|s=="--demo");
    let mutex=CreateMutexW(0,0,w(if demo{"Local\\RustDrop.Sample"}else{"Local\\RustDrop.Shelf"}).as_ptr());
    if mutex==0{return}
    if GetLastError()==183{
        let other=FindWindowW(w(if demo{"CopyAnything.Demo"}else{EDGE_CLASS}).as_ptr(),std::ptr::null());
        if other!=0{PostMessageW(other,REOPEN,0,0);}
        CloseHandle(mutex);return
    }
    SetProcessDPIAware();
    if OleInitialize(0)<0{return}
    let mut token=0;
    if GdiplusStartup(&mut token,&[1,0,0],0)!=0{return}
    let instance=GetModuleHandleW(0);
    let class=w(if demo{"CopyAnything.Demo"}else{EDGE_CLASS});
    let mut ico=LoadImageW(instance,1usize as W,1,32,32,0);
    if ico==0{ico=icon()}
    let wc=WC(0,wndproc,0,0,instance,ico,LoadCursorW(0,32512),0,std::ptr::null(),class.as_ptr());
    if RegisterClassW(&wc)==0{return}
    let h=CreateWindowExW(NOACT|0x88,class.as_ptr(),w(if demo{"Copy Anything · تجربة"}else{"Copy Anything"}).as_ptr(),
        POPUP|0x02000000,0,0,270,420,0,0,instance,0);
    if h==0{return}
    let mut app=App::new(h,ico,demo);
    app.start();
    APP.with(|cell|*cell.borrow_mut()=Some(app));
    InvalidateRect(h,0,0);
    let mut msg=Message::default();
    let ptr=&mut msg as *mut _ as H;
    while GetMessageW(ptr,0,0,0)>0{
        if matches!(msg.msg,0x100|0x104) && APP.with(|c|c.borrow_mut().as_mut().is_some_and(|a|a.keyboard(msg.wp as u32))){continue}
        if demo && matches!(msg.msg,0x7b|0x300..=0x302){continue}
        TranslateMessage(ptr);DispatchMessageW(ptr);
    }
    if let Some(mut app)=APP.with(|c|c.borrow_mut().take()){
        app.flush();
        if !demo{RemoveClipboardFormatListener(h);UnregisterHotKey(h,1);crate::drop::unregister(h,app.drop_target);}
        app.tray(2);DestroyWindow(h);DeleteObject(app.edit_font);
    }
    crate::feedback::close();DestroyIcon(ico);io::clear_thumbnails();GdiplusShutdown(token);OleUninitialize();CloseHandle(mutex);
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn encrypted_recovery_does_not_replace_unreadable_history(){
        let dir=std::env::temp_dir().join(format!("edr-recover-{}-{}",std::process::id(),now()));
        fs::create_dir(&dir).unwrap();
        let first=Card::new(vec![Part::Text("السجل".into())]);
        let second=Card::new(vec![Part::Text("pending".into())]);
        let primary=dir.join("history.bin");
        let pending=dir.join("pending.bin");
        fs::write(&primary,b"unreadable").unwrap();
        assert!(io::store(&pending,std::slice::from_ref(&second)));
        assert_eq!(recover(&dir),(vec![second.clone()],true,false));
        assert_eq!(fs::read(&primary).unwrap(),b"unreadable");
        assert!(io::store(&primary,std::slice::from_ref(&first)));
        assert_eq!(recover(&dir),(vec![second,first],false,true));
        fs::remove_file(&primary).unwrap();
        let _=fs::remove_file(primary.with_extension("bak"));
        fs::remove_file(&pending).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn hit_zone_follows_dock_and_monitor(){
        let m=Monitor{work:R(-1920,0,0,1080),..Default::default()};
        let mut p=Prefs::default();
        for (edge,cursor) in [(0,P(-1920,540)),(1,P(-1,540)),(2,P(-960,0))]{
            p.edge=edge;
            let r=geometry(&p,m,96,View::Main);
            let hot=zone(r,&p);
            assert!(contains(hot,cursor));assert!(!contains(hot,P(-960,300)));
        }
    }
    #[test]
    fn copy_indicator_visible_on_each_dock_and_dpi(){
        for dpi in [96,120,144,192,240]{
            for edge in 0..3{
                let (width,height)=if edge==2{(112,52)}else{(52,112)};
                let r=R(0,0,width*dpi/96,height*dpi/96);
                let (icon,size)=indicator_icon(edge,dpi,r);
                assert!(icon.0>0 && icon.1>0 && icon.2<r.2 && icon.3<r.3);
                assert!(size>=26 && size<=icon.2-icon.0);
            }
        }
    }
    #[test]
    fn native_render_and_hit_test_without_clipboard(){
        #[link(name="gdi32")]
        extern "system"{
            fn GetPixel(dc:H,x:i32,y:i32)->u32;
        }
        unsafe{
            let mut token=0;
            assert_eq!(GdiplusStartup(&mut token,&[1,0,0],0),0);
            // Use a nonvisible test window solely as a compatible drawing surface.
            let h=CreateWindowExW(NOACT,w("STATIC").as_ptr(),w("").as_ptr(),POPUP,
                0,0,1080,720,0,0,GetModuleHandleW(0),0);
            assert_ne!(h,0);
            let dc=GetDC(h);
            let mem=CreateCompatibleDC(dc);
            let bmp=CreateCompatibleBitmap(dc,1080,720);
            let old=SelectObject(mem,bmp);
            let mut app=App::new(h,0,true);
            app.showing=true;app.prefs.fullscreen=false;
            app.flash();
            assert!(!app.pending_beacon && !app.u.toast.is_empty());
            app.showing=false;app.u.toast.clear();app.u.toast_t=0.;
            app.anim_active=false;
            app.u.width=270;app.u.height=540;
            let paint=|a:&mut App|{
                let mut g=Canvas::new(mem,a.u.width,a.u.height,96);
                a.u.paint(&mut g,&a.prefs,&a.s);
            };
            let old_edge=app.prefs.edge;
            app.s.cards.insert(0,Card::new(vec![Part::Text("عند نسخ نص أو صورة تظهر بطاقة جديدة في السجل. اختر زر التكبير لمعاينة المحتوى كاملًا، ثم اضغط على زر النسخ للعودة إليه في أي وقت.".into())]));
            for edge in [0,1]{
                app.prefs.edge=edge;
                for i in [0,1]{
                    app.u.go(View::Preview(i));app.u.view_t=1.;app.u.width=722;app.u.height=540;
                    paint(&mut app);
                    let r=crate::ui::flyout(&app.s,i,722,540,&app.prefs);
                    assert_eq!(r.2-r.0,440);
                    assert_eq!(app.u.hit(P(r.0+120,270)),Body(i));
                    assert!(app.u.hits.iter().any(|(rect,a)|*a==Copy(i)&&rect.0>=r.0&&rect.2<=r.2));
                    let button=app.u.hits.iter().find(|(rect,a)|*a==Copy(i)&&rect.0>=r.0&&rect.2<=r.2).unwrap().0;
                    assert!((button.1..button.3).any(|y|(button.0..button.2).any(|x|GetPixel(mem,x,y)&255>130)),"missing copy glyph {edge} {i} {button:?}");
                    let card=app.u.hits.iter().find(|(_,a)|*a==Body(1)).unwrap().0;
                    if i==0{
                        assert_eq!(card.2-card.0,card.3-card.1);
                        assert!((r.1+54..r.3-15).any(|y|(r.0+16..r.2-16).any(|x|GetPixel(mem,x,y)&255>130)),"missing text pixels");
                    }
                    if edge==0 && std::env::var_os("CA_PREVIEW").is_some(){
                        let mut data=Vec::new();
                        for y in 0..540{for x in 0..722{data.extend_from_slice(&GetPixel(mem,x,y).to_le_bytes()[..3])}}
                        std::fs::write(format!("../work/fly{i}.rgb"),data).unwrap();
                    }
                }
            }
            app.s.cards.remove(0);app.prefs.edge=old_edge;app.u.go(View::Main);app.u.width=270;app.u.height=540;
            if std::env::var_os("CA_PREVIEW").is_some(){
                for i in 0..5 {
                    {let mut g=Canvas::new(mem,136,136,192);crate::feedback::draw(&mut g,i%4,i!=4);}
                    let mut data=Vec::new();
                    for y in 0..136{for x in 0..136{data.extend_from_slice(&GetPixel(mem,x,y).to_le_bytes()[..3])}}
                    std::fs::write(format!("../work/pulse{i}.rgb"),data).unwrap();
                }
                println!("faces {:?}",crate::fonts::available());
                for (i,view) in [View::Settings(1),View::Settings(0),View::Settings(2),View::Emoji(0),View::Main].into_iter().enumerate(){
                    app.u.go(view);app.u.view_t=1.;app.u.width=292;app.u.height=590;paint(&mut app);
                    let mut data=Vec::new();
                    for y in 0..590{for x in 0..292{data.extend_from_slice(&GetPixel(mem,x,y).to_le_bytes()[..3])}}
                    std::fs::write(format!("../work/test{i}.rgb"),data).unwrap();
                }
                app.u.go(View::Main);app.u.width=270;app.u.height=540;
            }
            paint(&mut app);
            assert_eq!(app.u.hit(P(31,137)),Select(0));
            assert_eq!(app.u.hit(P(120,170)),Body(0));
            assert_ne!(GetPixel(mem,120,170),0);
            assert_ne!(GetPixel(mem,120,170),0xffffffff);
            for i in 0..4{
                app.u.scroll=(i*182).min(app.u.max);
                paint(&mut app);
                let (r,a)=app.u.hits.iter().find(|(_,a)|*a==Select(i as usize)).copied().unwrap();
                assert_eq!(app.u.hit(P((r.0+r.2)/2,(r.1+r.3)/2)),a);
                app.act(a);
            }
            paint(&mut app);
            assert_eq!(app.u.hit(P(150,100)),Stack);
            app.act(Stack);
            assert_eq!(app.s.cards[0].parts.len(),4);
            for view in [View::Preview(0),View::Settings(0),View::Settings(1),View::Settings(2),View::Emoji(0),View::Tour(0)]{
                app.u.go(view);app.u.width=380;app.u.height=500;paint(&mut app);
                assert!(!app.u.hits.is_empty());
            }
            app.u.go(View::Main);app.prefs.edge=2;app.u.width=1050;app.u.height=320;paint(&mut app);
            assert_eq!(app.u.hit(P(935,200)),Body(0));
            assert!(!app.dirty && !app.registered);
            SelectObject(mem,old);DeleteObject(bmp);DeleteDC(mem);ReleaseDC(h,dc);
            DestroyWindow(h);DeleteObject(app.edit_font);io::clear_thumbnails();GdiplusShutdown(token);
        }
    }
    #[test]
    fn demo_four_distinct_images_in_drag_order(){
        unsafe{
            let mut token=0;assert_eq!(GdiplusStartup(&mut token,&[1,0,0],0),0);
            let mut s=Shelf{cards:sample(),..Default::default()};
            for i in [3,0,2,1]{assert!(s.toggle(i))}
            let direct=s.payload(0).unwrap();
            assert!(s.stack());assert_eq!(direct.parts,s.cards[0].parts);
            for (j,n) in [3,0,2,1].into_iter().enumerate(){
                let Part::Png(p)=&direct.parts[j] else{panic!()};
                assert_eq!(dim(p,16),480);
                assert_eq!(io::dib(p),io::dib(&demo_image(n)));
                assert_ne!(p,&demo_image((n+1)%4));
            }
            GdiplusShutdown(token);
        }
    }
}

#[test]
fn capture_decision_matrix(){
    assert!(should_capture(2,1,false,false,false));
    assert!(!should_capture(1,1,false,false,false));
    assert!(!should_capture(2,1,true,false,false));
    assert!(!should_capture(2,1,false,true,false));
    assert!(!should_capture(2,1,false,false,true));
}

#[test]
fn spring_hysteresis_swell_and_veil(){
    // Spring 500/32 mass 0.5 settles at the target from either side.
    for (start,target) in [(0.,1.),(1.,0.),(0.4,1.)]{
        let (mut x,mut v)=(start,0.);
        for _ in 0..240{spring_step(&mut x,&mut v,target,500.,32.,0.5,1./60.);}
        assert!((x-target).abs()<0.001,"x={x} target={target}");
        assert!(v.abs()<0.01);
    }
    // Dead band: 255 keep-open, 290 start-close for the 270px blade.
    assert_eq!(hysteresis(255.,0.,270.),Hysteresis::Inside);
    assert_eq!(hysteresis(270.,0.,270.),Hysteresis::DeadBand);
    assert_eq!(hysteresis(290.,0.,270.),Hysteresis::DeadBand);
    assert_eq!(hysteresis(291.,0.,270.),Hysteresis::Outside);
    assert_eq!(hysteresis(100.,21.,270.),Hysteresis::Outside);
    assert_eq!(hysteresis(100.,10.,270.),Hysteresis::DeadBand);
    // Bar swell: full on contact / drag approach, none far away.
    assert_eq!(bar_swell_target(0.,false),1.);
    assert_eq!(bar_swell_target(64.,false),0.);
    assert_eq!(bar_swell_target(90.,true),1.);
    assert!(bar_swell_target(32.,false)>0.4&&bar_swell_target(32.,false)<0.6);
    // Veil: opaque-ish when closed, gone when open.
    assert_eq!(veil_alpha(1.),0);
    assert!(veil_alpha(0.)>150);
    assert!(veil_alpha(0.5)<veil_alpha(0.));
}
