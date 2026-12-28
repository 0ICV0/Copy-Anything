use crate::{win::*};
#[link(name="gdiplus")]
extern "system" {
 fn GdipCreatePath(mode:i32,p:&mut H)->i32;
 fn GdipAddPathPolygon(p:H,pts:*const [f32;2],n:i32)->i32;
 fn GdipAddPathArc(p:H,x:f32,y:f32,width:f32,height:f32,start:f32,sweep:f32)->i32;
 fn GdipClosePathFigure(p:H)->i32;
 fn GdipDeletePath(p:H)->i32;
 fn GdipSetSmoothingMode(g:H,m:i32)->i32;
 fn GdipCreateSolidFill(rgb:u32,b:&mut H)->i32;
 fn GdipDeleteBrush(b:H)->i32;
 fn GdipFillPath(g:H,b:H,p:H)->i32;
 fn GdipResetPath(p:H)->i32;
 fn GdipSetSolidFillColor(b:H,rgb:u32)->i32;
 fn GdipSetClipHrgn(g:H,rgn:H,mode:i32)->i32;
 fn GdipResetClip(g:H)->i32;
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
fn fill(dc:H,argb:u32,shape:impl FnOnce(H)){
 unsafe{
 GDIP.with(|c|{
  let mut c=c.borrow_mut();
  if c.0!=dc{
   if c.1!=0{GdipDeleteGraphics(c.1);}
   c.0=dc;c.1=0;
   // GDI+ inherits the initial HDC clip as an immutable limit.
   // A partial first repaint must not constrain later frames.
   if c.4==0{c.4=CreateRectRgn(0,0,0,0);}
   let clipped=GetClipRgn(dc,c.4)==1;
   if clipped{SelectClipRgn(dc,0);}
   let status=GdipCreateFromHDC(dc,&mut c.1);
   if clipped{SelectClipRgn(dc,c.4);}
   if status!=0{c.0=0;return}
   GdipSetSmoothingMode(c.1,4);
  }
  if c.2==0&&GdipCreatePath(1,&mut c.2)!=0{return}
  if c.3==0&&GdipCreateSolidFill(argb,&mut c.3)!=0{return}
  if c.4==0{c.4=CreateRectRgn(0,0,0,0);}
  // Sync clip: GetClipRgn returns 1 with a clip, 0 without, -1 error.
  match GetClipRgn(dc,c.4){
   1=>{GdipSetClipHrgn(c.1,c.4,0);}
   _=>{GdipResetClip(c.1);}
  }
  GdipResetPath(c.2);
  shape(c.2);
  GdipSetSolidFillColor(c.3,argb);
  GdipFillPath(c.1,c.3,c.2);
 });
 }
}
fn draw(dc:H,color:u32,shape:impl FnOnce(H)){
 fill(dc,color|0xff000000,shape);
}
/// Fill a rounded rect with an explicit alpha (veils, shadows, fades).
pub fn panel_alpha(dc:H,R(x,y,b,h):R,d:i32,alpha:u32,color:u32){
 let d=d.min(b-x).min(h-y);
 fill(dc,(alpha.min(255)<<24)|(color&0xffffff),|path|unsafe{
 if d==0{
  let pts=[[x as f32,y as f32],[b as f32,y as f32],[b as f32,h as f32],[x as f32,h as f32]];
  GdipAddPathPolygon(path,pts.as_ptr(),4);
 }else{
  for (a,t,start) in [(x,y,180),(b-d,y,270),(b-d,h-d,0),(x,h-d,90)]{
   GdipAddPathArc(path,a as f32-0.5,t as f32-0.5,d as f32,d as f32,start as f32,90.);
  }
 }
 GdipClosePathFigure(path);
 });
}
pub fn panel(dc:H,R(x,y,b,h):R,d:i32,color:u32){
 let d=d.min(b-x).min(h-y);
 draw(dc,color,|p|unsafe{
 for (a,t,start) in [(x,y,180),(b-d,y,270),(b-d,h-d,0),(x,h-d,90)]{
 GdipAddPathArc(p,a as f32-0.5,t as f32-0.5,d as f32,d as f32,start as f32,90.);
 }
 GdipClosePathFigure(p);
 });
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
