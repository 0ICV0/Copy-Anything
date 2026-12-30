//! One optical pass per change, never per animation tick. Only the coarse
//! colour field behind the closed shelf is sampled. No clipboard or disk I/O.
use crate::{surface::Surface, win::*};
use rust_glass::{headless::Headless, rect, vec2, App, Color, Context, FrameInfo, Glass, Material};
use std::{
    sync::{mpsc, Arc},
    time::Duration,
};

pub const READY: u32 = 0x8000 + 499;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    size: P,
    dpi: i32,
    style: usize,
    tint: usize,
    contact: Option<(R, P, bool)>,
    panes: Option<(R, R)>,
    buttons: [R; 6],
}

struct Scene {
    key: Key,
    field: Arc<Field>,
    uploaded: Option<rust_glass::ImageId>,
}

pub struct Field {
    pub size: P,
    pub rgba: Vec<u8>,
}

impl Field {
    // A temporary opaque, low-resolution backdrop prevents the desktop or
    // a black companion window from showing during GPU startup and resize.
    fn preview(&self, P(w,h):P) -> Vec<u32> {
        let P(cols,rows)=self.size;
        let mut out=Vec::with_capacity((w*h) as usize);
        let axis=|i:i32,n:i32,count:i32|{
            let f=((i as i64*2+1)*count as i64*128/n as i64-128).max(0) as i32;
            let a=f/256;
            (a,(a+1).min(count-1),(f%256) as u32)
        };
        let blend=|a:u32,b:u32,t:u32| {
            let pair=|mask| ((a&mask)*(256-t)+(b&mask)*t)>>8 & mask;
            pair(0xff00ffu32)|pair(0xff00u32)
        };
        let colors:Vec<u32>=self.rgba.chunks_exact(4).map(|p|{
            let rgb=u32::from_le_bytes([p[2],p[1],p[0],0]);
            blend(rgb,0x424550,65)
        }).collect();
        let xs:Vec<_>=(0..w).map(|x|axis(x,w,cols)).collect();
        let mut line=vec![0;cols as usize];
        for y in 0..h {
            let (a,b,t)=axis(y,h,rows);
            for x in 0..cols {
                line[x as usize]=blend(colors[(a*cols+x) as usize],colors[(b*cols+x) as usize],t);
            }
            for &(a,b,t) in &xs {
                out.push(0xff000000|blend(line[a as usize],line[b as usize],t));
            }
        }
        out
    }
}

#[test]
fn pending_frame_is_opaque_and_interpolated(){
    let field=Field{size:P(2,1),rgba:vec![255,0,0,255,0,0,255,255]};
    let preview=field.preview(P(9,3));
    assert_eq!(preview.len(),27);
    assert!(preview.iter().all(|p|p>>24==255));
    assert!((preview[4]&255)>80 && (preview[4]>>16&255)>80);
    assert!((preview[0]>>16&255)>180 && (preview[8]&255)>180);
}

impl App for Scene {
    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        let P(w, h) = self.field.size;
        let id = ctx.add_image(w as u32, h as u32, self.field.rgba.clone());
        self.uploaded = Some(id);
        let screen = ctx.screen;
        let control = self.key.contact.and_then(|(r, P(x, y), down)| {
            if r.2 - r.0 < 8 || r.3 - r.1 < 8 || r.3 - r.1 > 68 {
                return None;
            }
            let pos = vec2(x as f32, y as f32);
            let bounds = rect(
                r.0 as f32,
                r.1 as f32,
                (r.2 - r.0) as f32,
                (r.3 - r.1) as f32,
            );
            let response = rust_glass::Response {
                id: rust_glass::Id::new((r.0, r.1, r.2, r.3)),
                rect: bounds,
                pointer: Some(pos),
                hovered: true,
                held: down,
                pressed: down,
                released: false,
                clicked: false,
                double_clicked: false,
                secondary_clicked: false,
                focused: false,
                changed: false,
                delta: vec2(0., 0.),
            };
            ctx.input.press_origin = pos;
            let effect = rust_glass::widgets::press::PressEffect::update(ctx, &response, 1.);
            let mut button = Glass::new(effect.rect, 14., Material::CLEAR).darkness(1.);
            effect.apply(&mut button);
            Some(button)
        });
        let mut p = ctx.background();
        p.image(screen, 0., id, rect(0., 0., 1., 1.), Color::WHITE);
        let preset = match self.key.style {
            0 => Material::REGULAR,
            1 => Material::CLEAR,
            _ => Material::THICK,
        };
        // CLEAR lights all four edges. Use its rim on vertical docks too.
        let material = Material {
            edge_sides: Material::CLEAR.edge_sides,
            rim: Material::CLEAR.rim,
            dark_edge: Material::CLEAR.dark_edge,
            rim_width: 1.45,
            rim_base: 0.68,
            ..preset
        };
        // Keep each pane's rim on its actual window region. They share one
        // background at screen scale, so opening a preview cannot stretch it.
        let make = |bounds, radius| Glass::new(bounds, radius, material).darkness(1.);
        if let Some((shelf, fly)) = self.key.panes {
            let bounds =
                |R(x, y, b, h): R| rect(x as f32, y as f32, (b - x) as f32, (h - y) as f32);
            p.glass(&make(bounds(shelf), 24.));
            p.glass(&make(bounds(fly), 18.));
        } else {
            p.glass(&make(screen, 24.));
        }
        if let Some(button) = control {
            p.glass(&button);
        }
        // Fixed controls stay in the GPU frame while the list scrolls.
        // Win32 supplies the accessible hit targets, Arabic text and icons.
        use rust_glass::{Id, Order, Ui, widgets::button::Button};
        let layer = ctx.layer(Id::new("shelf-controls"), Order::Bar);
        let height = ctx.theme.control_height;
        for (index, &R(x,y,b,h)) in self.key.buttons.iter().enumerate() {
            if b<=x || h<=y { continue; }
            let width = (b-x) as f32;
            ctx.theme.control_height = (h-y) as f32;
            let area = rect(x as f32,y as f32,width,ctx.theme.control_height);
            let mut ui = Ui::new(ctx,layer,Id::new(("shelf-control",index)),area);
            ui.surface = rust_glass::Surface::Glass { dark: 1. };
            ui.add(Button::new("").width(width));
        }
        ctx.theme.control_height = height;
    }
}

fn draw(gpu: &mut Headless, mut scene: Scene) -> Vec<u32> {
    gpu.ctx.theme.dark = true;
    gpu.ctx.theme.glass_tint = scene.key.tint as f32 / 100.;
    gpu.step(&mut scene, 1. / 60., &[]);
    if let Some(id) = scene.uploaded {
        gpu.ctx.remove_image(id);
    }
    gpu.pixels()
        .chunks_exact(4)
        .map(|p| u32::from_le_bytes([p[2], p[1], p[0], 255]))
        .collect()
}

struct Worker {
    send: mpsc::SyncSender<Scene>,
    recv: mpsc::Receiver<(std::sync::Weak<Field>, Key, Vec<u32>)>,
}

fn start(hwnd: H) -> Option<Worker> {
    let (send, input) = mpsc::sync_channel::<Scene>(1);
    let (out, recv) = mpsc::channel();
    std::thread::Builder::new()
        .name("ShelfGlass".into())
        .spawn(move || {
            let mut host = None;
            while let Ok(scene) = input.recv_timeout(Duration::from_secs(12)) {
                let source = Arc::downgrade(&scene.field);
                let key = scene.key;
                let P(w, h) = key.size;
                let dims = (key.size, key.dpi);
                let pixels = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if !matches!(host,Some((d,_)) if d==dims) {
                        drop(host.take());
                        let mut gpu =
                            Headless::new(w as u32, h as u32, key.dpi as f32 / 96.).ok()?;
                        gpu.set_full_redraw(true);
                        host = Some((dims, gpu));
                    }
                    Some(draw(&mut host.as_mut()?.1, scene))
                }))
                .ok()
                .flatten()
                .unwrap_or_default();
                let failed = pixels.is_empty();
                if out.send((source, key, pixels)).is_err() {
                    break;
                }
                unsafe {
                    PostMessageW(hwnd, READY, 0, 0);
                }
                if failed {
                    break;
                }
            }
        })
        .ok()?;
    Some(Worker { send, recv })
}

#[derive(Default)]
pub struct Backdrop {
    field: Option<Arc<Field>>,
    dock: Option<(R, usize)>,
    snapshot: Option<(R, Field)>,
    worker: Option<Worker>,
    pending: bool,
    disabled: bool,
    current: Option<(Key, Vec<u32>)>,
    previous: Option<(R, Key, Vec<u32>)>,
    wanted: Option<Key>,
    preview: Option<(P,Vec<u32>)>,
}

impl Backdrop {
    pub fn covers(&self, area: R, edge: usize) -> bool {
        self.dock == Some((area, edge))
    }
    pub fn ready(&self, size: P) -> bool {
        self.current.as_ref().is_some_and(|(k, _)| k.size == size)
    }
    pub fn select_area(&mut self, area: R, edge: usize) -> bool {
        let Some((bounds, field)) = self.snapshot.as_ref() else { return false };
        if self.dock.is_some_and(|(_, previous)| previous != edge)
            || area.0 >= area.2 || area.1 >= area.3
            || area.0 < bounds.0 || area.1 < bounds.1 || area.2 > bounds.2 || area.3 > bounds.3 {
            return false;
        }
        let P(w, h) = field.size;
        let left = (area.0 - bounds.0) * w / (bounds.2 - bounds.0);
        let top = (area.1 - bounds.1) * h / (bounds.3 - bounds.1);
        let right = (((area.2 - bounds.0) * w + bounds.2 - bounds.0 - 1) / (bounds.2 - bounds.0)).min(w);
        let bottom = (((area.3 - bounds.1) * h + bounds.3 - bounds.1 - 1) / (bounds.3 - bounds.1)).min(h);
        let mut rgba = Vec::with_capacity(((right-left)*(bottom-top)*4) as usize);
        for y in top..bottom {
            rgba.extend_from_slice(&field.rgba[((y*w+left)*4) as usize..((y*w+right)*4) as usize]);
        }
        self.field = Some(Arc::new(Field {size: P(right-left,bottom-top), rgba}));
        let restore = self.previous.take().filter(|(r,_,_)| *r == area);
        if let (Some((old,_)),Some((key,frame)))=(self.dock,self.current.take()){
            if key.contact.is_none() && frame.len()<=1_572_864 {
                self.previous=Some((old,key,frame));
            }
        }
        self.current=restore.map(|(_,key,frame)|(key,frame));
        self.wanted=None;
        self.preview=None;
        self.dock = Some((area, edge));
        true
    }
    pub unsafe fn open(&mut self, bounds: R, area: R, dpi: i32, edge: usize) {
        // Called before the window or its DWM companion is revealed.
        self.clear();
        self.snapshot = Some((bounds, Surface::colours(bounds, dpi).unwrap_or_else(|| {
            Field {
                size: P(1, 1),
                rgba: vec![48, 53, 62, 255],
            }
        })));
        self.select_area(area, edge);
    }
    pub fn clear(&mut self) {
        self.preview = None;
        self.previous = None;
        self.wanted = None;
        self.snapshot = None;
        self.field = None;
        self.dock = None;
        self.current = None;
        // The worker drops its GPU host after twelve idle seconds. It holds
        // no strong reference to a completed scene between requests.
    }
    pub fn receive(&mut self) -> bool {
        let Some((source, key, frame)) = self.worker.as_ref().and_then(|w| w.recv.try_recv().ok())
        else {
            return false;
        };
        self.pending = false;
        // An old job can finish after a hide and immediate reopen. Request
        // the latest field on repaint but never install the stale result.
        if source.upgrade().is_none() {
            return self.field.is_some();
        }
        if frame.len() != (key.size.0 * key.size.1) as usize {
            self.disabled = true;
            self.worker = None;
            return false;
        }
        if self.wanted.is_some_and(|wanted|wanted!=key) && self.current.is_some(){
            return true;
        }
        self.preview=None;
        self.current = Some((key, frame));
        true
    }
    pub fn frame(
        &mut self,
        hwnd: H,
        size: P,
        dpi: i32,
        style: usize,
        tint: usize,
        contact: Option<(R, P, bool)>,
        panes: Option<(R, R)>,
        buttons: [R; 6],
    ) -> Option<&[u32]> {
        if self.disabled
            || size.0 <= 0
            || size.1 <= 0
            || size.0 > 8192
            || size.1 > 8192
            || size.0 as i64 * size.1 as i64 > 4_194_304
        {
            return None;
        }
        let field = self.field.as_ref()?;
        let key = Key {
            size,
            dpi,
            style,
            tint,
            contact,
            panes,
            buttons,
        };
        self.wanted=Some(key);
        // At most one outstanding job. READY invalidates the shelf so a
        // drag coalesces into the latest requested value while the GPU works.
        if !self.pending && self.current.as_ref().is_none_or(|v| v.0 != key) {
            let job = || Scene {
                key,
                field: field.clone(),
                uploaded: None,
            };
            if !self
                .worker
                .as_ref()
                .is_some_and(|w| w.send.try_send(job()).is_ok())
            {
                self.worker = start(hwnd);
                self.worker.as_ref()?.send.try_send(job()).ok()?;
            }
            self.pending = true;
        }
        if let Some((_,pixels))=self.current.as_ref().filter(|(k,_)|k.size==size && k.dpi==dpi && k.buttons==buttons && k.panes==panes){
            return Some(pixels);
        }
        if self.preview.as_ref().is_none_or(|(s,_)|*s!=size){
            self.preview=Some((size,field.preview(size)));
        }
        self.preview.as_ref().map(|(_,pixels)|pixels.as_slice())
    }
}

#[test]
#[ignore = "requires GPU; synthetic colour field only"]
fn shelf_materials_and_tint_are_distinct() {
    let mut gpu = Headless::new(360, 180, 1.).unwrap();
    gpu.set_full_redraw(true);
    let field = Arc::new(Field {
        size: P(36, 18),
        rgba: (0..648)
            .flat_map(|i| {
                if (i % 36 / 5 + i / 108) % 2 == 0 {
                    [240, 120, 40, 255]
                } else {
                    [24, 68, 232, 255]
                }
            })
            .collect(),
    });
    let mut frame = |style, tint| {
        draw(
            &mut gpu,
            Scene {
                key: Key {
                    size: P(360, 180),
                    dpi: 96,
                    style,
                    tint,
                    contact: None,
                    panes: None,
                    buttons: Default::default(),
                },
                field: field.clone(),
                uploaded: None,
            },
        )
    };
    let a = frame(0, 35);
    let b = frame(1, 35);
    let c = frame(2, 35);
    let diff = |a: &[u32], b: &[u32]| {
        a.iter()
            .zip(b)
            .filter(|(x, y)| (*x & 255).abs_diff(*y & 255) > 5)
            .count()
    };
    assert!(diff(&a, &b) > 5000 && diff(&a, &c) > 5000 && diff(&b, &c) > 5000);
    for i in 0..3 {
        assert!(diff(&frame(i, 0), &frame(i, 100)) > 5000);
    }
    let key = Key {
        size: P(360, 180),
        dpi: 96,
        style: 0,
        tint: 35,
        panes: None,
        buttons: Default::default(),
        contact: Some((R(100, 60, 200, 100), P(146, 80), true)),
    };
    let mut resting = Key { contact: None, ..key };
    resting.buttons[0]=R(100,60,200,100);
    let button = draw(&mut gpu, Scene{key:resting,field:field.clone(),uploaded:None});
    assert!(diff(&a,&button)>1000);
    let held = draw(
        &mut gpu,
        Scene {
            key,
            field: field.clone(),
            uploaded: None,
        },
    );
    assert!(
        diff(&a, &held) > 200,
        "press should change the glass surface"
    );
}

#[test]
#[ignore = "requires GPU; low-contrast synthetic side shelf"]
fn vertical_rims_stand_out_on_a_pale_desktop() {
    let mut gpu = Headless::new(270, 432, 1.).unwrap();
    gpu.set_full_redraw(true);
    let level = 122
        + (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos()
            % 14) as u8;
    let frame = draw(
        &mut gpu,
        Scene {
            key: Key {
                size: P(270, 432),
                dpi: 96,
                style: 2,
                tint: 35,
                contact: None,
                panes: None,
                buttons: Default::default(),
            },
            field: Arc::new(Field {
                size: P(27, 43),
                rgba: [level, level, level, 255].repeat(27 * 43),
            }),
            uploaded: None,
        },
    );
    let row = &frame[216 * 270..217 * 270];
    let green = |i: usize| (row[i] >> 8) & 255;
    for x in [0, 269] {
        assert!(
            green(x) > green(135) + 20,
            "edge {}: {} vs {}",
            x,
            green(x),
            green(135)
        );
    }
}

#[test]
fn changing_edge_or_monitor_needs_a_fresh_sample() {
    let work = R(0, 0, 1920, 1080);
    let mut shelf = Backdrop {
        dock: Some((work, 0)),
        ..Default::default()
    };
    assert!(shelf.covers(work, 0));
    assert!(!shelf.covers(work, 1));
    assert!(!shelf.covers(work, 2));
    assert!(!shelf.covers(R(-1920, 0, 0, 1080), 0));
    shelf.clear();
    assert!(!shelf.covers(work, 0));
}

#[test]
fn resizing_a_page_crops_the_original_sample() {
    let mut shelf = Backdrop {
        snapshot: Some((R(-200, 0, 0, 100), Field {
            size: P(2, 1), rgba: vec![210, 20, 30, 255, 10, 240, 60, 255],
        })),
        ..Default::default()
    };
    assert!(shelf.select_area(R(-200, 0, -100, 100), 0));
    assert_eq!(shelf.field.as_ref().unwrap().rgba, [210, 20, 30, 255]);
    assert!(shelf.select_area(R(-100, 0, 0, 100), 0));
    assert_eq!(shelf.field.as_ref().unwrap().rgba, [10, 240, 60, 255]);
    assert!(!shelf.select_area(R(-100, 0, 0, 100), 1));
}

#[test]
fn late_frames_do_not_replace_the_reopened_shelf() {
    let make = || {
        Arc::new(Field {
            size: P(1, 1),
            rgba: vec![30, 42, 120, 255],
        })
    };
    let (send, _input) = mpsc::sync_channel(1);
    let (out, recv) = mpsc::channel();
    let mut shelf = Backdrop {
        field: Some(make()),
        worker: Some(Worker { send, recv }),
        pending: true,
        ..Default::default()
    };
    let source = Arc::downgrade(shelf.field.as_ref().unwrap());
    shelf.clear();
    shelf.field = Some(make());
    let key = Key {
        size: P(1, 1),
        dpi: 96,
        style: 1,
        tint: 30,
        contact: None,
        panes: None,
        buttons: Default::default(),
    };
    out.send((source, key, vec![0xff898989])).unwrap();
    assert!(shelf.receive());
    assert!(shelf.current.is_none() && !shelf.pending);
}
