use crate::win::*;
#[link(name = "user32")]
extern "system" {
    fn UpdateLayeredWindow(
        h: H,
        screen: H,
        dst: *const P,
        size: *const P,
        src: H,
        origin: *const P,
        key: u32,
        blend: *const u8,
        flags: u32,
    ) -> i32;
}
#[link(name = "gdi32")]
extern "system" {
    fn CreateDIBSection(
        dc: H,
        info: *const u8,
        usage: u32,
        bits: &mut H,
        section: H,
        off: u32,
    ) -> H;
    pub(crate) fn GdiFlush() -> i32;
}

#[link(name = "msimg32")]
extern "system" {
    fn AlphaBlend(dst: H, x: i32, y: i32, w: i32, h: i32,
                  src: H, sx: i32, sy: i32, sw: i32, sh: i32, blend: u32) -> i32;
}

fn premultiply(rgb: u32, a: u32) -> u32 {
    let channel = |shift: u32| ((((rgb >> shift) & 255) * a + 127) / 255) << shift;
    (a << 24) | channel(16) | channel(8) | channel(0)
}

// GDI has flattened the ink against the neutral #101010 backing. Undo
// the part of that backing which is going to be replaced by live glass.
// A single ramp keeps animated grays continuous across palette entries.
fn pixel(value: u32) -> u32 {
    let rgb = value & 0xffffff;
    let (r, g, b) = (rgb >> 16, (rgb >> 8) & 255, rgb & 255);
    let peak = r.max(g).max(b);
    let chroma = peak - r.min(g).min(b);
    let coverage = peak.saturating_sub(16) + chroma * 4;
    if coverage >= 239 {
        return 0xff000000 | rgb;
    }
    let alpha = 72 + (183 * coverage + 119) / 239;
    let matte = (16 * (255 - alpha) + 127) / 255;
    let channel = |c: u32| c.saturating_sub(matte).min(alpha);
    (alpha << 24) | (channel(r) << 16) | (channel(g) << 8) | channel(b)
}

// 2x GPU sample made by examples/bake_glass.rs. Keep corners at 24 DIP,
// stretch only the centre. DWM supplies the moving scene independently.
const OPTICS: &[u8;192*192]=include_bytes!("../assets/optics.bin");
fn optical_axis(i:i32,n:i32,dpi:i32)->usize {
    let d=i.min(n-1-i);
    let sample=((2*d+1)*96/dpi.max(1)).min(95) as usize;
    if 2*i<n {sample} else {191-sample}
}
fn light(p:u32,x:usize,y:usize)->u32 {
    let a=p>>24;
    if a>=200{return p}
    let offset=(OPTICS[y*192+x] as i32-128)*(200-a) as i32/200;
    if offset==0{return p}
    let alpha=(a+offset.unsigned_abs()).min(255);
    let channel=|shift:u32| ((((p>>shift)&255) as i32+offset).clamp(0,alpha as i32) as u32)<<shift;
    (alpha<<24)|channel(16)|channel(8)|channel(0)
}
// The foreground is premultiplied. The GPU has already sampled and
// refracted the scene: never let sharp desktop pixels through a second time.
fn over_glass(ink:u32, glass:u32)->u32{
    let inv=255-(ink>>24);
    let ch=|shift:u32| ((((glass>>shift)&255)*inv+127)/255)<<shift;
    (0xff000000|(ink&0xffffff)) + ch(16)+ch(8)+ch(0)
}

// Use the spare alpha byte for a soft drop shadow until the final composite.
// Only white ink inside label boxes casts it. Alpha 255 belongs to photos.
fn shade_labels(rows:&mut [u32], stride:i32, dirty:R, labels:&[R], offset:i32) {
    let R(x,y,right,bottom)=dirty;
    for &R(l,t,r,b) in labels {
        let left=l.max(x);
        let end=r.min(right);
        if end<=left {continue}
        for j in t.max(y)..b.min(bottom-offset) {
            let row=(j-y)*stride;
            for i in left..end {
                let index=(row+i) as usize;
                let ink=rows[index];
                if ink>>24==255 || (ink&255)<100 {continue}
                let strength=((ink&255).min((ink>>8)&255).min((ink>>16)&255)).saturating_sub(96);
                if strength==0{continue}
                for dx in -1..=1 {
                    if i+dx<x || i+dx>=right {continue}
                    let idx=(row+offset*stride+i+dx) as usize;
                    let shadow=strength/if dx==0{2}else{5};
                    if rows[idx]>>24<shadow {
                        rows[idx]=(rows[idx]&0xffffff)|(shadow<<24);
                    }
                }
            }
        }
    }
}

pub struct Surface {
    pub(crate) dc: H,
    bmp: H,
    old: H,
    bits: H,
    pub(crate) size: P,
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}
impl Surface {
    unsafe fn new(src: H, w: i32, h: i32) -> Option<Self> {
        if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > 16_777_216 {
            return None;
        }
        let info = [40i32, w, -h, 0x00200001, 0, 0, 0, 0, 0, 0];
        let mut bits = 0;
        let dc = CreateCompatibleDC(src);
        if dc == 0 {
            return None;
        }
        let bmp = CreateDIBSection(src, info.as_ptr().cast(), 0, &mut bits, 0, 0);
        if bmp == 0 || bits == 0 {
            DeleteObject(bmp);
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, bmp);
        if old == 0 || old == -1 {
            DeleteObject(bmp);
            DeleteDC(dc);
            return None;
        }
        Some(Self {
            dc,
            bmp,
            old,
            bits,
            size: P(w, h),
        })
    }

    // Render a shaped run once at high resolution. Average exact blocks
    // into a grayscale coverage mask, independent of display smoothing.
    pub(crate) unsafe fn label_mask(
        src: H, P(w, h): P, ss: i32, font: H, text: &[u16], flags: u32, ink: u32,
    ) -> Option<Self> {
        let (sw, sh) = (w * ss, h * ss);
        let pad=if flags&0x20!=0 && flags&0x20000!=0{(sh/2).min(16*ss)}else{0};
        let high = Self::new(src, sw, sh+2*pad)?;
        let mask = Self::new(src, w, h)?;
        let old = SelectObject(high.dc, font);
        if old == 0 || old == -1 {
            return None;
        }
        // Leave bearings at both ends for Arabic joining strokes and final ع.
        let inset=if flags&0x20000!=0 { (sh/9).max(2*ss).min(sw/8) } else { 0 };
        let mut bounds = R(inset, pad, sw-inset, sh+pad);
        let flags=if pad>0{flags|0x100}else{flags}; // DT_NOCLIP inside padded bitmap
        FillRect(high.dc, &R(0,0,sw,sh+2*pad), GetStockObject(4)); // BLACK_BRUSH
        SetBkMode(high.dc, 1);
        SetTextColor(high.dc, 0xffffff);
        let drawn = DrawTextW(high.dc, text.as_ptr(), -1, &mut bounds, flags);
        SelectObject(high.dc, old);
        if drawn == 0 || GdiFlush() == 0 {
            return None;
        }
        let len=(sw*(sh+2*pad)) as usize;
        let raw=std::slice::from_raw_parts(high.bits as *const u32,len);
        // Ink can extend past the font's nominal line box. Move the full
        // run just enough to leave a pixel on either side of its ink.
        let mut start=pad;
        if pad>0{
            let ink_row=|row:&[u32]|row.iter().any(|p|p&0xff00!=0);
            let mut lines=raw.chunks_exact(sw as usize);
            if let Some(first)=lines.position(ink_row){
                let last=raw.chunks_exact(sw as usize).rposition(ink_row).unwrap_or(first);
                let lo=last as i32+1+ss-sh;
                let hi=first as i32-ss;
                if lo>hi {return None}
                start=pad.clamp(lo,hi).clamp(0,2*pad);
            }
        }
        let samples=&raw[(start*sw) as usize..((start+sh)*sw) as usize];
        let out = std::slice::from_raw_parts_mut(mask.bits as *mut u32, (w * h) as usize);
        let (stride, ss) = (sw as usize, ss as usize);
        let count = (ss * ss) as u32;
        for (block, row) in samples.chunks_exact(stride * ss).zip(out.chunks_exact_mut(w as usize)) {
            for (x, pixel) in row.iter_mut().enumerate() {
                let mut sum = 0;
                for line in block.chunks_exact(stride) {
                    for &p in &line[x * ss..(x + 1) * ss] {
                        sum += (p >> 8) & 255;
                    }
                }
                *pixel = premultiply(ink, (sum + count / 2) / count);
            }
        }
        Some(mask)
    }

    pub(crate) unsafe fn blend_label(&self, dst: H, x: i32, y: i32) -> bool {
        let P(w, h) = self.size;
        // AC_SRC_OVER, constant alpha 255, AC_SRC_ALPHA.
        AlphaBlend(dst, x, y, w, h, self.dc, 0, 0, w, h, 0x01ff0000) != 0
    }

    #[cfg(test)]
    pub fn sample(&self) -> &[u32] {
        unsafe {
            std::slice::from_raw_parts(
                self.bits as *const u32,
                (self.size.0 * self.size.1) as usize,
            )
        }
    }
    pub unsafe fn present(
        slot: &mut Option<Self>,
        hwnd: H,
        src: H,
        bounds: R,
        dirty: R,
        images: &[R], labels:&[R], dpi:i32, glass:Option<&[u32]>,
    ) -> bool {
        let R(_, _, w, h) = bounds;
        let fresh = slot.as_ref().is_none_or(|s| s.size != P(w, h));
        if fresh {
            *slot = Self::new(src, w, h)
        }
        let Some(s) = slot else { return false };
        let R(x, y, r, b) = if fresh { bounds } else { dirty };
        let (x, y, r, b) = (x.clamp(0, w), y.clamp(0, h), r.clamp(0, w), b.clamp(0, h));
        if r <= x || b <= y {
            return false;
        }
        if BitBlt(s.dc, x, y, r - x, b - y, src, x, y, 0x00cc0020) == 0 || GdiFlush() == 0 {
            return false;
        }
        let data = std::slice::from_raw_parts_mut(s.bits as *mut u32, (w * h) as usize);
        // Discard undefined GDI alpha, then stamp only the actual image
        // spans. Rounded thumbnails can contribute many small spans.
        let rows = &mut data[(y * w) as usize..(b * w) as usize];
        for row in rows.chunks_exact_mut(w as usize) {
            for v in &mut row[x as usize..r as usize] {
                *v &= 0xffffff;
            }
        }
        for &R(l, t, right, bottom) in images {
            let (left, end) = (l.max(x), right.min(r));
            if left >= end {
                continue;
            }
            for row in t.max(y)..bottom.min(b) {
                let base = (row - y) * w;
                for v in &mut rows[(base + left) as usize..(base + end) as usize] {
                    *v |= 0xff000000;
                }
            }
        }
        shade_labels(rows,w,R(x,y,r,b),labels,crate::canvas::dpi_px(1,dpi).max(1));
        let edge=crate::canvas::dpi_px(32,dpi);
        for (j,row) in rows.chunks_exact_mut(w as usize).enumerate() {
            let py=y+j as i32;
            let sy=optical_axis(py,h,dpi);
            for (k,v) in row[x as usize..r as usize].iter_mut().enumerate() {
                if *v >> 24 != 255 {
                    let shade=*v>>24;
                    *v = pixel(*v);
                    if shade!=0 {
                        // Shadow sits behind the glyph, never over its white strokes.
                        *v+=((255-(*v>>24))*shade/255)<<24;
                    }
                    let px=x+k as i32;
                    if let Some(frame)=glass{
                        *v=over_glass(*v,frame[(py*w+px) as usize]);
                    }else if w>=2*edge && h>=2*edge && (py.min(h-1-py)<edge || px.min(w-1-px)<edge){
                        *v=light(*v,optical_axis(px,w,dpi),sy);
                    }
                }
            }
        }
        let origin = P(0, 0);
        let blend = [0u8, 0, 255, 1];
        UpdateLayeredWindow(
            hwnd,
            0,
            std::ptr::null(),
            &s.size,
            s.dc,
            &origin,
            0,
            blend.as_ptr(),
            2,
        ) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{rgb, DestroyWindow, SetDCBrushColor};
    #[test]
    fn smooth_ink_coverage_over_moving_backdrops() {
        for level in 0..=255u32 {
            let p = pixel(level * 0x010101);
            let a = p >> 24;
            let ink = p & 255;
            assert!(ink <= a);
            assert_eq!(p & 0xffffff, ink * 0x010101);
            if level < 16 {
                continue;
            }
            let previous = pixel((level - 1) * 0x010101);
            assert!(a >= previous >> 24 && a - (previous >> 24) <= 1);
            for bg in [0, 64, 128, 192, 255] {
                let over = |c: u32| (c & 255) + ((255 - (c >> 24)) * bg + 127) / 255;
                assert!(over(p).abs_diff(over(previous)) <= 2);
                // Coverage must follow a white glyph over the same live
                // material, including on a bright background.
                let base = over(pixel(0x101010));
                let expected = base + (255 - base) * (level - 16) / 239;
                assert!(over(p).abs_diff(expected) <= 2);
            }
        }
        assert_eq!(premultiply(0xffffff, 255), 0xffffffff);
        assert_eq!(premultiply(0x804020, 128), 0x80402010);
        assert_eq!(premultiply(0xffffff, 0), 0);
    }

    #[test]
    fn ink_survives_bright_and_dark_backdrops() {
        let pal = crate::canvas::Canvas::palette_for(crate::prefs::THEME_GLASS);
        for &colour in &pal[..5] {
            assert_eq!(colour & 255, (colour >> 16) & 255);
            assert_eq!(colour & 255, (colour >> 8) & 255);
            assert!(pixel(colour) >> 24 < 255);
        }
        assert_eq!(pixel(0xffffff), 0xffffffff);
        assert_eq!(pixel(0xd3dbe6), 0xffd3dbe6);
        assert_eq!(pixel(0x8b5cf6), 0xff8b5cf6);
        assert!(pixel(0x101010) >> 24 < pixel(0x232323) >> 24);
        // Anti-aliased edge near a material stays translucent.
        assert!(pixel(0x1c1c1c) >> 24 < 255);
        assert!(pixel(0x101010) >> 24 >= 56 && pixel(0x101010) >> 24 < 110);
        assert!(pixel(0x232323) >> 24 < 160);
    }
    #[test]
    fn glass_window_updates_only_dirty_pixels_and_preserves_images() {
        unsafe {
            let hwnd = CreateWindowExW(
                0x08080080,
                w("STATIC").as_ptr(),
                w("").as_ptr(),
                0x80000000,
                0,
                0,
                320,
                480,
                0,
                0,
                GetModuleHandleW(0),
                0,
            );
            assert_ne!(hwnd, 0);
            let dc = GetDC(hwnd);
            let mem = CreateCompatibleDC(dc);
            let bmp = CreateCompatibleBitmap(dc, 320, 480);
            let old = SelectObject(mem, bmp);
            let r = R(0, 0, 320, 480);
            let mut surface = None;
            SetDCBrushColor(mem, rgb(0x101010));
            FillRect(mem, &r, GetStockObject(18));
            assert!(
                Surface::present(&mut surface, hwnd, mem, r, r, &[R(0, 0, 8, 8)],&[],96,None),
                "ULW error {}",
                GetLastError()
            );
            let ptr = surface.as_ref().unwrap().bits as *const u32;
            assert_eq!(*ptr, 0xff101010);
            assert_eq!(*ptr.add(8), light(pixel(0x101010),17,1));
            assert_eq!(*ptr.add(320*100+160), pixel(0x101010));
            let untouched=*ptr.add(16);
            SetDCBrushColor(mem, rgb(0xffffff));
            FillRect(mem, &r, GetStockObject(18));
            assert!(Surface::present(
                &mut surface,
                hwnd,
                mem,
                r,
                R(8, 0, 16, 8),
                &[],&[],96,None
            ));
            assert_eq!(ptr, surface.as_ref().unwrap().bits as *const u32);
            assert_eq!(*ptr.add(8), 0xffffffff);
            assert_eq!(*ptr.add(16), untouched);
            drop(surface);
            SelectObject(mem, old);
            DeleteObject(bmp);
            DeleteDC(mem);
            ReleaseDC(hwnd, dc);
            DestroyWindow(hwnd);
        }
    }
}

#[test]
fn letter_shadow_is_soft_and_preserves_photos_and_white_ink(){
    let mut sample=[0x232323;35];
    sample[10]=0xffffff;
    sample[24]=0xffdddddd;
    shade_labels(&mut sample,7,R(0,0,7,5),&[R(1,0,6,5)],1);
    assert_eq!(sample[10],0xffffff);
    assert_eq!(sample[24],0xffdddddd);
    assert!(sample[17]>>24>sample[16]>>24 && sample[16]>>24>0);
    assert_eq!(sample[14]>>24,0);
    assert_eq!(over_glass(pixel(0xffffff),0xaaaaaa),0xffffffff);
}

#[test]
fn optics_respect_dpi_and_leave_ink_intact(){
    assert!(OPTICS.iter().any(|&a|a>150));
    for dpi in [96,120,144,192,240]{
        let n=6*dpi;
        for i in 0..n {
            let x=optical_axis(i,n,dpi);
            assert_eq!(x+optical_axis(n-1-i,n,dpi),191);
            assert_eq!(light(0xffffffff,x,0),0xffffffff);
            let v=light(pixel(0x101010),x,0);
            assert!((v&255)<=v>>24);
        }
    }
}

#[link(name="gdi32")]
extern "system" {
    fn SetStretchBltMode(dc:H,mode:i32)->i32;
    fn SetBrushOrgEx(dc:H,x:i32,y:i32,old:H)->i32;
    fn StretchBlt(dst:H,x:i32,y:i32,w:i32,h:i32,src:H,sx:i32,sy:i32,sw:i32,sh:i32,rop:u32)->i32;
}
impl Surface{
    pub unsafe fn colours(area:R,dpi:i32)->Option<crate::glass_frame::Field>{
        let (w,h)=(area.2-area.0,area.3-area.1);
        if w<1||h<1{return None}
        let step=crate::canvas::dpi_px(16,dpi).max(12);
        let (cols,rows)=((w/step).max(1),(h/step).max(1));
        let dc=GetDC(0);
        if dc==0{return None}
        let field=Self::new(dc,cols,rows).and_then(|mut tile|{
            if SetStretchBltMode(tile.dc,4)==0 || SetBrushOrgEx(tile.dc,0,0,0)==0 ||
                StretchBlt(tile.dc,0,0,cols,rows,dc,area.0,area.1,w,h,0xcc0020)==0 || GdiFlush()==0{return None}
            let pixels=tile.rgba();
            for p in pixels.chunks_exact_mut(4){
                p.swap(0,2);p[3]=255;
                // Reserve contrast for white text even at the clear end of
                // the tint slider. Keep the hue, including on bright pages.
                let luma=(54*p[0] as u32+183*p[1] as u32+19*p[2] as u32)>>8;
                if luma>112{
                    let target=112+(luma-112)/6;
                    for c in &mut p[..3]{*c=(*c as u32*target/luma) as u8;}
                }
            }
            Some(crate::glass_frame::Field{size:P(cols,rows),rgba:pixels.to_vec()})
        });
        ReleaseDC(0,dc);
        field
    }
    pub unsafe fn tile(dc:H,w:i32,h:i32)->Option<Self>{Self::new(dc,w,h)}
    pub unsafe fn blit_frame(dc:H,w:i32,h:i32,frame:&[u32]){
        if frame.len()!=(w*h) as usize{return}
        if let Some(tile)=Self::new(dc,w,h){
            std::ptr::copy_nonoverlapping(frame.as_ptr(),tile.bits as *mut u32,frame.len());
            BitBlt(dc,0,0,w,h,tile.dc,0,0,0xcc0020);
        }
    }
    pub unsafe fn capture_card(&mut self,dc:H,r:R)->bool{
        let w=r.2-r.0;
        let h=r.3-r.1;
        let pad=(h*8+15)/30;
        if w<=0||h<=0||r.0<pad||r.1<pad{return false}
        if StretchBlt(self.dc,0,0,self.size.0,self.size.1,dc,r.0-pad,r.1-pad,w+2*pad,h+2*pad,0xcc0020)==0||GdiFlush()==0{return false}
        for p in self.rgba().chunks_exact_mut(4){p.swap(0,2);p[3]=255;}
        true
    }
    pub unsafe fn rgba(&mut self)->&mut [u8]{
        std::slice::from_raw_parts_mut(self.bits as *mut u8,(self.size.0*self.size.1*4) as usize)
    }
    pub unsafe fn draw_lens(&mut self,frame:&[u8],dc:H,r:R)->bool{
        if frame.len()!=self.rgba().len(){return false}
        self.rgba().copy_from_slice(frame);
        for p in self.rgba().chunks_exact_mut(4){p.swap(0,2);}
        let h=r.3-r.1;
        let region=CreateRoundRectRgn(r.0,r.1,r.2+1,r.3+1,h,h);
        if region==0{return false}
        if crate::native::SaveDC(dc)==0{DeleteObject(region);return false}
        let ok=crate::native::ExtSelectClipRgn(dc,region,1)!=0 && StretchBlt(dc,r.0,r.1,r.2-r.0,h,self.dc,16,16,self.size.0-32,self.size.1-32,0xcc0020)!=0;
        crate::native::RestoreDC(dc,-1);DeleteObject(region);ok
    }
}
