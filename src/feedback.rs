//! A copy notification owns its own window, clock and paint cycle. It never
//! changes the shelf region, steals focus or intercepts mouse input.
use crate::{canvas::Canvas, native::*, win::*};
use std::{cell::Cell, time::Instant};
#[link(name = "user32")]
extern "system" {
    fn SetLayeredWindowAttributes(h: H, key: u32, alpha: u8, flags: u32) -> i32;
    fn UpdateWindow(h: H) -> i32;
}
#[derive(Clone, Copy)]
struct Pulse {
    h: H,
    started: Instant,
    edge: usize,
    dpi: i32,
    style: usize,
    motion: bool,
    lang_ar: bool,
    thickness: usize,
    area: R,
    saved: bool,
    theme: usize,
}
thread_local! {static ACTIVE:Cell<Option<Pulse>>=const{Cell::new(None)};}
const LIFE: u64 = 1449;
fn phase(ms: u64, motion: bool) -> (f64, u8) {
    if ms>=LIFE {return (0.,0)}
    if !motion {return (1.,255)}
    if ms<444 {return (crate::app::beacon_enter(ms as f64/444.),255)}
    let t=ms.saturating_sub(1160) as f64/289.;
    let v=1.-t*t*t*(10.+t*(6.*t-15.));
    (v,(v*255.).round() as u8)
}
/// Logical (depth, half-length) of the indicator tab per style:
/// icon styles are a compact tab; word styles need room for the
/// word, so side docks grow deeper and top dock grows wider.
pub fn tab_size(style:usize,edge:usize)->(i32,i32){
    match (style,edge){
        (3|4,2)=>(60,92),
        (3|4,_)=>(104,34),
        _=>(60,62),
    }
}
fn bounds(r:R,edge:usize,dpi:i32,style:usize)->R{
    let (depth,half_len)=tab_size(style,edge);
    let d=(depth*dpi+48)/96;
    let half=(half_len*dpi+48)/96;
    let (x,y)=((r.0+r.2)/2,(r.1+r.3)/2);
    match edge{
        0=>R(r.0,y-half,r.0+d,y+half),
        1=>R(r.2-d,y-half,r.2,y+half),
        _=>R(x-half,r.1,x+half,r.1+d)
    }
}
fn draw(g:&mut Canvas,b:Pulse,client:R){
    // The tab is the black edge border itself, grown inward: flat
    // black fill shaped by the region (see tick), white content.
    // No square card, no emoji, no check, no sparkle, no halo.
    let (w,h)=(client.2*96/b.dpi.max(1),client.3*96/b.dpi.max(1));
    // Tab follows the current style: glass translucent charcoal,
    // white in light, original black in dark. Never black in Glass.
    let (fill,ink0)=match b.theme{1=>(0xffffff,0x111111),2=>(0x141414,0xffffff),_=>(0x000000,0xffffff)};
    // Canvas must know the theme or label pal()/ground sampling
    // run as dark: in Glass the word got an opaque sampled ground.
    g.theme=b.theme;
    g.round_raw(R(0,0,w,h),0,fill);
    // Bright rim so the tab reads against any wallpaper (the old
    // borderless translucent tab was effectively invisible).
    g.border(R(0,0,w,h),18,if b.theme==1{0x99111111}else{0x99ffffff});
    let t=b.started.elapsed().as_millis();
    let (scale,alpha)=crate::app::beacon_icon(t,b.motion);
    if alpha<=0.01{return}
    let (depth,_)=tab_size(b.style,b.edge);
    // Content centre sits inside the grown tab, anchored to the
    // border it emerges from; the region reveals it as it grows.
    let (cx,cy)=match b.edge{0=>(depth/2,h/2),1=>(w-depth/2,h/2),_=>(w/2,depth/2)};
    let ink=if b.saved{ink0}else{0x8a8a8a};
    if b.style>=3{
        let bw=if b.edge==2{150}else{depth-10};
        let r=R(cx-bw/2,cy-18,cx+bw/2,cy+18);
        g.indicator(b.style,r,ink,b.lang_ar);
        if alpha<0.99{g.fade_rect(r,0,((1.-alpha)*255.) as u32,fill);}
    }else{
        let half=(22.*scale).round() as i32;
        let r=R(cx-half,cy-half,cx+half,cy+half);
        g.indicator(b.style,r,ink,b.lang_ar);
        if alpha<0.99{g.fade_rect(R(cx-22,cy-22,cx+22,cy+22),0,((1.-alpha)*255.) as u32,fill);}
    }
}
unsafe fn tick(b: Pulse, initial: bool) {
    let t = b.started.elapsed().as_millis() as u64;
    let (progress, alpha) = phase(if initial {t.max(16)}else{t}, b.motion);
    if t >= LIFE {
        KillTimer(b.h, 1);
        ShowWindow(b.h, 0);
        return;
    }
    let R(x, y, right, bottom) = bounds(b.area, b.edge, b.dpi, b.style);
    let pts=crate::app::indicator_path(R(x,y,right,bottom),progress,b.edge,b.dpi,b.thickness,tab_size(b.style,b.edge).0-4);
    let region=CreatePolygonRgn(pts.as_ptr(),pts.len() as i32,1);
    if region!=0 && SetWindowRgn(b.h,region,0)==0{DeleteObject(region);}
    SetLayeredWindowAttributes(b.h, 0, if b.theme==2{alpha.min(242)}else{alpha}, 2);
    SetWindowPos(b.h, -1, x, y, right - x, bottom - y, 0x50);
    if initial || b.motion {
        InvalidateRect(b.h, 0, 0);
        UpdateWindow(b.h);
    }
    let interval = if !b.motion {
        LIFE - t
    } else if (620..1160).contains(&t) {
        1160 - t
    } else {
        16
    };
    SetTimer(b.h, 1, interval.max(10) as u32, 0);
}
unsafe extern "system" fn proc(h: H, m: u32, a: H, b: H) -> H {
    match m {
        0x14 => return 1,
        0x84 => return -1,
        0x113 if a == 1 => {
            if let Some(p) = ACTIVE.get() {
                tick(p, false)
            }
            return 0;
        }
        15 => {
            let mut ps = [0isize; 12];
            let ptr = ps.as_mut_ptr() as H;
            let dc = BeginPaint(h, ptr);
            if let Some(p) = ACTIVE.get() {
                let mut r = R::default();
                GetClientRect(h, &mut r);
                if dc != 0 && r.2 > 0 && r.3 > 0 {
                    let mut c = Canvas::new(dc, r.2, r.3, p.dpi);
                    c.arabic=0;draw(&mut c,p,r);
                }
            }
            EndPaint(h, ptr);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, m, a, b)
}
pub unsafe fn show(
    area: R,
    edge: usize,
    dpi: i32,
    style: usize,
    motion: bool,
    saved: bool,
    lang_ar: bool,
    thickness: usize,
    theme: usize,
) -> bool {
    if style==0 && saved {
        close_tab();
        return crate::mark_logo::show(area,edge,dpi,style,motion,saved);
    }
    crate::mark_logo::close();
    let old = ACTIVE.get();
    let h = if let Some(p) = old {
        p.h
    } else {
        let instance = GetModuleHandleW(0);
        let name = w("CopyEverything.CopyFeedback");
        let wc = WC(
            0,
            proc,
            0,
            0,
            instance,
            0,
            0,
            0,
            std::ptr::null(),
            name.as_ptr(),
        );
        RegisterClassW(&wc);
        CreateWindowExW(
            0x080800a8,
            name.as_ptr(),
            w("Copy Everything").as_ptr(),
            0x80000000,
            0,
            0,
            1,
            1,
            0,
            0,
            instance,
            0,
        )
    };
    if h == 0 {
        return false;
    }
    let pulse = Pulse {
        h,
        area,
        edge,
        dpi,
        style,
        motion,
        saved,
        lang_ar,
        thickness,
        theme,
        started: Instant::now(),
    };
    ACTIVE.set(Some(pulse));
    KillTimer(h, 1);
    tick(pulse, true);
    IsWindowVisible(h) != 0
}
pub unsafe fn close() {
    crate::mark_logo::close();
    close_tab();
}
unsafe fn close_tab(){
    if let Some(b) = ACTIVE.take() {
        KillTimer(b.h, 1);
        DestroyWindow(b.h);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_feedback_restarts_and_disappears() {
        unsafe {
            let mut token = 0;
            assert_eq!(GdiplusStartup(&mut token, &[1, 0, 0], 0), 0);
            let area = R(-30000, -30000, -29000, -29000);
            assert!(show(area, 0, 96, 1, true, true, true, 3, 0));
            let first = ACTIVE.get().unwrap();
            assert_ne!(GetForegroundWindow(), first.h);
            assert!(show(area, 2, 144, 1, false, false, false, 3, 2));
            let mut second = ACTIVE.get().unwrap();
            assert_eq!(first.h, second.h);
            assert!(!second.saved);
            let mut rect = R::default();
            assert_ne!(GetWindowRect(second.h, &mut rect), 0);
            assert_eq!(rect.2 - rect.0, 186);
            second.started = Instant::now() - std::time::Duration::from_millis(LIFE + 1);
            tick(second, false);
            assert_eq!(IsWindowVisible(second.h), 0);
            close();
            GdiplusShutdown(token);
        }
    }
    #[test]
    fn smooth_and_bounded() {
        for ms in 0..LIFE {
            let p = phase(ms, true).0;
            assert!((0.0..=1.14).contains(&p));
            assert!((p - phase(ms + 1, true).0).abs() < 0.016);
        }
        assert_eq!(phase(500, true), (1., 255));
        assert_eq!(phase(0, false), (1., 255));
        assert_eq!(phase(LIFE, false).1, 0);
    }
    #[test]
    fn within_all_edges_and_dpi() {
        for area in [
            R(-1920, 0, 0, 1080),
            R(0, -1080, 1920, 0),
            R(0, 0, 1366, 768),
        ] {
            for edge in 0..3 {
                for dpi in [96, 120, 144, 192, 240] {
                    for style in 0..5 {
                        let r = bounds(area, edge, dpi, style);
                        assert!(r.0 >= area.0 && r.1 >= area.1 && r.2 <= area.2 && r.3 <= area.3);
                    }
                }
            }
        }
    }
}
