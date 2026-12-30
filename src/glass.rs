//! Liquid Glass layer: a click-through Composition "show" window
//! behind the GDI shelf, the BalamShell way (technique studied from
//! BanBalam/BalamShell-Taskbar crates/compose, MIT/Apache-2.0; code
//! written fresh). It exists ONLY in Glass appearance mode — dark
//! and light are opaque original surfaces with no glass at all.
//! DWM supplies the live, blurred host backdrop. A neutral tint and
//! clipped edge highlights sit above it. The foreground window owns
//! input, text and images, and supplies the current spring position.
use crate::win::R;
use windows::core::*;
use windows::UI::Composition::*;
use windows::UI::Color;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::Vector2;

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, w, l) }
}

fn col(rgb: u32, a: u8) -> Color {
    Color { A: a, R: (rgb >> 16) as u8, G: (rgb >> 8) as u8, B: rgb as u8 }
}

pub struct Glass {
    hwnd: HWND,
    clipped: bool,
    body: ContainerVisual,
    clip_geo: CompositionRoundedRectangleGeometry,
    backdrop: SpriteVisual,
    tint: SpriteVisual,
    sheen: SpriteVisual,
    highlight: Option<CompositionLinearGradientBrush>,
    focus: (i32,i32),
    refract: ShapeVisual,
    refract_geo: CompositionRoundedRectangleGeometry,
    rim: ShapeVisual,
    rim_geo: CompositionRoundedRectangleGeometry,
    inner: ShapeVisual,
    inner_geo: CompositionRoundedRectangleGeometry,
    last: Option<(R, usize, i32)>,
    theme: usize,
    _target: windows::UI::Composition::Desktop::DesktopWindowTarget,
    compositor: Compositor,
    _queue: Option<windows::System::DispatcherQueueController>,
}

// The dispatcher belongs to the UI thread, not a single theme instance.
// Reuse it across switches. Compositor targets and visuals stay per-window.
thread_local!{
    static QUEUE:std::cell::OnceCell<windows::System::DispatcherQueueController>=const{std::cell::OnceCell::new()};
    static COMPOSITOR:std::cell::OnceCell<Compositor>=const{std::cell::OnceCell::new()};
}
impl Glass {
    /// (glass, detail): detail is "on" or "step hr=0x........" so
    /// diag.log names the exact Composition step that failed instead
    /// of a bare off-fallback (v0.4.23 diagnosis round).
    pub unsafe fn new(theme: usize) -> (Option<Box<Glass>>, String) {
        unsafe {
            match Self::try_new(theme) {
                Ok(g) => (Some(Box::new(g)), "on".into()),
                Err((step, e)) => (None, format!("{step} hr=0x{:08X}", e.code().0 as u32)),
            }
        }
    }

    unsafe fn try_new(theme: usize) -> std::result::Result<Glass, (&'static str, Error)> {
        fn tag<T>(step: &'static str, r: Result<T>) -> std::result::Result<T, (&'static str, Error)> {
            r.map_err(|e| (step, e))
        }
        unsafe {
            // OleInitialize already ran (STA); RoInitialize is a no-op
            // then, and required for the DispatcherQueue either way.
            if !COMPOSITOR.with(|c| c.get().is_some()){let _ = RoInitialize(RO_INIT_SINGLETHREADED);}
            // A queue may already exist on this thread (created by an
            // earlier Glass or another component): that is fine, the
            // Compositor only needs one to exist. Only fail when
            // there is no queue at all.
            let queue = if let Some(q)=QUEUE.with(|c|c.get().cloned()){ Some(q) }else if windows::System::DispatcherQueue::GetForCurrentThread().is_ok(){
                None
            }else{match CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_STA,
            }) {
                Ok(q) => {QUEUE.with(|c|{let _=c.set(q.clone());});Some(q)},
                Err(e) => {
                    if windows::System::DispatcherQueue::GetForCurrentThread().is_ok() {
                        None
                    } else {
                        return Err(("queue", e));
                    }
                }
            }};
            let hi = tag("module", GetModuleHandleW(None))?;
            let class = w!("CopyAnything.Glass");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: hi.into(),
                lpszClassName: class,
                ..Default::default()
            };
            if RegisterClassW(&wc)==0 && GetLastError()!=ERROR_CLASS_ALREADY_EXISTS{
                return Err(("register-class", Error::from_thread()));
            }
            // No WS_EX_LAYERED: a DesktopWindowTarget window presents
            // through DWM composition alpha; layered redirection
            // fights the host backdrop. Click-through is TRANSPARENT.
            let ex = WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE
                | WS_EX_TOPMOST
                | WS_EX_TRANSPARENT;
            let hwnd = tag("window", CreateWindowExW(
                ex, class, w!(""), WS_POPUP, 0, 0, 10, 10, None, None,
                Some(hi.into()), None,
            ))?;
            let on = BOOL(1);
            struct WindowGuard(HWND);
            impl Drop for WindowGuard {
                fn drop(&mut self) { unsafe { let _=DestroyWindow(self.0); } }
            }
            let guard=WindowGuard(hwnd);
            tag("host-backdrop",DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const _ as _, 4))?;
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_EXCLUDED_FROM_PEEK, &on as *const _ as _, 4);

            let compositor = if let Some(compositor)=COMPOSITOR.with(|c|c.get().cloned()){
                compositor
            }else{
                let compositor = tag("compositor", Compositor::new())?;
                COMPOSITOR.with(|c|{let _=c.set(compositor.clone());});
                compositor
            };
            let target = tag("target", compositor
                .cast::<ICompositorDesktopInterop>()
                .and_then(|i| i.CreateDesktopWindowTarget(hwnd, false)))?;
            let tree = (|| -> Result<Glass> {
            let root = compositor.CreateContainerVisual()?;
            target.SetRoot(&root)?;

            let body = compositor.CreateContainerVisual()?;
            let clip_geo = compositor.CreateRoundedRectangleGeometry()?;
            body.SetClip(&compositor.CreateGeometricClipWithGeometry(&clip_geo)?)?;
            root.Children()?.InsertAtTop(&body)?;

            let sprite = |parent: &ContainerVisual| -> Result<SpriteVisual> {
                let s = compositor.CreateSpriteVisual()?;
                parent.Children()?.InsertAtTop(&s)?;
                Ok(s)
            };
            // Use DWM's live blur directly. Avoid a second blur kernel
            // reaching beyond the moving sprite into transparent black.
            let backdrop = sprite(&body)?;
            backdrop.SetBrush(&compositor.CreateHostBackdropBrush()?)?;
            // Keep some live colour at the edge even when DWM strongly diffuses the scene.
            let material=rust_glass::Material::REGULAR.lerp(&rust_glass::Material::CLEAR,0.45);
            backdrop.SetOpacity((1.0-material.haze*0.6).clamp(0.60,0.78))?;
            let tint = sprite(&body)?;
            let sheen = sprite(&body)?;

            let shape = |geo: &CompositionRoundedRectangleGeometry| -> Result<(ShapeVisual, CompositionSpriteShape)> {
                let v = compositor.CreateShapeVisual()?;
                let s = compositor.CreateSpriteShape()?;
                s.SetGeometry(geo)?;
                v.Shapes()?.Append(&s)?;
                body.Children()?.InsertAtTop(&v)?;
                Ok((v, s))
            };
            // Edge light band: thick soft gradient stroke (brush set
            // in apply_theme). A HostBackdropBrush here is the bug
            // that killed glass in v0.4.22: shape strokes only accept
            // color/gradient brushes, SetStrokeBrush(backdrop) fails
            // E_INVALIDARG (0x80070057, probe-verified on-device) and
            // the whole layer fell back to GDI. Decorative failures
            // below are ignored for the same reason: only queue /
            // window / compositor / target / backdrop are fatal.
            let refract_geo = compositor.CreateRoundedRectangleGeometry()?;
            let (refract, refract_shape) = shape(&refract_geo)?;
            let _ = refract_shape.SetStrokeThickness(8.0);
            let _ = refract.SetOpacity(material.rim * 0.4);
            // Bright rim + inner rim (brushes set in apply_theme).
            let rim_geo = compositor.CreateRoundedRectangleGeometry()?;
            let (rim, _) = shape(&rim_geo)?;
            let inner_geo = compositor.CreateRoundedRectangleGeometry()?;
            let (inner, _) = shape(&inner_geo)?;

            let mut g = Glass {
                hwnd, clipped:false, _queue: queue, compositor, _target: target, body, clip_geo,
                backdrop, tint, sheen,
                refract, refract_geo, rim, rim_geo, inner, inner_geo,
                last: None, theme: usize::MAX, highlight:None, focus:(-1,-1),
            };
            g.apply_theme(theme);
            Ok(g)
            })();
            let glass=tag("tree", tree)?;
            std::mem::forget(guard);
            Ok(glass)
        }
    }

    fn gradient(&self, stops: &[(f32, Color)], x1: f32, y1: f32) -> Result<CompositionLinearGradientBrush> {
        let b = self.compositor.CreateLinearGradientBrush()?;
        b.SetMappingMode(CompositionMappingMode::Relative)?;
        b.SetStartPoint(Vector2 { X: 0.0, Y: 0.0 })?;
        b.SetEndPoint(Vector2 { X: x1, Y: y1 })?;
        for (off, c) in stops {
            let s = self.compositor.CreateColorGradientStop()?;
            s.SetOffset(*off)?;
            s.SetColor(*c)?;
            b.ColorStops()?.Append(&s)?;
        }
        Ok(b)
    }

    // Only a brush changes on pointer movement. No bitmap upload or timer.
    pub fn illuminate(&mut self,x:i32,y:i32,w:i32,h:i32){
        let Some(b)=&self.highlight else{return};
        let q=((x.clamp(0,w.max(1))*64)/w.max(1),(y.clamp(0,h.max(1))*48)/h.max(1));
        if q==self.focus{return}
        self.focus=q;
        let u=q.0 as f32/64.;
        let v=q.1 as f32/48.;
        let _=b.SetStartPoint(Vector2{X:u-0.55,Y:v-0.44});
        let _=b.SetEndPoint(Vector2{X:u+0.55,Y:v+0.44});
    }

    fn apply_theme(&mut self, theme: usize) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        let pal = crate::canvas::Canvas::palette_for(theme);
        let lum = ((pal[0] >> 16) * 30 + ((pal[0] >> 8) & 255) * 59 + (pal[0] & 255) * 11) / 100;
        let light = lum > 140;
        // A modest neutral scrim keeps contrast without stacking black
        // fills under the translucent foreground.
        let accent = 0xfafafa;
        if let Ok(b) = self.gradient(
            &[(0.0, col(pal[0], 68)), (0.42, col(pal[0], 50)), (1.0, col(pal[0], 43))],
            0.0, 1.0,
        ) {
            let _ = self.tint.SetBrush(&b);
        }
        // Specular sheen: bright at the lit corner, gone by mid-piece.
        let sheen_a = if light { 92 } else { 23 };
        if let Ok(b) = self.gradient(
            &[(0.0, col(0xffffff, sheen_a)), (0.35, col(0xffffff, sheen_a / 2)), (0.70, col(0xffffff, 0))],
            0.9, 1.0,
        ) {
            let _ = self.sheen.SetBrush(&b); self.highlight=Some(b);
        }
        // Rim: white catch-light -> accent -> faint white.
        if let Ok(b) = self.gradient(
            &[(0.0, col(0xffffff, 96)), (0.45, col(accent, 48)), (1.0, col(0xffffff, 64))],
            0.0, 1.0,
        ) {
            if let Ok(shapes) = self.rim.Shapes() {
                if let Ok(s) = shapes.GetAt(0).and_then(|s| s.cast::<CompositionSpriteShape>()) {
                    let _ = s.SetStrokeBrush(&b);
                    let _ = s.SetStrokeThickness(1.6);
                }
            }
        }
        // Refraction band: wide soft gradient under the rim.
        if let Ok(b) = self.gradient(
            &[(0.0, col(0xffffff, if light { 80 } else { 44 })),
              (0.5, col(accent, if light { 52 } else { 24 })),
              (1.0, col(0xffffff, 0))],
            1.0, 1.0,
        ) {
            if let Ok(shapes) = self.refract.Shapes() {
                if let Ok(s) = shapes.GetAt(0).and_then(|s| s.cast::<CompositionSpriteShape>()) {
                    let _ = s.SetStrokeBrush(&b);
                }
            }
        }
        if let Ok(b) = self.compositor.CreateColorBrushWithColor(col(0xffffff, if light { 34 } else { 20 })) {
            if let Ok(shapes) = self.inner.Shapes() {
                if let Ok(s) = shapes.GetAt(0).and_then(|s| s.cast::<CompositionSpriteShape>()) {
                    let _ = s.SetStrokeBrush(&b);
                    let _ = s.SetStrokeThickness(1.0);
                }
            }
        }
    }

    /// Follow the latest physical blade rect directly, even mid-reversal.
    /// A second timeline here would lag the foreground on interruption.
    pub unsafe fn show(&mut self, rect: R, theme: usize, dpi: i32) {
        if rect.2-rect.0 < 16 || rect.3-rect.1 < 16 {
            self.hide(); return;
        }
        let key = (rect, theme, dpi);
        if self.last == Some(key) {
            return;
        }
        self.apply_theme(theme);
        let (x, y) = (rect.0, rect.1);
        let (w, h) = (rect.2 - x, rect.3 - y);
        let same_size = self.last.is_some_and(|(prev, _, old_dpi)| {
            old_dpi == dpi && prev.2 - prev.0 == w && prev.3 - prev.1 == h
        });
        if !same_size {
            self.resize(w, h, dpi);
        }
        if SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w, h,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW).is_ok() {
            self.last = Some(key);
        } else {
            self.hide();
        }
    }

    fn resize(&self, w: i32, h: i32, dpi: i32) {
        let scale = dpi as f32 / 96.0;
        let (pw, ph) = (w as f32, h as f32);
        // Match the foreground's 48-DIP rounded region diameter.
        let radius = crate::canvas::dpi_px(48, dpi).min(w).min(h) as f32 * 0.5;
        let place = |s: &SpriteVisual| {
            let _ = s.SetSize(Vector2 { X: pw, Y: ph });
        };
        place(&self.backdrop);
        place(&self.tint);
        place(&self.sheen);
        let _ = self.body.SetSize(Vector2 { X: w as f32, Y: h as f32 });
        let geo = |g: &CompositionRoundedRectangleGeometry, inset: f32, r: f32| {
            let _ = g.SetOffset(Vector2 { X: inset, Y: inset });
            let _ = g.SetSize(Vector2 { X: (pw - inset * 2.0).max(1.0), Y: (ph - inset * 2.0).max(1.0) });
            let _ = g.SetCornerRadius(Vector2 { X: r, Y: r });
        };
        geo(&self.clip_geo, 0.0, radius);
        geo(&self.refract_geo, 4.0 * scale, (radius - 4.0 * scale).max(2.0));
        geo(&self.rim_geo, 0.9, radius);
        geo(&self.inner_geo, 2.6 * scale, (radius - 2.6 * scale).max(2.0));
        for v in [&self.refract, &self.rim, &self.inner] {
            let _ = v.SetSize(Vector2 { X: w as f32, Y: h as f32 });
        }
    }

    // SetWindowRgn takes ownership. Copy the foreground union before
    // handing it to Windows, so no glass spills into the flyout gap.
    pub unsafe fn clip_flyout(&mut self,region:isize)->bool{
        use crate::native::{CreateRectRgn,CombineRgn};
        use crate::win::{DeleteObject,SetWindowRgn};
        let h=self.hwnd.0 as isize;
        if region==0{
            if self.clipped && SetWindowRgn(h,0,0)==0{return false}
            self.clipped=false;
            return true
        }
        let copy=CreateRectRgn(0,0,1,1);
        if copy==0{return false}
        if CombineRgn(copy,region,0,5)==0 || SetWindowRgn(h,copy,0)==0{
            DeleteObject(copy);return false
        }
        self.clipped=true;
        true
    }
    pub unsafe fn hide(&mut self) {
        if self.last.take().is_none(){return}
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub unsafe fn destroy(&mut self) {
        unsafe {
            self.hide();
            let _ = self._target.SetRoot(None::<&Visual>);
            let _ = self._target.Close();
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // Called from the live contrast test. Both probes must use the same
    // STA and dispatcher, like the real shelf on its UI thread.
    pub(crate) fn backdrop_tracks_reversed_motion_and_dpi_changes() {
        unsafe {
            for _ in 0..4 {
            let (glass, detail) = Glass::new(2);
            let mut glass = glass.expect(&detail);
            // Synthetic positions off screen. Reverse before reaching the
            // open size, then move without resizing and change DPI.
            for (x, width, dpi) in [
                (-32000, 48, 96), (-31980, 140, 96), (-31990, 80, 96),
                (-32000, 80, 96), (-32000, 80, 144), (-32000, 48, 144),
            ] {
                let rect = R(x, -32000, x + width, -31760);
                glass.show(rect, 2, dpi);
                assert_eq!(glass.last, Some((rect, 2, dpi)));
                let size = glass.backdrop.Size().unwrap();
                assert_eq!((size.X, size.Y), (width as f32, 240.0));
                assert_eq!(glass.clip_geo.Size().unwrap(), size);
                let radius = crate::canvas::dpi_px(48, dpi).min(width) as f32 * 0.5;
                assert_eq!(glass.clip_geo.CornerRadius().unwrap().X, radius);
            }
            let region=crate::native::CreateRectRgn(0,0,40,100);
            assert_ne!(region,0);
            assert!(glass.clip_flyout(region));
            crate::win::DeleteObject(region);
            assert!(glass.clip_flyout(0));
            glass.hide();
            assert!(glass.last.is_none());
            glass.destroy();
            }
        }
    }
}
