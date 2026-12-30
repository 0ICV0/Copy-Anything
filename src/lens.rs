use crate::win::*;
use rust_glass::{headless::Headless, rect, App, Color, Context, FrameInfo, Glass, Material};
use std::{
    cell::RefCell,
    sync::mpsc::{self, Receiver, SyncSender},
    time::Duration,
};

pub const READY: u32 = 0x8000 + 498;
const W: i32 = 276;
const HGT: i32 = 92;
type Job = (u64, Vec<u8>);
struct Frame {
    bytes: Vec<u8>,
    material: Material,
    id: Option<rust_glass::ImageId>,
}
impl App for Frame {
    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        let id = ctx.add_image(W as u32, HGT as u32, std::mem::take(&mut self.bytes));
        let screen = ctx.screen;
        let mut p = ctx.background();
        p.image(screen, 0., id, rect(0., 0., 1., 1.), Color::WHITE);
        p.glass(&Glass::new(screen.shrink(8.), 15., self.material).darkness(1.));
        self.id = Some(id);
    }
}
fn render(gpu: &mut Headless, bytes: Vec<u8>, material: Material) -> Vec<u8> {
    let mut frame = Frame {
        bytes,
        material,
        id: None,
    };
    gpu.step(&mut frame, 1. / 60., &[]);
    if let Some(id) = frame.id {
        gpu.ctx.remove_image(id);
    }
    gpu.pixels()
}
fn material() -> Material {
    Material::CLEAR
        .lerp(&Material::REGULAR, 0.38)
        .tinted(Color::rgba(0.04, 0.04, 0.04, 0.42))
}
struct Worker {
    tx: SyncSender<Job>,
    rx: Receiver<Job>,
}
const BYTES: usize = (W * HGT * 4) as usize;
use std::io::{Read, Write};
// Only our own anonymous stdin/stdout pipes carry pixels. No filesystem,
// network, screen capture or clipboard APIs in the renderer.
pub fn run_renderer() -> std::io::Result<()> {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut bytes = vec![0; BYTES];
    input.read_exact(&mut bytes)?;
    let mut gpu = Headless::new(W as u32, HGT as u32, 2.).map_err(std::io::Error::other)?;
    gpu.set_full_redraw(true);
    loop {
        let frame = render(&mut gpu, bytes, material());
        output.write_all(&frame)?;
        output.flush()?;
        bytes = vec![0; BYTES];
        if input.read_exact(&mut bytes).is_err() {
            return Ok(());
        }
    }
}
#[cfg(not(test))]
struct Renderer(std::process::Child);
#[cfg(not(test))]
impl Renderer {
    fn new() -> Option<Self> {
        use std::{
            os::windows::process::CommandExt,
            process::{Command, Stdio},
        };
        let child = Command::new(std::env::current_exe().ok()?)
            .arg("--lens-worker")
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        Some(Self(child))
    }
    fn frame(&mut self, bytes: Vec<u8>) -> Option<Vec<u8>> {
        if bytes.len() != BYTES {
            return None;
        }
        self.0.stdin.as_mut()?.write_all(&bytes).ok()?;
        let mut frame = vec![0; BYTES];
        self.0.stdout.as_mut()?.read_exact(&mut frame).ok()?;
        Some(frame)
    }
}
#[cfg(not(test))]
impl Drop for Renderer {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}
#[cfg(test)]
struct Renderer(Headless);
#[cfg(test)]
impl Renderer {
    fn new() -> Option<Self> {
        Some(Self(Headless::new(W as u32, HGT as u32, 2.).ok()?))
    }
    fn frame(&mut self, bytes: Vec<u8>) -> Option<Vec<u8>> {
        self.0.set_full_redraw(true);
        Some(render(&mut self.0, bytes, material()))
    }
}
fn worker(hwnd: H) -> Option<Worker> {
    let (tx, input) = mpsc::sync_channel::<Job>(1);
    let (output, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("GlassLens".into())
        .spawn(move || {
            let Ok(mut job) = input.recv() else { return };
            let mut gpu = Renderer::new();
            loop {
                let (key, source) = job;
                let frame = gpu
                    .as_mut()
                    .and_then(|g| g.frame(source))
                    .unwrap_or_default();
                let failed = frame.is_empty();
                if output.send((key, frame)).is_err() {
                    return;
                }
                unsafe {
                    PostMessageW(hwnd, READY, 0, 0);
                }
                if failed {
                    return;
                }
                match input.recv_timeout(Duration::from_millis(1500)) {
                    Ok(next) => job = next,
                    Err(_) => return,
                }
            }
        })
        .ok()?;
    Some(Worker { tx, rx })
}
#[derive(Default)]
struct State {
    hwnd: H,
    worker: Option<Worker>,
    pending: bool,
    disabled: bool,
    delivered: bool,
    cache: std::collections::VecDeque<Job>,
}
thread_local! {static STATE:RefCell<State>=RefCell::new(State::default());}
pub fn bind(hwnd: H) {
    STATE.with(|s| {
        *s.borrow_mut() = State {
            hwnd,
            ..Default::default()
        }
    });
}
pub fn take_delivery() -> bool {
    STATE.with(|s| std::mem::take(&mut s.borrow_mut().delivered))
}
pub fn clear() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.worker = None;
        s.pending = false;
        s.cache.clear();
    });
}
pub fn receive() -> bool {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(w) = s.worker.as_ref() else {
            return false;
        };
        let Ok(result) = w.rx.try_recv() else {
            return false;
        };
        s.pending = false;
        if result.1.is_empty() {
            s.disabled = true;
            return false;
        }
        s.cache.push_front(result);
        s.cache.truncate(4);
        true
    })
}
// Only read the application's offscreen bitmap. Never sample a desktop DC.
pub unsafe fn lens(dc: H, r: R) -> bool {
    STATE.with(|state| {
        let mut s = state.borrow_mut();
        if s.hwnd == 0 || s.disabled || s.pending {
            return false;
        }
        let Some(mut tile) = crate::surface::Surface::tile(dc, W, HGT) else {
            return false;
        };
        if !tile.capture_card(dc, r) {
            return false;
        }
        let bytes = tile.rgba();
        use std::hash::{DefaultHasher, Hasher};
        let mut hash = DefaultHasher::new();
        hash.write(bytes);
        let key = hash.finish();
        if let Some((_, frame)) = s.cache.iter().find(|(k, _)| *k == key) {
            let ok = tile.draw_lens(frame, dc, r);
            s.delivered |= ok;
            return ok;
        }
        let job = (key, bytes.to_vec());
        let job = if let Some(w) = s.worker.as_ref() {
            match w.tx.try_send(job) {
                Ok(()) => {
                    s.pending = true;
                    return false;
                }
                Err(e) => match e {
                    mpsc::TrySendError::Disconnected(j) => j,
                    _ => return false,
                },
            }
        } else {
            job
        };
        s.worker = worker(s.hwnd);
        s.pending = s
            .worker
            .as_ref()
            .is_some_and(|w| w.tx.try_send(job).is_ok());
        false
    })
}
#[test]
#[ignore = "requires a GPU; uses only generated stripes"]
fn physical_refraction() {
    let mut gpu = Headless::new(W as u32, HGT as u32, 2.).unwrap();
    println!("{}", gpu.describe());
    gpu.set_full_redraw(true);
    let stripes = |phase: i32| {
        (0..W * HGT)
            .flat_map(|i| {
                let c = if ((i % W + phase) / 12) % 2 == 0 {
                    240
                } else {
                    14
                };
                [c, 70, 255 - c, 255]
            })
            .collect::<Vec<u8>>()
    };
    let mat = material();
    let a = render(&mut gpu, stripes(0), mat);
    let b = render(&mut gpu, stripes(12), mat);
    let mut flat = mat;
    flat.refraction = 0.;
    flat.outer_refraction = 0.;
    let c = render(&mut gpu, stripes(0), flat);
    let delta = |other: &Vec<u8>| {
        (19..73)
            .flat_map(|y| (36..240).map(move |x| 4 * (y * W as usize + x)))
            .filter(|&i| a[i].abs_diff(other[i]) > 5)
            .count()
    };
    println!("scene={} refraction={}", delta(&b), delta(&c));
    assert!(delta(&b) > 1000 && delta(&c) > 300);
}

#[test]
#[ignore = "requires a GPU; only reads a synthetic offscreen bitmap"]
fn delivery_to_card() {
    unsafe {
        use crate::native::SetDCBrushColor;
        let h = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            w("").as_ptr(),
            0x80000000,
            -30000,
            -30000,
            360,
            130,
            0,
            0,
            GetModuleHandleW(0),
            0,
        );
        assert_ne!(h, 0);
        let dc = GetDC(h);
        let mem = CreateCompatibleDC(dc);
        let bmp = CreateCompatibleBitmap(dc, 360, 130);
        let old = SelectObject(mem, bmp);
        for i in 0..30 {
            SetDCBrushColor(mem, if i % 2 == 0 { 0x33aaee } else { 0x772211 });
            FillRect(mem, &R(i * 12, 0, i * 12 + 12, 130), GetStockObject(18));
        }
        bind(h);
        let r = R(50, 32, 294, 92);
        let t = std::time::Instant::now();
        assert!(!lens(mem, r));
        println!("first request queued in {:?}", t.elapsed());
        while !receive() {
            assert!(t.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(lens(mem, r));
        println!("delivered in {:?}", t.elapsed());
        clear();
        SelectObject(mem, old);
        DeleteObject(bmp);
        DeleteDC(mem);
        ReleaseDC(h, dc);
        crate::native::DestroyWindow(h);
    }
}
