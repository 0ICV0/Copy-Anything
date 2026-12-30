use crate::{win::*};
#[link(name="gdiplus")]
extern "system" {
 fn GdipCreatePath(mode:i32,p:&mut H)->i32;
 fn GdipAddPathPolygon(p:H,pts:*const [f32;2],n:i32)->i32;
 fn GdipAddPathArc(p:H,x:f32,y:f32,width:f32,height:f32,start:f32,sweep:f32)->i32;
 fn GdipClosePathFigure(p:H)->i32;
 fn GdipDeletePath(p:H)->i32;
 fn GdipSetSmoothingMode(g:H,m:i32)->i32;
 fn GdipSetPixelOffsetMode(g:H,m:i32)->i32;
 fn GdipCreateSolidFill(rgb:u32,b:&mut H)->i32;
 fn GdipDeleteBrush(b:H)->i32;
 fn GdipFillPath(g:H,b:H,p:H)->i32;
 fn GdipResetPath(p:H)->i32;
 fn GdipSetSolidFillColor(b:H,rgb:u32)->i32;
 fn GdipSetClipHrgn(g:H,rgn:H,mode:i32)->i32;
 fn GdipResetClip(g:H)->i32;
 fn GdipSetClipPath(g:H,p:H,mode:i32)->i32;
 fn GdipCreateLineBrush(p1:*const [f32;2],p2:*const [f32;2],c1:u32,c2:u32,wrap:i32,b:&mut H)->i32;
 fn GdipCreatePen1(color:u32,width:f32,unit:i32,pen:&mut H)->i32;
 fn GdipDeletePen(p:H)->i32;
 fn GdipDrawPath(g:H,pen:H,p:H)->i32;
}
#[link(name="gdi32")]
extern "system" {
 fn CreateRectRgn(x:i32,y:i32,b:i32,h:i32)->H;
 fn GetClipRgn(dc:H,rgn:H)->i32;
}
thread_local!{
 /// Reused GDI+ objects: creating Graphics+Path+Brush per rounded
 /// rect/icon/veil was the largest per-frame paint cost (dozens of
 /// shapes per frame). One Graphics per DC, one reset path, one
 /// recolored brush; the DC clip is re-synced before every fill so
 /// dirty-rect and card clipping behave exactly as with fresh objects.
 static GDIP:std::cell::RefCell<(H,H,H,H,H)>=const{std::cell::RefCell::new((0,0,0,0,0))};
}
pub fn release_surface(dc:H){
 GDIP.with(|c|{
  let mut c=c.borrow_mut();
  if c.0==dc && c.1!=0{
   unsafe{GdipDeleteGraphics(c.1);}
   c.0=0;c.1=0;
  }
 });
}
pub fn begin_surface(dc:H){let _=prepare(dc);}
fn sync_clip(g:H,dc:H,rgn:H){
 unsafe{
  match GetClipRgn(dc,rgn){
   1=>{GdipSetClipHrgn(g,rgn,0);}
   _=>{GdipResetClip(g);}
  }
 }
}
/// (graphics, path, solid brush, clip region) bound to `dc`, clip synced.
fn prepare(dc:H)->Option<(H,H,H,H)>{
 GDIP.with(|c|{
  let mut c=c.borrow_mut();
  unsafe{
   if c.0!=dc{
    if c.1!=0{GdipDeleteGraphics(c.1);}
    c.0=dc;c.1=0;
    // A Graphics created while the DC has a dirty clip cannot expand
    // beyond it later, even with ResetClip. Capture the whole surface.
    if c.4==0{c.4=CreateRectRgn(0,0,0,0);}
    let clipped=GetClipRgn(dc,c.4)==1;
    if clipped{SelectClipRgn(dc,0);}
    let status=GdipCreateFromHDC(dc,&mut c.1);
    if clipped{SelectClipRgn(dc,c.4);}
    if status!=0{c.0=0;return None}
    GdipSetSmoothingMode(c.1,4); // AntiAlias
    GdipSetPixelOffsetMode(c.1,2); // Half: crisp axis-aligned edges
   }
   if c.2==0&&GdipCreatePath(1,&mut c.2)!=0{return None}
   if c.3==0&&GdipCreateSolidFill(0,&mut c.3)!=0{return None}
   if c.4==0{c.4=CreateRectRgn(0,0,0,0);}
   sync_clip(c.1,dc,c.4);
   GdipResetPath(c.2);
   Some((c.1,c.2,c.3,c.4))
  }
 })
}
/// Superellipse (continuous) corner point, exponent n=4 — the
/// Liquid Glass Design Spec / article corner: curvature grows
/// gradually into the corner instead of meeting a circular arc at
/// a visible tangent point (Apple `style: .continuous`).
pub fn superellipse_pt(cx:f32,cy:f32,r:f32,deg:f32)->[f32;2]{
 let t=deg.to_radians();let (c,sn)=(t.cos(),t.sin());
 let k=(c.abs().powf(4.)+sn.abs().powf(4.)).powf(-0.25);
 [cx+r*k*c,cy+r*k*sn]
}
fn rounded_path(path:H,R(x,y,b,h):R,d:i32){
 unsafe{
  let d=d.min(b-x).min(h-y);
  if d<=0{
   let pts=[[x as f32,y as f32],[b as f32,y as f32],[b as f32,h as f32],[x as f32,h as f32]];
   GdipAddPathPolygon(path,pts.as_ptr(),4);
  }else{
   // One superellipse outline for every rounded surface: 10
   // samples per corner, straight runs implied between corners.
   let r=d as f32/2.;
   let (x,y,b,h)=(x as f32-0.5,y as f32-0.5,b as f32-0.5,h as f32-0.5);
   let mut pts=[[0f32;2];40];let mut n=0;
   for (cx,cy,start) in [(b-r,y+r,-90.),(b-r,h-r,0.),(x+r,h-r,90.),(x+r,y+r,180.)]{
    for i in 0..10{
     pts[n]=superellipse_pt(cx,cy,r,start+i as f32*10.);n+=1;
    }
   }
   GdipAddPathPolygon(path,pts.as_ptr(),n as i32);
  }
  GdipClosePathFigure(path);
 }
}
#[cfg(test)]
mod tests{
 #[test]
 fn superellipse_corner_is_fuller_than_circle(){
  // At 45 degrees a circle sits at 0.707r; n=4 superellipse at
  // ~0.84r — the continuous-corner fullness the spec requires.
  let p=super::superellipse_pt(0.,0.,100.,45.);
  assert!(p[0]>80.&&p[0]<88.,"{}",p[0]);
  let top=super::superellipse_pt(0.,0.,100.,-90.);
  assert!((top[1]+100.).abs()<0.01&&top[0].abs()<0.01);
 }
}
fn fill(dc:H,argb:u32,shape:impl FnOnce(H)){
 if let Some((g,path,brush,_))=prepare(dc){
  shape(path);
  unsafe{GdipSetSolidFillColor(brush,argb);GdipFillPath(g,brush,path);}
 }
}
fn draw(dc:H,color:u32,shape:impl FnOnce(H)){
 fill(dc,color|0xff000000,shape);
}
/// Fill a rounded rect with an explicit alpha (veils, shadows, fades).
pub fn panel_alpha(dc:H,r:R,d:i32,alpha:u32,color:u32){
 fill(dc,(alpha.min(255)<<24)|(color&0xffffff),|path|rounded_path(path,r,d));
}
pub fn panel(dc:H,r:R,d:i32,color:u32){
 draw(dc,color,|p|rounded_path(p,r,d));
}
/// Hairline rounded border (alpha in the top byte of argb).
pub fn panel_border(dc:H,r:R,d:i32,argb:u32){
 if let Some((g,path,_,_))=prepare(dc){
  rounded_path(path,R(r.0,r.1,r.2-1,r.3-1),d);
  stroke(g,path,argb,1.);
 }
}
fn vgrad(g:H,path:H,x:f32,y0:f32,y1:f32,c1:u32,c2:u32){
 // WrapModeClamp=4: edge colors hold past the gradient ends.
 let (p1,p2)=([x,y0],[x,y1.max(y0+1.)]);
 let mut brush=0;
 unsafe{
  if GdipCreateLineBrush(&p1,&p2,c1,c2,4,&mut brush)==0&&brush!=0{
   GdipFillPath(g,brush,path);
   GdipDeleteBrush(brush);
  }
 }
}
fn stroke(g:H,path:H,argb:u32,width:f32){
 let mut pen=0;
 unsafe{
  if GdipCreatePen1(argb,width,2,&mut pen)==0&&pen!=0{
   GdipDrawPath(g,pen,path);
   GdipDeletePen(pen);
  }
 }
}
/// Liquid-glass surface, simulated inside the opaque GDI back-buffer:
/// soft drop shadow, translucent-feeling vertical gradient (specular
/// light falling from the top edge, shade pooling at the bottom), a
/// diagonal reflection sheen clipped to the shape, a bright inner rim
/// and a themed outer border. This is NOT backdrop blur: the window
/// presents through BitBlt with no alpha channel, so nothing behind
/// the panel can show through (see app::apply_native_glass).
pub fn glass(dc:H,r:R,d:i32,base:u32,border:u32,light:u32,dark:u32,shadow:bool){
 let R(x,y,b,h)=r;
 if b<=x||h<=y{return}
 let Some((g,path,brush,rgn))=prepare(dc) else{return};
 unsafe{
  if shadow{
   GdipResetPath(path);
   rounded_path(path,R(x+1,y+3,b-1,h+2),d);
   GdipSetSolidFillColor(brush,0x38000000);
   GdipFillPath(g,brush,path);
  }
  GdipResetPath(path);
  rounded_path(path,r,d);
  GdipSetSolidFillColor(brush,0xff000000|(base&0xffffff));
  GdipFillPath(g,brush,path);
  let (fx,fy,fh)=(x as f32,y as f32,(h-y) as f32);
  // Specular falloff from the top edge, then bottom shade.
  vgrad(g,path,fx,fy,fy+fh*0.62,(light.min(255)<<24)|0x00ffffff,0x00ffffff);
  vgrad(g,path,fx,fy+fh*0.45,fy+fh,0x00000000,dark.min(255)<<24);
  // Diagonal reflection, clipped to the rounded shape.
  GdipSetClipPath(g,path,0);
  GdipResetPath(path);
  let w=(b-x) as f32;
  let pts=[[fx,fy],[fx+w*0.58,fy],[fx+w*0.24,fy+fh],[fx,fy+fh]];
  GdipAddPathPolygon(path,pts.as_ptr(),4);
  GdipClosePathFigure(path);
  GdipSetSolidFillColor(brush,((light/3).min(255)<<24)|0x00ffffff);
  GdipFillPath(g,brush,path);
  sync_clip(g,dc,rgn);
  // Bright inner rim (the liquid edge catching light), then border.
  GdipResetPath(path);
  rounded_path(path,R(x+1,y+1,b-1,h-1),(d-2).max(0));
  stroke(g,path,((light+70).min(255)<<24)|0x00ffffff,1.);
  GdipResetPath(path);
  rounded_path(path,r,d);
  stroke(g,path,0xd2000000|(border&0xffffff),1.);
 }
}
/// Ambient shelf backdrop: vertical theme gradient, an accent glow
/// washing down from the top and a faint diagonal sheen, so glass
/// surfaces sit on a lit field instead of a flat fill.
pub fn backdrop(dc:H,r:R,top:u32,bg:u32,accent:u32,accent_alpha:u32,sheen_alpha:u32){
 let R(x,y,b,h)=r;
 if b<=x||h<=y{return}
 let Some((g,path,brush,rgn))=prepare(dc) else{return};
 unsafe{
  GdipResetPath(path);
  rounded_path(path,r,0);
  vgrad(g,path,x as f32,y as f32,h as f32,0xff000000|(top&0xffffff),0xff000000|(bg&0xffffff));
  // Accent glow over the top half.
  GdipResetPath(path);
  rounded_path(path,R(x,y,b,y+(h-y)/2),0);
  vgrad(g,path,x as f32,y as f32,(y+(h-y)/2) as f32,
        (accent_alpha.min(255)<<24)|(accent&0xffffff),accent&0xffffff);
  // Diagonal sheen.
  GdipResetPath(path);
  rounded_path(path,r,0);
  GdipSetClipPath(g,path,0);
  GdipResetPath(path);
  let (fx,fy,fw,fh)=(x as f32,y as f32,(b-x) as f32,(h-y) as f32);
  let pts=[[fx,fy],[fx+fw*0.72,fy],[fx+fw*0.30,fy+fh],[fx,fy+fh]];
  GdipAddPathPolygon(path,pts.as_ptr(),4);
  GdipClosePathFigure(path);
  GdipSetSolidFillColor(brush,(sheen_alpha.min(255)<<24)|0x00ffffff);
  GdipFillPath(g,brush,path);
  sync_clip(g,dc,rgn);
 }
}
pub fn icon(dc:H,R(x,y,b,h):R,name:&str,size:i32,color:u32){
 let k=size.min(b-x).min(h-y) as f32/232.;
 let (cx,cy)=((x+b-1) as f32/2.,(y+h-1) as f32/2.);
 let mut bytes=&include_bytes!("../assets/icons.bin")[..];
 while !bytes.is_empty(){
 let len=bytes[0] as usize;
 let hit=&bytes[1..=len]==name.as_bytes();
 let count=bytes[len+1];bytes=&bytes[len+2..];
 let mut lines=Vec::new();
 for _ in 0..count{
 let n=u16::from_le_bytes([bytes[0],bytes[1]]) as usize;
 if hit{lines.push(&bytes[2..2+n*4]);}
 bytes=&bytes[2+n*4..];
 }
 if !hit{continue}
 draw(dc,color,|p|for line in lines{
 let offset=|a,b|(i16::from_le_bytes([a,b]) as f32/32.-128.)*k;
 let mut pts=[[0f32;2];512];let mut n=0;
 for v in line.chunks_exact(4){if n>=512{break}pts[n]=[cx+offset(v[0],v[1]),cy+offset(v[2],v[3])];n+=1;}
 if n>=3{unsafe{GdipAddPathPolygon(p,pts.as_ptr(),n as i32);}}
 });
 return
 }
}

/// Annulus-sector ring as one filled polygon (no pen objects to
/// create per frame): outer arc clockwise from the top, inner arc
/// back. Only painted during the 6s back-to-spot offer.
pub fn ring(dc:H,r:R,frac:f64){ring_c(dc,r,frac,0xe6ffffff)}
pub fn ring_c(dc:H,R(x,y,b,h):R,frac:f64,argb:u32){
 let frac=frac.clamp(0.,1.) as f32;
 if frac<=0.01{return}
 let (cx,cy)=((x+b) as f32/2.,(y+h) as f32/2.);
 let r=((b-x).min(h-y) as f32/2.-1.).max(2.);
 let thick=(r/7.).clamp(1.5,2.5);
 let n=((48.*frac).ceil() as usize).max(2);
 let pt=|i:usize,rad:f32|{
  let a=-std::f32::consts::FRAC_PI_2+std::f32::consts::TAU*frac*(i as f32/n as f32);
  [cx+rad*a.cos(),cy+rad*a.sin()]
 };
 let mut pts:Vec<[f32;2]>=Vec::with_capacity(2*(n+1));
 for i in 0..=n{pts.push(pt(i,r));}
 for i in (0..=n).rev(){pts.push(pt(i,r-thick));}
 fill(dc,argb,|p|unsafe{GdipAddPathPolygon(p,pts.as_ptr(),pts.len() as i32);});
}

/// Copy Anything logo: three stacked layers, drawn vectorially with
/// GDI+ anti-aliasing so it stays crisp at any size. `argb` carries
/// the alpha; lower layers fade so the stack reads at small sizes.
pub fn logo(dc:H,R(x,y,b,h):R,argb:u32){
 let (w,hh)=((b-x) as f32,(h-y) as f32);
 if w<4.||hh<4.{return}
 let cx=x as f32+w/2.;
 let hw=w/2.;
 let lh=hh*0.30;          // one layer's diamond height
 let step=hh*0.26;        // vertical offset between layers
 let a=(argb>>24)&0xff;
 for i in 0..3{
  let top=y as f32+hh*0.04+step*i as f32;
  let fade=[255u32,185,125][i];
  let alpha=(a*fade/255).min(255);
  let col=(alpha<<24)|(argb&0xffffff);
  fill(dc,col,|path|unsafe{
   let pts=[[cx,top],[cx+hw,top+lh/2.],[cx,top+lh],[cx-hw,top+lh/2.]];
   GdipAddPathPolygon(path,pts.as_ptr(),4);
   GdipClosePathFigure(path);
  });
 }
}
