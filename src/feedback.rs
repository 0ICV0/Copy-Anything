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
    area: R,
    saved: bool,
}
thread_local! {static ACTIVE:Cell<Option<Pulse>>=const{Cell::new(None)};}
const LIFE: u64 = 1760;
fn phase(ms: u64, motion: bool) -> (f64, u8) {
    if ms >= LIFE {
        return (0., 0);
    }
    if !motion {
        return (1., 255);
    }
    let p = if ms < 200 {
        1. - (1. - ms as f64 / 200.).powi(3)
    } else if ms < 1500 {
        1.
    } else {
        let t = (ms - 1500) as f64 / 260.;
        1. - t * t * (3. - 2. * t)
    };
    let alpha = if ms < 200 { 140. + 115. * p } else { 255. * p };
    (p, alpha.round() as u8)
}
fn bounds(r: R, edge: usize, dpi: i32, p: f64) -> R {
    let px = |n: i32| (n * dpi + 48) / 96;
    let size = px(68);
    let inset = px(12) + (p * px(18) as f64).round() as i32;
    let midx = (r.0 + r.2 - size) / 2;
    let midy = (r.1 + r.3 - size) / 2;
    let (x, y) = match edge {
        0 => (r.0 + inset, midy),
        1 => (r.2 - inset - size, midy),
        _ => (midx, r.1 + inset),
    };
    R(x, y, x + size, y + size)
}
pub fn draw(g: &mut Canvas, style: usize, saved: bool) {
    g.round_raw(R(0, 0, 68, 68), 0, 0x56565b);
    g.round_raw(R(1, 1, 67, 67), 19, 0x151518);
    let icon = R(10, 10, 56, 56);
    if style == 0 || (!saved && style == 1) {
        g.image(
            icon,
            include_bytes!("../assets/copy-anything-icon.png"),
            11,
            true,
        );
    } else {
        g.glyph(
            icon,
            ["clipboard", "check", "copy", "sparkle"][style.min(3)],
            31,
            0xffffff,
        )
    }
    g.round_raw(R(40, 40, 65, 65), 13, 0x151518);
    g.round_raw(
        R(43, 43, 62, 62),
        10,
        if saved { 0x68edb1 } else { 0xffbf60 },
    );
    if saved {
        g.glyph(R(45, 45, 60, 60), "check", 11, 0x0b251b)
    } else {
        g.label(R(43, 42, 62, 62), "!", 14, 700, 0x281500, 1)
    }
}
unsafe fn tick(b: Pulse, initial: bool) {
    let t = b.started.elapsed().as_millis() as u64;
    let (progress, alpha) = phase(t, b.motion);
    if t >= LIFE {
        KillTimer(b.h, 1);
        ShowWindow(b.h, 0);
        return;
    }
    let R(x, y, right, bottom) = bounds(b.area, b.edge, b.dpi, progress);
    SetLayeredWindowAttributes(b.h, 0, alpha, 2);
    SetWindowPos(b.h, -1, x, y, right - x, bottom - y, 0x50);
    if initial {
        InvalidateRect(b.h, 0, 0);
        UpdateWindow(b.h);
    }
    let interval = if !b.motion {
        LIFE - t
    } else if (200..1500).contains(&t) {
        1500 - t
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
                    draw(&mut c, p.style, p.saved);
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
) -> bool {
    let old = ACTIVE.get();
    let h = if let Some(p) = old {
        p.h
    } else {
        let instance = GetModuleHandleW(0);
        let name = w("CopyAnything.CopyFeedback");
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
            w("Copy Anything").as_ptr(),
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
        started: Instant::now(),
    };
    ACTIVE.set(Some(pulse));
    KillTimer(h, 1);
    let size = (68 * dpi + 48) / 96;
    let d = 40 * dpi / 96;
    let region = CreateRoundRectRgn(0, 0, size + 1, size + 1, d, d);
    if SetWindowRgn(h, region, 0) == 0 {
        DeleteObject(region);
    }
    tick(pulse, true);
    IsWindowVisible(h) != 0
}
pub unsafe fn close() {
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
            assert!(show(area, 0, 96, 0, true, true));
            let first = ACTIVE.get().unwrap();
            assert_ne!(GetForegroundWindow(), first.h);
            assert!(show(area, 2, 144, 1, false, false));
            let mut second = ACTIVE.get().unwrap();
            assert_eq!(first.h, second.h);
            assert!(!second.saved);
            let mut rect = R::default();
            assert_ne!(GetWindowRect(second.h, &mut rect), 0);
            assert_eq!(rect.2 - rect.0, 102);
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
            assert!((0.0..=1.0).contains(&p));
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
                    for p in [0., 0.5, 1.] {
                        let r = bounds(area, edge, dpi, p);
                        assert!(r.0 >= area.0 && r.1 >= area.1 && r.2 <= area.2 && r.3 <= area.3);
                    }
                }
            }
        }
    }
}
