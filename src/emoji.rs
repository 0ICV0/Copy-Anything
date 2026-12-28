// ID2D1DCRenderTarget + DirectWrite. Only create resources when displaying emoji.
use crate::win::*;
#[link(name="d2d1")]
extern "system"{fn D2D1CreateFactory(kind:u32,id:*const u8,opt:H,out:&mut H)->i32;}
#[link(name="dwrite")]
extern "system"{fn DWriteCreateFactory(kind:u32,id:*const u8,out:&mut H)->i32;}
struct Com(H);
unsafe fn slot(p:H,i:usize)->H{*(*(p as *const *const H)).add(i)}
impl Drop for Com{fn drop(&mut self){if self.0!=0{unsafe{
 let release:unsafe extern "system" fn(H)->u32=std::mem::transmute(slot(self.0,2));release(self.0);
}}}}
macro_rules! com {($obj:expr,$idx:expr,$($typ:ty=>$arg:expr),*)=>{{
 let f:unsafe extern "system" fn(H,$($typ),*)->i32=std::mem::transmute(slot($obj,$idx));
 f($obj,$($arg),*)
}}}
pub struct ColorText{target:Com,brush:Com,write:Com,formats:std::collections::HashMap<i32,Com>}
impl ColorText{
 pub unsafe fn new(dc:H,bounds:R)->Option<Self>{
 let (mut factory,mut target,mut brush,mut write)=(Com(0),Com(0),Com(0),Com(0));
 let id=[0x06152247u32,0x465a6f50,0x8b114592,0x07603bfd];
 let wid=[0xb859ee5au32,0x4b5bd838,0xdc1ae8a2,0x48db937d];
 if D2D1CreateFactory(0,id.as_ptr().cast(),0,&mut factory.0)<0 || DWriteCreateFactory(0,wid.as_ptr().cast(),&mut write.0)<0{return None}
 let props=[1u32,87,3,96f32.to_bits(),96f32.to_bits(),0,0];
 if com!(factory.0,16,*const u32=>props.as_ptr(),&mut H=>&mut target.0)<0{return None}
 if com!(target.0,57,H=>dc,&R=>&bounds)<0{return None}
 if com!(target.0,8,*const f32=>[1f32;4].as_ptr(),H=>0,&mut H=>&mut brush.0)<0{return None}
 Some(Self{target,brush,write,formats:Default::default()})
 }
 pub unsafe fn draw(&mut self,r:R,s:&str,size:i32)->bool{
 if !self.formats.contains_key(&size){
 let mut fmt=Com(0);
 if com!(self.write.0,15,W=>w("Segoe UI Emoji").as_ptr(),H=>0,u32=>400,u32=>0,u32=>5,f32=>size as f32,W=>w("en-US").as_ptr(),&mut H=>&mut fmt.0)<0{return false}
 com!(fmt.0,3,u32=>2);com!(fmt.0,4,u32=>2);com!(fmt.0,5,u32=>1);
 self.formats.insert(size,fmt);
 }
 let rt=self.target.0;
 let begin:unsafe extern "system" fn(H)=std::mem::transmute(slot(rt,48));
 let text:unsafe extern "system" fn(H,W,u32,H,*const f32,H,u32,u32)=std::mem::transmute(slot(rt,27));
 let rect=[r.0 as f32,r.1 as f32,r.2 as f32,r.3 as f32];
 let chars=w(s);
 begin(rt);
 text(rt,chars.as_ptr(),(chars.len()-1) as u32,self.formats[&size].0,rect.as_ptr(),self.brush.0,6,0);
 com!(rt,49,H=>0,H=>0)>=0
 }
}
