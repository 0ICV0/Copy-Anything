//! Double-buffered drawing, in 96-DPI logical units.
use crate::{io,model::*,native::*,win::*};
use std::{cell::RefCell,collections::HashMap};
#[link(name="msimg32")]
extern "system"{fn TransparentBlt(d:H,x:i32,y:i32,w:i32,h:i32,s:H,a:i32,b:i32,c:i32,e:i32,key:u32)->i32;}
thread_local!{
    /// Grain pattern cache: (seed,w,h,ink) -> (dc,bmp,old). A card's
    /// speck field is rendered once, then blitted with a color key
    /// instead of up to 220 one-pixel FillRect calls per frame.
    static GRAIN:RefCell<HashMap<(u32,i32,i32,u32),(H,H,H)>>=RefCell::new(HashMap::new());
    /// Fonts outlive each paint's Canvas; bounded by distinct size/weight/face.
    static FONTS:RefCell<HashMap<(i32,i32,&'static str),H>>=RefCell::new(HashMap::new());
    /// Persistent back-buffer: the memory DC, bitmap and emoji renderer
    /// survive between paints and are reused when the size still matches,
    /// so animation frames do not allocate a full-screen bitmap each time.
    static SURFACE:RefCell<Option<(H,H,H,i32,i32,Option<crate::emoji::ColorText>)>>=const{RefCell::new(None)};
}
fn cached_font(px:i32,weight:i32,name:&'static str)->H{
    FONTS.with(|f|*f.borrow_mut().entry((px,weight,name)).or_insert_with(||unsafe{font(px,weight,name)}))
}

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
    }
impl Canvas {
    pub unsafe fn new(dest:H,width:i32,height:i32,dpi:i32)->Self {
        let cached=SURFACE.with(|s|s.borrow_mut().take());
        let (dc,bmp,old,emoji)=match cached{
            Some((dc,bmp,old,w,h,emoji)) if w==width&&h==height=>(dc,bmp,old,emoji),
            other=>{
                if let Some((dc,bmp,old,_,_,emoji))=other{
                    drop(emoji);crate::art::release_surface(dc);SelectObject(dc,old);DeleteObject(bmp);DeleteDC(dc);
                }
                let dc=CreateCompatibleDC(dest);
                let bmp=CreateCompatibleBitmap(dest,width,height);
                let old=SelectObject(dc,bmp);
                (dc,bmp,old,None)
            }
        };
        SetBkMode(dc,1);
        // The surface DC is reused between paints; drop last paint's
        // dirty-rect clip so this paint starts unclipped.
        SelectClipRgn(dc,0);
        SelectObject(dc,GetStockObject(18));
        SelectObject(dc,GetStockObject(8));
        // No initial fill: set_theme()/ui paint fill the bg next.
        Self{arabic:0,ui_arabic:false,scale:100,theme:0,emoji,dc,dest,bmp,old,width,height,dpi,ox:0,oy:0,zoom:1.,blit:R(0,0,width,height)}
    }
    /// Designed theme palettes: (bg, panel, card, hover, pressed, ink,
    /// muted, accent/button, on-accent, border, track). Every surface
    /// and text role is chosen per theme, not luminance-remapped.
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
    pub fn palette(&self)->[u32;11]{Self::palette_for(self.theme)}
    pub fn palette_for(theme:usize)->[u32;11]{
        match theme{
            1=>[0xf4f4f5,0xffffff,0xffffff,0xe9e9ec,0xdcdce1,0x17171a,0x666666,0x111111,0xffffff,0xdedee3,0xd8d8de],
            2=>[0x0b1220,0x101a2e,0x16213a,0x1e2c4a,0x283a5f,0xe8eefc,0x93a5c8,0xdbe7ff,0x0b1220,0x24365c,0x223356],
            3=>[0x0d1712,0x12211a,0x18281e,0x213729,0x2c4a36,0xe9f5ec,0x93b39c,0xdff3e4,0x0d1712,0x294636,0x264231],
            4=>[0x1a1016,0x22141e,0x2a1a24,0x382434,0x4a3045,0xfff0f6,0xc49ab2,0xffd9ea,0x1a1016,0x452c3e,0x402838],
            _=>[0x101010,0x161616,0x1c1c1c,0x262626,0x333333,0xffffff,0x9a9a9a,0xffffff,0x000000,0x2c2c2c,0x303030],
        }
    }
    pub fn pal(&self,color:u32)->u32{
        let t=self.palette();
        match color{
            0x020202=>t[7],
            0x030303=>t[8],
            0x000000|0x050505|0x0a0a0a|0x0d0d0d|0x101010=>t[0],
            0x151515=>t[1],
            0x141414|0x181818|0x1a1a1a|0x1c1c1c|0x1f1f1f|0x211a34=>t[2],
            0x242424|0x262626|0x2a2a2a=>t[3],
            0x282828=>t[9],
            0x2e2e2e|0x333333|0x383838|0x393939=>t[4],
            0x303030|0x494949|0x575757=>t[10],
            0xffffff|0xf6f1ea|0xebebeb|0xdddddd|0xdadada=>t[5],
            0xc8c8c8|0xc7c7c7|0xbcbcbf|0xb9b9bb|0xa9a9ac|0xa6a6a6|0x99999d|0x949494|0x8a8a8a|0x9a9a9a=>t[6],
            0x8b5cf6=>t[7],
            _=>color,
        }
    }
    pub fn px(&self,n:i32)->i32{(n*self.dpi+48)/96}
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
    pub fn grain(&self,r:R,seed:u32){
        let R(x,y,b,h)=self.rect(r);let (w,hh)=(b-x,h-y);
        if w<24||hh<24||!self.phys_visible(x,y,b,h){return}
        let ink=self.palette()[6];
        if ink==0xff00ff{return}
        let key=(seed,w,hh,ink);
        let dc=GRAIN.with(|c|{
            let mut c=c.borrow_mut();
            if let Some(&(dc,_,_))=c.get(&key){return dc}
            if c.len()>=24{
                for (_,(dc,bmp,old)) in c.drain(){
                    unsafe{SelectObject(dc,old);DeleteObject(bmp);DeleteDC(dc);}
                }
            }
            unsafe{
                let dc=CreateCompatibleDC(self.dc);
                let bmp=CreateCompatibleBitmap(self.dc,w,hh);
                let old=SelectObject(dc,bmp);
                SetDCBrushColor(dc,rgb(0xff00ff));
                FillRect(dc,&R(0,0,w,hh),GetStockObject(18));
                SetDCBrushColor(dc,rgb(ink));
                let n=((w*hh)/900).clamp(24,220);
                for i in 0..n{
                    let mut v=seed^((i as u32).wrapping_mul(0x9e3779b1));
                    v^=v>>15;v=v.wrapping_mul(0x85ebca6b);v^=v>>13;
                    let px=4+(v%(w-8)as u32)as i32;
                    let py=4+((v>>16)%(hh-8)as u32)as i32;
                    FillRect(dc,&R(px,py,px+1,py+1),GetStockObject(18));
                }
                c.insert(key,(dc,bmp,old));
                dc
            }
        });
        unsafe{TransparentBlt(self.dc,x,y,w,hh,dc,0,0,w,hh,rgb(0xff00ff));}
    }
    /// Frosted-glass    /// Frosted-glass file icon: tinted base, lighter top sheen band,
    /// inner hairline and bottom shade — layered, no bitmaps.
    pub fn glass_tile(&self,r:R,color:u32,open:f64){
        self.round_raw(r,10,color);
        let R(x,y,b,h)=r;let hh=h-y;
        // Top sheen.
        self.fade_rect(R(x+2,y+2,b-2,y+hh/2),8,70,0xffffff);
        // Bottom shade for depth.
        self.fade_rect(R(x+2,h-hh/3,b-2,h-2),8,60,0x000000);
        // Inner hairline highlight.
        self.fade_rect(R(x+1,y+1,b-1,y+3),2,90,0xffffff);
        if open>0.01{
            // Folder lid tipping open on hover: a lighter flap whose
            // height grows with `open` (0..1), hinged at the top.
            let flap=((hh as f64)*0.34*open).round() as i32;
            if flap>2{self.fade_rect(R(x+3,y+3,b-3,y+3+flap),6,110,0xffffff);}
        }
    }
    /// Paint an exact color, bypassing theme remapping (theme previews).
    pub fn round_raw(&self,r:R,radius:i32,color:u32){self.round_mapped(r,radius,color)}
    pub fn label(&mut self,r:R,s:&str,size:i32,weight:i32,color:u32,align:u32){
        self.face(r,s,size,weight,color,align,"Segoe UI");
    }
    pub fn glyph(&mut self,r:R,s:&str,size:i32,color:u32){
        if !self.visible(r){return}
        crate::art::icon(self.dc,self.rect(r),s,self.px(size+2),self.pal(color));
    }
    pub fn face(&mut self,r:R,s:&str,size:i32,weight:i32,color:u32,align:u32,name:&'static str){
        if s.is_empty()||!self.visible(r){return}
        let ar=s.chars().any(|c| matches!(c as u32,0x600..=0x6ff|0x750..=0x77f|0xfb50..=0xfdff));
 let name=if ar || (self.ui_arabic && name=="Segoe UI") {crate::fonts::face(self.arabic)}else{name};
 let weight=if name.starts_with("thmanyah"){crate::fonts::weight(if ar&&weight<=400{500}else{weight})}else{weight};
 let px=(self.px(size)*self.scale as i32/100).max(8);
 if name=="Segoe UI Emoji" || s.chars().next().is_some_and(|c|c as u32>=0x1f000||c=='\u{2764}'||c=='\u{203c}'){
 let rect=self.rect(r);
 unsafe{
 if self.emoji.is_none(){self.emoji=crate::emoji::ColorText::new(self.dc,R(0,0,self.width,self.height))}
 if self.emoji.as_mut().is_some_and(|e|e.draw(rect,s,px+2)){return}
 }
 }
        let mut r=self.rect(r);
        let dir=s.chars().find(|c|c.is_alphabetic()).is_some_and(|c|matches!(c,'\u{590}'..='\u{8ff}'|'\u{fb1d}'..='\u{fefc}'));
        if ar{r.1-=self.px(3);r.3+=self.px(3);}
        let flags=0x800|0x8000|0x100|(align&3)|if align&4==4{0x10|0x40000|0x2000}else{0x24}|if dir{0x20000}else{0};
        unsafe{
            let f=cached_font(px,weight,name);
            let old=SelectObject(self.dc,f);
            SetTextColor(self.dc,rgb(self.pal(color)));
            DrawTextW(self.dc,w(s).as_ptr(),-1,&mut r,flags);
            SelectObject(self.dc,old);
        }
    }
    /// Logical width of `s` at the given size/weight/face (for token
    /// advances when drawing highlighted code).
    pub fn wrapped_height(&self,text:&str,width:i32,size:i32,weight:i32)->i32{
        let arabic=self.ui_arabic || text.chars().any(|c|matches!(c as u32,0x600..=0x6ff|0x750..=0x77f|0xfb50..=0xfdff));
        let name=if arabic{crate::fonts::face(self.arabic)}else{"Segoe UI"};
        let weight=if name.starts_with("thmanyah"){crate::fonts::weight(weight)}else{weight};
        let mut r=R(0,0,self.px(width),0);
        unsafe{
            let f=cached_font((self.px(size)*self.scale as i32/100).max(8),weight,name);
            let old=SelectObject(self.dc,f);
            DrawTextW(self.dc,w(text).as_ptr(),-1,&mut r,0xc10|0x2000);
            SelectObject(self.dc,old);
        }
        (r.3*96+self.dpi-1)/self.dpi
    }
    pub fn measure(&mut self,s:&str,size:i32,weight:i32,name:&'static str)->i32{
        if s.is_empty(){return 0}
        let px=(self.px(size)*self.scale as i32/100).max(8);
        unsafe{
            let f=cached_font(px,weight,name);
            let old=SelectObject(self.dc,f);
            let mut extent=P(0,0);
            let w=crate::win::w(s);
            GetTextExtentPoint32W(self.dc,w.as_ptr(),(w.len()-1) as i32,&mut extent);
            SelectObject(self.dc,old);
            extent.0*96/self.dpi.max(1)
        }
    }
    /// One highlighted code line, always LTR in Consolas. Returns the
    /// x just past the last token. Bounded: caller caps line length.
    pub fn code_line(&mut self,x:i32,y:i32,line:&str,lang:&str,size:i32)->i32{
        let mut cx=x;
        for (tok,kind) in crate::rich::highlight(line,lang){
            let color=match kind{
                crate::rich::Tok::Keyword=>0xb18cff,
                crate::rich::Tok::Str=>0x7fb069,
                crate::rich::Tok::Num=>0xe0a458,
                crate::rich::Tok::Comment=>0x9a9a9a,
                crate::rich::Tok::Type=>0x6cb6ff,
                crate::rich::Tok::Punct=>0x9a9a9a,
                crate::rich::Tok::Plain=>0xffffff,
            };
            let w=self.measure(&tok,size,500,"Consolas");
            if !tok.trim().is_empty(){
                self.face(R(cx,y,cx+w+2,y+size+8),&tok,size,500,color,0,"Consolas");
            }
            cx+=w;
        }
        cx
    }
    pub fn image(&self,r:R,p:&[u8],radius:i32,contain:bool){
        let (iw,ih)=(dim(p,16) as f64,dim(p,20) as f64);
        if iw<1. || ih<1. || iw*ih>40_000_000.{return}
        let R(x,y,b,h)=self.rect(r);
        if !self.phys_visible(x,y,b,h){return}
        let sx=(b-x) as f64/iw;let sy=(h-y) as f64/ih;
        let k=if contain{sx.min(sy)}else{sx.max(sy)};
        let (cw,ch)=((iw*k).round() as i32,(ih*k).round() as i32);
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
                    GdipDrawImageRectI(g,img,(x+b-cw)/2,(y+h-ch)/2,cw,ch);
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
    /// Thumbnail of an image *file* (file card / preview), cover-fit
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
            let ok=io::with_file_image(path,b-x,h-y,false,|img,cw,ch|{
                let mut g=0;
                if GdipCreateFromHDC(dc,&mut g)==0{
                    GdipSetInterpolationMode(g,7);
                    GdipDrawImageRectI(g,img,(x+b-cw)/2,(y+h-ch)/2,cw,ch);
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
        if w>0&&h>0{BitBlt(self.dest,x,y,w,h,self.dc,x,y,0x00cc0020);}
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
