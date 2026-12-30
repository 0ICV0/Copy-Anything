//! Double-buffered drawing, in 96-DPI logical units.
use crate::{io,model::*,native::*,win::*};
use std::{cell::RefCell,collections::HashMap};
use crate::surface::Surface;
#[cfg(test)]
#[link(name="gdi32")]
extern "system" { fn GetPixel(dc:H,x:i32,y:i32)->u32; }

type LabelKey = (String, i32, i32, i32, i32, &'static str, u32, u32);
thread_local!{
    /// Grain pattern cache: (seed,w,h,ink) -> (dc,bmp,old). A card's
    /// speck field is rendered once, then blitted with a color key
    /// instead of up to 220 one-pixel FillRect calls per frame.
    static GRAIN:RefCell<HashMap<(u32,i32,i32,u32),(H,H,H)>>=RefCell::new(HashMap::new());
    /// Fonts outlive each paint's Canvas; bounded by distinct size/weight/face.
    static FONTS:RefCell<HashMap<(i32,i32,&'static str,i32),H>>=RefCell::new(HashMap::new());
    /// Persistent back-buffer: the memory DC, bitmap and emoji renderer
    /// survive between paints and are reused when the size still matches,
    /// so animation frames do not allocate a full-screen bitmap each time.
    static SURFACE:RefCell<Option<(H,H,H,i32,i32,Option<crate::emoji::ColorText>)>>=const{RefCell::new(None)};
    // The same glyphs can move across different backgrounds and clips.
    static TEXT_CACHE:RefCell<(HashMap<LabelKey,Surface>,i64)>=RefCell::new((HashMap::new(),0));
}

// Limit temporary coverage storage to 32 MiB per label.
fn sample_scale(width:i32,height:i32,px:i32)->Option<i32>{
    let ss=if px>=32{3}else{4};
    (width>0 && height>0 && width<=4096 && height<=2048 &&
        width*height*ss*ss<=8_388_608).then_some(ss)
}
/// Font at an exact pixel size (never a scaled bitmap). Quality 5 =
/// ClearType for opaque surfaces; 4 = grayscale anti-alias, which is
/// what text over the translucent Glass backdrop needs — ClearType's
/// subpixel fringes assume an opaque background and smear over blur.
fn cached_font_q(px:i32,weight:i32,name:&'static str,quality:i32)->H{
    FONTS.with(|f|*f.borrow_mut().entry((px,weight,name,quality)).or_insert_with(||unsafe{font_q(px,weight,name,quality)}))
}

/// Logical -> physical px, one rounding rule everywhere (half away
/// from zero); truncating `n*dpi/96` elsewhere caused 1px seams and
/// blurry text edges at fractional DPI.
pub fn dpi_px(n:i32,dpi:i32)->i32{let v=n*dpi;(v+if v>=0{48}else{-48})/96}
pub struct Canvas {
    pub arabic:usize,pub ui_arabic:bool,pub scale:usize,pub theme:usize,emoji:Option<crate::emoji::ColorText>,pub dc:H, dest:H, bmp:H, old:H, width:i32,height:i32, dpi:i32,
    /// Logical-pixel content offset for view-switch slides.
    pub ox:i32,pub oy:i32,
    /// Elastic content scale on shelf open (1.0 = settled); rects scale
    /// around the panel centre so the rebound reads as one surface.
    pub zoom:f64,
    /// Physical dirty rect actually blitted to the window on drop;
    /// the rest of the back-buffer is left untouched on screen.
    pub blit:R,
    pub label_regions:Vec<R>,
    pub image_regions:std::cell::RefCell<Vec<R>>,
    pub presented:bool,
    pub emoji_window:H,
    pub fresh:bool,
    }
impl Canvas {
    pub unsafe fn warm_emoji(hwnd:H,dpi:i32,scale:usize,top:bool,width:i32){
        SURFACE.with_borrow_mut(|slot|{
            let Some((dc,_,_,_,_,renderer))=slot else{return};
            let cache=renderer.get_or_insert_with(crate::emoji::ColorText::cache);
            let mut batch=Vec::new();
            let px=|n:i32|dpi_px(n,dpi);
            let size=|n:i32|(n*dpi*scale as i32+4800)/9600+2;
            let tab=R(0,0,px((width-36)/9-4),px(26));
            for (i,(_,items)) in crate::ui::EMOJI.iter().enumerate(){
                batch.push((tab,if i==0{"🕘"}else{items[0].0},size(17)));
            }
            let cols=if top{((width-28)/46).max(7)}else{7};
            let cell=R(0,0,px((width-28)/cols-2),px(if top{46}else{36}));
            // Bound the warm set below both the tile count and pixel budgets,
            // even at 200% DPI, so preparing a category never evicts its start.
            let side=cell.2.min(cell.3).clamp(1,96) as usize;
            let budget=(1_400_000/(side*side)).min(228);
            let lead=((budget-if top{132}else{77})/7).min(cols as usize);
            for (index,(_,items)) in crate::ui::EMOJI.iter().enumerate().skip(1){
                let count=if index==1{if top{132}else{77}}else{lead};
                for &(glyph,_,_) in items.iter().take(count){
                    batch.push((cell,glyph,size(if top{34}else{26})));
                }
            }
            cache.prime(*dc,hwnd,&batch);
        });
    }
    pub unsafe fn new(dest:H,width:i32,height:i32,dpi:i32)->Self {
        let cached=SURFACE.with(|s|s.borrow_mut().take());
        let fresh=!matches!(&cached,Some((_,_,_,w,h,_)) if *w==width && *h==height);
        let (dc,bmp,old,emoji)=match cached{
            Some((dc,bmp,old,w,h,emoji)) if w==width&&h==height=>(dc,bmp,old,emoji),
            other=>{
                let emoji=other.and_then(|(dc,bmp,old,_,_,emoji)|{
                    crate::art::release_surface(dc);SelectObject(dc,old);DeleteObject(bmp);DeleteDC(dc);
                    emoji
                });
                let dc=CreateCompatibleDC(dest);
                let bmp=CreateCompatibleBitmap(dest,width,height);
                let old=SelectObject(dc,bmp);
                (dc,bmp,old,emoji)
            }
        };
        SetBkMode(dc,1);
        // The surface DC is reused between paints; drop last paint's
        // dirty-rect clip so this paint starts unclipped.
        SelectClipRgn(dc,0);
        crate::art::begin_surface(dc);
        SelectObject(dc,GetStockObject(18));
        SelectObject(dc,GetStockObject(8));
        // No initial fill: set_theme()/ui paint fill the bg next.
        Self{fresh,emoji_window:0,label_regions:Vec::new(),image_regions:Default::default(),presented:false,arabic:0,ui_arabic:false,scale:100,theme:0,emoji,dc,dest,bmp,old,width,height,dpi,ox:0,oy:0,zoom:1.,blit:R(0,0,width,height)}
    }
    /// Appearance palettes: (bg, panel, card, hover, pressed, ink,
    /// muted, accent/button, on-accent, border, track). Exactly three
    /// modes: 0 original Edge-Drop dark, 1 clean light, 2 Glass.
    /// Dark is the upstream tokens.css verbatim: blade #000000,
    /// card #141414, hover #1c1c1c, action surface #262626, ink
    /// #ffffff, secondary white 78% (#c7c7c7), accent white (dark) / near-black (light),
    /// edge-strong white 12% (#1f1f1f), bg-glass rgb(12,12,16).
    /// Glass is its own mode: neutral charcoal surfaces meant to sit
    /// translucent over the live HostBackdrop blur (see glass.rs);
    /// dark/light surfaces are opaque and flat, no glass finish.
    pub fn palette(&self)->[u32;11]{Self::palette_for(self.theme)}
    pub fn palette_for(theme:usize)->[u32;11]{
        match theme{
            1=>[0xe8e8ee,0xf7f7fa,0xffffff,0xe2e2e9,0xd6d6df,0x111111,0x55555e,0x111111,0xffffff,0xcfcfd8,0xd9d9e1],
            2=>[0x101010,0x191919,0x232323,0x303030,0x393939,0xffffff,0xdadada,0xe9e9e9,0x111111,0x535353,0x393939],
            _=>[0x000000,0x0c0c10,0x141414,0x1c1c1c,0x262626,0xffffff,0xc7c7c7,0xffffff,0x000000,0x1f1f1f,0x262626],
        }
    }
    /// True only in Glass mode: the one mode with a glass finish.
    pub fn is_glass(&self)->bool{self.theme==2}
    pub fn set_theme(&mut self,theme:usize){self.theme=theme;let bg=self.palette()[0];
        // Fill only the dirty rect: the rest of the back-buffer (and
        // screen) already holds the previous frame.
        let b=self.blit;let r=R(b.0.clamp(0,self.width),b.1.clamp(0,self.height),b.2.clamp(0,self.width),b.3.clamp(0,self.height));
        unsafe{SetDCBrushColor(self.dc,rgb(bg));FillRect(self.dc,&r,GetStockObject(18));}}
    /// Clip all drawing to a physical rect (the paint update rect).
    pub fn clip_phys(&self,r:R){unsafe{IntersectClipRect(self.dc,r.0,r.1,r.2,r.3);}}
    /// Does a physical rect touch the dirty rect (with a small margin
    /// for shadows/overhang)? Off-dirty drawing is skipped entirely,
    /// not just clipped at raster time.
    fn phys_visible(&self,x:i32,y:i32,b:i32,h:i32)->bool{
        let m=6;let d=self.blit;
        b>d.0-m&&x<d.2+m&&h>d.1-m&&y<d.3+m
    }
    fn visible(&self,r:R)->bool{let R(x,y,b,h)=self.rect(r);self.phys_visible(x,y,b,h)}
    pub fn pal(&self,color:u32)->u32{
        let t=self.palette();
        match color{
            0x020202=>t[7],
            0x030303=>t[8],
            0x000000|0x050505|0x0a0a0a|0x0d0d0d|0x101010=>t[0],
            0x151515=>t[1],
            // Pinned card surface: original #181818 dark / #f0f0f0 light.
            0x181818=>match self.theme{0=>0x181818,1=>0xf0f0f0,_=>Self::mix(t[2],t[5],6)},
            0x141414|0x1a1a1a|0x1f1f1f|0x211a34=>t[2],
            0x1c1c1c|0x242424|0x262626|0x2a2a2a=>t[3],
            0x282828=>t[9],
            0x2e2e2e|0x333333|0x383838|0x393939|0x4a4a4a=>t[4],
            0x303030|0x494949|0x575757=>t[10],
            0xffffff|0xf6f1ea|0xebebeb|0xe8e8e8|0xf5f5f5|0xdddddd|0xdadada=>t[5],
            // Tertiary text: ink at 48% over bg (original .48 alpha).
            0x7a7a7a|0x8a8a8a|0x949494|0x99999d=>if self.is_glass(){t[6]}else{Self::mix(t[0],t[5],48)},
            0xc8c8c8|0xc7c7c7|0xbcbcbf|0xb9b9bb|0xa9a9ac|0xa6a6a6|0x9a9a9a|0x555555=>t[6],
            0x8b5cf6|0xc2adff|0xd4beff|0xc1a5ff|0x4ade80=>t[7],
            // Accent-tinted surfaces (selected card, active filter):
            // accent washed into the card colour per theme.
            0x252043|0x2a2140|0x33254d=>Self::mix(t[2],t[7],22),
            0xff6b6b|0xff4d4d=>if self.theme==1{0xd92d20}else{0xff6b6b},
            _=>color,
        }
    }
    pub fn px(&self,n:i32)->i32{dpi_px(n,self.dpi)}
    pub fn dpi(&self)->i32{self.dpi}
    pub fn rect(&self,r:R)->R{
        let (ox,oy)=(self.px(self.ox),self.px(self.oy));
        if (self.zoom-1.).abs()<0.0005{return R(self.px(r.0)+ox,self.px(r.1)+oy,self.px(r.2)+ox,self.px(r.3)+oy)}
        // Scale around the panel centre (physical px); font sizes stay
        // put, only geometry breathes — cheap and blur-free.
        let (cx,cy)=(self.width as f64/2.,self.height as f64/2.);
        let z=|v:i32,c:f64|((self.px(v) as f64-c)*self.zoom+c).round() as i32;
        R(z(r.0,cx)+ox,z(r.1,cy)+oy,z(r.2,cx)+ox,z(r.3,cy)+oy)
    }
    /// Scroll-edge gradient mask: `steps` alpha bands of panel bg fading
    /// from opaque at the `from` edge to clear, so cards dissolve into
    /// the shelf instead of cutting off (upstream list fade). Bands are
    /// plain alpha fills — no per-frame allocation, only when scrolled.
    pub fn fade_strip(&self,r:R,horizontal:bool,from_start:bool){
        let bg=self.palette()[0];
        let steps=14;
        let R(x,y,b,h)=r;
        for i in 0..steps{
            let t=i as f64/steps as f64;
            let alpha=(235.*(1.-t)*(1.-t)) as u32;
            if alpha==0{continue}
            let band=if horizontal{
                let w=(b-x) as f64/steps as f64;
                let a=x+(w*i as f64) as i32;let c=x+(w*(i+1) as f64) as i32;
                if from_start{R(a,y,c,h)}else{R(b-(c-x),y,b-(a-x),h)}
            }else{
                let w=(h-y) as f64/steps as f64;
                let a=y+(w*i as f64) as i32;let c=y+(w*(i+1) as f64) as i32;
                if from_start{R(x,a,b,c)}else{R(x,h-(c-y),b,h-(a-y))}
            };
            let R(px,py,pb,ph)=self.rect(band);
            if pb>px&&ph>py{crate::art::panel_alpha(self.dc,R(px,py,pb,ph),0,alpha,bg);}
        }
    }
    pub fn clip(&self,r:R){
        let R(x,y,b,h)=self.rect(r);
        unsafe{SaveDC(self.dc);IntersectClipRect(self.dc,x,y,b,h);}
    }
    pub fn restore(&self){unsafe{RestoreDC(self.dc,-1);}}
    pub fn round(&self,r:R,radius:i32,color:u32){self.round_mapped(r,radius,self.pal(color))}
    fn round_mapped(&self,r:R,radius:i32,color:u32){
        let R(x,y,b,h)=self.rect(r);
        if b<=x || h<=y || !self.phys_visible(x,y,b,h){return}
        let d=self.px(radius*2);
        unsafe{
            SetDCBrushColor(self.dc,rgb(color));
            if d==0{FillRect(self.dc,&R(x,y,b,h),GetStockObject(18));}
            else{crate::art::panel(self.dc,R(x,y,b,h),d,color);}
        }
    }
    /// Preserve the literal colour, including neutral greys, through glass compositing.
    pub fn swatch(&self,r:R,radius:i32,color:u32){
        self.round_raw(r,radius,color);
        if !self.is_glass(){return}
        let area @ R(x,y,b,h)=self.rect(r);
        if b<=x||h<=y||!self.phys_visible(x,y,b,h){return}
        unsafe{
            let d=self.px(radius*2);
            let region=CreateRoundRectRgn(x,y,b+1,h+1,d,d);
            if region==0{return}
            if SaveDC(self.dc)!=0{
                ExtSelectClipRgn(self.dc,region,1);
                self.mark_image(area,b-x,h-y);
                RestoreDC(self.dc,-1);
            }
            DeleteObject(region);
        }
    }
    /// Translucent overlay (content veil, toast fade, card shadow).
    pub fn fade_rect(&self,r:R,radius:i32,alpha:u32,color:u32){
        if alpha==0{return}
        let R(x,y,b,h)=self.rect(r);
        if b<=x||h<=y||!self.phys_visible(x,y,b,h){return}
        crate::art::panel_alpha(self.dc,R(x,y,b,h),self.px(radius*2),alpha,color);
    }

    /// Deterministic card grain (upstream subtle texture): sparse 1px
    /// specks from a fixed hash, clipped to the card by the caller.
    /// The speck field is cached as a color-keyed bitmap per
    /// (seed,size,ink) and blitted in one call per frame.
    pub fn grain(&self,_r:R,_seed:u32){} // flat themes: no grain
    pub fn glass_tile(&self,r:R,color:u32,_open:f64){
        if self.is_glass(){self.glass_flat(r,10,color)}else{self.round_raw(r,10,color)}
    }
    /// Hairline rounded border in an exact ARGB colour.
    pub fn border(&self,r:R,radius:i32,argb:u32){
        let R(x,y,b,h)=self.rect(r);
        if b<=x||h<=y||!self.phys_visible(x,y,b,h){return}
        crate::art::panel_border(self.dc,R(x,y,b,h),self.px(radius*2),argb);
    }
    /// Paint an exact color, bypassing theme remapping (theme previews).
    pub fn round_raw(&self,r:R,radius:i32,color:u32){self.round_mapped(r,radius,color)}
    /// Blend two RGB colors; `pct` of `b` (0..=100).
    pub fn mix(a:u32,b:u32,pct:u32)->u32{
        let p=pct.min(100);
        let ch=|s:u32|{let (x,y)=((a>>s)&255,(b>>s)&255);(x*(100-p)+y*p+50)/100};
        (ch(16)<<16)|(ch(8)<<8)|ch(0)
    }
    /// A surface on the shelf's rust-glass pane.
    pub fn glass(&self,r:R,radius:i32,base:u32){self.glass_s(r,radius,base,true)}
    /// Glass without the drop shadow (chips, rows inside a surface).
    pub fn glass_flat(&self,r:R,radius:i32,base:u32){self.glass_s(r,radius,base,false)}
    fn glass_s(&self,r:R,radius:i32,base:u32,shadow:bool){
        // Dark/light: the original flat opaque surface (upstream
        // cards flat #141414 / white) with the hairline rim users
        // needed when white-on-white and #141414-on-black washed
        // out. Unchanged by the glass rebuild.
        let R(x,y,b,h)=self.rect(r);
        if b<=x||h<=y||!self.phys_visible(x,y,b,h){return}
        if !self.is_glass(){
            let d=self.px(radius*2);
            crate::art::panel(self.dc,R(x,y,b,h),d,base);
            let rim=if self.theme==1{0xffc9c9d4}else{0xff333333};
            crate::art::panel_border(self.dc,R(x,y,b,h),d,rim);
            return;
        }
        // rust-glass Button uses Surface fills for controls on an existing pane.
        let surface=rust_glass::Surface::Glass{dark:1.};
        let pal=self.palette();
        let fill=if base==pal[4]{surface.strong_fill_color()}
            else if base==pal[7]{surface.text_color()}
            else if base==pal[1]||base==pal[2]||base==pal[3]{surface.fill_color()}
            else{rust_glass::Color{r:((base>>16)&255) as f32/255.,g:((base>>8)&255) as f32/255.,b:(base&255) as f32/255.,a:surface.strong_fill_color().a}};
        let byte=|v:f32|(v*255.).round() as u32;
        let color=byte(fill.r)<<16|byte(fill.g)<<8|byte(fill.b);
        let corner=if !shadow && h-y<=self.px(36) && b-x>=h-y{h-y}else{self.px(radius*2)};
        crate::art::panel_alpha(self.dc,R(x,y,b,h),corner,byte(fill.a),color);
    }
    // The compositor supplies the gradient. Keep the material pixels uniform.
    pub fn backdrop(&self,w:i32,h:i32){
        let r=self.rect(R(0,0,w,h));let pal=self.palette();
        unsafe{SetDCBrushColor(self.dc,rgb(pal[0]));FillRect(self.dc,&r,GetStockObject(18));}
    }
    /// Repaint only strip `r` of the backdrop (fixed headers over a
    /// scrolling list), keeping the full-panel gradient geometry.
    pub fn backdrop_strip(&self,r:R,w:i32,h:i32){
        self.clip(r);self.backdrop(w,h);self.restore();
    }
    /// Countdown/progress ring in an exact color.
    pub fn ring_color(&self,r:R,frac:f64,color:u32){
        let r=self.rect(r);
        if r.2<=r.0||r.3<=r.1||!self.phys_visible(r.0,r.1,r.2,r.3){return}
        crate::art::ring_c(self.dc,r,frac,0xe6000000|(color&0xffffff));
    }
    /// Countdown ring (upstream .back-btn-ring): white arc at 90%
    /// alpha, `frac` of the circle remaining, from 12 o'clock.
    pub fn ring(&self,r:R,frac:f64){
        let r=self.rect(r);
        if r.2<=r.0||r.3<=r.1||!self.phys_visible(r.0,r.1,r.2,r.3){return}
        crate::art::ring(self.dc,r,frac);
    }
    pub fn label(&mut self,r:R,s:&str,size:i32,weight:i32,color:u32,align:u32){
        self.face(r,s,size,weight,color,align,"Segoe UI");
    }
    pub fn glyph(&mut self,r:R,s:&str,size:i32,color:u32){
        if !self.visible(r){return}
        // Icon geometry follows display DPI, independent of reading size.
        let px=self.px(size+2);
        crate::art::icon(self.dc,self.rect(r),s,px.max(8),self.pal(color));
    }
    /// The app logo (stacked layers) in `color`, crisp at any size.
    pub fn logo(&self,r:R,color:u32){
        if !self.visible(r){return}
        crate::art::logo(self.dc,self.rect(r),0xff000000|self.pal(color));
    }
    /// Copy-indicator content by style: 0 app logo, 1 copy icon,
    /// 2 paste (clipboard) icon, 3 the word Copy, 4 Copied — the
    /// word styles in the UI language. Vector icons / real text,
    /// never emoji.
    pub fn indicator(&mut self,style:usize,r:R,color:u32,arabic_lang:bool){
        match style{
            1=>self.glyph(r,"copy",26,color),
            2=>self.glyph(r,"clipboard",26,color),
            3=>self.label(r,if arabic_lang{"نسخ"}else{"Copy"},18,700,color,1),
            4=>self.label(r,if arabic_lang{"تم النسخ"}else{"Copied"},18,700,color,1),
            _=>self.logo(r,color),
        }
    }
    fn text_px(&self,size:i32)->i32{
        // Round once after both display and reading scales.
        ((i64::from(size)*i64::from(self.dpi)*self.scale as i64+4800)/9600).max(8) as i32
    }
    fn text_style(&self,s:&str,size:i32,weight:i32,name:&'static str)->(&'static str,i32){
        let ar=s.chars().any(|c|matches!(c as u32,0x600..=0x6ff|0x750..=0x77f|0x870..=0x8ff|0xfb50..=0xfdff|0xfe70..=0xfefc));
        let chosen=crate::fonts::face(self.arabic);
        let name=if ar && name=="Segoe UI"{chosen}else{name};
        let weight=if self.is_glass()&&weight<500{500}else{weight};
        let weight=if name.starts_with("thmanyah"){
            crate::fonts::weight(if ar&&weight<=400{500}else{weight})
        }else if name=="Segoe UI"&&weight<=400&&size<=14{500}else{weight};
        (name,weight)
    }
    pub fn emoji_grid(&mut self,cells:&[(R,&str,i32)])->Vec<R>{
        let mut loading=Vec::new();
        let visible:Vec<_>=cells.iter().copied().filter(|(r,_,_)|self.visible(*r)).collect();
        if visible.is_empty(){return loading}
        let batch:Vec<_>=visible.iter().map(|&(r,s,size)|(self.rect(r),s,self.text_px(size)+2)).collect();
        unsafe{
            self.emoji.get_or_insert_with(crate::emoji::ColorText::cache);
            if let Some(renderer)=&mut self.emoji{renderer.prime(self.dc,self.emoji_window,&batch);}
            for ((mut r,s,size),(logical,_,_)) in batch.into_iter().zip(visible){
                if self.emoji.as_ref().is_some_and(|e|e.cached(self.dc,r,s,size)){continue}
                // Avoid shaping an entire second monochrome grid on the UI thread.
                // Retain the normal-size tile on hover until its larger tile arrives.
                if let Some(renderer)=self.emoji.as_ref().filter(|e|e.pending()){
                    let normal=self.text_px(if r.3-r.1>=self.px(45){34}else{26})+2;
                    if normal!=size && renderer.cached(self.dc,r,s,normal){continue}
                    loading.push(logical);
                    let x=(logical.0+logical.2)/2;
                    let y=(logical.1+logical.3)/2;
                    self.fade_rect(R(x-4,y-4,x+4,y+4),4,54,0xffffff);
                    continue
                }
                let old=SelectObject(self.dc,cached_font_q(size.min((r.3-r.1)*3/4),400,"Segoe UI Emoji",4));
                SetTextColor(self.dc,0xffffff);
                DrawTextW(self.dc,w(s).as_ptr(),-1,&mut r,0x825);
                SelectObject(self.dc,old);
            }
        }
        loading
    }
    pub fn face(&mut self,r:R,s:&str,size:i32,weight:i32,color:u32,align:u32,name:&'static str){
        if s.is_empty()||!self.visible(r){return}
        let (name,weight)=self.text_style(s,size,weight,name);
        let px=self.text_px(size);
        if name=="Segoe UI Emoji" || !s.chars().any(char::is_alphanumeric) && s.chars().next().is_some_and(|c|c as u32>=0x1f000||c=='\u{2764}'||c=='\u{203c}'){
 let rect=self.rect(r);
 unsafe{
 if self.emoji.is_none(){self.emoji=crate::emoji::ColorText::new()}
 if self.emoji.as_mut().is_some_and(|e|e.draw(self.dc,rect,s,px+2)){return}
 }
 }
        let mut r=self.rect(r);
        let dir=s.chars().find(|c|c.is_alphabetic()).is_some_and(|c|matches!(c,'\u{590}'..='\u{8ff}'|'\u{fb1d}'..='\u{fefc}'));
        if r.2<=r.0 || r.3<=r.1{return}
        // Wrap mode: no WORD_ELLIPSIS (it ate whole lines of Arabic
        // desc text); single-line keeps END_ELLIPSIS.
        let flags=0x800|(align&3)|if align&4==4{0x10|0x2000}else{0x8000|0x24}|if dir{0x20000}else{0};
        unsafe{
            let mut eff_px=px;
            let f=cached_font_q(px,weight,name,4);
            let old=SelectObject(self.dc,f);
            let text=w(s);
            if align&4==0 {
                // Match the mask renderer's metrics at fractional DPI. Arabic
                // vowel marks and descenders extend on both sides of the line.
                let arabic=s.chars().any(|c|matches!(c,'\u{600}'..='\u{8ff}'|'\u{fb50}'..='\u{fefc}'));
                let ss=sample_scale(r.2-r.0,r.3-r.1,px).unwrap_or(1);
                let mut line=P(0,0);
                SelectObject(self.dc,cached_font_q(px*ss,weight,name,4));
                GetTextExtentPoint32W(self.dc,text.as_ptr(),(text.len()-1) as i32,&mut line);
                let pad=if arabic{(px/5).max(3)}else{0};
                let space=(r.3-r.1-pad).max(1)*ss;
                if line.1>space {eff_px=(px*space/line.1).max(8);}
                // Keep short Arabic control labels whole at larger reading scales.
                if arabic && s.chars().count()<=28 && line.0>0 {
                    let fit=px*((r.2-r.0-2*self.px(3)).max(1)*ss)/line.0;
                    eff_px=eff_px.min(fit.max(self.px(9)));
                }
                SelectObject(self.dc,cached_font_q(eff_px,weight,name,4));
            }
            let ink=self.pal(color);
            if self.is_glass() && (ink&255)>128{self.label_regions.push(r);}
            let (width,height)=(r.2-r.0,r.3-r.1);
            // Keep the full line box for Arabic vowel marks and descenders.
            let done=if let Some(ss)=sample_scale(width,height,eff_px){
                let key=(s.to_owned(),width,height,eff_px,weight,name,ink,flags);
                TEXT_CACHE.with(|cache|{
                    let mut cache=cache.borrow_mut();
                    if let Some(mask)=cache.0.get(&key){
                        return mask.blend_label(self.dc,r.0,r.1);
                    }
                    let render=|size|Surface::label_mask(self.dc,P(width,height),ss,
                        cached_font_q(size*ss,weight,name,4),&text,flags,ink);
                    let mask=render(eff_px).or_else(||{
                        if dir && align&4==0 && eff_px>9 {render(eff_px-2)}else{None}
                    });
                    let Some(mask)=mask else{return false};
                    let area=i64::from(width)*i64::from(height);
                    if cache.0.len()>=320 || cache.1+area>6_000_000{
                        cache.0.clear();
                        cache.1=0;
                    }
                    let ok=mask.blend_label(self.dc,r.0,r.1);
                    cache.0.insert(key,mask);
                    cache.1+=area;
                    ok
                })
            }else{false};
            if !done{
                SetTextColor(self.dc,rgb(ink));
                DrawTextW(self.dc,text.as_ptr(),-1,&mut r,flags);
            }
            SelectObject(self.dc,old);
        }
    }
    pub fn wrapped_height(&self,text:&str,width:i32,size:i32,weight:i32)->i32{
        self.wrapped_extent(text,width,size,weight,false).ceil() as i32
    }
    pub fn wrapped_extent(&self,text:&str,width:i32,size:i32,weight:i32,single:bool)->f64{
        let (name,weight)=self.text_style(text,size,weight,"Segoe UI");
        let px=self.text_px(size);
        let ss=sample_scale(self.px(width),1,px).unwrap_or(1);
        let mut r=R(0,0,self.px(width)*ss,0);
        unsafe{
            let old=SelectObject(self.dc,cached_font_q(px*ss,weight,name,4));
            let run=if single{"Ag"}else{text};
            let rtl=text.chars().find(|c|c.is_alphabetic()).is_some_and(|c|matches!(c,'\u{590}'..='\u{8ff}'|'\u{fb1d}'..='\u{fefc}'));
            DrawTextW(self.dc,w(run).as_ptr(),-1,&mut r,0xc10|0x2000|if rtl{0x20000}else{0});
            SelectObject(self.dc,old);
        }
        let units=self.dpi*ss;
        r.3 as f64*96./units as f64
    }
    pub fn measure(&mut self,s:&str,size:i32,weight:i32,name:&'static str)->i32{
        if s.is_empty(){return 0}
        let px=self.text_px(size);
        let (name,weight)=self.text_style(s,size,weight,name);
        unsafe{
            let f=cached_font_q(px,weight,name,4);
            let old=SelectObject(self.dc,f);
            let mut extent=P(0,0);
            let w=crate::win::w(s);
            GetTextExtentPoint32W(self.dc,w.as_ptr(),(w.len()-1) as i32,&mut extent);
            SelectObject(self.dc,old);
            extent.0*96/self.dpi.max(1)
        }
    }
    /// One highlighted code line, always LTR in the embedded face.
    /// Returns the
    /// x just past the last token. Bounded: caller caps line length.
    pub fn code_line(&mut self,x:i32,y:i32,line:&str,lang:&str,size:i32)->i32{
        let mut cx=x;
        for (tok,kind) in crate::rich::highlight(line,lang){
            let light=self.theme==1;
            let color=match kind{
                crate::rich::Tok::Keyword=>0x020202,
                crate::rich::Tok::Str=>if light{0x1a7f37}else{0x7fb069},
                crate::rich::Tok::Num=>if light{0xb45309}else{0xe0a458},
                crate::rich::Tok::Comment=>0xc7c7c7,
                crate::rich::Tok::Type=>if light{0x0969da}else{0x6cb6ff},
                crate::rich::Tok::Punct=>0xc7c7c7,
                crate::rich::Tok::Plain=>0xffffff,
            };
            let face=crate::fonts::face(self.arabic);
            let w=self.measure(&tok,size,500,face);
            if !tok.trim().is_empty(){
                self.face(R(cx,y,cx+w+2,y+size+8),&tok,size,500,color,0,face);
            }
            cx+=w;
        }
        cx
    }
    // The image exclusion must follow the actual rounded, scrolled clip.
    // Marking its bounding box made the untouched corners opaque black.
    fn mark_image(&self,R(x,y,b,h):R,cw:i32,ch:i32){
        if !self.is_glass(){return}
        #[link(name="gdi32")]
        extern "system" {
            fn GetClipRgn(dc:H,region:H)->i32;
            fn GetRegionData(region:H,size:u32,data:*mut u32)->u32;
        }
        let (left,top)=((x+b-cw)/2,(y+h-ch)/2);
        unsafe{
            let clip=CreateRectRgn(0,0,0,0);
            if clip==0{return}
            let size=if GetClipRgn(self.dc,clip)==1{
                GetRegionData(clip,0,std::ptr::null_mut())
            }else{0};
            // RGNDATAHEADER is eight DWORDs followed by RECTs.
            let mut data=vec![0u32;(size as usize).div_ceil(4)];
            let ok=size>=32 && GetRegionData(clip,size,data.as_mut_ptr())==size;
            DeleteObject(clip);
            if !ok{return}
            let mut images=self.image_regions.borrow_mut();
            for span in data[8..].chunks_exact(4).take(data[2] as usize){
                let l=left.max(span[0] as i32);
                let t=top.max(span[1] as i32);
                let r=(left+cw).min(span[2] as i32);
                let bottom=(top+ch).min(span[3] as i32);
                if l<r && t<bottom{images.push(R(l,t,r,bottom));}
            }
        }
    }
    pub fn image(&self,r:R,p:&[u8],radius:i32,contain:bool){
        self.draw_bitmap(r,p,radius,contain,false)
    }
    pub fn decoration(&self,r:R,p:&[u8],radius:i32){
        let n=self.image_regions.borrow().len();
        self.draw_bitmap(r,p,radius,true,true);
        self.image_regions.borrow_mut().truncate(n);
    }
    fn draw_bitmap(&self,r:R,p:&[u8],radius:i32,contain:bool,stretch:bool){
        let (iw,ih)=(dim(p,16) as f64,dim(p,20) as f64);
        if iw<1. || ih<1. || iw*ih>40_000_000.{return}
        let R(x,y,b,h)=self.rect(r);
        if !self.phys_visible(x,y,b,h){return}
        let sx=(b-x) as f64/iw;let sy=(h-y) as f64/ih;
        let k=if contain{sx.min(sy)}else{sx.max(sy)};
        let (cw,ch)=if stretch{(b-x,h-y)}else{((iw*k).round() as i32,(ih*k).round() as i32)};
        if cw<1 || ch<1{return}
        let d=self.px(2*radius);
        unsafe{
            SaveDC(self.dc);
            let region=CreateRoundRectRgn(x,y,b+1,h+1,d,d);
            ExtSelectClipRgn(self.dc,region,1);DeleteObject(region);
            let dc=self.dc;
            let draw=move |img:H|{
                let mut g=0;
                if GdipCreateFromHDC(dc,&mut g)==0{
                    GdipSetInterpolationMode(g,7);
                    let drawn=GdipDrawImageRectI(g,img,(x+b-cw)/2,(y+h-ch)/2,cw,ch)==0;
                    if drawn{self.mark_image(R(x,y,b,h),cw,ch);}
                    GdipDeleteGraphics(g);
                }
            };
            // Cached thumbnail at the exact draw size; the PNG is decoded
            // only on a cache miss. Oversized/failed thumbnails fall back
            // to decoding and scaling the full image as before.
            if !io::with_thumbnail(p,cw,ch,draw){
                io::with_image(p,draw);
            }
            RestoreDC(self.dc,-1);
        }
    }
    /// Thumbnail of an image *file* (file card / preview), contain-fit
    /// into `r` with rounded corners. False when the file is not a
    /// decodable image, so the caller keeps its file tile. Decoding
    /// happens once per file+box in io's LRU cache, never per paint.
    pub fn image_file(&self,r:R,path:&str,radius:i32)->bool{
        let R(x,y,b,h)=self.rect(r);
        if b<=x || h<=y || !self.phys_visible(x,y,b,h){return false}
        let d=self.px(2*radius);
        unsafe{
            SaveDC(self.dc);
            let region=CreateRoundRectRgn(x,y,b+1,h+1,d,d);
            ExtSelectClipRgn(self.dc,region,1);DeleteObject(region);
            let dc=self.dc;
            let ok=io::with_file_image(path,b-x,h-y,true,|img,cw,ch|{
                let mut g=0;
                if GdipCreateFromHDC(dc,&mut g)==0{
                    GdipSetInterpolationMode(g,7);
                    let drawn=GdipDrawImageRectI(g,img,(x+b-cw)/2,(y+h-ch)/2,cw,ch)==0;
                    if drawn{self.mark_image(R(x,y,b,h),cw,ch);}
                    GdipDeleteGraphics(g);
                }
            });
            RestoreDC(self.dc,-1);
            ok
        }
    }
}
impl Drop for Canvas{
    fn drop(&mut self){unsafe{
        // Dirty-rect blit: only the invalidated region reaches the screen.
        let b=self.blit;
        let (x,y)=(b.0.clamp(0,self.width),b.1.clamp(0,self.height));
        let (w,h)=((b.2-x).clamp(0,self.width-x),(b.3-y).clamp(0,self.height-y));
        if !self.presented&&w>0&&h>0{BitBlt(self.dest,x,y,w,h,self.dc,x,y,0x00cc0020);}
        let emoji=self.emoji.take();
        let kept=SURFACE.with(|s|{
            let mut slot=s.borrow_mut();
            if slot.is_none(){
                *slot=Some((self.dc,self.bmp,self.old,self.width,self.height,emoji));
                true
            }else{false}
        });
        if !kept{
            crate::art::release_surface(self.dc);SelectObject(self.dc,self.old);DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }}
}

#[cfg(test)]
mod tests{
    use super::Canvas;
    fn lum(c:u32)->f64{
        let f=|s:u32|{let v=((c>>s)&255) as f64/255.;
            if v<=0.03928{v/12.92}else{((v+0.055)/1.055).powf(2.4)}};
        0.2126*f(16)+0.7152*f(8)+0.0722*f(0)
    }
    fn contrast(a:u32,b:u32)->f64{
        let (x,y)=(lum(a),lum(b));
        (x.max(y)+0.05)/(x.min(y)+0.05)
    }
    #[test]
    fn every_theme_meets_contrast_on_every_surface(){
        for theme in 0..3{
            let p=Canvas::palette_for(theme);
            for surface in &p[0..5]{
                assert!(contrast(*surface,p[5])>=4.5,"theme {theme} ink");
            }
            // Muted is secondary text, held to >=3:1 on surfaces.
            assert!(contrast(p[0],p[6])>=3.,"theme {theme} muted on bg");
            assert!(contrast(p[2],p[6])>=3.,"theme {theme} muted on card");
            // Accent is white on dark / near-black on light (UI:
            // no violet, no red); held to >=3:1 as a UI fill.
            assert!(contrast(p[7],p[8])>=3.,"theme {theme} on-accent");
            assert!(contrast(p[7],p[2])>=3.,"theme {theme} accent on card");
            // Elevation bg->panel->card steps one way; hover/pressed
            // step back the other way, so states read as pressed-in.
            let l:Vec<f64>=p[0..5].iter().map(|c|lum(*c)).collect();
            // Card must step away from bg.
            let dir=(l[2]-l[0]).signum();
            assert!(dir!=0.&&(l[2]-l[1])*dir>=0.,
                "theme {theme} elevation {l:?}");
            let toward=(lum(p[5])-l[2]).signum();
            assert!((l[3]-l[2])*toward>=0.&&(l[4]-l[3])*toward>=0.,
                "theme {theme} states {l:?}");
        }
    }
    #[test]
    fn original_dark_and_light_palettes(){
        // Dark = upstream tokens.css exactly.
        let d=Canvas::palette_for(0);
        assert_eq!((d[0],d[1],d[2],d[3],d[4],d[5],d[6],d[7],d[9],d[10]),
            (0x000000,0x0c0c10,0x141414,0x1c1c1c,0x262626,0xffffff,0xc7c7c7,0xffffff,0x1f1f1f,0x262626));
        let l=Canvas::palette_for(1);
        assert_eq!((l[0],l[2],l[3],l[5],l[7]),
            (0xe8e8ee,0xffffff,0xe2e2e9,0x111111,0x111111));
        // Glass is its own dark mode; any stale coloured-theme value
        // that reaches here defensively reads as original dark.
        assert_eq!(Canvas::palette_for(2)[5],0xffffff);
        assert_ne!(Canvas::palette_for(2),d);
        assert_eq!(Canvas::palette_for(3),d);
        assert_eq!(Canvas::palette_for(4),d);
    }
    #[test]
    fn mixed_script_labels_have_antialiased_edges(){
        unsafe{
            let dc=crate::win::GetDC(0);
            let mut g=super::Canvas::new(dc,320,48,96);
            g.presented=true;
            g.set_theme(0);
            g.label(super::R(4,2,200,24),"Copy Anything 123",14,400,0xffffff,0);
            g.label(super::R(4,24,200,46),"نسخ 123",14,400,0xffffff,0);
            let mut fringe=0;let mut ink=0;let mut gray=0;
            for y in 0..48{for x in 0..320{
                let c=super::GetPixel(g.dc,x,y);
                let (r,gg,b)=((c&255) as i32,((c>>8)&255) as i32,((c>>16)&255) as i32);
                if r+gg+b>60{ink+=1;}
                if (r-gg).abs()>28||(gg-b).abs()>28{fringe+=1;}
                if r>40&&r<215&&(r-gg).abs()<=28{gray+=1;}
            }}
            drop(g);
crate::win::ReleaseDC(0,dc);
            assert!(ink>200,"ink {ink}");
            assert!(fringe>20||gray>40,"no AA: fringe {fringe} gray {gray} ink {ink}");
        }
    }
    #[test]
    fn position_label_keeps_ink_inside_its_button(){
        unsafe{
            let dc=crate::win::GetDC(0);
            for dpi in [96,120,144,192]{
                let mut g=Canvas::new(dc,220,90,dpi);
                g.presented=true;g.set_theme(2);g.ui_arabic=true;
                for face in [0,11]{for scale in [80,100,125]{
                    g.arabic=face;g.scale=scale;
                    let label=super::R(0,0,66,24);
                    g.round_raw(label,0,0x101010);
                    g.label(label,"الموضع",14,600,0xffffff,1);
                    let mut count=0;
                    for y in 0..g.px(24){for x in 0..g.px(66){
                        if super::GetPixel(g.dc,x,y)&255>45{
                            count+=1;
                            assert!(x>0&&y>0&&x<g.px(66)-1&&y<g.px(24)-1,"{face} {dpi} {scale}: {x},{y}");
                        }
                    }}
                    assert!(count>30);
                }}
            }
            crate::win::ReleaseDC(0,dc);
        }
    }
    #[test]
    fn arabic_marks_fit_short_glass_buttons(){
        unsafe {
            let dc=crate::win::GetDC(0);
            for dpi in [96,120,144,192]{
                let mut g=Canvas::new(dc,440,90,dpi);
                g.presented=true;
                for scale in [80,100,125]{
                    g.set_theme(2);g.scale=scale;
                    g.label(super::R(0,0,190,24),"نَسْخُ النَّصِّ والتَّعْتِيمِ ١٢٣",14,600,0xffffff,1);
                    let count=|y|(0..g.px(190)).filter(|&x|super::GetPixel(g.dc,x,y)&255>72).count();
                    assert_eq!(count(0)+count(g.px(24)-1),0,"{dpi} {scale}");
                    assert!((0..g.px(24)).map(count).sum::<usize>()>55);
                }
            }
            crate::win::ReleaseDC(0,dc);
        }
    }
    #[test]
    fn arabic_coverage_survives_fractional_dpi_and_background_changes(){
        unsafe{
            let dc=crate::win::GetDC(0);
            for dpi in [96,120,144,192]{
                let mut g=Canvas::new(dc,480,96,dpi);
                g.presented=true; // Offscreen only.
                g.set_theme(2);
                g.scale=125;
                let label=super::R(0,0,220,44);
                let draw=|g:&mut Canvas|g.label(label,"نَسْخُ النَّصِّ ١٢٣",15,500,0xffffff,1);
                let mut first=Vec::new();
                for base in [16u32,96]{
                    g.round_raw(label,0,base*0x010101);
                    draw(&mut g);
                    let mut edges=0;
                    let mut ink=0;
                    let mut index=0;
                    for y in 0..g.px(44){for x in 0..g.px(220){
                        let c=super::GetPixel(g.dc,x,y);
                        let v=c&255;
                        assert_eq!(c,v*0x010101,"colour fringe at {dpi} DPI");
                        assert!(v>=base);
                        if v>base+4 && v<250{edges+=1}
                        if v>=250{ink+=1}
                        if base==16{first.push(v)}else{
                            let expected=96+(first[index]-16)*159/239;
                            assert!(v.abs_diff(expected)<=2,"cache repainted the background");
                        }
                        index+=1;
                    }}
                    assert!(edges>40 && ink>20,"{edges} edges and {ink} ink at {dpi} DPI");
                }
            }
            crate::win::ReleaseDC(0,dc);
        }
    }

    #[test]
    fn thumbnail_exclusion_respects_rounded_and_scrolled_clip(){
        unsafe{
            let dc=crate::win::GetDC(0);
            let mut g=Canvas::new(dc,100,80,144);
            g.presented=true;
            g.set_theme(2);
            let clip=super::CreateRoundRectRgn(0,0,100,80,32,32);
            super::SelectClipRgn(g.dc,clip);
            super::DeleteObject(clip);
            g.clip_phys(super::R(0,0,80,80));
            g.mark_image(super::R(0,0,100,80),100,80);
            let marked=|x,y|g.image_regions.borrow().iter().any(|&super::R(l,t,r,b)|
                x>=l && x<r && y>=t && y<b);
            assert!(marked(40,40) && marked(5,40));
            assert!(!marked(0,0) && !marked(0,79) && !marked(85,40));
            drop(g);
            crate::win::ReleaseDC(0,dc);
        }
    }

    #[test]
    fn dpi_px_rounds_half_away_from_zero(){
        assert_eq!(super::dpi_px(10,96),10);
        assert_eq!(super::dpi_px(10,144),15);
        assert_eq!(super::dpi_px(1,144),2);
        assert_eq!(super::dpi_px(-1,144),-2);
        assert_eq!(super::dpi_px(3,120),4);
    }
    #[test]
    fn mix_blends_endpoints_and_midpoint(){
        assert_eq!(Canvas::mix(0x000000,0xffffff,0),0x000000);
        assert_eq!(Canvas::mix(0x000000,0xffffff,100),0xffffff);
        assert_eq!(Canvas::mix(0x000000,0xffffff,50),0x808080);
    }
    #[test]
    fn bench_label_frames(){
        unsafe{
            let dc=crate::win::GetDC(0);
            let mut g=super::Canvas::new(dc,360,720,96);
            g.presented=true;
            g.set_theme(1);g.backdrop(360,720);
            let labels=["المشاكل اللي قلتها ولسه ما اتصلحت","Copy Anything 12345","حجم النص داخل البطاقات","Settings appearance behaviour","تم النسخ بنجاح","365 x 738 - 79 KB"];
            let t0=std::time::Instant::now();
            for frame in 0..30{
                g.backdrop(360,720);
                for i in 0..40{
                    let y=10+i as i32*17;
                    g.label(super::R(15,y,345,y+16),labels[(i+frame)%labels.len()],13,500,0xffffff,2);
                }
            }
            println!("BENCH 30 frames x 40 labels: {} ms",t0.elapsed().as_millis());
            drop(g);crate::win::ReleaseDC(0,dc);
        }
    }
}
