//! Native shelf host. Only the normal mode registers a clipboard listener.
use crate::{canvas::Canvas,io,labels::NAMES,model::*,native::*,prefs::*,shelf::*,ui::{age_label,paint_menu_rows,push_recent,spring_step,top_slider_span,union_rect,Action,GlassMenu,MenuRow,Ui,View},win::*};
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
const COPY_RETRY:H=16;
const WARM_EMOJI:H=17;
const RETRY:u32=0x8002;
const NOACT:u32=0x08000000;
const POPUP:u32=0x80000000;
#[link(name="dwmapi")]
extern "system"{fn DwmSetWindowAttribute(h:H,attr:u32,val:*const u32,size:u32)->i32;}
#[link(name="winmm")]
extern "system"{fn timeBeginPeriod(ms:u32)->u32;fn timeEndPeriod(ms:u32)->u32;}
#[link(name="shell32")]
extern "system"{fn Shell_NotifyIconGetRect(id:*const NotifyIconId,rect:&mut R)->i32;}
#[repr(C)]
struct NotifyIconId{size:u32,hwnd:H,id:u32,guid:[u8;16]}
/// Only the immersive dark/light frame. DWMSBT_TRANSIENTWINDOW was
/// removed in v0.4.19: this window is an opaque GDI back-buffer with
/// no alpha, and the acrylic backdrop material left a stuck gray
/// rectangle behind the region-shaped bar/beacon on re-show.
unsafe fn apply_native_glass(h:H,theme:usize){
    let dark=if theme==THEME_LIGHT{0}else{1}; // DWMWA_USE_IMMERSIVE_DARK_MODE
    DwmSetWindowAttribute(h,20,&dark,4);
}
/// Fallback opacity only if the per-pixel presenter fails. Dark/light are opaque
/// original surfaces (255, ClearType text on a solid ground).
/// Glass is translucent (158) so the Composition backdrop blur
/// behind the shelf is plainly visible through the content — at
/// the old 208 it read as a faint coloured layer, not glass.
fn shelf_alpha(theme:usize)->u8{if theme==THEME_GLASS{172}else{255}}
/// Closed bar / copy tab follow the current style (in Glass
/// the notch must be glass, not black): (fill, ink, window alpha).
/// Glass fill is translucent charcoal over the live backdrop;
/// light is white with dark ink; dark is the original black.
fn notch(theme:usize)->(u32,u32,u8){
    match theme{1=>(0xffffff,0x111111,255),2=>(0x171717,0xffffff,0),_=>(0x000000,0xffffff,255)}
}
const EDGE_CLASS:&str="RustDrop.Shelf.1";
thread_local!{static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
thread_local!{
    /// Dropped cards that arrived while APP was borrowed (modal menu /
    /// own drag pumping messages); drained by the DROP_RETRY timer so
    /// a drop is never lost or leaked.
    static PENDING_DROP:RefCell<Option<H>>=const{RefCell::new(None)};
}
fn diag(path:&Path,msg:&str){use std::io::Write;let f=path.join("diag.log");if std::fs::metadata(&f).map(|m|m.len()>262144).unwrap_or(false){let _=std::fs::remove_file(&f);}if let Ok(mut o)=std::fs::OpenOptions::new().create(true).append(true).open(f){let _=writeln!(o,"{} {msg}",now());}}
pub(crate) fn indicator_path(R(x,y,b,h):R,progress:f64,edge:usize,dpi:i32,thickness:usize,max_depth:i32)->Vec<P>{
        // The tab grows out of the black edge border itself: at
        // progress 0 it is exactly the closed bar (thickness deep,
        // tapered ends), then the centre bulges inward with a
        // smooth cosine taper back to the border at both ends.
        // Never a detached square.
        let (w,hh)=((b-x) as f64,(h-y) as f64);
        let p=progress.clamp(0.,1.04);
        let bar=(thickness as f64).clamp(1.,12.);
        let along_total=if edge==2{w}else{hh};
        let half=(along_total/2.)*(0.62+0.38*p.min(1.));
        let plateau=half*0.52;
        let centre=bar+(max_depth as f64-bar)*p;
        let mut pts:Vec<P>=vec![];
        for i in 0..=56{
            let along=-half+2.*half*i as f64/56.;
            let a=along.abs();
            let boxv=if a<=plateau{1.}else{0.5*(1.+((a-plateau)/(half-plateau).max(1.)*std::f64::consts::PI).cos())};
            let d=(bar+(centre-bar)*boxv)*dpi as f64/96.;
            let pt=match edge{
                0=>P(d.round() as i32,(hh/2.+along).round() as i32),
                1=>P((w-d).round() as i32,(hh/2.+along).round() as i32),
                _=>P((w/2.+along).round() as i32,d.round() as i32),
            };
            pts.push(pt);
        }
        match edge{
            0=>{pts.push(P(0,hh as i32));pts.push(P(0,0));}
            1=>{pts.push(P(w as i32,hh as i32));pts.push(P(w as i32,0));}
            _=>{pts.push(P(w as i32,0));pts.push(P(0,0));}
        }
        pts
}
/// Closed edge bar region: almost hidden and curved like the
/// original — 1px at the ends tapering to the chosen thickness at
/// the centre (plus swell), never a square strip.
fn bar_path(r:R,edge:usize)->Vec<P>{
    let (w,h)=((r.2-r.0) as f64,(r.3-r.1) as f64);
    let depth=if edge==2{h}else{w};
    let mut pts:Vec<P>=vec![];
    for i in 0..=56{
        let t=i as f64/56.;
        let d=1.+(depth-1.)*(std::f64::consts::PI*t).sin().powf(0.65);
        let pt=match edge{
            0=>P(r.0+d.round() as i32,r.1+(h*t).round() as i32),
            1=>P(r.2-d.round() as i32,r.1+(h*t).round() as i32),
            _=>P(r.0+(w*t).round() as i32,r.1+d.round() as i32),
        };
        pts.push(pt);
    }
    match edge{
        0=>{pts.push(P(r.0,r.3));pts.push(P(r.0,r.1));}
        1=>{pts.push(P(r.2,r.3));pts.push(P(r.2,r.1));}
        _=>{pts.push(P(r.2,r.1));pts.push(P(r.0,r.1));}
    }
    pts
}
fn indicator_icon(edge:usize,dpi:i32,r:R)->(R,i32){
    let unit=|n:i32|(n*dpi+48)/96;
    let (cx,cy)=match edge{0=>(unit(25),r.3/2),1=>(r.2-unit(25),r.3/2),_=>(r.2/2,unit(25))};
    let half=unit(15);
    (R(cx-half,cy-half,cx+half,cy+half),unit(26))
}

fn should_capture(seq:u32,seen:u32,owner_is_self:bool,pause:bool,demo:bool)->bool{!demo&&!pause&&seq!=seen&&!owner_is_self}
/// True fullscreen geometry: exact monitor cover and NOT maximized
/// (a zoomed window covers the work area and is normal use).
fn fullscreen_rect(r:R,b:R,zoomed:bool)->bool{!zoomed && r.0==b.0 && r.1==b.1 && r.2==b.2 && r.3==b.3}
/// Upstream paste cooldown: allowed when no paste yet or the last
/// one is at least `cooldown_ms` old (600 item / 180 emoji).
fn paste_allowed(last:Option<Instant>,now:Instant,cooldown_ms:u64)->bool{
    last.is_none_or(|t|now.saturating_duration_since(t).as_millis() as u64>=cooldown_ms)
}

/// Logical rect a scroll frame must repaint. Top-dock settings cards
/// start under the 52px header (card top 58, titles at 68); the old
/// fixed 85px dirty top never repainted those titles while the cards
/// slid horizontally, so they clipped at 85px and ghosted/overlapped.
/// Side views keep the 85px top (their content clip starts at 86).
/// Top-settings slider geometry lives in ui::top_slider_span,
/// shared with ui::settings_top paint so bars and pointer agree.
fn side_slider_dx(width:i32,x:i32,rtl:bool)->i32{
    (if rtl{width+27-x}else{x-27}).clamp(0,width)
}
fn scroll_dirty_rect(view:View,edge:usize,w:i32,h:i32)->R{
    match view{
        View::Settings(_) if edge==2=>R(0,46,w,h),
        View::Preview(_)=>R(0,0,w,h),
        View::Main=>R(0,50,w,h),
        _=>R(0,85,w,h),
    }
}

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
fn pull_out(edge:usize,start:P,end:P)->bool{
    let (across,along)=match edge{
        0=>(end.0-start.0,end.1-start.1),
        1=>(start.0-end.0,end.1-start.1),
        _=>(end.1-start.1,end.0-start.0)
    };
    across.abs()>along.abs() && (across < -18 || across>if edge==2{56}else{68})
}
fn bar_swell_target(dist:f64,dragging:bool)->f64{
    if dragging&&dist<96.{return 1.}
    // Muelle magnify falloff: inverted smoothstep 1-3d^2+2d^3,
    // so the bar swells elastically instead of linearly.
    let d=(dist/64.).clamp(0.,1.);
    1.-3.*d*d+2.*d*d*d
}
/// Power tier for polling: 0 = AC/unknown, 1 = on battery,
/// 2 = battery saver. Upstream slows its closed-panel cursor poll
/// on battery (window.ts POLL_SLOW_BATTERY_MS=100 vs AC 75); ours is
/// already far lighter far away, so only the mid tiers stretch and
/// the near-edge 16ms frame clock never changes (hover feel intact).
fn power_tier(ac:u8,flag:u8)->u32{
    if flag&1!=0{2}else if ac==0{1}else{0}
}
/// Closed-shelf edge polling interval. Near/inside (or swelling) stays
/// on the 16ms frame clock so hover-open and swell feel instant; the
/// approach band polls at 60ms (100 battery / 150 saver); farther out
/// the interval backs off with cursor stillness (still_ms = how long
/// the cursor has not moved), so an idle desktop wakes ~1x/4s instead
/// of 1x/s, while a moving cursor still gets a 250ms approach check
/// at 240-480px. Battery/saver stretch the mid and still tiers.
fn probe_interval(dist:f64,swell:f64,still_ms:u32,power:u32)->u32{
    if swell>=0.01||dist<=96.{16}
    else if dist<=240.{[60,100,150][power.min(2) as usize]}
    else if dist<=480.{
        if still_ms>=2000{[1000,1500,2000][power.min(2) as usize]}
        else{[250,400,600][power.min(2) as usize]}
    }
    else if still_ms>=2000{[4000,6000,8000][power.min(2) as usize]}
    else if still_ms>=500{[2000,3000,4000][power.min(2) as usize]}
    else{[1000,1500,2000][power.min(2) as usize]}
}
/// Content veil alpha behind the blade shape: content dims first on
/// close and fades in behind the growing shape on open (upstream Panel).
// Integer scroll positions must always converge, even with sub-pixel wheel deltas.
fn wheel_step(current:i32,target:f64,dt:f64)->(i32,bool){
    let gap=target.round() as i32-current;
    if gap==0{return (current,false)}
    let step=((gap.abs() as f64*(1.-(-dt*32.).exp())).ceil() as i32).clamp(1,gap.abs());
    (current+step*gap.signum(),step!=gap.abs())
}
fn veil_alpha(progress:f64)->u32{((1.-progress.clamp(0.,1.))*170.) as u32}
/// Copy-indicator entry curve (upstream 444ms easeOutBack, ~3.8%
/// overshoot) and its inverse on the rising part, so a re-copy can
/// reverse from the tab's current progress instead of jumping.
pub(crate) fn beacon_enter(u:f64)->f64{let c=1.9;1.+(c+1.)*(u-1.).powi(3)+c*(u-1.).powi(2)}
fn beacon_enter_u(progress:f64)->f64{
    let (mut best,mut bd)=(0.,f64::MAX);
    for i in 0..=200{let u=i as f64/200.;let d=(beacon_enter(u)-progress).abs();
        if d<bd{bd=d;best=u;}}
    best
}
/// Indicator icon choreography (upstream): 110ms delay, grow
/// 0.5 -> 1.082, settle to 1; on exit the icon leaves before the tab.
/// Returns (scale, alpha 0..1).
pub(crate) fn beacon_icon(t:u128,motion:bool)->(f64,f64){
    if !motion{return (1.,1.)}
    let smooth=|u:f64|{let u=u.clamp(0.,1.);u*u*(3.-2.*u)};
    if t<110{(0.5,0.)}
    else if t<390{let u=(t-110) as f64/280.;(0.5+0.582*smooth(u),((t-110) as f64/120.).clamp(0.,1.))}
    else if t<550{(1.082-0.082*smooth((t-390) as f64/160.),1.)}
    else if t<1160{(1.,1.)}
    else{let u=((t-1160) as f64/180.).clamp(0.,1.);(1.-0.3*u,1.-u)}
}
/// Blade shape animation state: (last frame, opening, progress, velocity).
type Anim=(Instant,bool,f64,f64);

// A stock edit control handles a few clipboard commands synchronously, before
// the application message loop. Prevent those routes in the isolated demo too.
#[link(name="comctl32")]
extern "system"{
    fn SetWindowSubclass(h:H,proc:unsafe extern "system" fn(H,u32,H,H,usize,usize)->H,id:usize,data:usize)->i32;
    fn DefSubclassProc(h:H,m:u32,a:H,b:H)->H;
}
pub(crate) unsafe fn guard_demo(h:H)->bool{SetWindowSubclass(h,isolated_edit,2,0)!=0}
unsafe extern "system" fn isolated_edit(h:H,m:u32,a:H,b:H,_:usize,_:usize)->H{
    if matches!(m,0x7b|0x300..=0x302) || (m==0x102 && matches!(a,3|22|24)){return 0}
    DefSubclassProc(h,m,a,b)
}
#[derive(Default)]
pub(crate) struct Wheel { last: Option<(Instant,i32)>, streak:u32 }
impl Wheel {
    pub(crate) fn delta(&mut self,delta:i32,now:Instant)->i32{
        // Precision touchpads already encode velocity in fractional ticks.
        let rapid=self.last.is_some_and(|(t,d)|d.signum()==delta.signum()
            && d.abs()>=120 && now.saturating_duration_since(t).as_millis()<=85);
        self.streak=if rapid&&delta.abs()>=120{(self.streak+1).min(4)}else{0};
        self.last=Some((now,delta));
        delta*(4+self.streak as i32)/4
    }
}
struct App {
    wheel:Wheel,backdrop:crate::glass_frame::Backdrop,
    h:H,edit:H,edit_font:H,icon:H,taskbar:u32,
    prefs:Prefs,s:Shelf,u:Ui,path:PathBuf,dir:PathBuf,dirty:bool,locked:bool,recovered:bool,first_run:bool,
    monitor:Monitor,displays:Vec<Monitor>,rect:R,dpi:i32,
    showing:bool,held:bool,armed:bool,beacon:bool,target:H,
    inside:Option<Instant>,left:Option<Instant>,anim:Option<Anim>,pending_beacon:bool,closed_at:Option<Instant>,closed_spot:Option<(u64,i32)>,new_while_closed:bool,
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
    probe_ms:u32,probe_pt:P,probe_still:u32,power:u32,power_at:Option<Instant>,pos_cache:Option<(R,R,usize,i32,Option<R>)>,beacon_cache:Option<(R,i32,usize,i32,usize)>,
    // One 16ms frame clock (FRAME) drives blade spring, ui anims,
    // smooth scroll, press tracking, fast probe and beacon phases.
    frame_on:bool,anim_active:bool,scroll_active:bool,track_active:bool,beacon_hold:bool,beacon_progress:f64,probe_hit_pt:P,scroll_last:Option<Instant>,
    // In-panel glass menu: what the open menu acts on, and the last
    // mouse position (menu anchor) in logical panel coordinates.
    pending_menu:Option<PendingMenu>,mouse_pt:P,
    // OLE drop target (drop.rs): registration handle, whether the
    // current external drag opened the shelf (so DragLeave closes it
    // again), and whether a drag is hovering (probe must not auto-hide
    // the shelf from under an in-progress drag).
    drop_target:H,drop_opened:bool,drop_hover:bool,
    glass:Option<Box<crate::glass::Glass>>,
    surface:Option<crate::surface::Surface>,per_pixel:bool, surface_failed:bool,
    tray_pop:Option<Box<TrayPopup>>,
    // Upstream paste guards (tryPaste.ts + ipc.ts): a second paste
    // inside 600ms (item) / 180ms (emoji) is dropped, so the second
    // click of a double-click never pastes twice. Timestamps only.
    last_paste:Option<Instant>,last_emoji_paste:Option<Instant>,
    pending_copy:Option<(Card,bool,u32,u8,H)>,
    demo_frames:Vec<(View,u128)>,
}
/// Tray menu popup: its own small topmost window anchored to the
/// tray icon (not inside the shelf — it appeared at the top
/// shelf instead of beside the tray icon). Spring entrance/exit:
/// fade + 8px rise from the taskbar edge, themed glass rows shared
/// with the in-panel menu (ui::paint_menu_rows).
struct TrayPopup{
    hwnd:H,rows:Vec<MenuRow>,hover:Option<usize>,focus:usize,scroll:i32,
    t:f64,v:f64,closing:bool,rect:R,above:bool,dpi:i32,last:Instant,
}
/// Place a w x h popup beside the tray icon rect, clamped inside
/// the work area. Above the icon when it sits in the lower half
/// (normal taskbar), below otherwise. Returns (rect, above).
/// Tray menu logical width: widest label measured with the real
/// font at the real text size, plus icon (40) + check (34) +
/// padding (12). Clamped 300..=440 so it always fits whole.
unsafe fn tray_menu_width(rows:&[MenuRow],scale:usize,dpi:i32,font_id:usize)->i32{
    let dc=CreateCompatibleDC(0);
    if dc==0{return 340}
    let px=(crate::canvas::dpi_px(13,dpi)*scale as i32+50)/100;
    let f=font(px.max(8),500,crate::fonts::face(font_id));
    let old=SelectObject(dc,f);
    let mut widest=0;
    for row in rows{
        if row.label.is_empty(){continue}
        let mut extent=P(0,0);
        let w=crate::win::w(&row.label);
        if GetTextExtentPoint32W(dc,w.as_ptr(),(w.len()-1) as i32,&mut extent)!=0{
            widest=widest.max(extent.0);
        }
    }
    SelectObject(dc,old);DeleteObject(f);DeleteDC(dc);
    ((widest*96+dpi-1)/dpi.max(96)+102).max(260)
}
fn tray_popup_rect(icon:R,work:R,w:i32,h:i32)->(R,bool){
    let gap=8;
    let above=icon.1+icon.3>work.1+work.3;
    // Align to the icon's own side (Windows tray menus open with
    // their corner at the click): right-half icon -> menu right
    // edge at the icon, left-half -> menu left edge at the icon.
    // Centring on the icon then clamping pushed the menu far from
    // a right-side tray icon on wide screens.
    let x=if (icon.0+icon.2)/2>=(work.0+work.2)/2{icon.2-w+8}else{icon.0-8};
    let x=x.clamp(work.0+gap,(work.2-w-gap).max(work.0+gap));
    let y=if above{icon.1-h-gap}else{icon.3+gap};
    let y=y.clamp(work.1+gap,(work.3-h-gap).max(work.1+gap));
    (R(x,y,x+w,y+h),above)
}
/// What an open glass menu will act on when a row is picked.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum PendingMenu{Card(usize,Option<usize>),Clear,Font,Lang,Edit(usize,usize),Tray}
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
    let px=|i:i32|crate::canvas::dpi_px(i,dpi);
    let top=p.edge==2;
    let (width,height)=match view {
        View::Main|View::Preview(_)|View::Settings(_) if top=>((sw-px(60)).max(px(320)).min(px(1080)),px(210)),
        View::Main=>(px(270), (sh*p.height as i32/100).max(px(340))),

        View::Preview(_)=>(px(808),(sh*p.height as i32/100).max(px(340))),
        View::Settings(_)=>(px(270),(sh*p.height as i32/100).max(px(340))),
        View::Tour(_)=>(px(380),px(480)),
        View::WhatsNew=>(px(340),px(520)),
        View::Emoji(_) if top=>((sw-px(60)).max(px(320)).min(px(1080)),px(420)),
        View::Emoji(_)=>(px(316),px(420)),
    };
    let (width,height)=(width.min(sw),height.min(sh));
    let left=match p.edge{0=>x,1=>b-width,_=>x+(sw-width)*p.align_h as i32/100};
    let up=if top{y}else{y+(sh-height)*p.align as i32/100};
    R(left,up,left+width,up+height)
}
fn zone(r:R,work:R,p:&Prefs)->R{
    let R(x,y,b,h)=r;
    // Original: strip length = min(panelHeight, screenHeight x
    // hotZoneHeight) (useEdgeHover) - zone% is of the work area, not
    // of the panel, so it stays put when panel height changes.
    // Thickness floor 6px physical so the strip stays pointable.
    let thick=(p.thickness as i32).max(6);
    if p.edge==2{
        let want=if p.zone<35{275}else if p.zone<55{400}else{575};
        let len=want.min(b-x);
        let a=x+(b-x-len)*p.trigger as i32/2;
        R(a,y,a+len,y+thick)
    }else{
        let len=((work.3-work.1)*p.zone as i32/100).min(h-y);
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
        Body(i)=>(9,i as u64),Piece(i,j)=>(10,(i as u64)<<20|j as u64),FolderItem(i,j)=>(43,(i as u64)<<20|j as u64),
        Select(i)=>(11,i as u64),Stack=>(12,0),Deselect=>(13,0),SelectAll=>(14,0),
        Preview(i)=>(15,i as u64),Copy(i)=>(16,i as u64),Pin(i)=>(17,i as u64),
        Menu(i)=>(18,i as u64),Remove(i)=>(19,i as u64),Split(i)=>(20,i as u64),
        SaveNote=>(21,0),CancelNote=>(22,0),Category(k)=>(23,k as u64),
        Symbol(i)=>(24,i as u64),SkinTone(k)=>(25,k as u64),EmojiSearch=>(26,0),
        ClearRecents=>(27,0),Tab(k)=>(28,k as u64),Guide=>(29,0),
        Pick(k,i)=>(30,(k.len() as u64)<<20|i as u64),Slide(k)=>(31,k.len() as u64),
        Setting(k)=>(32,k.len() as u64),Collapse=>(33,0),Top=>(34,0),
        Next=>(35,0),Prev=>(36,0),Skip=>(37,0),
        MenuItem(i)=>(38,i as u64),ColorFormat(i)=>(39,i as u64),Batch(b)=>(40,b as u64),Tag(i,j)=>(41,(i as u64)<<20|j as u64),BatchDelete=>(42,0),HotkeyCancel=>(44,0),HotkeyReset=>(45,0),TourPlay=>(46,0),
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
/// Fill NOTIFYICONDATAW's balloon fields inside Tray::rest:
/// dwState/dwStateMask, szInfo[256], uVersion, szInfoTitle[64],
/// dwInfoFlags (NIIF_INFO). Text truncates on a UTF-16 boundary with
/// room for the NUL, so a long translation can never overflow.
fn fill_balloon(rest:&mut [u8;680],title:&str,body:&str){
    fn put(rest:&mut [u8;680],off:usize,cap:usize,text:&str){
        for (i,c) in text.encode_utf16().take(cap-1).enumerate(){
            rest[off+i*2..off+i*2+2].copy_from_slice(&c.to_le_bytes());
        }
    }
    put(rest,8,256,body);
    put(rest,524,64,title);
    rest[652..656].copy_from_slice(&1u32.to_le_bytes());
}
impl App{
    unsafe fn new(h:H,icon:H,demo:bool)->Self{
        let dpi=GetDpiForWindow(h).max(96) as i32;
        let path=if demo{std::env::current_exe().unwrap_or_default().parent().unwrap_or(Path::new(".")).join("RustDropDemo")}else{home()};
        let dir=path.join("Transfers");
        let mut prefs=Prefs::default();
        if cfg!(feature="portable"){prefs.launch=false;}
        let mut locked=false;
        let mut recovered=false;
        let mut s=Shelf::default();
        let mut view=View::Main;
        let mut first_run=false;
        if demo{
            s.cards=sample();
            let demo_file=path.join("Project notes.txt");
            if demo_file.is_file(){s.cards.push(Card::new(vec![Part::File(demo_file.to_string_lossy().into_owned())]));}
            if std::env::args_os().any(|s|s=="--top"){
                prefs.edge=2;prefs.lang=0;prefs.align_h=50;
                s.cards.insert(0,Card::new(vec![Part::Text("صباح الخير، هذه تجربة لعرض النص العربي مع الأرقام ١٢٣ داخل بطاقة زجاجية. اترك المؤشر على البطاقة لقراءة بقية النص. يستمر التمرير داخل البطاقة من دون تحريك الصور المجاورة أو تغيير موضع الرف. ".repeat(2))]));
            }
            if std::env::args_os().any(|s|s=="--glass"){
                prefs.theme=THEME_GLASS;
                if std::env::args_os().any(|s|s=="--serif-clear"){
                    prefs.font_id=11;prefs.glass_style=1;prefs.glass_amount=0;
                }
                if std::env::args_os().any(|s|s=="--right"){prefs.edge=1;}
                let _=std::fs::create_dir_all(&path);
            }
        }else{
            let _=fs::create_dir_all(&dir);io::clean(&dir);
            match fs::read_to_string(path.join("settings")){
                Ok(raw)=>if let Some(p)=Prefs::parse(&raw){prefs=p;
                if !raw.split_whitespace().any(|t|t=="notice41=1"){
                    // Keep explicit preferences. Upgrade the old invisible default logo only.
                    if prefs.style==0{prefs.style=4;}
                }
                if !raw.split_whitespace().any(|line|line=="glass38=1"){
                    prefs.theme=THEME_GLASS;
                }}else{prefs.pause=true},
                Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{prefs.theme=THEME_GLASS;view=View::Tour(0);first_run=true},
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
        let edit_font=font(14*dpi/96*prefs.scale as i32/100,400,crate::fonts::face(prefs.font_id));
        SendMessageW(edit,0x30,edit_font,0);
        SendMessageW(edit,0xc5,512,0);
        let mut u=Ui{demo,view,blocked:locked,..Ui::default()};
        // Autoplay on unless reduced motion (upstream Onboarding).
        u.tour_playing=prefs.motion;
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
        Self{wheel:Wheel::default(),backdrop:Default::default(),h,edit,edit_font,icon,taskbar:RegisterWindowMessageW(w("TaskbarCreated").as_ptr()),
            prefs,s,u,path,dir,dirty:recovered,locked,recovered,first_run,monitor,displays,rect:R::default(),dpi,showing:false,held:false,
            armed:true,beacon:false,target:0,inside:None,left:None,anim:None,pending_beacon:false,closed_at:None,closed_spot:None,new_while_closed:false,press:None,dragging:false,seen:0,retries:0,registered:false,beacon_at:None,beacon_rect:R(0,0,0,0),
            last_key:None,last_at:None,bump_at:None,incomplete:0,settling:false,pending_copy:None,demo_frames:Vec::new(),
            bar:false,swell:0.,shape:0.,dirty_rect:None,force_paint:true,last_sig:0,anim_last:None,
            probe_ms:0,probe_pt:P(-1,-1),probe_still:0,power:0,power_at:None,pos_cache:None,beacon_cache:None,frame_on:false,anim_active:false,scroll_active:false,track_active:false,beacon_hold:false,beacon_progress:0.,probe_hit_pt:P(-9999,-9999),scroll_last:None,pending_menu:None,mouse_pt:P(24,120),drop_target:0,drop_opened:false,drop_hover:false,glass:None,surface:None,per_pixel:false,surface_failed:false,tray_pop:None,last_paste:None,last_emoji_paste:None}
    }
    unsafe fn start(&mut self){
        crate::lens::bind(self.h);
        apply_native_glass(self.h,self.prefs.theme);
        self.ensure_glass();
        self.tray(0);
        // First-run tray welcome (upstream tray.ts): one balloon
        // notification when no settings file existed yet. Demo and
        // returning users never see it; zero idle cost afterwards.
        if self.first_run&&!self.u.demo{self.tray_welcome();}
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
        self.open(true);
    }
    /// Glass layer exists only in Glass mode. Dark/light destroy
    /// it and run opaque; switching to Glass creates it and makes
    /// the shelf translucent so the backdrop blur shows through.
    /// Creation failure falls back to opaque GDI (diag names why).
    // Windows requires resetting WS_EX_LAYERED before switching between
    // uniform opacity (native EDIT, bar, indicator) and per-pixel alpha.
    unsafe fn layer_mode(&mut self,pixels:bool,alpha:u8){
        let style=GetWindowLongPtrW(self.h,-20);
        if pixels!=self.per_pixel{
            SetWindowLongPtrW(self.h,-20,style & !0x80000);
            self.per_pixel=pixels;
            self.force_paint=true;
            self.surface=None;
        }
        if GetWindowLongPtrW(self.h,-20)&0x80000==0{
            SetWindowLongPtrW(self.h,-20,style|0x80000);
        }
        if !pixels{SetLayeredWindowAttributes(self.h,0,alpha,2);}
    }
    unsafe fn ensure_glass(&mut self){
        if self.prefs.theme==THEME_GLASS&&self.glass.is_none(){
            let (glass,detail)=crate::glass::Glass::new(self.prefs.theme);
            self.glass=glass;self.surface_failed=false;
            diag(&self.path,&format!("glass={detail} theme={} edge={}",self.prefs.theme,self.prefs.edge));
        }else if self.prefs.theme!=THEME_GLASS{
            self.backdrop.clear();
            if let Some(mut g)=self.glass.take(){g.destroy();}
        }
        if self.prefs.theme!=THEME_GLASS{self.layer_mode(false,255);self.surface_failed=false;}
        self.pos_cache=None;self.beacon_cache=None;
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
        let brand="Copy Everything";
        SetWindowTextW(self.h,w(brand).as_ptr());
        let mut title=if self.u.demo{format!("{brand} · Demo")}else{format!("{brand}  ·  {}",self.prefs.shortcut())};
        if !self.registered && !self.u.demo{title=brand.into()}
        if self.prefs.pause{title.push_str("  ⏸")}
        for (d,c) in data.tip.iter_mut().zip(title.encode_utf16()){*d=c}
        Shell_NotifyIconW(mode,&data);
    }
    /// Balloon notification on the existing tray icon (NIM_MODIFY +
    /// NIF_INFO). Title/body come from the tray welcome labels in the
    /// UI language, with the brand swapped to Copy Everything.
    unsafe fn tray_welcome(&self){
        let mut data:Tray=std::mem::zeroed();
        data.size=std::mem::size_of::<Tray>() as u32;
        data.hwnd=self.h;data.id=1;data.flags=0x10;
        let title=self.prefs.t("tray.welcomeTitle").replace("Edge-Drop","Copy Everything");
        let body=self.prefs.t("tray.welcomeBody").replace("Alt+C",&self.prefs.shortcut());
        fill_balloon(&mut data.rest,&title,&body);
        Shell_NotifyIconW(1,&data);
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
        let px=|n:i32|crate::canvas::dpi_px(n,self.dpi);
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
            self.u.snap_anims();self.anim_last=None;self.redraw();
            // Reduced motion hides the ring but the 6s back offer
            // still expires on the frame clock.
            // A playing tour still counts down on the frame clock
            // (explicit play under reduced motion included).
            self.anim_active=self.u.back.is_some()
                ||matches!(self.u.view,View::Tour(k) if k<7)&&self.u.tour_playing;
            if self.anim_active{if self.anim_last.is_none(){self.anim_last=Some(Instant::now());}self.ensure_frame();}
        }
    }
    unsafe fn save_emoji_prefs(&self){
        if self.u.demo{return}
        let mut raw=format!("tone={}\n",self.u.emoji_tone);
        for g in &self.u.emoji_recents{raw.push_str(g);raw.push('\n');}
        let _=fs::write(self.path.join("emoji-prefs"),raw);
    }
    unsafe fn changed(&mut self){
        // Expanded index must still point at an expandable card
        // after inserts/deletes/stack edits, else fold it.
        if self.u.expanded.is_some_and(|i|!self.s.cards.get(i).is_some_and(crate::ui::expandable)){
            self.u.expanded=None;self.u.folder_items.clear();
        }
        if self.prefs.motion{self.u.arm_flip();}
        // Cards moved under a still pointer: re-hit on the next probe
        // (upstream useHoverResync) instead of keeping stale hover.
        self.probe_hit_pt=P(-9999,-9999);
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
        if self.showing{self.redraw_force();}
        if index.is_some(){SetTimer(self.h,COPIED,1700,0);}else{KillTimer(self.h,COPIED);}
    }
    unsafe fn refresh_font(&mut self){
 let next=font(14*self.dpi/96*self.prefs.scale as i32/100,400,crate::fonts::face(self.prefs.font_id));
 if next!=0{SendMessageW(self.edit,0x30,next,1);DeleteObject(self.edit_font);self.edit_font=next;}
 }
 unsafe fn layout(&mut self){
        self.probe_hit_pt=P(-9999,-9999);
        // DPI follows the selected monitor, not wherever the window last was.
        let b=self.monitor.bounds;
        let m=MonitorFromPoint(P((b.0+b.2)/2,(b.1+b.3)/2),2);
        let (mut dx,mut dy)=(0u32,0u32);
        if m!=0 && GetDpiForMonitor(m,0,&mut dx,&mut dy)==0 && dx>=96{self.dpi=dx as i32;}
        self.rect=geometry(&self.prefs,self.monitor,self.dpi,self.u.view);
        if let View::Preview(i)=self.u.view{
            if self.prefs.edge==2{
                let scale=self.dpi;
                let width=(self.rect.2-self.rect.0)*96/scale;
                let room=(self.monitor.work.3-self.rect.1-12)*96/scale;
                if let Some(f)=crate::ui::top_image(&self.s,i,width,room,scale,self.u.preview_anchor){
                    self.rect.3=self.rect.1+(f.3*scale+95)/96;
                }
            }
        }
        let R(x,y,b,h)=self.rect;
        self.u.width=(b-x)*96/self.dpi;self.u.height=(h-y)*96/self.dpi;
        if self.showing && self.prefs.theme==THEME_GLASS && !self.backdrop.covers(self.rect,self.prefs.edge)
            && !self.backdrop.select_area(self.rect,self.prefs.edge) {
            // Re-sample only while hidden; never feed our own foreground into the glass.
            ShowWindow(self.h,0);
            if let Some(g)=&mut self.glass{g.hide();}
            // Reserve the dock footprint while hidden; resize by cropping it.
            let mut bounds=self.rect;
            for view in [View::Main,View::Emoji(1),View::Tour(0),View::WhatsNew,View::Preview(0)] {
                let other=geometry(&self.prefs,self.monitor,self.dpi,view);
                bounds=R(bounds.0.min(other.0),bounds.1.min(other.1),bounds.2.max(other.2),bounds.3.max(other.3));
            }
            if self.prefs.edge==2 {bounds.3=self.monitor.work.3;}
            self.backdrop.open(bounds,self.rect,self.dpi,self.prefs.edge);
            self.pos_cache=None;
            self.position(self.shape);
            ShowWindow(self.h,4);
        }
        let progress=if self.bar&&!self.showing&&self.anim.is_none(){0.}else if self.showing||self.anim.is_some(){self.shape}else{1.};
        self.position(progress);
        self.redraw_force()
    }
    /// Blade rect in logical client coords at a shape progress, for
    /// dirty-rect invalidation and bar painting.
    fn blade_rect(&self,progress:f64)->R{
        let p=progress.clamp(0.,1.);
        let bar=(self.prefs.thickness as f64).max(6.);
        let (w,h)=(self.u.width as f64,self.u.height as f64);
        let z=zone(self.rect,self.monitor.work,&self.prefs);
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
        let px=|n:i32|crate::canvas::dpi_px(n,self.dpi);
        let r=R(px(logical.0),px(logical.1),px(logical.2),px(logical.3));
        // Unchanged window+region: skip SetWindowRgn/SetWindowPos.
        let fly=match self.u.view{
            View::Preview(i) if self.prefs.edge==2&&progress>=0.999=>
                crate::ui::top_image(&self.s,i,self.u.width,self.u.height,self.dpi,self.u.preview_anchor),
            View::Preview(i) if self.prefs.edge!=2&&self.u.width>=552&&progress>=0.999=>
                Some(crate::ui::flyout(&self.s,i,self.u.width,self.u.height,&self.prefs,self.dpi)),
            _=>None,
        };
        let key=(self.rect,r,self.prefs.edge,self.dpi,fly);
        if self.pos_cache==Some(key){return}
        self.pos_cache=Some(key);self.beacon_cache=None;
        if progress<=0.001&&fly.is_none(){
            // Closed bar: tapered curved sliver, almost hidden.
            let pts=bar_path(r,self.prefs.edge);
            let rgn=CreatePolygonRgn(pts.as_ptr(),pts.len() as i32,1);
            if rgn!=0&&SetWindowRgn(self.h,rgn,1)==0{DeleteObject(rgn);}
            if let Some(g)=&mut self.glass{g.hide();}
            SetWindowPos(self.h,-1,x,y,width,height,0x10);
            self.force_paint=true;InvalidateRect(self.h,0,0);
            return;
        }
        let d=crate::canvas::dpi_px(48,self.dpi).min(r.2-r.0).min(r.3-r.1).max(2);
        let rounded=CreateRoundRectRgn(r.0,r.1,r.2+1,r.3+1,d,d);
        // Square off the screen-edge side; round only the inner
        // corners. The strip never exceeds a third of the blade
        // depth, or a thin blade became a square strip.
        let strip=crate::canvas::dpi_px(24,self.dpi).min((r.2-r.0)/3).min((r.3-r.1)/3).max(1);
        let square=if self.prefs.theme==THEME_GLASS{0}else{match self.prefs.edge{
            0=>CreateRectRgn(r.0,r.1,(r.0+strip).min(r.2),r.3),
            1=>CreateRectRgn((r.2-strip).max(r.0),r.1,r.2,r.3),
            _=>CreateRectRgn(r.0,r.1,r.2,(r.1+strip).min(r.3)),
        }};
        let mut clipped=true;
        if rounded!=0{
            if square!=0{CombineRgn(rounded,rounded,square,2);}
            if let Some(f)=fly{
                let sx=if self.prefs.edge==1{width-px(270)}else{0};
                let inner=if self.prefs.edge==2{CreateRoundRectRgn(0,0,width+1,px(210)+1,d,d)}
                    else{CreateRoundRectRgn(sx,0,sx+px(270)+1,height+1,d,d)};
                if inner!=0{CombineRgn(rounded,rounded,inner,1);DeleteObject(inner);}
                if square!=0&&self.prefs.edge!=2{CombineRgn(rounded,rounded,square,2);}
                let pop=CreateRoundRectRgn(px(f.0),px(f.1),px(f.2)+1,px(f.3)+1,px(36),px(36));
                if pop!=0{CombineRgn(rounded,rounded,pop,2);DeleteObject(pop);}
            }
            if let Some(g)=&mut self.glass{
                clipped=g.clip_flyout(if fly.is_some(){rounded}else{0});
            }
            if SetWindowRgn(self.h,rounded,1)==0{DeleteObject(rounded);}
        }
        if square!=0{DeleteObject(square);}
        if let Some(g)=&mut self.glass{
            if progress<=0.001 || !clipped || rounded==0 || (self.per_pixel&&self.backdrop.ready(P(width,height))) {g.hide()}else{g.show(R(x+r.0,y+r.1,x+r.2,y+r.3),self.prefs.theme,self.dpi);}
        }
        SetWindowPos(self.h,-1,x,y,width,height,0x10|0x100); // SWP_NOCOPYBITS on page resize.
        // New region/pos exposes pixels the paint signature cannot
        // see; force the next paint (stuck gray rect fix).
        self.force_paint=true;InvalidateRect(self.h,0,0);
    }
    /// Closed state: the thin edge bar stays visible (never a full hide),
    /// except over a fullscreen app when protection is on.
    unsafe fn show_bar(&mut self){
        if self.prefs.theme==THEME_GLASS{ShowWindow(self.h,0);}
        self.backdrop.clear();
        self.layer_mode(false,notch(self.prefs.theme).2);
        self.bar=true;self.showing=false;self.swell=0.;
        self.pos_cache=None;self.beacon_cache=None;
        self.rect=geometry(&self.prefs,self.monitor,self.dpi,View::Main);
        let R(x,y,b,h)=self.rect;
        self.u.width=(b-x)*96/self.dpi;self.u.height=(h-y)*96/self.dpi;
        self.position(0.);
        // Strict fullscreen only (exact cover, not zoomed, QUNS 3/4):
        // a maximized app must never hide the closed bar.
        if self.prefs.fullscreen&&self.is_fullscreen(){ShowWindow(self.h,0);if let Some(g)=&mut self.glass{g.hide();}}
        else if self.prefs.theme!=THEME_GLASS{ShowWindow(self.h,4);}
        diag(&self.path,&format!("bar rect={x},{y},{b},{h} edge={} theme={} alpha={}",self.prefs.edge,self.prefs.theme,notch(self.prefs.theme).2));
        self.redraw_force();self.probe_timer();
    }
    /// Cached power tier: GetSystemPowerStatus at most once per 30s
    /// (WM_POWERBROADCAST forces a refresh), so the probe path stays
    /// syscall-light. Unknown AC status counts as AC (no slowdown).
    unsafe fn power_tier_now(&mut self)->u32{
        if self.power_at.is_none_or(|t|t.elapsed().as_secs()>=30){
            let mut ps=PowerStatus::default();
            if GetSystemPowerStatus(&mut ps)!=0{self.power=power_tier(ps.0,ps.3);}
            self.power_at=Some(Instant::now());
        }
        self.power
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
        if self.showing{self.set_probe(80);}
        else if self.prefs.hover||self.bar{self.set_probe(60);}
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
        let was_showing=self.showing;
        if !self.showing{self.sound(crate::rich::Sound::ShelfOpen);}
        self.remember_target();
        self.beacon=false;self.pending_beacon=false;self.beacon_hold=false;KillTimer(self.h,INDICATOR);
        self.bar=false;self.swell=0.;self.u.view_t=1.;self.u.view_v=0.;
        if self.prefs.motion{self.u.rebound();}
        self.showing=true;self.held=held;self.left=None;self.inside=None;
        self.probe_hit_pt=P(-9999,-9999);
        if !was_showing && self.u.view==View::Main{
            SetTimer(self.h,WARM_EMOJI,450,0);
            // Reopen at the top, never silently (upstream backPill):
            // after a minute closed or a new copy while closed, start
            // at the top and offer the anchored spot back for 6s.
            // A quick reopen restores the exact scroll instead.
            let closed_ms=self.closed_at.map_or(0,|t|t.elapsed().as_millis());
            if crate::ui::reopen_at_top(closed_ms,self.new_while_closed){
                self.u.prev=if self.closed_spot.is_some(){self.u.scroll}else{0};
                self.u.scroll=0;self.u.scroll_target=0.;self.u.main_scroll=0;
                self.u.back=self.closed_spot.take();self.u.back_left=if self.u.back.is_some(){6.}else{0.};
            }else{
                self.u.scroll=self.u.main_scroll;self.u.scroll_target=self.u.scroll as f64;
                self.u.back=None;self.u.back_left=0.;
            }
            self.new_while_closed=false;
        }
        self.layout();if !self.per_pixel{self.layer_mode(false,if self.surface_failed{shelf_alpha(self.prefs.theme)}else{255});}self.animate(true);ShowWindow(self.h,4);self.redraw_force();self.probe_timer();
        if self.prefs.motion{self.start_anim();}
        if self.u.back.is_some()&&!self.anim_active{self.anim_active=true;self.anim_last=Some(Instant::now());self.ensure_frame();}
        SetTimer(self.h,REFRESH,30000,0);
    }
    unsafe fn hide(&mut self){
        crate::lens::clear();
        crate::reader::close();
        if !self.showing{return}
        self.sound(crate::rich::Sound::Retract);
        self.end_edit();
        self.showing=false;self.held=false;self.armed=false;self.closed_at=Some(Instant::now());self.inside=None;
        self.u.back=None;self.u.back_left=0.;
        if self.u.view==View::Main{
            self.u.main_scroll=self.u.scroll;
            // Nothing to go back to within half a view of the top.
            let room=if self.prefs.edge==2{self.u.width}else{self.u.height-113};
            self.closed_spot=if self.u.scroll>=room.max(2)/2{self.u.lead}else{None};
            if self.u.scroll>0{self.u.prev=self.u.scroll}
        }
        self.s.selected.clear();self.s.query.clear();self.s.filter=0;
        self.pending_menu=None;self.u.go(View::Main);
        self.animate(false);self.probe_timer();KillTimer(self.h,REFRESH);
        if crate::uia::listening(){crate::uia::publish(self.h,Vec::new(),crate::uia::ScrollInfo::NONE);}
    }
    unsafe fn navigate(&mut self,v:View){
        crate::lens::clear();
        crate::reader::close();
        // Entering the tour restarts autoplay (off under reduced
        // motion); stepping inside it keeps the pause choice.
        if matches!(v,View::Tour(_))&&!matches!(self.u.view,View::Tour(_)){
            self.u.tour_playing=self.prefs.motion;
        }
        self.scroll_active=false;self.scroll_last=None;self.end_edit();self.pending_menu=None;self.u.go(v);self.held=true;
        if !self.showing {self.open(true)}else{self.layout()}
        self.start_anim();
    }
    unsafe fn is_fullscreen(&self)->bool{
        // QUNS 3/4 (D3D game / presentation) or a borderless window
        // EXACTLY covering the monitor. The old `covers-or-bigger`
        // check fired for every maximized window (diag.log: flash
        // suppressed x70 vs shown x9) and hid the bar/indicator.
        if fullscreen_active(){return true}
        let fg=GetForegroundWindow();let mut r=R::default();
        if fg==0 || fg==self.h || fg==GetDesktopWindow() || fg==GetShellWindow() || GetWindowRect(fg,&mut r)==0{return false}
        fullscreen_rect(r,self.monitor.bounds,IsZoomed(fg)!=0)
    }
    // Separate from the edge hint: opening/closing the shelf never cancels
    // a copy acknowledgement. No text from the clipboard reaches the popup.
    unsafe fn copy_notice(&mut self, saved:bool, preview:bool){
        if !self.prefs.beacon || (!preview && self.u.demo){return}
        let mut work=self.monitor.work;
        if self.showing{
            match self.prefs.edge{0=>work.0=self.rect.2,1=>work.2=self.rect.0,_=>work.1=self.rect.3}
            // Centre the tab on the PANEL, not the whole screen:
            // in vertical (side) mode the note appeared below the
            // shelf because bounds() centred on full work height.
            if self.prefs.edge==2{work.0=self.rect.0;work.2=self.rect.2}
            else{work.1=self.rect.1;work.3=self.rect.3}
            let min=crate::canvas::dpi_px(104,self.dpi);
            if work.2-work.0<min||work.3-work.1<min{work=self.monitor.work}
        }
        if !self.showing{
            let z=zone(geometry(&self.prefs,self.monitor,self.dpi,View::Main),work,&self.prefs);
            if self.prefs.edge==2{work.0=z.0;work.2=z.2}else{work.1=z.1;work.3=z.3}
        }
        let shown=crate::feedback::show(work,self.prefs.edge,self.dpi,self.prefs.style,self.prefs.motion,saved,self.prefs.lang==0,self.prefs.thickness,self.prefs.theme);
        diag(&self.path,&format!("notice shown={shown} work={},{},{},{} edge={} theme={} style={} showing={}",work.0,work.1,work.2,work.3,self.prefs.edge,self.prefs.theme,self.prefs.style,self.showing));
        if shown{
            if saved && !preview{self.sound(crate::rich::Sound::Beacon);}
        }else if saved && !preview{self.flash()}
    }
    unsafe fn flash(&mut self){
        if self.beacon{
            // Re-copy: extend/reverse from the tab's current progress
            // (upstream) instead of restarting the curve, which jumped
            // the tab from 0.72 back to ~0 on the next frame.
            KillTimer(self.h,INDICATOR);
            if self.prefs.motion{
                let back=(beacon_enter_u(self.beacon_progress.clamp(0.,1.))*444.) as u64;
                self.beacon_at=Some(Instant::now()-std::time::Duration::from_millis(back));
            }else{self.beacon_at=Some(Instant::now());self.beacon_pos(1.);}
            self.beacon_hold=false;
            self.ensure_frame();return
        }
        // No fullscreen gate: the original never suppresses the copy
        // indicator, and the gate was the #1 cause of "no indicator".
        if self.showing{
            // The shelf and the edge indicator share a single HWND.
            // A visible shelf must acknowledge a copy immediately, not poll indefinitely.
            self.pending_beacon=false;KillTimer(self.h,INDICATOR);
            self.toast(self.prefs.t("toast.copiedToClipboard"));
            self.redraw_force();return
        }
        if self.anim.is_some(){self.pending_beacon=true;SetTimer(self.h,INDICATOR,300,0);return}
        let r=zone(geometry(&self.prefs,self.monitor,self.dpi,View::Main),self.monitor.work,&self.prefs);
        let (depth,half_len)=crate::feedback::tab_size(self.prefs.style,self.prefs.edge);
        let d=depth*self.dpi/96;let half=half_len*self.dpi/96;
        let (x,y,b,h)=match self.prefs.edge{
            0=>(r.0,(r.1+r.3)/2-half,r.0+d,(r.1+r.3)/2+half),
            1=>(r.2-d,(r.1+r.3)/2-half,r.2,(r.1+r.3)/2+half),
            _=>((r.0+r.2)/2-half,r.1,(r.0+r.2)/2+half,r.1+d)
        };
        self.sound(crate::rich::Sound::Beacon);
        self.bar=false;self.beacon_cache=None;self.beacon=true;self.beacon_at=Some(Instant::now());self.beacon_rect=R(x,y,b,h);
        // Indicator at full opacity even in Glass mode, so the tab
        // itself is unmistakable; show_bar/open restore shelf alpha.
        self.layer_mode(false,if self.prefs.theme==THEME_GLASS{242}else{255});diag(&self.path,&format!("flash show rect={x},{y},{b},{h} edge={}",self.prefs.edge));
        
        self.beacon_pos(if self.prefs.motion{beacon_enter(16./444.)}else{1.});
        self.beacon_hold=false;self.ensure_frame();self.redraw();
    }
    unsafe fn beacon_pos(&mut self,progress:f64){
        self.beacon_progress=progress;
        // Hold phase (progress pinned at 1) and any repeated frame:
        // geometry unchanged, so no region/pos update and no repaint.
        let key=(self.beacon_rect,(progress*1000.).round() as i32,self.prefs.edge,self.dpi,self.prefs.thickness);
        if self.beacon_cache==Some(key){return}
        self.beacon_cache=Some(key);self.pos_cache=None;
        // Liquid tab (upstream copyIndicatorShape): Gaussian-softened box,
        // depth 48, half-length ~52, grows out of the edge bar itself.
        // Window stays anchored; only the region morphs with the spring.
        let R(x,y,b,h)=self.beacon_rect;
        let pts=indicator_path(self.beacon_rect,progress,self.prefs.edge,self.dpi,self.prefs.thickness,crate::feedback::tab_size(self.prefs.style,self.prefs.edge).0-4);
        let rgn=CreatePolygonRgn(pts.as_ptr(),pts.len() as i32,1);
        if rgn!=0 && SetWindowRgn(self.h,rgn,1)==0{DeleteObject(rgn);}
        if let Some(g)=&mut self.glass{g.hide();}
        SetWindowPos(self.h,-1,x,y,b-x,h-y,0x50);
        // The growing region exposes pixels even when the shelf signature is identical.
        self.redraw_force();
    }
    unsafe fn probe(&mut self){
        if self.u.demo && std::env::args_os().any(|s|s=="--lens-test"){return}
        if crate::reader::active(){self.left=None;return}
        if self.dragging || self.press.is_some() || self.drop_hover{return}
        let mut pt=P::default();if GetCursorPos(&mut pt)==0{return}
        // Cursor stillness drives the far-tier backoff; any move
        // resets it so approach polling tightens immediately.
        if pt.0==self.probe_pt.0&&pt.1==self.probe_pt.1{self.probe_still=self.probe_still.saturating_add(self.probe_ms.max(16));}
        else{self.probe_pt=pt;self.probe_still=0;}
        // Cursor stillness drives the far-tier backoff; any move
        // resets it so approach polling tightens immediately.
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
                    self.left=None;if !self.u.editing && !self.u.demo{self.held=false}
                    // Synthesize hover for a stationary cursor (panel opened
                    // under it), but only once per cursor position: the
                    // 80ms probe used to re-run the linear hit scan forever
                    // while the cursor sat still. Animation/scroll still
                    // re-hit, since cards move under a still cursor.
                    if pt.0==self.probe_hit_pt.0&&pt.1==self.probe_hit_pt.1 && self.anim.is_none() && !self.anim_active && !self.scroll_active{
                        return;
                    }
                    self.probe_hit_pt=pt;
                    let local=P((pt.0-self.rect.0)*96/self.dpi,(pt.1-self.rect.1)*96/self.dpi);
                    let a=self.u.hit(local);
                    if self.u.hover!=a{
                        let old=self.u.hover;self.u.reset_read();self.u.hover=a;
                        self.u.lift_card=match a{Body(i)|Select(i)|Preview(i)|Copy(i)|Pin(i)|Menu(i)=>Some(i),_=>None};
            if let Body(i)=a{self.u.focus=Some(i);}
                        self.redraw_action(old,a);self.start_anim();
                    }
                }
                Hysteresis::DeadBand=>{
                    // Neither start nor cancel: shift the grace start
                    // forward by one probe tick so time in the band is free.
                    if let Some(t)=self.left{self.left=Some(t+std::time::Duration::from_millis(self.probe_ms.max(16) as u64));}
                }
                Hysteresis::Outside=>{
                    if self.u.hover!=Idle{
                        let old=self.u.hover;self.u.reset_read();self.u.hover=Idle;self.u.lift_card=None;
                        self.redraw_action(old,Idle);self.start_anim();
                    }
                    if !self.u.demo && !self.u.editing && self.prefs.hover && (!self.held || matches!(self.u.view,View::Settings(_))) && self.left.get_or_insert_with(Instant::now).elapsed().as_millis()>=250{self.hide()}
                }
            }
        }else if !self.beacon{
            let r=geometry(&self.prefs,self.monitor,self.dpi,View::Main);
            let z=zone(r,self.monitor.work,&self.prefs);
            // Edge-bar swell on approach (a held button proxies a drag
            // from another app; OLE drag-enter is not hooked).
            if self.bar{
                if self.prefs.fullscreen&&self.is_fullscreen(){
                    ShowWindow(self.h,0);if let Some(g)=&mut self.glass{g.hide();}
                }else{
                    if self.prefs.theme!=THEME_GLASS && IsWindowVisible(self.h)==0{
                        // Re-show after true fullscreen: stale region/
                        // paint caches left a gray rect — reset all.
                        self.pos_cache=None;self.beacon_cache=None;
                        self.position(0.);ShowWindow(self.h,4);self.redraw_force();
                    }
                    let dx=(z.0-pt.0).max(pt.0-z.2).max(0) as f64*96./self.dpi as f64;
                    let dy=(z.1-pt.1).max(pt.1-z.3).max(0) as f64*96./self.dpi as f64;
                    let dist=(dx*dx+dy*dy).sqrt();
                    let target=if self.prefs.theme==THEME_GLASS{0.}else{bar_swell_target(dist,key(1))};
                    if (self.swell-target).abs()>0.01{
                        self.swell+=(target-self.swell)*0.35;
                        if (self.swell-target).abs()<=0.01{self.swell=target;}
                        self.position(0.);self.redraw_force();
                    }
                }
            }
            if self.prefs.hover{
                // Distance + stillness-tiered polling (probe_interval):
                // near 16ms, approach 60ms, far backs off to 4s while
                // the cursor is still. set_probe skips the SetTimer
                // call while the tier is unchanged.
                let dx=(z.0-pt.0).max(pt.0-z.2).max(0) as f64*96./self.dpi as f64;
                let dy=(z.1-pt.1).max(pt.1-z.3).max(0) as f64*96./self.dpi as f64;
                let dist=(dx*dx+dy*dy).sqrt();
                let pw=self.power_tier_now();self.set_probe(probe_interval(dist,self.swell,self.probe_still,pw));
                if !contains(z,pt){
                    self.inside=None;self.armed=true;self.closed_at=None;
                    if self.prefs.hint && (match self.prefs.edge{0=>pt.0==r.0,1=>pt.0==r.2-1,_=>pt.1==r.1}){self.flash()}
                }else if (self.armed || self.closed_at.is_some_and(|t|t.elapsed().as_millis()>=600)) && self.inside.get_or_insert_with(Instant::now).elapsed().as_millis()>=40+self.prefs.delay as u128 &&
                    !(self.prefs.fullscreen && self.is_fullscreen()){self.open(false)}
            }else if self.bar{
                // No hover-open: same distance+stillness tiers as hover
                // mode instead of a flat 250ms wake forever, however far
                // the cursor is. Swell is already 0 beyond 64px.
                let dx=(z.0-pt.0).max(pt.0-z.2).max(0) as f64*96./self.dpi as f64;
                let dy=(z.1-pt.1).max(pt.1-z.3).max(0) as f64*96./self.dpi as f64;
                let dist=(dx*dx+dy*dy).sqrt();
                let pw=self.power_tier_now();self.set_probe(probe_interval(dist,self.swell,self.probe_still,pw));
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
        self.layer_mode(false,255);
        let px=|n:i32|n*self.dpi/96;
        SetWindowPos(self.edit,0,px(a),px(b),px(c-a),px(d-b),0x50);
        SetForegroundWindow(self.h);SetFocus(self.edit);SendMessageW(self.edit,0xb1,0,-1);
        self.redraw();
    }
    unsafe fn end_edit(&mut self){
        if !self.u.editing && !self.u.recording{return}
        self.u.editing=false;self.u.note=None;self.u.emoji_edit=false;self.u.recording=false;self.u.recording_mods=0;ShowWindow(self.edit,0);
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
    /// count — but the indicator still flashes for the re-copy.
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
                    diag(&self.path,"capture absorbed");
                    // A re-copy absorbed as duplicate still gets its
                    // indicator — silence read as "copy did nothing".
                    self.copy_notice(true,false);
                    return
                }
                self.last_key=Some(key);self.last_at=Some(Instant::now());
                self.insert(card);self.mark_copied(Some(0));
                diag(&self.path,"captured");self.copy_notice(true,false);
            }
            Ok((None,true)) if should_retry_incomplete(self.incomplete)=>{
                // Formats advertised but not readable yet (Explorer
                // delay-render): retry after another settle window,
                // at most MAX_INCOMPLETE_RETRIES times. seen stays
                // unset so the retry is not filtered out.
                self.incomplete+=1;self.settling=true;
                diag(&self.path,&format!("capture incomplete retry {}",self.incomplete));
                SetTimer(self.h,CAPTURE,SETTLE_MS,0);
            }
            Ok((None,eligible))=>{
                self.seen=seq;self.retries=0;self.incomplete=0;
                self.settling=false;self.bump_at=None;
                diag(&self.path,if eligible{"capture unreadable"}else{"capture excluded or unsupported"});
                if eligible{self.copy_notice(false,false);}
            }
            Err(()) if self.retries<8=>{self.retries+=1;self.settling=true;SetTimer(self.h,CAPTURE,35,0);}
            _=>{
                self.retries=0;self.settling=false;self.bump_at=None;
                diag(&self.path,"capture busy");self.copy_notice(false,false);
            }
        }
    }
    unsafe fn insert(&mut self,c:Card){
        if !self.showing{self.new_while_closed=true;}
        self.u.back=None;self.u.back_left=0.;
        if matches!(self.u.view,View::Preview(_)){self.navigate(View::Main)}
        self.s.insert(c,self.prefs.limit);self.u.hits.clear();self.u.reset_read();self.u.hover=Idle;
        if let Some(i)=self.u.expanded{self.u.expanded=Some(i+1);}
        if self.s.selected.is_empty() && self.u.view==View::Main{self.u.scroll=0;self.u.scroll_target=0.;self.scroll_active=false;}
        self.changed()
    }
    unsafe fn send(&mut self,card:Card,paste:bool){self.send_kind(card,paste,false)}
    unsafe fn send_kind(&mut self,card:Card,paste:bool,emoji:bool){
        if paste{
            let now=Instant::now();
            let (last,cooldown)=if emoji{(self.last_emoji_paste,180)}else{(self.last_paste,600)};
            if !paste_allowed(last,now,cooldown){return}
            if emoji{self.last_emoji_paste=Some(now)}else{self.last_paste=Some(now)}
        }
        self.end_edit();
        if self.u.demo{
            self.copy_notice(true,true);
            self.toast(self.prefs.t("ca.demoIsolated").into());return
        }
        KillTimer(self.h,COPY_RETRY);
        self.pending_copy=None;
        self.publish_card(card,paste,GetClipboardSequenceNumber(),0);
    }
    unsafe fn publish_card(&mut self,card:Card,paste:bool,seq:u32,attempt:u8){
        let result=io::publish_at(self.h,&card,&self.dir,(attempt>0).then_some(seq));
        if result.is_err() && attempt<4 && card.is_textual() && SetTimer(self.h,COPY_RETRY,25,0)!=0{
            self.pending_copy=Some((card,paste,seq,attempt+1,self.target));
            return
        }
        if result!=Ok(true){
            diag(&self.path,if result.is_err(){"copy busy"}else{"copy cancelled or failed"});
            self.mark_copied(None);
            self.toast(self.prefs.t("ca.copyFailed"));return
        }
        self.seen=GetClipboardSequenceNumber();
        self.last_key=None;self.last_at=None;
        self.sound(crate::rich::Sound::Tap);
        if self.prefs.promote{
            if let Some(i)=self.s.cards.iter().position(|c|c.parts==card.parts){
                if !self.s.cards[i].pin && !matches!(self.u.view,View::Preview(_)){
                    let mut c=self.s.cards.remove(i);c.at=now();self.s.cards.insert(0,c);self.s.touch();
                    self.s.selected.clear();self.u.scroll=0;self.u.scroll_target=0.;self.changed();
                }
            }
        }
        // Rebind the check-mark after promote may have moved the card to
        // the top; a preset index from the Copy action would point at the
        // wrong card. Derived text (clean link, colour) matches no card
        // and clears the mark instead of leaving a stale one.
        self.mark_copied(self.s.cards.iter().position(|c|c.parts==card.parts));
        self.copy_notice(true,false);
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

    }
    unsafe fn text(&mut self,s:String,paste:bool){self.send(Card::new(vec![Part::Text(s)]),paste)}
    unsafe fn drag(&mut self,a:Action){
        let c=match a{
            Body(i)=>self.s.payload(i),
            Piece(i,j)=>self.s.cards.get(i).and_then(|c|c.parts.get(j)).map(|p|Card::new(vec![p.clone()])),
            FolderItem(_,j)=>self.u.folder_items.get(j).map(|p|Card::new(vec![Part::File(p.clone())])),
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
        let mut menu=GlassMenu{rows,x:self.mouse_pt.0,y:self.mouse_pt.1,t:0.,v:0.,closing:false,scroll:0,focus};
        if focus>0{menu.move_focus(0,self.u.height);}
        self.u.menu=Some(menu);
        self.pending_menu=Some(pending);
        self.start_anim();self.redraw();
    }
    unsafe fn close_menu(&mut self){
        // Animated exit: the spring in Ui::tick shrinks/fades the
        // menu and drops it; input ignores it while closing.
        if let Some(m)=&mut self.u.menu{
            if !m.closing{m.closing=true;self.pending_menu=None;self.start_anim();self.redraw();}
        }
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
                    let removed=if id==4{self.s.delete_matching(|c|!c.keep())}
                    else{let hours=[1,6,24][id-1];let at=now();self.s.delete_matching(|c|!c.keep()&&at.saturating_sub(c.at)<hours*3600)};
                    self.u.scroll=0;self.u.scroll_target=0.;self.changed();
                    if removed>0{self.toast(&format!("{} · Ctrl+Z",self.prefs.t("toast.itemDeleted")))}
                }
            }
            Some(PendingMenu::Tray)=>self.tray_pick(id),
            Some(PendingMenu::Font)=>{self.prefs.font_id=id-1;self.after_setting_pick();}
            Some(PendingMenu::Lang)=>{if id==NAMES.len()+1{self.prefs.lang_system=true;self.prefs.lang=system_lang();}else{self.prefs.lang_system=false;self.prefs.lang=id-1;}self.after_setting_pick();}
            None=>{}
        }
        self.start_anim();self.redraw();
    }
    unsafe fn after_setting_pick(&mut self){
        apply_native_glass(self.h,self.prefs.theme);self.ensure_glass();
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
            self.s.cards[i].refresh_meta();
            self.s.touch();
            self.changed();
        }
        self.end_edit();
    }
    /// Custom glass tray menu (not the Windows default popup):
    /// opens the shelf and shows the same glass menu as in-panel,
    /// anchored near the docked edge, themed like everything else.
    unsafe fn tray_menu(&mut self,click:Option<P>){
        self.refresh_displays();
        if self.tray_pop.is_some(){self.tray_close();return}
        let p=&self.prefs;
        let quit=p.local("إنهاء Copy Everything","Quit Copy Everything").to_string();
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
        items.push((9,quit,false));
        let icons=[(1,"clipboardText"),(2,"gearSix"),(3,"heart"),(4,"magnifyingGlass"),(5,"info"),
                   (6,"caretLeft"),(7,"caretRight"),(8,"caretUp"),(9,"x")];
        let rows=items.into_iter().map(|(id,label,on)|{
            let icon=icons.iter().find(|(k,_)|*k==id).map_or("",|(_,v)|*v);
            let mut r=MenuRow::new(id,label,icon);r.on=on;r.danger=id==9;r
        }).collect();
        self.tray_open(rows,click);
    }
    /// Open the tray popup beside the tray icon: icon rect from the
    /// shell, cursor as fallback, clamped to that monitor's work
    /// area. The shelf itself stays as it is.
    unsafe fn tray_open(&mut self,rows:Vec<MenuRow>,click:Option<P>){
        // Anchor at the click point captured from the tray message:
        // that is where the icon is, by construction. The shell icon
        // rect is only trusted when it agrees with the click (it
        // returned a far-away rect and the menu opened on the wrong
        // side of the screen); otherwise the click point is the icon.
        let mut cursor=P::default();GetCursorPos(&mut cursor);
        let pt=click.filter(|q| self.displays.iter().any(|m|contains(m.bounds,*q))).unwrap_or(cursor);
        let mut icon=R(pt.0-12,pt.1-12,pt.0+12,pt.1+12);
        let id=NotifyIconId{size:std::mem::size_of::<NotifyIconId>() as u32,hwnd:self.h,id:1,guid:[0;16]};
        let mut shell=R(0,0,0,0);
        if Shell_NotifyIconGetRect(&id,&mut shell)==0&&shell.2>shell.0
            &&shell.3>shell.1 && contains(R(shell.0-3,shell.1-3,shell.2+3,shell.3+3),pt){
            icon=shell;
        }
        let mon=self.displays.iter().find(|m|contains(m.bounds,pt))
            .copied().unwrap_or(self.monitor);
        let dpi=(mon.dpi as i32).max(96);
        let px=|n:i32|crate::canvas::dpi_px(n,dpi);
        let content_h=rows.iter().map(|r|r.height()).sum::<i32>()+12;
        // Width measured from the actual labels at the actual text
        // size, so no label is ever ellipsised (Arabic tray labels
        // were cut at the old fixed 248).
        let logical_w=tray_menu_width(&rows,self.prefs.scale,dpi,self.prefs.font_id);
        let (mw,mh)=(px(logical_w).min((mon.work.2-mon.work.0-16).max(1)),px(content_h).min((mon.work.3-mon.work.1-16).max(1)));
        let (rect,above)=tray_popup_rect(icon,mon.work,mw,mh);
        let class=w("CopyEverything.TrayMenu");
        let wc=WC(0,tray_proc,0,0,GetModuleHandleW(0),0,LoadCursorW(0,32512),0,std::ptr::null(),class.as_ptr());
        RegisterClassW(&wc); // already-exists is fine
        // TOOLWINDOW|TOPMOST|LAYERED (alpha for the spring fade)
        let hwnd=CreateWindowExW(0x80|0x8|0x80000,class.as_ptr(),w("").as_ptr(),POPUP,
            rect.0,rect.1,mw,mh,0,0,GetModuleHandleW(0),0);
        if hwnd==0{return}
        let d=px(36).min(mw).min(mh).max(2);
        let rgn=CreateRoundRectRgn(0,0,mw+1,mh+1,d,d);
        if rgn!=0&&SetWindowRgn(hwnd,rgn,1)==0{DeleteObject(rgn);}
        SetLayeredWindowAttributes(hwnd,0,0,2);
        let focus=rows.iter().position(|r|r.id!=0).unwrap_or(0);
        self.tray_pop=Some(Box::new(TrayPopup{hwnd,rows,hover:None,focus,scroll:0,
            t:if self.prefs.motion{0.}else{1.},v:0.,closing:false,rect,above,dpi,last:Instant::now()}));
        timeBeginPeriod(1);
        ShowWindow(hwnd,4); // SW_SHOWNOACTIVATE, then take focus for keys/deactivate
        SetForegroundWindow(hwnd);SetFocus(hwnd);
        SetTimer(hwnd,1,16,0);
        InvalidateRect(hwnd,0,0);
    }
    unsafe fn tray_close(&mut self){
        if let Some(pop)=&mut self.tray_pop{
            if self.prefs.motion&&!pop.closing{pop.closing=true;pop.last=Instant::now();SetTimer(pop.hwnd,1,16,0);}
            else{let hwnd=pop.hwnd;self.tray_pop=None;timeEndPeriod(1);DestroyWindow(hwnd);}
        }
    }
    unsafe fn tray_destroy(&mut self){
        if let Some(pop)=self.tray_pop.take(){timeEndPeriod(1);DestroyWindow(pop.hwnd);}
    }
    /// Messages for the tray popup window (own wndproc below).
    unsafe fn tray_message(&mut self,msg:u32,a:H,b:H)->Option<H>{
        let pop=self.tray_pop.as_mut()?;
        let hwnd=pop.hwnd;
        match msg{
            0x14=>Some(1),
            0xf=>{
                let mut ps=[0isize;12];let ptr=ps.as_mut_ptr() as H;
                let dc=BeginPaint(hwnd,ptr);
                let mut r=R::default();GetClientRect(hwnd,&mut r);
                if dc!=0&&r.2>0&&r.3>0{
                    let mut g=Canvas::new(dc,r.2,r.3,pop.dpi);
                    g.arabic=self.prefs.font_id;g.ui_arabic=self.prefs.lang==0;
                    g.scale=self.prefs.scale;g.set_theme(self.prefs.theme);
                    let lw=r.2*96/pop.dpi;let lh=r.3*96/pop.dpi;
                    paint_menu_rows(&mut g,&self.prefs,&pop.rows,R(0,0,lw,lh),pop.scroll,pop.hover,Some(pop.focus),self.prefs.rtl());
                }
                EndPaint(hwnd,ptr);
                Some(0)
            }
            0x200=>{
                let pt=P((b as i16) as i32,((b>>16) as i16) as i32);
                let ly=pt.1*96/pop.dpi;
                let mut y=6-pop.scroll;let mut hover=None;
                for (i,row) in pop.rows.iter().enumerate(){
                    if row.id!=0&&ly>=y&&ly<y+row.height(){hover=Some(i);}
                    y+=row.height();
                }
                if hover!=pop.hover{pop.hover=hover;if let Some(i)=hover{pop.focus=i;}InvalidateRect(hwnd,0,0);}
                Some(0)
            }
            0x20a=>{
                let step=(a>>16) as i16 as i32;
                let cap=(pop.rect.3-pop.rect.1)*96/pop.dpi;
                let total=pop.rows.iter().map(MenuRow::height).sum::<i32>()+12;
                pop.scroll=(pop.scroll-step*48/120).clamp(0,(total-cap).max(0));
                pop.hover=None;InvalidateRect(hwnd,0,0);Some(0)
            }
            0x202=>{
                let ly=xy(b).1*96/pop.dpi+pop.scroll;
                let mut y=6;
                let id=pop.rows.iter().find(|row|{let start=y;y+=row.height();row.id!=0&&ly>=start&&ly<y}).map(|row|row.id);
                match id{
                    Some(id)=>{self.tray_destroy();if id!=0{self.tray_pick(id);}}
                    None=>self.tray_close(),
                }
                Some(0)
            }
            0x100=>{
                match a as u32{
                    0x1b=>self.tray_close(),
                    0x26|0x28=>{
                        let step=if a==0x26{-1}else{1};
                        let n=pop.rows.len() as i32;
                        let mut i=pop.focus as i32;
                        for _ in 0..n{i=(i+step).rem_euclid(n);if pop.rows[i as usize].id!=0{break}}
                        pop.focus=i as usize;pop.hover=None;
                        let cap=(pop.rect.3-pop.rect.1)*96/pop.dpi;
                        let top=pop.rows[..pop.focus].iter().map(MenuRow::height).sum::<i32>();
                        pop.scroll=pop.scroll.min(top).max(top+pop.rows[pop.focus].height()+12-cap).max(0);
                        InvalidateRect(hwnd,0,0);
                    }
                    0x0d=>{
                        let id=pop.rows[pop.focus].id;
                        self.tray_destroy();
                        if id!=0{self.tray_pick(id);}
                    }
                    // (borrow of pop ends above via NLL: id is Copy)
                    _=>{}
                }
                Some(0)
            }
            0x6=>{ // WM_ACTIVATE: click-away closes (animated)
                if a&0xffff==0{self.tray_close();}
                Some(0)
            }
            0x113=>{ // spring tick
                let now=Instant::now();
                let dt=now.duration_since(pop.last).as_secs_f64().clamp(0.001,0.05);
                pop.last=now;
                let target=if pop.closing{0.}else{1.};
                spring_step(&mut pop.t,&mut pop.v,target,500.,32.,0.5,dt);
                let t=pop.t.clamp(0.,1.);
                let max_a=if self.prefs.theme==THEME_GLASS{235.}else{255.};
                SetLayeredWindowAttributes(hwnd,0,(max_a*t) as u8,2);
                let dy=((1.-t)*8.*pop.dpi as f64/96.).round() as i32*if pop.above{1}else{-1};
                SetWindowPos(hwnd,-1,pop.rect.0,pop.rect.1+dy,pop.rect.2-pop.rect.0,pop.rect.3-pop.rect.1,0x10);
                let done=pop.closing&&pop.t<=0.02;
                let settled=!pop.closing&&(pop.t-target).abs()<0.001&&pop.v.abs()<0.01;
                let rect=pop.rect;
                if done{self.tray_destroy();}
                else if settled{
                    SetLayeredWindowAttributes(hwnd,0,if self.prefs.theme==THEME_GLASS{235}else{255},2);
                    SetWindowPos(hwnd,-1,rect.0,rect.1,rect.2-rect.0,rect.3-rect.1,0x10);
                    KillTimer(hwnd,1);
                }
                Some(0)
            }
            _=>None
        }
    }
    unsafe fn tray_pick(&mut self,id:usize){
        match id{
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
        items.push((11,p.t(if self.s.selected.contains(&i){"flyout.deselectItem"}else{"flyout.selectItem"}).into(),false));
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
                    let path=dir.join(format!("CopyEverything-{}-{}.png",now(),i+1));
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
            "groups.beaconStyle"=>p.style=step(p.style,5),
            "behaviour.soundEffectsTitle"=>p.sound=!p.sound,
            "motion"=>p.motion=!p.motion,
            "theme"=>p.theme=step(p.theme,3),
            "tray.tour"=>{self.navigate(View::Tour(0));return}
            "whatsnew"=>{self.prefs.seen_version=version_code();self.prefs_save();
                self.navigate(View::WhatsNew);return}
            "tray.quit"=>{PostQuitMessage(0);return}
            _=>{}
        }
        if !self.u.demo{
            if self.prefs.expiry>0{SetTimer(self.h,CLEAN,600000,0);}else{KillTimer(self.h,CLEAN);}
        }
        apply_native_glass(self.h,self.prefs.theme);self.ensure_glass();
        self.refresh_font();self.prefs_save();self.tray(1);self.probe_timer();self.layout();
        if matches!(k,"groups.copyBeacon"|"groups.beaconStyle"){
            if self.prefs.beacon{self.copy_notice(true,true)}else{crate::feedback::close()}
        }
        // Distinct synthesized sounds (upstream): toggle on/off pitch,
        // plain tap for the rest. Turning sound off stays silent.
        if k=="behaviour.soundEffectsTitle"{self.sound(crate::rich::Sound::Toggle(self.prefs.sound));}
        else{self.sound(crate::rich::Sound::Tap);}
    }
    /// Inline-expand a stack/folder card (upstream open stack):
    /// pieces/entries unfold inside the card; clicking again folds.
    /// Folder entries are listed once here (capped, dirs first) so
    /// paint never touches the filesystem.
    unsafe fn toggle_expand(&mut self,i:usize){
        if self.u.expanded==Some(i){
            self.u.expanded=None;self.u.folder_items.clear();
            self.sound(crate::rich::Sound::Card(false));
        }else{
            self.u.expanded=Some(i);self.u.expand_t=0.;self.u.expand_v=0.;
            self.u.folder_items.clear();
            if let Some(Part::File(path))=self.s.cards.get(i).and_then(|c|c.parts.first()){
                if std::fs::metadata(path).is_ok_and(|m|m.is_dir()){
                    if let Ok(rd)=std::fs::read_dir(path){
                        let mut items:Vec<(bool,String)>=rd.flatten().take(200)
                            .map(|e|(e.file_type().is_ok_and(|t|t.is_dir()),e.path().to_string_lossy().into_owned()))
                            .collect();
                        items.sort_by(|a,b|b.0.cmp(&a.0).then(a.1.to_lowercase().cmp(&b.1.to_lowercase())));
                        self.u.folder_items=items.into_iter().take(24).map(|(_,p)|p).collect();
                    }
                }
            }
            self.sound(crate::rich::Sound::Card(true));
        }
        if self.prefs.motion{self.u.arm_flip();}
        self.start_anim();self.redraw();
    }
    /// Toggle one card in the ordered selection, explaining a
    /// refusal: mixed groups, the 50 text-card cap, or a full stack.
    unsafe fn toggle_select(&mut self,i:usize){
        let mixed=!self.s.selected.contains(&i)
            && self.s.selected.first().and_then(|&f|self.s.cards.get(f))
                .zip(self.s.cards.get(i)).is_some_and(|(f,c)|f.is_textual()!=c.is_textual());
        let textual=self.s.cards.get(i).is_some_and(|c|c.is_textual());
        if !self.s.toggle(i){
            self.toast(self.prefs.t(if mixed{"ca.selectSameKind"}
                else if textual{"ca.selectLimit"}else{"toast.mergeImagesFull"}));
        }
    }
    unsafe fn act(&mut self,a:Action){
        if !matches!(a,Preview(_)|Pin(_)|Copy(_)){crate::reader::close();}
        if let Preview(i)=a{
            if let Some(c)=self.s.cards.get(i).filter(|c|c.content_parts()==1&&c.kind()!=5){
                if let Some(Part::Text(text))=c.parts.first(){
                    if crate::reader::signature()==Some(c.sig){crate::reader::close();return}
                    let r=self.u.hits.iter().find(|(_,a)|*a==Body(i)).map(|(r,_)|*r).unwrap_or(R(0,0,self.u.width,self.u.height));
                    let anchor=P(self.rect.0+(r.0+r.2)*self.dpi/192,self.rect.1+(r.1+r.3)*self.dpi/192);
                    if crate::reader::show(self.h,self.monitor.work,self.rect,anchor,self.dpi,&self.prefs,c,text,self.u.demo){
                        self.u.reset_read();self.u.hover=Idle;self.redraw_force();return
                    }
                }
            }
        }
        if self.u.recording && !matches!(a,HotkeyCancel|HotkeyReset|Setting("behaviour.toggleHotkeyTitle")){self.end_edit()}
        if self.u.editing && self.u.note.is_none() && a!=Search && a!=EmojiSearch{self.end_edit()}
        match a{
            Close=>{if self.u.demo{PostQuitMessage(0)}else{self.hide()}},
            Back|Skip=>{if matches!(self.u.view,View::Preview(_)){self.sound(crate::rich::Sound::Card(false));}
                if matches!(self.u.view,View::Tour(_)){self.prefs.onboarding=1;self.prefs_save()}
                self.navigate(View::Main)},
            Settings=>self.navigate(View::Settings(0)),Tab(k)=>self.navigate(View::Settings(k)),
            Search=>{self.u.emoji_edit=false;self.begin_edit(None)},
            EmojiSearch=>{self.u.emoji_edit=true;self.begin_edit(None)},
            Reset=>{self.s.query.clear();self.u.scroll=0;self.u.back=None;self.u.back_left=0.;if self.prefs.motion{self.u.arm_flip();}}
            Clear=>self.clear_menu(),
            Filter(k)=>{
                self.sound(crate::rich::Sound::Tap);self.u.focus=None;self.u.back=None;self.u.back_left=0.;
                self.u.filter_scroll[self.s.filter.min(6)]=self.u.scroll;self.s.filter=if self.s.filter==k{0}else{k};self.u.scroll=self.u.filter_scroll[self.s.filter.min(6)];self.u.scroll_target=self.u.scroll as f64;self.s.selected.clear();
                self.u.filter_target=self.s.filter.min(5) as f64;if self.prefs.motion{self.u.arm_flip();}self.start_anim();
            },
            Emoji(k)=>self.navigate(View::Emoji(if k==0&&self.u.emoji_recents.is_empty(){1}else{k})),
            Category(k)=>self.navigate(View::Emoji(k)),
            SkinTone(k)=>{self.u.emoji_tone=k.min(5);self.save_emoji_prefs()},
            ClearRecents=>{self.u.emoji_recents.clear();self.save_emoji_prefs()},
            Symbol(i)=>if let Some(glyph)=self.u.emoji_items.get(i).cloned(){
                push_recent(&mut self.u.emoji_recents,&glyph);
                self.save_emoji_prefs();
                self.send_kind(Card::new(vec![Part::Text(glyph)]),true,true);
            },
            Body(i) if i<self.s.cards.len()=>{
                if key(17) || key(16){self.act(Select(i))}
                else if matches!(self.u.view,View::Preview(j) if j!=i){self.act(Preview(i))}
                else if self.u.view==View::Preview(i){self.navigate(View::Main)}
                else if crate::ui::expandable(&self.s.cards[i]) && self.u.view==View::Main{self.toggle_expand(i)}
                else if let Some(c)=self.s.payload(i){self.send(c,true)}
            }
            Piece(i,j)=>if let Some(p)=self.s.cards.get(i).and_then(|c|c.parts.get(j)){self.send(Card::new(vec![p.clone()]),true)},
            FolderItem(_,j)=>if let Some(path)=self.u.folder_items.get(j).cloned(){
                self.send(Card::new(vec![Part::File(path)]),true)
            },
            Select(i)=>self.toggle_select(i),
            SelectAll=>self.s.select_all_visible(),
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
                    let ids=self.s.selected.clone();
                    if self.s.delete(&ids)>0{
                        self.u.focus=None;self.changed();
                        self.toast(&format!("{} · Ctrl+Z",self.prefs.t("toast.itemDeleted")));
                    }
                }
            }
            Tag(i,j)=>if let Some(t)=self.s.cards.get(i).and_then(|c|c.tags.get(j)).cloned(){self.s.query=t;self.u.scroll=0;self.u.back=None;self.u.back_left=0.;self.navigate(View::Main);self.redraw()},
            Remove(i) if i<self.s.cards.len()=>{self.sound(crate::rich::Sound::Delete);if self.prefs.motion{if let Some((r,_))=self.u.hits.iter().find(|(_,x)|*x==Body(i)){let r=*r;self.u.burst(r);self.start_anim();}}self.s.delete(&[i]);self.u.focus=None;self.navigate(View::Main);self.changed();self.toast(&format!("{} · Ctrl+Z",self.prefs.t("toast.itemDeleted")))},
            Split(i)=>{self.s.extract(i,None);self.navigate(View::Main);self.changed()},
            SaveNote=>self.save_edit(),
            CancelNote=>self.end_edit(),
            Setting(k)=>self.setting(k,false),
            HotkeyCancel=>{self.end_edit();self.sound(crate::rich::Sound::Tap)},
            HotkeyReset=>{
                // Upstream handleResetDefault: back to Alt+C, with the
                // same unavailable-shortcut rollback as recording.
                let prev=(self.prefs.mods,self.prefs.key);
                self.prefs.mods=crate::prefs::DEFAULT_MODS;self.prefs.key=crate::prefs::DEFAULT_KEY;
                self.register();
                if !self.u.demo && !self.registered{
                    (self.prefs.mods,self.prefs.key)=prev;self.register();
                    self.toast(self.prefs.t("ca.shortcutUnavailable"))
                }else{
                    self.toast(&self.prefs.t("toast.shortcutUpdated").replace("{shortcut}",&self.prefs.shortcut()))
                }
                self.end_edit();self.prefs_save();self.tray(1);
                self.sound(crate::rich::Sound::Tap)
            }
            Guide=>self.navigate(View::Tour(0)),
            Pick(k,i)=>{
              match k{
              "position.edgePlacementTitle"=>self.prefs.edge=[0,2,1][i],
              "groups.panelHeight"=>self.prefs.height=[50,65,80][i],
              "groups.triggerPosition"=>self.prefs.trigger=i,
              "appearance.cardViewTitle"=>self.prefs.compact=i==1,
              "groups.beaconStyle"=>{self.prefs.beacon=true;self.prefs.style=i.min(4);
                  if self.prefs.beacon{self.copy_notice(true,true)}},
              "glass.style"=>{
                  self.prefs.glass_style=i.min(2);
                  if self.prefs.theme!=THEME_GLASS{
                      self.prefs.theme=THEME_GLASS;apply_native_glass(self.h,THEME_GLASS);self.ensure_glass();
                  }
              },
              "groups.textSize"=>{self.prefs.scale=crate::ui::FONT_STOPS[i];self.refresh_font();},
              "groups.alignment"=>if self.prefs.edge==2{self.prefs.align_h=i*50}else{self.prefs.align=i*50},
              _=>return
              }
              self.prefs_save();self.layout();self.probe_timer();self.tray(1);
            }
            Slide(_)=>{},
            Collapse=>{self.u.focus=None;self.u.back=None;self.u.back_left=0.;self.sound(crate::rich::Sound::Expand(!self.s.collapsed));self.s.collapsed=!self.s.collapsed;self.u.scroll=0;if self.prefs.motion{self.u.arm_flip();}}
            Top=>{
                if let Some(spot)=self.u.back.take(){
                    self.u.back_left=0.;
                    self.u.scroll=crate::ui::back_target(&self.u.flip_prev,spot,self.u.prev,self.u.max);
                    self.u.scroll_target=self.u.scroll as f64;self.u.prev=0;
                }else{
                    std::mem::swap(&mut self.u.prev,&mut self.u.scroll);
                    self.u.scroll=self.u.scroll.min(self.u.max);self.u.scroll_target=self.u.scroll as f64;
                }
            }
            TourPlay=>{self.sound(crate::rich::Sound::Tap);self.u.tour_playing=!self.u.tour_playing}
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
        let start=if self.u.width>=640{52}else{87}+if self.s.selected.is_empty(){31}else{38};
        let mut offset=0;
        let mut last_pin=false;
        for (n,&i) in ids.iter().enumerate(){
            let c=&self.s.cards[i];
            if last_pin && !c.pin && !top{offset+=28;}
            last_pin=c.pin;
            let expanded=self.u.expanded==Some(i);
            let ch=if top{if expanded{460}else{210}}else{
                crate::ui::card_height(c,&self.prefs,self.u.width)
                    +if expanded{(crate::ui::expand_extra(c,self.u.folder_items.len()) as f64*self.u.expand_t).round() as i32}else{0}
            };
            if n==pos{
                let room=if top{self.u.width-24}else{self.u.height-start};
                if offset<self.u.scroll{self.u.scroll=offset;}
                else if offset+ch>self.u.scroll+room{self.u.scroll=offset+ch-room;}
                self.u.scroll=self.u.scroll.clamp(0,self.u.max.max(offset));
                self.u.scroll_target=self.u.scroll as f64;
                break;
            }
            offset+=if top{ch+8}else{ch+if self.prefs.compact{6}else{8}};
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
            if mods!=self.u.recording_mods{self.u.recording_mods=mods;self.redraw()}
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
                90 if key(17)=>{
                    if self.s.undo_delete()>0{self.u.focus=None;self.changed();return true}
                }
                70 if key(17)=>{self.act(Search);return true}
                65 if key(17)=>{self.act(SelectAll);return true}
                32 if key(17)=>{
                    if let Some(i)=self.u.focus.filter(|&i|i<self.s.cards.len()){
                        self.act(Select(i));return true
                    }
                }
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
            match top_slider_span(tab,self.u.drag_scale.unwrap_or(p.scale),k,self.u.width,p.rtl()){
                Some((sx,width))=>(width,(if p.rtl(){sx+width-x}else{x-sx}+self.u.scroll).clamp(0,width)),
                None=>return,
            }
        }else{
            let width=(self.u.width-54).max(1);
            (width,side_slider_dx(width,x,p.rtl()))
        };
        let value=|n:i32|((dx*n+width/2)/width) as usize;
        let before=match k{
            "groups.alignment"=>if p.edge==2{p.align_h}else{p.align},
            "groups.hoverZoneLength"=>p.zone,
            "groups.triggerThickness"=>p.thickness,
            "glass.amount"=>p.glass_amount,
            "groups.textSize"=>p.scale,
            "behaviour.hoverDelayTitle"=>p.delay,
            _=>return
        };
        match k{
            "groups.alignment"=>if p.edge==2{p.align_h=value(100)}else{p.align=value(100)},
            "groups.hoverZoneLength"=>p.zone=5+value(95),
            "groups.triggerThickness"=>p.thickness=1+value(19),
            "glass.amount"=>p.glass_amount=value(100),
            "groups.textSize"=>p.scale=80+value(45),
            "behaviour.hoverDelayTitle"=>p.delay=50*value(20),
            _=>return
        }
        let after=match k{
            "groups.alignment"=>if p.edge==2{p.align_h}else{p.align},
            "groups.hoverZoneLength"=>p.zone,
            "groups.triggerThickness"=>p.thickness,
            "glass.amount"=>p.glass_amount,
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
            "glass.amount"=>"glass.amount",
            "groups.textSize"=>"groups.textSize",
            _=>"behaviour.hoverDelayTitle"
        },pct);
        if after==before{self.start_anim();return}
        self.sound(crate::rich::Sound::Dial);
        // No layout() per pointer move: it repositioned the window
        // and force-painted the whole settings view on every mouse
        // event (the settings hang while dragging a slider). The
        // slider + wake repaint now; geometry applies on release
        // (mouse_up already calls layout()).
        self.redraw();self.start_anim();
    }
    unsafe fn mouse_move(&mut self,point:P){
        if self.u.contact.is_some() && self.press.is_some(){
            let old=self.u.pull;self.u.pull_to(point);
            if old!=self.u.pull{self.redraw();}
        }
        if self.prefs.motion && self.showing && self.press.is_none() && !self.backdrop.ready(P(self.rect.2-self.rect.0,self.rect.3-self.rect.1)){
            if let Some(g)=&mut self.glass{g.illuminate(point.0,point.1,self.u.width,self.u.height);}
        }
        if let Some((Slide(k),_))=self.press{self.slide(k,point.0);return}
        let a=self.u.hit(point);
        if let MenuItem(idx)=a{
            if let Some(m)=&mut self.u.menu{if m.focus!=idx{m.focus=idx;}}
        }
        if self.u.hover!=a{
            let old=self.u.hover;self.u.reset_read();self.u.hover=a;
            self.u.lift_card=match a{Body(i)|Select(i)|Preview(i)|Copy(i)|Pin(i)|Menu(i)=>Some(i),_=>None};
            self.redraw_action(old,a);self.start_anim();
            // Pre-stage drag files while hovering a card.
            if let Body(i)=a{if let Some(c)=self.s.cards.get(i){io::prepare(c,&self.dir);}}
        }
        SetCursor(LoadCursorW(0,if a!=Idle{32649}else{32512}));
        if let Some((down,origin))=self.press{
            if (point.0-origin.0).abs().max((point.1-origin.1).abs())<5{return}
            if !matches!(down,Body(_)|Piece(_,_)|FolderItem(_,_)|Stack){return}
            // Pulling a piece toward the screen edge arms detach
            // (upstream: drop it on the edge light to ungroup);
            // dragging anywhere else still starts the OS drag out.
            if let Piece(i,j)=down{
                let near_edge=match self.prefs.edge{0=>point.0<26,1=>point.0>self.u.width-26,_=>point.1<26};
                let inside=contains(R(0,0,self.u.width,self.u.height),point);
                if inside && self.s.cards.get(i).is_some_and(|c|c.parts.len()>1){
                    if self.u.detach!=Some((i,j))||self.u.detach_hot!=near_edge{
                        self.u.detach=Some((i,j));self.u.detach_hot=near_edge;self.redraw();
                    }
                    return
                }
                self.u.detach=None;self.u.detach_hot=false;
            }
            let inside=contains(R(0,0,self.u.width,self.u.height),point);
            // Start an OS drag on the first deliberate movement of a stack or
            // multi-selection. A single card can also be moved onto a neighbour.
            let immediate=matches!(down,Body(i) if self.s.cards.get(i).is_some_and(|c|
                c.parts.len()>1 || self.s.selected.len()>1 && self.s.selected.contains(&i)));
            if inside && !immediate && matches!(down,Body(_)){
                // Dragging toward the docked edge / far pull = drag OUT
                // (upstream starts the OS drag on deliberate movement);
                // dragging across neighbours = stack-onto-card mode.
                // A long motion along the list is still a stack gesture.
                if pull_out(self.prefs.edge,origin,point){
                    self.press=None;self.u.drag=None;self.track_active=false;ReleaseCapture();
                    if key(1){self.drag(down)}
                    return
                }
                if let Body(i)=down{if self.u.drag!=Some(i){self.u.drag=Some(i);self.redraw()}}
                if self.prefs.edge==2{
                    if point.0<60 || point.0>self.u.width-60{
                        self.u.scroll=(self.u.scroll+if (point.0<60)^self.prefs.rtl(){-8}else{8}).clamp(0,self.u.max);self.u.scroll_target=self.u.scroll as f64;
                        self.redraw();
                    }
                }else if point.1<120 || point.1>self.u.height-24{
                    self.u.scroll=(self.u.scroll+if point.1<120{-8}else{8}).clamp(0,self.u.max);self.u.scroll_target=self.u.scroll as f64;
                    self.redraw();
                }
                return
            }
            self.press=None;self.u.drag=None;self.track_active=false;ReleaseCapture();
            if key(1){self.drag(down)}
        }
    }
    unsafe fn mouse_up(&mut self,point:P){
        self.track_active=false;let press=self.press.take();self.u.pressed=None;let drag=self.u.drag.take();let drag_scale=self.u.drag_scale.take();ReleaseCapture();self.start_anim();
        if let Some((i,j))=self.u.detach.take(){
            let hot=self.u.detach_hot;self.u.detach_hot=false;
            if hot{
                // Released on the edge light: the piece becomes its
                // own card, the stack keeps the rest.
                self.s.extract(i,Some(j));
                if self.s.cards.get(i).is_some_and(|c|c.parts.len()<2){self.u.expanded=None;self.u.folder_items.clear();}
                self.sound(crate::rich::Sound::Card(true));
                self.changed();return
            }
            self.redraw();
        }
        let a=self.u.hit(point);
        if self.u.menu.is_some() && !matches!(a,MenuItem(_)){
            self.close_menu();return
        }
        if let Some(i)=drag{
            self.redraw();
            if let Body(j)|Select(j)|Menu(j)|Copy(j)|Preview(j)|Pin(j)|Piece(j,_)|FolderItem(j,_)=a{
                if i!=j{
                    let prev=self.s.selected.clone();
                    if !self.s.selected.contains(&i){self.s.selected=vec![i]}
                    if !self.s.selected.contains(&j){self.s.selected.push(j)}
                    if self.s.stack(){self.u.scroll=0;self.changed()}
                    else{self.s.selected=prev;self.toast(self.prefs.t("toast.mergeIncompatible"))}
                }
            }
        }else if let Some((down,_))=press{
            if let Slide(k)=down{self.u.drag_scale=drag_scale;self.slide(k,point.0);self.u.drag_scale=None;if k=="groups.textSize"{self.refresh_font();}self.prefs_save();self.layout();self.probe_timer();}else if a==down{self.act(a)}
        }
    }
    unsafe fn ensure_frame(&mut self){
        if !self.frame_on{
            self.frame_on=true;
            // 1ms timer resolution while animating: the default
            // ~15.6ms granularity makes a 16ms WM_TIMER fire at
            // 15.6/31.2ms alternately, which reads as stutter even
            // though every spring is dt-correct. Released when the
            // clock stops, so idle power cost stays zero.
            timeBeginPeriod(1);
            SetTimer(self.h,FRAME,16,0);
        }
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
        if !self.needs_frame(){self.frame_on=false;KillTimer(self.h,FRAME);timeEndPeriod(1);}
    }
    unsafe fn timer(&mut self,n:H){
        match n {
            PROBE=>self.probe(),
            WARM_EMOJI=>{
                KillTimer(self.h,WARM_EMOJI);
                if self.showing && self.u.view==View::Main && !self.scroll_active{
                    Canvas::warm_emoji(self.h,self.dpi,self.prefs.scale,self.prefs.edge==2,self.u.width);
                }
            }
            COPY_RETRY=>{
                KillTimer(self.h,COPY_RETRY);
                if let Some((card,paste,seq,attempt,target))=self.pending_copy.take(){
                    self.publish_card(card,paste && self.showing && target==self.target && GetForegroundWindow()==target,seq,attempt);
                }
            }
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
                    if opening{self.bar=false;self.redraw();}
                    else{self.show_bar();}
                }
            }
            ANIM=>{
                let now=Instant::now();
                let dt=self.anim_last.map_or(0.016,|t|now.duration_since(t).as_secs_f64());
                self.anim_last=Some(now);
                let active=self.u.tick(dt);
                if self.u.tour_due(){
                    // Autoplay: demo + reading rest are up, move on.
                    self.act(Next);
                }else{
                    match self.u.dirty.take(){
                        Some(r)=>self.redraw_rect(r),
                        None=>if active && self.u.read_id.is_none(){self.redraw()},
                    }
                    if !active{self.anim_active=false;self.anim_last=None;}
                }
            }
            CAPTURE=>self.capture(),
            TOAST=>{KillTimer(self.h,TOAST);self.u.toast_out=true;self.start_anim()}
            COPIED=>{KillTimer(self.h,COPIED);self.u.copied=None;if self.showing{self.redraw_force()}}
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
                    else if t<444{self.beacon_pos(beacon_enter(t as f64/444.));}
                    else if t<1100{self.beacon_pos(1.);if t>=560{self.beacon_hold=true;SetTimer(self.h,INDICATOR,(1100-t) as u32,0);}else{self.redraw_force();}}
                    else if t<1449{KillTimer(self.h,INDICATOR);self.beacon_hold=false;let u=(t.saturating_sub(1160) as f64/289.).clamp(0.,1.);self.beacon_pos(if self.prefs.motion{1.-u*u*u*(u*(u*6.-15.)+10.)}else{0.});}
                    else{KillTimer(self.h,INDICATOR);self.beacon=false;self.beacon_hold=false;self.beacon_at=None;if !self.showing{self.show_bar();}}
                    // Hold timer fired into the exit phase: hand the
                    // beacon back to the frame clock.
                    if self.beacon&&!self.beacon_hold{self.ensure_frame();}
                }else{KillTimer(self.h,INDICATOR);}
            }
            SCROLL=>{
                // Time-based smoothing (was a fixed 0.28/frame, so
                // scroll speed depended on the frame rate).
                let now=Instant::now();
                let dt=self.scroll_last.map_or(0.016,|t|now.duration_since(t).as_secs_f64()).clamp(0.001,0.05);
                self.scroll_last=Some(now);
                self.u.scroll_target=self.u.scroll_target.clamp(0.,self.u.max as f64);
                (self.u.scroll,self.scroll_active)=wheel_step(self.u.scroll,self.u.scroll_target,dt);
                if !self.scroll_active{
                    self.scroll_last=None;
                    self.probe_hit_pt=P(-9999,-9999);
                }
                let r=scroll_dirty_rect(self.u.view,self.prefs.edge,self.u.width,self.u.height);self.redraw_rect(r);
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
                    (if k==6{p.local("المثبّتات","Pinned")}else{p.t(key)}.into(),format!("filter{k}"),50013,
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
                FolderItem(i,j)=>{let name=self.u.folder_items.get(j).map(|p|p.rsplit(['\\','/']).next().unwrap_or(p).to_string()).unwrap_or_default();(name,format!("folder{i}Item{j}"),50007,String::new(),card_name(i).0)}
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
                HotkeyCancel=>(p.t("behaviour.hotkeyCancel").into(),"hotkeyCancel".into(),50000,String::new(),String::new()),
                HotkeyReset=>(p.t("behaviour.hotkeyReset").replace("{shortcut}","Alt+C"),"hotkeyReset".into(),50000,String::new(),String::new()),
                Setting(k)=>(p.t(k).into(),format!("setting:{k}"),50000,p.value(k),String::new()),
                Slide(k)=>(p.t(k).into(),format!("slider:{k}"),50015,String::new(),p.value(k)),
                Pick(k @ ("groups.textSize"|"groups.alignment"),i)=>(format!("{} {}%",p.t(k),if k=="groups.textSize"{crate::ui::FONT_STOPS[i]}else{i*50}),format!("pick:{k}:{i}"),50013,String::new(),String::new()),
                Pick("glass.style",i)=>(p.t(["glass.regular","glass.clear","glass.thick"][i]).into(),format!("pick:glass.style:{i}"),50013,String::new(),String::new()),
                Pick(k,i)=>(p.t(k).into(),format!("pick:{k}:{i}"),50013,String::new(),String::new()),
                Collapse=>(p.t(if self.s.collapsed{"item.expandPinned"}else{"item.collapsePinned"}).into(),
                    "collapsePinned".into(),50000,String::new(),String::new()),
                Top=>(p.t(if self.u.back.is_some(){"item.backToSpot"}else{"item.scrollToTop"}).into(),"scrollTop".into(),50000,String::new(),String::new()),
                Next=>(p.t("onboarding.next").into(),"next".into(),50000,String::new(),String::new()),
                Prev=>(p.t("onboarding.back").into(),"prev".into(),50000,String::new(),String::new()),
                Skip=>(p.t("onboarding.skip").into(),"skip".into(),50000,String::new(),String::new()),
                TourPlay=>(p.t(if self.u.tour_playing{"onboarding.pause"}else{"onboarding.play"}).into(),"tourPlay".into(),50000,String::new(),String::new()),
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
                    "groups.panelHeight"=>p.height==[50,65,80][i.min(2)],
                    "appearance.cardViewTitle"=>p.compact==(i==1),
                    "groups.triggerPosition"=>p.trigger==i,
                    "glass.style"=>p.glass_style==i,
                    "groups.beaconStyle"=>p.style==i,
                    "groups.textSize"=>p.scale==crate::ui::FONT_STOPS[i],
                    "groups.alignment"=>(if p.edge==2{p.align_h}else{p.align})==i*50,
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
                TourPlay=>Some(self.u.tour_playing),
                _=>None};
            let range=match *a{
                Slide(k)=>Some(match k{
                    "groups.alignment"=>[0.,100.,if p.edge==2{p.align_h}else{p.align} as f64,5.,10.],
                    "groups.hoverZoneLength"=>[5.,100.,p.zone as f64,5.,10.],
                    "groups.triggerThickness"=>[1.,20.,p.thickness as f64,1.,2.],
                    "glass.amount"=>[0.,100.,p.glass_amount as f64,1.,10.],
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
                Body(i)|Piece(i,_)|Select(i) if self.s.cards.get(i).is_some()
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
                Filter(k)=>Some((k as i32+1,7)),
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
            // Grid/Table cell: cards form one column (side dock) or
            // one row (top dock) in visible order.
            let grid=match *a{
                Body(_)=>pos.map(|(n,_)|if p.edge==2{(0,n-1)}else{(n-1,0)}),
                Piece(_,j)=>Some(if p.edge==2{(0,j as i32)}else{(j as i32,0)}),
                _=>None};
            // Grid/Table cell: cards form one column (side dock) or
            // one row (top dock) in visible order.
            let px=|n:i32|n*self.dpi/96;
            out.push(crate::uia::Elem{name,id,kind,hit,status,help,toggle,range,focused,value,selected,pos,expand,text,scroll_item,grid,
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
        mix(self.u.back.map_or(0,|(id,o)|id^(o as i64 as u64)));mix((self.u.back_left*20.) as u64);
        mix(self.s.filter as u64);mix(self.s.collapsed as u64);
        mix(self.s.cards.len() as u64);
        for &i in &self.s.selected{mix(i as u64+1);}
        mix(self.u.copied.map_or(0,|i|i as u64+1));
        mix(self.u.focus.map_or(0,|i|i as u64+1));
        mix(self.u.note.map_or(0,|i|i as u64+1));
        let p=&self.prefs;
        for v in [p.font_id,p.lang,p.edge,p.monitor,p.align,p.align_h,p.trigger,p.height,
                  p.zone,p.thickness,p.delay,p.style,p.scale,p.limit,p.expiry,
                  p.theme,p.glass_style,p.glass_amount,p.onboarding,p.seen_version]{mix(v as u64);}
        for v in [p.hover,p.pause,p.fullscreen,p.promote,p.forget,p.motion,
                  p.compact,p.beacon,p.hint,p.sound,p.launch]{mix(v as u64);}
        mix(p.mods as u64);mix(p.key as u64);
        mix((self.shape*1000.) as u64);mix((self.swell*100.) as u64);
        mix((self.u.view_t*1000.) as u64);mix((self.u.toast_t*1000.) as u64);mix((self.u.open_t*1000.) as u64);
        mix(self.u.toast_out as u64);
        mix((self.u.filter_x*100.) as u64);mix((self.u.cat_x*100.) as u64);
        mix(self.u.flip_sig());mix(self.u.flip_armed as u64);
        mix(self.u.read_y.max(0.).round() as u64);mix((self.u.lift*1000.) as u64);mix(self.u.lift_card.map_or(0,|i|i as u64+1));
        mix((self.u.press_amt*1000.) as u64);mix((self.u.hover_amt*1000.) as u64);
        // WakeSlider spring and deletion particles move with no value
        // change behind them; missing from the signature, paint()
        // skipped those frames and the animation froze mid-motion
        // (bars stuck lifted, particles hanging) until another change.
        for b in self.u.wake_key.bytes(){mix(b as u64);}
        mix((self.u.wake_head*100.) as u64);mix((self.u.wake_vel*10.) as i64 as u64);
        mix((self.u.wake_target*100.) as u64);
        mix(self.u.particles.len() as u64);
        for &(px,py,_,_,life) in &self.u.particles{
            mix(px as i64 as u64);mix(py as i64 as u64);mix((life*100.) as u64);
        }
        mix(self.u.emoji_tone as u64);mix(self.u.emoji_items.len() as u64);
        for g in &self.u.emoji_recents{for c in g.bytes(){mix(c as u64);}}
        for c in self.s.query.bytes().chain(self.u.toast.bytes()).chain(self.u.emoji_query.bytes()){mix(c as u64);}
        for c in &self.s.cards{
            // Cached content signature: paint never re-hashes card
            // text/html/png bytes to decide whether a frame changed.
            mix(c.at);mix(c.count as u64);mix(c.pin as u64);mix(c.kind() as u64);
            mix(c.sig);mix(c.img_source as u64);
            // Note/name/tags/img_name enter via the cached meta hash
            // (lengths too, as a cheap guard for direct field writes).
            mix(c.meta_sig);mix(c.note.len() as u64);mix(c.name.len() as u64);
            mix(c.img_name.len() as u64);mix(c.tags.len() as u64);
        }
        if let Some(m)=&self.u.menu{
            mix(0x6d656e75);mix(m.rows.len() as u64);mix((m.t*1000.) as u64);
            mix(m.scroll as u64);mix(m.focus as u64);mix(m.x as u64);mix(m.y as u64);
            for r in &m.rows{mix(r.id as u64);mix(r.on as u64);mix(r.danger as u64);
                for b in r.label.bytes(){mix(b as u64);}}
        }
        if matches!(self.u.view,View::Tour(_)){
            mix((self.u.tour_phase*1000.) as u64);
            mix((self.u.tour_elapsed*20.) as u64);mix(self.u.tour_playing as u64);
        }
        mix(action_sig(self.u.hover));
        mix(self.u.pressed.map_or(0,action_sig));
        mix(self.u.pull.0 as u64);mix(self.u.pull.1 as u64);
        mix(self.u.drag.map_or(0,|i|i as u64+1));
        mix(self.u.expanded.map_or(0,|i|i as u64+1));mix((self.u.expand_t*1000.) as u64);
        mix(self.u.folder_items.len() as u64);
        mix(self.u.drop_at.map_or(0,|pt|(pt.0 as u64)<<20|pt.1 as u64));
        mix(self.u.detach.map_or(0,|(i,j)|((i as u64)<<20|j as u64)+1));mix(self.u.detach_hot as u64);
        mix(self.bar as u64);mix(self.beacon as u64);mix(self.showing as u64);
        if self.beacon{mix((self.beacon_progress*1000.) as i64 as u64);
            let t=self.beacon_at.map_or(9999,|s|s.elapsed().as_millis());
            let (sc,al)=beacon_icon(t,self.prefs.motion);
            mix((sc*1000.) as u64);mix((al*1000.) as u64);}
        mix(self.u.editing as u64);mix(self.u.blocked as u64);
        mix(self.dpi as u64);mix(self.u.emoji_edit as u64);mix(self.u.edit_kind as u64);
        if let Some(m)=&self.u.menu{mix(m.closing as u64);}
        mix(self.u.recording as u64);mix(self.u.recording_mods as u64);mix(self.u.demo as u64);
        hash
    }
    unsafe fn paint(&mut self){
        let mut update=R::default();
        if GetUpdateRect(self.h,&mut update,0)==0{return}
        let pixels=self.prefs.theme==THEME_GLASS && !self.surface_failed && !self.u.editing && !self.beacon && (self.showing||self.anim.is_some());
        if pixels!=self.per_pixel{
            self.layer_mode(pixels,255);
            InvalidateRect(self.h,0,0);
            GetUpdateRect(self.h,&mut update,0);
        }
        let sig=self.paint_sig();
        let mut ps=[0isize;12];let ptr=ps.as_mut_ptr() as H;
        let dc=BeginPaint(self.h,ptr);let mut r=R::default();GetClientRect(self.h,&mut r);
        // Skip the frame when nothing changed since the last paint.
        if dc!=0 && r.2>0 && r.3>0 && (self.force_paint||sig!=self.last_sig){
            let started=(self.u.demo && self.demo_frames.len()<4096).then(Instant::now);
            let mut g=Canvas::new(dc,r.2,r.3,if self.beacon{96}else{self.dpi});
            g.emoji_window=self.h;
            // Settings repaint in full: dirty-rect partial paints
            // erased tab/setting labels outside the update rect.
            // A resized layered surface copies the entire bitmap, including
            // pixels outside Windows' dirty strip. Paint all of them first.
            let fresh=pixels && self.surface.as_ref().is_none_or(|s|s.size!=P(r.2,r.3));
            let update=if g.fresh || fresh || matches!(self.u.view,View::Settings(_)){r}else{update};
            g.blit=update;g.clip_phys(update);
            g.scale=self.prefs.scale;g.set_theme(self.prefs.theme);
            if self.beacon{
                let pal=g.palette();
                let _=pal;let (nfill,nink,_)=notch(self.prefs.theme);g.round_raw(R(0,0,self.u.width,self.u.height),0,nfill);
                let (ir,size)=indicator_icon(self.prefs.edge,self.dpi,r);
                let t=self.beacon_at.map_or(9999,|s|s.elapsed().as_millis());
                let (sc,al)=beacon_icon(t,self.prefs.motion);
                if al>0.02{
                    let (cx,cy)=((ir.0+ir.2)/2,(ir.1+ir.3)/2);
                    let (hw,hh)=(((ir.2-ir.0) as f64*sc/2.).round() as i32,((ir.3-ir.1) as f64*sc/2.).round() as i32);
                    let ir=R(cx-hw,cy-hh,cx+hw,cy+hh);
                    let rad=hw.min(hh).max(4);
                    let ring_r=R(ir.0-3,ir.1-3,ir.2+3,ir.3+3);
                    let sweep=((t as f64)/900.).clamp(0.,1.);
                    // Chosen indicator style, white on the black
                    // border tab: logo / copy / paste / word.
                    // No emoji, no check, no sparkle, no halo.
                    let _=(size,rad,ring_r,sweep);
                    g.arabic=self.prefs.font_id;
                    let ir=if self.prefs.style>=3{
                        let (cx,cy)=((ir.0+ir.2)/2,(ir.1+ir.3)/2);
                        if self.prefs.edge==2{R(cx-75,cy-18,cx+75,cy+18)}else{R(cx-43,cy-18,cx+43,cy+18)}
                    }else{ir};
                    g.indicator(self.prefs.style,ir,nink,self.prefs.lang==0);
                    if al<0.99{g.fade_rect(R(0,0,self.u.width,self.u.height),0,((1.-al)*255.) as u32,nfill);}
                }
            }
            else if self.bar&&!self.showing&&self.anim.is_none(){
                // Closed edge bar: almost hidden, curved taper
                // shaped by the window region (bar_path), coloured
                // by the current style (glass/white/black).
                g.round_raw(R(0,0,self.u.width,self.u.height),0,notch(self.prefs.theme).0);
                // Inner-edge rim: a borderless translucent/white/black
                // strip vanished against matching wallpaper (UI:
                // the protruding shape does not appear).
                let br=self.blade_rect(0.);
                let rim=if self.prefs.theme==1{0x111111}else{0xffffff};
                let rr=match self.prefs.edge{0=>R(br.2-2,br.1,br.2,br.3),1=>R(br.0,br.1,br.0+2,br.3),_=>R(br.0,br.3-2,br.2,br.3)};
                if self.prefs.theme!=THEME_GLASS{g.fade_rect(rr,0,215,rim);}
            }
            else{
                let old=self.u.scroll;
                let probe=self.u.demo && std::env::args_os().any(|s|s=="--lens-test");
                if probe && self.u.view==View::Main{
                    if let Some(i)=self.s.cards.iter().position(|c|c.kind()==3){self.u.hover=Body(i);}
                }
                self.u.paint(&mut g,&self.prefs,&self.s);
                if probe && crate::lens::take_delivery(){diag(&self.path,"rust-glass lens drawn in demo");}
                // Content veil behind the blade shape while it moves.
                let alpha=veil_alpha(self.shape);
                if !g.is_glass()&&alpha>0&&self.anim.is_some(){g.fade_rect(R(0,0,self.u.width,self.u.height),0,alpha,0);}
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
            if pixels{
                let first=self.surface.is_none();
                let contact=if self.prefs.motion && self.u.pressed.is_some() && !self.scroll_active && self.anim.is_none() && !matches!(self.u.view,View::Emoji(_)){
                    let action=self.u.pressed.unwrap_or(self.u.hover);
                    self.u.hits.iter().rev().find(|(_,a)|*a==action && !matches!(action,Idle|Slide(_)) && (!matches!(action,Body(_)) || self.u.pressed.is_some()))
                        .map(|&(r,_)|{
                            let point=self.press.map_or(P((r.0+r.2)/2,(r.1+r.3)/2),|p|p.1);
                            (r,point,self.u.pressed.is_some())
                        })
                }else{None};
                let panes=self.pos_cache.and_then(|(_,_,edge,_,fly)|fly.map(|fly|{
                    let (w,h)=(self.u.width,self.u.height);
                    let shelf=match edge{
                        0=>R(0,0,270,h),
                        1=>R(w-270,0,w,h),
                        _=>R(0,0,w,210),
                    };
                    (shelf,fly)
                }));
                let mut buttons=[R::default();6];
                let fixed=self.u.hits.iter().filter(|(r,a)|r.1>=0 && r.3<=86 &&
                    matches!(a,Tab(_)|Settings|Guide|Back|Close|Emoji(_)));
                for (slot,&(r,_)) in buttons.iter_mut().zip(fixed){*slot=r;}
                let frame=self.backdrop.frame(self.h,P(r.2,r.3),self.dpi,self.prefs.glass_style,self.prefs.glass_amount,contact,panes,buttons);
                g.presented=crate::surface::Surface::present(&mut self.surface,self.h,g.dc,r,update,&g.image_regions.borrow(),&g.label_regions,self.dpi,frame);
                if frame.is_some() && g.presented {
                    if let Some(g)=&mut self.glass{g.hide();}
                }
                if first && g.presented && self.u.demo{diag(&self.path,"glass foreground ready");}
                if !g.presented{
                    let err=GetLastError();
                    self.surface_failed=true;
                    self.layer_mode(false,shelf_alpha(THEME_GLASS));
                    diag(&self.path,&format!("glass foreground fallback {err}"));
                    InvalidateRect(self.h,0,0);
                }
            }
            self.last_sig=sig;
            if let Some(start)=started{
                self.demo_frames.push((self.u.view,start.elapsed().as_micros()));
            }
        }
        self.force_paint=false;self.dirty_rect=None;
        EndPaint(self.h,ptr);
    }
    unsafe fn message(&mut self,msg:u32,a:H,b:H)->Option<H>{
        if msg==crate::emoji::READY{
            if self.showing && matches!(self.u.view,View::Emoji(_)){self.redraw_force();}
            else if self.showing && self.u.view==View::Main{
                Canvas::warm_emoji(self.h,self.dpi,self.prefs.scale,self.prefs.edge==2,self.u.width);
            }
            return Some(0)
        }
        if msg==crate::glass_frame::READY{
            if self.backdrop.receive() && self.showing{
                if self.u.demo{diag(&self.path,&format!("rust-glass shelf ready: style={} tint={}",self.prefs.glass_style,self.prefs.glass_amount));}
                self.redraw_force();
            }
            return Some(0)
        }
        if msg==crate::lens::READY{if crate::lens::receive() && self.showing{self.redraw_force();}return Some(0)}
        if msg==crate::reader::EVENT{
            if !crate::reader::sender(b){return Some(0)}
            let Some(i)=self.s.cards.iter().position(|c|Some(c.sig)==crate::reader::signature()) else{crate::reader::close();return Some(0)};
            match a{
                3=>{self.s.cards[i].pin=!self.s.cards[i].pin;self.s.collapsed=false;},
                4=>{
                    let range=crate::reader::selection();let c=&mut self.s.cards[i];
                    if range==c.mark && range.is_none(){self.toast(self.prefs.local("حدّد نصًا أولًا","Select text first"));return Some(0)}
                    c.mark=if range==c.mark{None}else{range};
                    if c.mark.is_some(){c.pin=true;self.s.collapsed=false;}
                }
                5=>{if !self.u.demo{let c=self.s.cards[i].clone();self.send(c,false);}return Some(0)}
                _=>return Some(0)
            }
            let c=&self.s.cards[i];crate::reader::sync(c.pin,c.mark.is_some());
            self.s.touch();self.changed();return Some(0)
        }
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
                                "glass.amount"=>p.glass_amount=v.clamp(0.,100.) as usize,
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
                                self.s.query=v.clone();self.u.scroll=0;self.u.scroll_target=0.;self.u.back=None;self.u.back_left=0.;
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
                                        let ok=self.s.cards.get(i).is_some_and(|c|c.is_textual()||c.parts.len()<=10);
                                        if ok&&self.s.selected!=vec![i]{self.s.selected=vec![i];self.redraw()}
                                    }else if !self.s.selected.contains(&i){
                                        self.toggle_select(i);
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
            crate::uia::TRANSFORM_MSG=>{
                if b as u64==crate::uia::generation(){
                    if let Some((mode,x,y))=crate::uia::take_transform(){
                        // Transform Move = shelf alignment along its
                        // dock; Resize = panel height percent. Both
                        // go through the same prefs the sliders edit.
                        let w=self.monitor.work;
                        if mode==0{
                            if self.prefs.edge==2{
                                let span=(w.2-w.0-(self.rect.2-self.rect.0)).max(1) as f64;
                                self.prefs.align_h=(((x-w.0 as f64)/span)*100.).round().clamp(0.,100.) as usize;
                            }else{
                                let span=(w.3-w.1-(self.rect.3-self.rect.1)).max(1) as f64;
                                self.prefs.align=(((y-w.1 as f64)/span)*100.).round().clamp(0.,100.) as usize;
                            }
                        }else{
                            let sh=(w.3-w.1).max(1) as f64;
                            self.prefs.height=((y/sh)*100.).round().clamp(30.,100.) as usize;
                        }
                        self.prefs_save();self.layout();self.redraw_force();
                    }
                }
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
            // Re-show / move: region + paint caches are stale; force
            // a full repaint instead of trusting paint_sig (gray rect).
            0x18=>if a!=0{self.pos_cache=None;self.beacon_cache=None;self.redraw_force()},
            0x47=>{self.force_paint=true;InvalidateRect(self.h,0,0);},
            // Per-monitor DPI change: adopt the new DPI, relayout and
            // repaint so text re-renders sharp instead of bitmap-scaled.
            0x2e0=>{
                let nd=(a&0xffff) as i32;
                if nd>=96&&nd!=self.dpi{self.dpi=nd;}
                self.pos_cache=None;self.beacon_cache=None;
                self.refresh_displays();self.layout();self.refresh_font();self.redraw_force();
            }
            0x21=>return Some(if self.u.editing{1}else{3}),
            0x133=>{let t=Canvas::palette_for(self.prefs.theme);SetTextColor(a,rgb(t[5]));SetBkColor(a,rgb(t[3]));SetDCBrushColor(a,rgb(t[3]));return Some(GetStockObject(18))}
            0x111 if b==self.edit && (a>>16)==0x300 && self.u.editing && self.u.note.is_none()=>{
                if self.u.emoji_edit{self.u.emoji_query=self.edit_text();}
                else{self.s.query=self.edit_text();self.u.back=None;self.u.back_left=0.;}
                self.u.scroll=0;
                let (w,h)=(self.u.width,self.u.height);self.redraw_rect(R(0,40,w,h));
            }
            0x113=>self.timer(a),
            REOPEN=>self.open(true),
            0x312=>if self.showing{self.hide()}else{self.open(true)},
            0x31d|RETRY=>self.schedule_capture(),
            0x200=>if self.beacon{self.open(false)}
                else if self.bar&&!self.showing{
                    if self.prefs.theme!=THEME_GLASS && self.swell<1.{self.swell=1.;self.position(0.);self.redraw();}
                }else{self.mouse_pt=pt;self.mouse_move(pt)},
            0x201=>{
                self.mouse_pt=pt;
                if self.beacon{self.open(false);return Some(0)}
                if self.bar&&!self.showing{self.open(true);return Some(0)}
                self.remember_target();self.press=Some((self.u.hit(pt),pt));self.u.pressed=self.press.map(|p|p.0);
                if self.prefs.motion&&self.prefs.theme==THEME_GLASS{self.u.press_start(pt);}
                if let Some(a)=self.u.pressed{self.redraw_action(a,a);}
                self.start_anim();SetCapture(self.h);
                if matches!(self.press,Some((Slide(_)|Pick(_,_),_))){
                    self.scroll_active=false;self.u.scroll_target=self.u.scroll as f64;
                }
                if let Some((Slide(k),_))=self.press{
                    self.u.drag_scale=Some(self.prefs.scale);
                    self.slide(k,pt.0)
                }
                self.track_active=true;self.ensure_frame();
            }
            0x202=>self.mouse_up(pt),
            0x215=>{self.u.drag_scale=None;self.press=None;self.u.drag=None;self.u.pressed=None;self.track_active=false;self.start_anim();self.redraw()}
            0x205=>{self.mouse_pt=pt;match self.u.hit(pt){
                Body(i)|Select(i)|Menu(i)|Copy(i)|Pin(i)|Preview(i)=>self.menu(i,None),
                Piece(i,j)=>self.menu(i,Some(j)),Setting(k)=>self.setting(k,true),
                _=>{self.close_menu();let mut pt=P::default();GetCursorPos(&mut pt);self.tray_menu(Some(pt))},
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
                if matches!(self.press,Some((Slide(_),_))){return Some(0)}
                let dy=self.wheel.delta(dy,Instant::now());
                if msg==0x20a && self.u.view==View::Main && self.press.is_none(){
                    // WM_MOUSEWHEEL uses screen coordinates, including negative monitors.
                    let here=P((x-self.rect.0)*96/self.dpi,(y-self.rect.1)*96/self.dpi);
                    if let Body(i)=self.u.hit(here){
                        if self.u.wheel_text(i,dy){
                            self.scroll_active=false;self.u.scroll_target=self.u.scroll as f64;
                            self.redraw_action(Body(i),Body(i));return Some(0)
                        }
                    }
                }
                let diff=if msg==0x20e{dy}else{-dy};
                let unit=match self.u.view{
                    View::Main if self.prefs.edge==2=>218.,
                    View::Settings(_) if self.prefs.edge==2=>200.,
                    _=>120.,
                };
                let pending=self.u.scroll_target-self.u.scroll as f64;
                if pending*(diff as f64)<0. || (!self.scroll_active && pending.abs()>0.5){
                    self.u.scroll_target=self.u.scroll as f64;
                }
                self.u.scroll_target=(self.u.scroll_target+diff as f64*unit/120.).clamp(0.,self.u.max as f64);
                if self.prefs.motion{
                    if !self.scroll_active{
                        (self.u.scroll,self.scroll_active)=wheel_step(self.u.scroll,self.u.scroll_target,0.012);
                        self.scroll_last=Some(Instant::now());
                    }
                    if self.scroll_active{self.ensure_frame();}
                }else{
                    self.scroll_active=false;self.u.scroll=self.u.scroll_target.round() as i32;
                }
                self.u.reset_read();self.u.hover=Idle;self.u.lift_card=None;self.u.back=None;self.u.back_left=0.;
                if !self.prefs.motion{self.probe_hit_pt=P(-9999,-9999);}
                let r=scroll_dirty_rect(self.u.view,self.prefs.edge,self.u.width,self.u.height);self.redraw_rect(r);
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
            crate::drop::DROP_ENTER|crate::drop::DROP_OVER=>{
                // External drag reached the edge bar / shelf: open so
                // there is somewhere to drop, and track the cursor
                // for the drop-zone / target-card highlight. Paused/
                // demo/editing shelves stay shut (drop guard below).
                if !self.u.demo && !self.prefs.pause && self.u.note.is_none(){
                    self.drop_hover=true;
                    let mut pt=P((a&0xffff) as i32,((a>>16)&0xffff) as i32);
                    if pt.0>=0x8000{pt.0-=0x10000;}if pt.1>=0x8000{pt.1-=0x10000;}
                    if ScreenToClient(self.h,&mut pt)!=0{
                        let pos=P(pt.0*96/self.dpi,pt.1*96/self.dpi);
                        if self.u.drop_at!=Some(pos){self.u.drop_at=Some(pos);self.redraw();}
                    }
                    if !self.showing{self.drop_opened=true;self.open(true);}
                }
            }
            crate::drop::DROP_LEAVE=>{
                self.drop_hover=false;self.u.drop_at=None;self.redraw();
                // Left without dropping: close only what the drag opened.
                if self.drop_opened{self.drop_opened=false;if self.showing{self.hide();}}
            }
            crate::drop::DROP_DATA=>{
                self.drop_hover=false;
                let cards=*Box::from_raw(a as *mut Vec<Card>);
                let was_opened=self.drop_opened;self.drop_opened=false;
                // Dropped onto a file/image card: stack onto it
                // (upstream drop zone), else insert as new cards.
                let mut pt=P((b&0xffff) as i32,((b>>16)&0xffff) as i32);
                if pt.0>=0x8000{pt.0-=0x10000;}if pt.1>=0x8000{pt.1-=0x10000;}
                let target=if ScreenToClient(self.h,&mut pt)!=0{
                    let pos=P(pt.0*96/self.dpi,pt.1*96/self.dpi);
                    match self.u.hit(pos){Body(i)|Select(i)|Preview(i)|Copy(i)|Pin(i)|Menu(i)|Piece(i,_)|FolderItem(i,_)=>Some(i),_=>None}
                }else{None};
                self.u.drop_at=None;
                if !self.u.demo && !self.prefs.pause && self.u.note.is_none() && self.press.is_none(){
                    let mut stacked=false;
                    if let Some(i)=target{
                        let room=10usize.saturating_sub(self.s.cards[i].parts.len());
                        let incoming:Vec<Part>=cards.iter().flat_map(|c|c.parts.clone()).collect();
                        let compatible=incoming.iter().all(|p|matches!(p,Part::Text(_)|Part::Html(_))==self.s.cards[i].is_textual());
                        if compatible && room>0 && !incoming.is_empty() && incoming.len()<=room{
                            self.s.cards[i].parts.extend(incoming);
                            self.s.cards[i].refresh_derived();
                            self.s.touch();stacked=true;
                        }
                    }
                    if stacked{self.changed();}
                    else{for card in cards{self.insert(card);}}
                    if !self.showing{self.open(true);}
                }else if was_opened && self.showing{self.hide();}
            }
            TRAY=>match b as u32{
                0x202=>if self.showing{self.hide()}else{self.open(true)},
                0x205=>{
                    // Position of the queued event, not the pointer after
                    // refreshing displays or processing a long paint.
                    extern "system"{fn GetMessagePos()->u32;}
                    let pt=xy(GetMessagePos() as H);self.tray_menu(Some(pt))
                },_=>{}
            }
            0x218=>{
                // WM_POWERBROADCAST: AC<->battery / saver toggles and
                // resume. Force a power-tier refresh and re-arm the
                // probe at once so unplugging lightens polling now,
                // not at the next tier change. On resume the clipboard
                // listener may have missed a change while asleep:
                // compare sequence numbers only (same check as POLL).
                self.power_at=None;self.power_tier_now();
                self.probe_ms=0;self.probe();
                if matches!(a,0x7|0x12) && !self.u.demo && !self.prefs.pause
                    && GetClipboardSequenceNumber()!=self.seen && GetClipboardOwner()!=self.h{
                    diag(&self.path,"resume seq changed");self.schedule_capture();
                }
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
unsafe extern "system" fn tray_proc(h:H,msg:u32,a:H,b:H)->H{
    let ret=APP.with(|cell|{
        let Ok(mut guard)=cell.try_borrow_mut() else{return None};
        guard.as_mut().and_then(|app|app.tray_message(msg,a,b))
    });
    ret.unwrap_or_else(||DefWindowProcW(h,msg,a,b))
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
    #[cfg(feature="portable")]
    if !demo {
        let data=home();
        let probe=data.join(format!(".write-{}",std::process::id()));
        if fs::create_dir_all(&data).and_then(|_|fs::OpenOptions::new()
            .create_new(true).write(true).open(&probe)).is_err(){
            MessageBoxW(0,w("Extract the portable app to a writable folder.\nفكّ ضغط النسخة المحمولة في مجلد يسمح بالكتابة.").as_ptr(),w("Copy Everything Portable").as_ptr(),0x10);
            return
        }
        let _=fs::remove_file(probe);
    }
    let mutex=CreateMutexW(0,0,w(if demo{"Local\\RustDrop.Sample"}else{"Local\\RustDrop.Shelf"}).as_ptr());
    if mutex==0{return}
    if GetLastError()==183{
        let other=FindWindowW(w(if demo{"CopyEverything.Demo"}else{EDGE_CLASS}).as_ptr(),std::ptr::null());
        if other!=0{PostMessageW(other,REOPEN,0,0);}
        CloseHandle(mutex);return
    }
    // Per-Monitor DPI V2 (-4); fall back to V1 (-3) on old Windows.
    // System-DPI-aware (old SetProcessDPIAware) bitmap-scaled the
    // window on other monitors — the pixelated font.
    if SetProcessDpiAwarenessContext(-4)==0{SetProcessDpiAwarenessContext(-3);}
    if OleInitialize(0)<0{return}
    let mut token=0;
    if GdiplusStartup(&mut token,&[1,0,0],0)!=0{return}
    let instance=GetModuleHandleW(0);
    let class=w(if demo{"CopyEverything.Demo"}else{EDGE_CLASS});
    let mut ico=LoadImageW(instance,1usize as W,1,32,32,0);
    if ico==0{ico=icon()}
    let wc=WC(0,wndproc,0,0,instance,ico,LoadCursorW(0,32512),0,std::ptr::null(),class.as_ptr());
    if RegisterClassW(&wc)==0{return}
    let h=CreateWindowExW(NOACT|0x88,class.as_ptr(),w(if demo{"Copy Everything · تجربة"}else{"Copy Everything"}).as_ptr(),
        POPUP|0x02000000,0,0,270,420,0,0,instance,0);
    if h==0{return}
    let mut app=App::new(h,ico,demo);
    app.start();
    APP.with(|cell|*cell.borrow_mut()=Some(app));
    InvalidateRect(h,0,0);
    let mut msg=Message::default();
    let ptr=&mut msg as *mut _ as H;
    while GetMessageW(ptr,0,0,0)>0{
        if crate::reader::owns(msg.hwnd){
            if msg.msg==0x100&&msg.wp==27{crate::reader::close();continue}
            TranslateMessage(ptr);DispatchMessageW(ptr);continue
        }
        if matches!(msg.msg,0x100|0x104) && APP.with(|c|c.borrow_mut().as_mut().is_some_and(|a|a.keyboard(msg.wp as u32))){continue}
        if matches!(msg.msg,0x101|0x105){APP.with(|c|{
            if let Some(a)=c.borrow_mut().as_mut(){
                if a.u.recording{
                    let m=key(18) as u32+2*key(17) as u32+4*key(16) as u32+8*(key(91)||key(92)) as u32;
                    if m!=a.u.recording_mods{a.u.recording_mods=m;a.redraw()}
                }
            }
        })}
        if demo && matches!(msg.msg,0x7b|0x300..=0x302){continue}
        TranslateMessage(ptr);DispatchMessageW(ptr);
    }
    if let Some(mut app)=APP.with(|c|c.borrow_mut().take()){
        ShowWindow(h,0);
        if let Some(g)=&mut app.glass{g.hide();}
        app.backdrop.clear();crate::lens::clear();crate::feedback::close();
        crate::reader::close();app.flush();
        if demo && std::env::args_os().any(|s|s=="--frame-times"){
            let report=app.demo_frames.iter().map(|(v,t)|format!("{v:?} {t}\n")).collect::<String>();
            let _=fs::write(app.path.join("frames-us.txt"),report);
        }
        if !demo{RemoveClipboardFormatListener(h);UnregisterHotKey(h,1);crate::drop::unregister(h,app.drop_target);}
        app.tray_destroy();app.tray(2);if let Some(g)=&mut app.glass{g.destroy();}DestroyWindow(h);DeleteObject(app.edit_font);
    }
    DestroyIcon(ico);io::clear_thumbnails();GdiplusShutdown(token);OleUninitialize();CloseHandle(mutex);
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn appearance_modes_and_top_settings_geometry(){
        assert_eq!(shelf_alpha(THEME_DARK),255);
        assert_eq!(shelf_alpha(THEME_LIGHT),255);
        assert!(shelf_alpha(THEME_GLASS)<180,"glass must show the blur");
        let m=Monitor{work:R(0,0,1920,1040),bounds:R(0,0,1920,1080),..Default::default()};
        let mut p=Prefs::default();p.edge=2;
        let r=geometry(&p,m,96,View::Settings(0));
        assert_eq!(r,geometry(&p,m,96,View::Main));assert_eq!(r.3-r.1,210);
        assert_eq!(r.2-r.0,1080);
    }
    #[test]
    fn top_emoji_matches_shelf_width(){
        let m=Monitor{work:R(-1920,0,0,1040),..Default::default()};
        let mut p=Prefs::default();p.edge=2;
        for dpi in [96,120,144,192]{
            let a=geometry(&p,m,dpi,View::Main);
            let b=geometry(&p,m,dpi,View::Emoji(2));
            assert_eq!((a.0,a.2),(b.0,b.2));
        }
    }
    #[test]
    fn preview_regions_match_image_and_keep_desktop_gaps_open(){
        #[link(name="user32")]extern "system"{fn GetWindowRgn(h:H,r:H)->i32;}
        #[link(name="gdi32")]extern "system"{fn PtInRegion(r:H,x:i32,y:i32)->i32;}
        unsafe{
            let h=CreateWindowExW(NOACT,w("STATIC").as_ptr(),w("").as_ptr(),POPUP,-30000,-30000,1080,600,0,0,GetModuleHandleW(0),0);
            assert_ne!(h,0);
            let mut token=0;assert_eq!(GdiplusStartup(&mut token,&[1,0,0],0),0);
            let mut test=App::new(h,0,true);
            test.prefs.edge=2;test.dpi=96;test.u.width=1080;test.u.height=600;
            test.rect=R(-30000,-30000,-28920,-29400);
            test.u.go(View::Preview(0));
            for anchor in [40,540,1040]{
                test.u.preview_anchor=Some(anchor);
                let f=crate::ui::top_image(&test.s,0,1080,600,96,Some(anchor)).unwrap();
                assert!(f.0>=12&&f.2<=1068&&f.1==222&&f.3<=600);
                test.position(1.);
                let r=CreateRectRgn(0,0,1,1);
                assert_ne!(GetWindowRgn(h,r),0);
                assert_ne!(PtInRegion(r,540,80),0);
                assert_eq!(PtInRegion(r,540,216),0);
                assert_eq!(PtInRegion(r,5,350),0);
                assert_ne!(PtInRegion(r,(f.0+f.2)/2,300),0);
                DeleteObject(r);
            }
            DestroyWindow(h);DeleteObject(test.edit_font);GdiplusShutdown(token);
        }
    }
    #[test]
    fn top_preview_keeps_shelf_bounds(){
        let m=Monitor{work:R(-1920,0,0,1040),bounds:R(-1920,0,0,1080),..Default::default()};
        let mut p=Prefs::default();p.edge=2;
        for align in [0,35,50,100]{
            p.align_h=align;
            for dpi in [96,120,144,192]{
                assert_eq!(geometry(&p,m,dpi,View::Main),geometry(&p,m,dpi,View::Preview(0)));
            }
        }
    }
    #[test]
    fn drag_to_next_card_stays_internal(){
        let at=P(130,150);
        assert!(!pull_out(0,at,P(86,410)));
        assert!(!pull_out(1,at,P(160,410)));
        assert!(!pull_out(2,at,P(385,127)));
        assert!(pull_out(0,at,P(220,155)));
        assert!(pull_out(1,at,P(40,149)));
        assert!(pull_out(2,at,P(135,222)));
    }
    #[test]
    fn tray_popup_anchors_beside_icon_and_clamps(){
        let work=R(0,0,1920,1040);
        // Bottom-right tray icon: popup above it, clamped in work area.
        let (r,above)=tray_popup_rect(R(1830,1048,1854,1072),work,340,420);
        assert!(above);
        // Beside the icon: menu right edge at the icon, not centred
        // on it and not pushed to the far side of the screen.
        assert_eq!(r.2,1854+8,"{r:?}");
        assert!(r.3<1048,"{r:?}");
        assert_eq!(r.2-r.0,340);assert_eq!(r.3-r.1,420);
        // Top taskbar: popup below the icon.
        let (r,above)=tray_popup_rect(R(1830,4,1854,28),R(0,40,1920,1080),248,420);
        assert!(!above);assert!(r.1>=36,"{r:?}");
        // Icon at far left edge clamps x.
        let (r,_)=tray_popup_rect(R(2,1048,26,1072),work,248,420);
        assert_eq!(r.0,8);
    }
    #[test]
    fn balloon_fields_fit_and_truncate(){
        let mut rest=[0u8;680];
        fill_balloon(&mut rest,&"T".repeat(200),&"B".repeat(600));
        let info:Vec<u16>=(0..256).map(|i|u16::from_le_bytes([rest[8+i*2],rest[9+i*2]])).collect();
        assert_eq!(info[254],b'B' as u16);assert_eq!(info[255],0);
        let title:Vec<u16>=(0..64).map(|i|u16::from_le_bytes([rest[524+i*2],rest[525+i*2]])).collect();
        assert_eq!(title[62],b'T' as u16);assert_eq!(title[63],0);
        assert_eq!(u32::from_le_bytes(rest[652..656].try_into().unwrap()),1);
    }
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
            let hot=zone(r,m.work,&p);
            assert!(contains(hot,cursor));assert!(!contains(hot,P(-960,300)));
        }
        // Strip length is 25% of the 1080 work height (270) at any
        // panel height, capped by the panel itself at zone=100.
        p.edge=1;
        for height in [35,50,80]{p.height=height;let r=geometry(&p,m,96,View::Main);
            let hot=zone(r,m.work,&p);assert_eq!(hot.3-hot.1,270,"height {height}");}
        p.height=35;p.zone=100;let r=geometry(&p,m,96,View::Main);
        assert_eq!(zone(r,m.work,&p).3-zone(r,m.work,&p).1,r.3-r.1);
    }
    #[test]
    fn closed_bar_is_curved_and_almost_hidden(){
        // Right edge bar 3px deep, 270 long: ends 1px, centre 3px.
        let pts=bar_path(R(267,0,270,270),1);
        let depth=|p:P|270-p.0;
        assert!(depth(pts[0])<=1&&depth(pts[56])<=1,"ends");
        assert_eq!(depth(pts[28]),3);
        // Indicator at progress 0 is exactly the bar thickness at
        // the centre (attached), and grows inward by progress 1.
        let r=R(0,0,52,112);
        let p0=indicator_path(r,0.,1,96,3,48);
        let p1=indicator_path(r,1.,1,96,3,48);
        assert_eq!(52-p0[28].0,3);
        assert_eq!(52-p1[28].0,48);
        assert!(52-p1[0].0<=4,"ends stay on the border");
    }
    #[test]
    fn beacon_curve_icon_and_recopy_reverse(){
        assert!(beacon_enter(0.).abs()<1e-9);
        assert!((beacon_enter(1.)-1.).abs()<1e-9);
        assert!(beacon_enter(0.8)>1.02); // overshoot
        for p in [0.1,0.35,0.72,0.95]{
            assert!((beacon_enter(beacon_enter_u(p))-p).abs()<0.01,"p={p}");
        }
        assert_eq!(beacon_icon(50,true),(0.5,0.));
        let (sc,al)=beacon_icon(390,true);assert!((sc-1.082).abs()<0.001&&al==1.);
        assert_eq!(beacon_icon(700,true),(1.,1.));
        let (sc,al)=beacon_icon(1340,true);assert!(sc<1.&&al<0.01);
        assert_eq!(beacon_icon(50,false),(1.,1.));
    }
    #[test]
    fn wheel_converges_at_high_and_low_frame_rates(){
        for hz in [30,60,120,240]{
            for delta in [-228,-1,1,120,228]{
                let mut y=300;
                for _ in 0..(hz/4){
                    let (next,active)=wheel_step(y,(300+delta) as f64,1./hz as f64);
                    assert_ne!(next,y);y=next;if !active{break}
                }
                assert_eq!(y,300+delta);
            }
        }
    }
    #[test]
    fn top_slider_geometry_matches_cards(){
        // Span comes from ui::top_slider_span (paint/drag shared);
        // side slider mapping is unchanged.
        let (sx,width)=top_slider_span(2,100,"groups.textSize",1080,false).unwrap();
        assert!(sx>=18&&width>=200);
        assert!(sx+width<=1080-18);
        for scale in 80..=125{assert_eq!(top_slider_span(2,scale,"groups.textSize",1080,false),Some((sx,width)));}
        // RTL mirrors the cell; vertical scroll never moves x.
        assert_eq!(top_slider_span(2,100,"groups.textSize",1080,true).unwrap().0,1080-sx-width);
        assert_eq!(side_slider_dx(216,27,false),0);
        assert_eq!(side_slider_dx(216,243,false),216);
        assert_eq!(side_slider_dx(216,27,true),216);
        assert_eq!(side_slider_dx(216,243,true),0);
    }
    #[test]
    fn scroll_dirty_covers_top_settings_titles(){
        // Top-dock settings: dirty top reaches the 46px header so
        // card titles repaint while cards slide sideways.
        assert_eq!(scroll_dirty_rect(View::Settings(0),2,1080,210),R(0,46,1080,210));
        assert_eq!(scroll_dirty_rect(View::Settings(0),0,292,590),R(0,85,292,590));
        assert_eq!(scroll_dirty_rect(View::Main,2,1080,320),R(0,50,1080,320));
        assert_eq!(scroll_dirty_rect(View::Preview(0),1,680,620),R(0,0,680,620));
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
    #[ignore="requires a composited desktop and shows a synthetic test pattern"]
    fn live_material_contrast(){
        #[link(name="gdi32")]
        extern "system" {fn GetPixel(dc:H,x:i32,y:i32)->u32;}
        #[link(name="user32")]
        extern "system" {fn PeekMessageW(msg:H,h:H,min:u32,max:u32,remove:u32)->i32;}
        unsafe {
            let pump=||{
                let mut msg=[0usize;12];
                for _ in 0..35{
                    while PeekMessageW(msg.as_mut_ptr() as H,0,0,0,1)!=0{DispatchMessageW(msg.as_ptr() as H);}
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            };
            let make=|x,style,ex| {
                let h=CreateWindowExW(NOACT|0x80|ex,w("STATIC").as_ptr(),w("").as_ptr(),POPUP|style,x,120,160,180,0,0,GetModuleHandleW(0),0);
                assert_ne!(h,0);SetWindowPos(h,-1,x,120,160,180,0x50);h
            };
            let dark=make(120,4,0);let white=make(280,6,0);
            let sample=||{
                pump();let dc=GetDC(0);
                let data=[198,276,284,362].map(|x|GetPixel(dc,x,210));
                ReleaseDC(0,dc);data
            };
            let base=sample();
            let (glass,log)=crate::glass::Glass::new(THEME_GLASS);
            let mut g=glass.expect(&log);
            g.show(R(132,132,428,288),THEME_GLASS,96);
            let material=sample();
            let h=make(132,0,0x80000);
            SetWindowPos(h,-1,132,132,296,156,0x50);
            let dc=GetDC(h);let mem=CreateCompatibleDC(dc);let bmp=CreateCompatibleBitmap(dc,296,156);
            let old=SelectObject(mem,bmp);
            let mut c=Canvas::new(mem,296,156,96);c.set_theme(THEME_GLASS);c.backdrop(296,156);
            let mut slot=None;
            assert!(crate::surface::Surface::present(&mut slot,h,c.dc,c.blit,c.blit,&[],&[],96,None));
            let front=sample();
            drop(c);SelectObject(mem,old);DeleteObject(bmp);DeleteDC(mem);ReleaseDC(h,dc);
            DestroyWindow(h);g.destroy();DestroyWindow(white);DestroyWindow(dark);
            println!("source={base:x?} material={material:x?} front={front:x?}");
            assert!(base[0]<0x999999 && base[3]==0xffffff);
            assert!((front[3]&255)>(front[0]&255)+50);
            drop(g);
            crate::glass::tests::backdrop_tracks_reversed_motion_and_dpi_changes();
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
            let bmp=CreateCompatibleBitmap(dc,1400,900);
            let old=SelectObject(mem,bmp);
            let mut app=App::new(h,0,true);
            // The fixture exercises both layouts regardless of the Windows account locale.
            app.prefs.lang_system=false;app.prefs.lang=0;
            app.showing=true;app.prefs.fullscreen=false;
            app.flash();
            assert!(!app.pending_beacon && !app.u.toast.is_empty());
            app.showing=false;app.u.toast.clear();app.u.toast_t=0.;
            app.anim_active=false;
            app.u.width=270;app.u.height=540;
            let paint=|a:&mut App|{
                let mut g=Canvas::new(mem,a.u.width,a.u.height,96);g.scale=a.prefs.scale;g.set_theme(a.prefs.theme);
                a.u.paint(&mut g,&a.prefs,&a.s);
            };
            for edge in [0,1]{
                let mut test=App::new(h,0,true);
                test.prefs.edge=edge;test.prefs.scale=125;test.prefs.lang=0;
                test.s.cards.insert(0,Card::new(vec![Part::Text("معاينة باللغة العربية لبطاقة نصية، جملة طويلة لتجربة التفاف النص وتكبير الخط".repeat(3))]));
                for i in [0,1]{
                    test.u.go(View::Preview(i));test.u.view_t=1.;test.u.width=680;test.u.height=540;
                    paint(&mut test);
                    let r=crate::ui::flyout(&test.s,i,680,540,&test.prefs,96);
                    assert_eq!(test.u.hit(P(r.0+120,270)),Body(i));
                    let button=test.u.hits.iter().find(|(b,a)|*a==Copy(i)&&b.0>=r.0&&b.2<=r.2).unwrap().0;
                    assert!((button.1..button.3).any(|y|(button.0..button.2).any(|x|GetPixel(mem,x,y)&255>130)));
                    if i==0{assert!((r.1+54..r.3-15).any(|y|(r.0+16..r.2-16).any(|x|GetPixel(mem,x,y)&255>130)))}
                }
            }
            let mut read=App::new(h,0,true);
            read.s.cards=vec![Card::new(vec![Part::Text("هٰذا نَصّ عَرَبِيّ مضبوط بالتشكيل، مع ١٢٣ وWindows. ".repeat(10))])];
            read.prefs.lang=0;read.prefs.motion=true;
            for (edge,width) in [(0,270),(1,270),(2,640),(2,1080)]{
                read.prefs.edge=edge;read.u.width=width;read.u.height=320;
                for scale in [80,100,125]{
                    read.prefs.scale=scale;
                    for id in [0,9,10]{
                        read.prefs.font_id=id;read.u.go(View::Main);read.u.hover=Body(0);read.u.view_t=1.;
                        paint(&mut read);
                        assert!(read.u.read_limit>0);
                        let edit=read.u.edit_rect(&read.prefs);
                        assert_eq!(read.u.hit(P((edit.0+edit.2)/2,24)),Search);
                        for j in 0..6{
                            let rect=read.u.hits.iter().find(|(_,a)|*a==Filter(j)).unwrap().0;
                            assert_eq!(read.u.hit(P((rect.0+rect.2)/2,(rect.1+rect.3)/2)),Filter(j));
                        }
                        for _ in 0..25{read.u.tick(0.05);}
                        assert!(read.u.read_y>0.);
                        read.u.reset_read();assert_eq!(read.u.read_y,0.);
                    }
                }
            }
            for lang in [0,1]{
                read.prefs.lang=lang;read.prefs.edge=2;read.prefs.sound=false;
                for scale in [80,100,125]{
                    read.u.go(View::Settings(2));read.u.view_t=1.;read.prefs.scale=scale;
                    read.u.width=1080;read.u.height=210+(scale as i32-100).max(0)*2;
                    let key="groups.textSize";
                    let (sx,width)=top_slider_span(2,scale,key,1080,read.prefs.rtl()).unwrap();
                    read.u.scroll=0;
                    paint(&mut read);
                    for i in 0..5{
                        let r=read.u.hits.iter().find(|(_,a)|*a==Pick(key,i)).unwrap().0;
                        assert_eq!(read.u.hit(P((r.0+r.2)/2,(r.1+r.3)/2)),Pick(key,i));
                    }
                    read.u.drag_scale=Some(scale);
                    let left=sx-read.u.scroll;
                    read.slide(key,left);let lo=read.prefs.scale;
                    read.slide(key,left+width);let hi=read.prefs.scale;
                    assert_eq!(lo.abs_diff(hi),45);
                    read.slide(key,left+width);assert_eq!(read.prefs.scale,hi);
                    read.u.drag_scale=None;
                }
            }
            if let Some(dir)=std::env::var_os("CA_GLASS_PREVIEW"){
                let mut preview=App::new(h,0,true);
                preview.prefs.theme=THEME_GLASS;
                preview.prefs.lang=0;
                preview.prefs.edge=0;
                preview.s.cards.insert(2,Card::new(vec![Part::File("Design Guide.pdf".into())]));
                preview.s.cards.insert(0,Card::new(vec![Part::Text("صباح الخير، هذه تجربة لعرض النص العربي مع الأرقام ١٢٣ داخل بطاقة زجاجية.".into())]));
                let glass_hwnd=CreateWindowExW(NOACT|0x80000,w("STATIC").as_ptr(),w("").as_ptr(),POPUP,0,0,360,700,0,0,GetModuleHandleW(0),0);
                assert_ne!(glass_hwnd,0);
                for (i,view) in [View::Main,View::Settings(2),View::Settings(0),View::Settings(1),View::Preview(0),View::Preview(1),View::Main,View::Preview(1),View::Main,View::Settings(2)].into_iter().enumerate(){
                    preview.u.go(view);preview.u.width=292;preview.u.height=590;preview.u.view_t=1.;
                    preview.prefs.scale=125;
                    let (w,h)=match i{
                        3=>{preview.prefs.edge=2;preview.u.width=900;preview.u.height=210;(1125,263)}
                        9=>{preview.prefs.edge=2;preview.u.width=1080;preview.u.height=210;preview.u.view_t=0.;(1350,263)}
                        7=>{preview.prefs.edge=2;preview.u.width=1080;preview.u.height=570;(1350,713)}
                        6|8=>{preview.prefs.edge=2;preview.u.width=1080;preview.u.height=210;if i==8{preview.s.query="NO_RESULTS_123".into();}(1350,263)}
                        4|5=>{preview.prefs.edge=0;preview.u.width=680;preview.u.height=540;(850,675)}
                        _=>(365,738),
                    };
                    let mut g=Canvas::new(mem,w,h,120);g.scale=125;
                    g.set_theme(THEME_GLASS);
                    preview.u.paint(&mut g,&preview.prefs,&preview.s);
                    let mut slot=None;
                    assert!(crate::surface::Surface::present(&mut slot,glass_hwnd,g.dc,g.blit,g.blit,&g.image_regions.borrow(),&g.label_regions,120,None));
                    let data=slot.as_ref().unwrap().sample();
                    let glass=data.iter().filter(|p|**p>>24<255).count();
                    println!("preview {i}: {glass} translucent pixels of {}",data.len());
                    assert!(glass>data.len()/10);
                    if i==7 {assert!(data[300*w as usize..].iter().filter(|p|**p>>24==255).count()>20000,"image missing below shelf");}
                    if i==3{assert!(data[..w as usize*54].iter().any(|p|*p&255>200),"top header missing");}
                    let bytes:Vec<u8>=data.iter().flat_map(|p|p.to_le_bytes()).collect();
                    std::fs::write(Path::new(&dir).join(format!("glass{i}.bgra")),bytes).unwrap();
                }
                DestroyWindow(glass_hwnd);
            }
            if std::env::var_os("CA_PREVIEW").is_some(){
                println!("faces {:?}",crate::fonts::available());
                for (i,view) in [View::Settings(1),View::Settings(0),View::Settings(2),View::Emoji(0),View::Main].into_iter().enumerate(){
                    app.u.go(view);app.u.width=292;app.u.height=590;paint(&mut app);
                    let mut data=Vec::new();
                    for y in 0..590{for x in 0..292{data.extend_from_slice(&GetPixel(mem,x,y).to_le_bytes()[..3])}}
                    std::fs::write(format!("../work/test{i}.rgb"),data).unwrap();
                }
                app.u.go(View::Main);app.u.width=270;app.u.height=540;
            }
            paint(&mut app);
            assert_eq!(app.u.hit(P(31,137)),Select(0));
            app.prefs.lang=1;paint(&mut app);
            assert_eq!(app.u.hit(P(239,137)),Select(0));
            app.prefs.lang=0;paint(&mut app);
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
            // Top-dock settings (wrapped landscape): each tab paints
            // at 1080 wide with every cell inside the panel (no
            // sideways clipping), all five indicator styles present,
            // and Glass mode paints the same layout.
            app.prefs.edge=2;
            for tab in 0..3{
                app.u.go(View::Settings(tab));app.u.width=1080;
                app.u.height=crate::ui::top_settings_height(tab,app.prefs.scale,1080);paint(&mut app);
                assert!(app.u.hits.iter().any(|(_,a)|*a==Tab(tab)),"tab {tab} header");
                assert!(app.u.hits.iter().any(|(_,a)|matches!(a,Setting(_)|Slide(_)|Pick(_,_))),"tab {tab} controls");
                assert!(app.u.hits.iter().all(|(r,_)|r.0>=0&&r.2<=1080),"tab {tab} no sideways clip");
            }
            app.u.go(View::Settings(2));app.u.width=1080;
            app.u.height=crate::ui::top_settings_height(2,app.prefs.scale,1080);paint(&mut app);
            let (left,_)=top_slider_span(2,app.prefs.scale,"groups.beaconStyle",1080,false).unwrap();
            app.u.scroll=(left-24).clamp(0,app.u.max);paint(&mut app);
            for i in 0..5{
                assert!(app.u.hits.iter().any(|(_,a)|*a==Pick("groups.beaconStyle",i)),"beacon style {i}");
            }
            app.prefs.theme=THEME_GLASS;
            app.u.go(View::Settings(2));app.u.width=1080;
            app.u.height=crate::ui::top_settings_height(2,app.prefs.scale,1080);paint(&mut app);
            assert!(app.u.hits.iter().any(|(_,a)|*a==Setting("theme")));
            app.prefs.theme=THEME_DARK;
            // Tray menu width is measured: a long Arabic label fits.
            let rows=vec![MenuRow::new(4,"تشغيل التحوييم فتح عند التمرير على الحافة".into(),"magnifyingGlass")];
            let tw=tray_menu_width(&rows,125,96,app.prefs.font_id);
            assert!((340..=440).contains(&tw),"tray width {tw}");
            app.u.go(View::Main);app.u.width=1050;app.u.height=320;paint(&mut app);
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
                assert_eq!(dim(p,20),270);
                let dib=io::dib(p).unwrap();
                let mut top_down=dib[..40].to_vec();
                top_down[8..12].copy_from_slice(&(-270i32).to_le_bytes());
                for row in dib[40..].chunks_exact(480*4).rev(){top_down.extend_from_slice(row);}
                let from_top=png(&top_down).unwrap();
                assert_eq!(io::dib(&from_top).unwrap(),dib);
                let pixel=|x:usize,y:usize|{
                    let offset=40+((269-y)*480+x)*4;
                    &dib[offset..offset+3]
                };
                assert_eq!(pixel(181,252),[0xfd,0x89,0x81]);
                assert_eq!(pixel(13,7),[0xea,0xf1,0xf6]);
                assert_eq!(io::dib(p),io::dib(&demo_image(n)));
                assert_ne!(p,&demo_image((n+1)%4));
            }
            GdiplusShutdown(token);
        }
    }
}

#[test]
fn paste_cooldown_matches_upstream(){
    let t=Instant::now();
    assert!(paste_allowed(None,t,600));
    assert!(!paste_allowed(Some(t),t,600));
    assert!(!paste_allowed(Some(t),t+std::time::Duration::from_millis(599),600));
    assert!(paste_allowed(Some(t),t+std::time::Duration::from_millis(600),600));
    assert!(!paste_allowed(Some(t),t+std::time::Duration::from_millis(179),180));
    assert!(paste_allowed(Some(t),t+std::time::Duration::from_millis(180),180));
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
    fn fullscreen_rect_is_exact_and_not_zoomed(){
        let b=R(0,0,1920,1080);
        assert!(fullscreen_rect(b,b,false));
        assert!(!fullscreen_rect(b,b,true)); // maximized != fullscreen
        assert!(!fullscreen_rect(R(0,0,1920,1040),b,false));
        assert!(!fullscreen_rect(R(-8,-8,1928,1088),b,false));
    }
    #[test]
    fn probe_interval_backs_off_when_still() {
        assert_eq!(probe_interval(0., 0., 0, 0), 16);
        assert_eq!(probe_interval(500., 0.5, 5000, 0), 16);
        assert_eq!(probe_interval(200., 0., 5000, 0), 60);
        assert_eq!(probe_interval(300., 0., 0, 0), 250);
        assert_eq!(probe_interval(300., 0., 2000, 0), 1000);
        assert_eq!(probe_interval(900., 0., 0, 0), 1000);
        assert_eq!(probe_interval(900., 0., 500, 0), 2000);
        assert_eq!(probe_interval(900., 0., 2000, 0), 4000);
    }
    #[test]
    fn probe_interval_stretches_on_battery_not_near_edge() {
        // Near edge / swelling: identical feel on every power tier.
        for p in 0..=2 {
            assert_eq!(probe_interval(0., 0., 0, p), 16);
            assert_eq!(probe_interval(96., 0., 9000, p), 16);
            assert_eq!(probe_interval(900., 0.5, 9000, p), 16);
        }
        // Approach band matches upstream's 100ms battery slow poll.
        assert_eq!(probe_interval(200., 0., 0, 1), 100);
        assert_eq!(probe_interval(200., 0., 0, 2), 150);
        assert_eq!(probe_interval(300., 0., 0, 1), 400);
        assert_eq!(probe_interval(300., 0., 0, 2), 600);
        assert_eq!(probe_interval(900., 0., 2000, 1), 6000);
        assert_eq!(probe_interval(900., 0., 2000, 2), 8000);
        // Monotonic: battery never polls faster than AC, saver never
        // faster than battery, at any distance/stillness.
        for dist in [0., 50., 120., 240., 300., 480., 900.] {
            for still in [0, 500, 2000, 9000] {
                let (a, b, c) = (probe_interval(dist, 0., still, 0),
                                 probe_interval(dist, 0., still, 1),
                                 probe_interval(dist, 0., still, 2));
                assert!(a <= b && b <= c, "dist={dist} still={still}");
            }
        }
        // Power tier decoding: saver wins, unknown AC = AC.
        assert_eq!(power_tier(1, 0), 0);
        assert_eq!(power_tier(255, 0), 0);
        assert_eq!(power_tier(0, 0), 1);
        assert_eq!(power_tier(0, 1), 2);
        assert_eq!(power_tier(1, 1), 2);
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


#[test]
fn accelerated_wheel_handles_small_ticks_reversals_and_pauses(){
    let mut wheel=Wheel::default();
    let start=Instant::now();
    let ms=|n|start+std::time::Duration::from_millis(n);
    assert_eq!(wheel.delta(-120,ms(0)), -120);
    assert!(wheel.delta(-120,ms(25)) < -120);
    assert_eq!(wheel.delta(120,ms(35)),120);
    assert_eq!(wheel.delta(120,ms(300)),120);
    assert_eq!(wheel.delta(12,ms(310)),12);
}
