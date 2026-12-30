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
type Key=(String,i32,i32);
pub const READY:u32=0x8000+502;
type Tiles=Vec<(Key,Vec<u8>)>;
struct Worker {
    send:std::sync::mpsc::SyncSender<Vec<Key>>,
    recv:std::sync::mpsc::Receiver<Tiles>,
}
fn worker(hwnd:H)->Option<Worker>{
    use std::sync::mpsc;
    let (send,requests)=mpsc::sync_channel::<Vec<Key>>(1);
    let (results,recv)=mpsc::channel();
    std::thread::Builder::new().name("EmojiGrid".into()).spawn(move||unsafe{
        let mut painter=ColorText::new();
        while let Ok(keys)=requests.recv_timeout(std::time::Duration::from_secs(10)){
            let mut pixels=Vec::new();
            if let Some(p)=&mut painter{
                let dc=GetDC(0);
                if dc!=0{
                    let ok=p.populate(dc,&keys);
                    ReleaseDC(0,dc);
                    if ok && crate::surface::GdiFlush()!=0{
                        for key in keys{
                            if let Some(mut tile)=p.tiles.remove(&key){
                                pixels.push((key,tile.rgba().to_vec()));
                            }
                        }
                    }
                    p.tiles.clear();p.order.clear();p.used=0;
                }
            }
            if results.send(pixels).is_err(){break}
            PostMessageW(hwnd,READY,0,0);
        }
    }).ok()?;
    Some(Worker{send,recv})
}
pub struct ColorText{worker:Option<Worker>,busy:bool,failed:bool,target:Com,tiles:std::collections::HashMap<Key,crate::surface::Surface>,order:std::collections::VecDeque<Key>,used:i32,brush:Com,write:Com,formats:std::collections::HashMap<i32,Com>}
impl ColorText{
 pub fn cache()->Self{
    Self{worker:None,busy:false,failed:false,tiles:Default::default(),order:Default::default(),used:0,
        target:Com(0),brush:Com(0),write:Com(0),formats:Default::default()}
 }
 pub unsafe fn new()->Option<Self>{
 let (mut factory,mut target,mut brush,mut write)=(Com(0),Com(0),Com(0),Com(0));
 let id=[0x06152247u32,0x465a6f50,0x8b114592,0x07603bfd];
 let wid=[0xb859ee5au32,0x4b5bd838,0xdc1ae8a2,0x48db937d];
 if D2D1CreateFactory(0,id.as_ptr().cast(),0,&mut factory.0)<0 || DWriteCreateFactory(0,wid.as_ptr().cast(),&mut write.0)<0{return None}
 let props=[1u32,87,1,96f32.to_bits(),96f32.to_bits(),0,0];
 if com!(factory.0,16,*const u32=>props.as_ptr(),&mut H=>&mut target.0)<0{return None}
 if com!(target.0,8,*const f32=>[1f32;4].as_ptr(),H=>0,&mut H=>&mut brush.0)<0{return None}
 Some(Self{target,brush,write,..Self::cache()})
 }
 fn key(r:R,s:&str,size:i32)->Option<Key>{
     let (width,height)=(r.2-r.0,r.3-r.1);
     if width<1 || height<1 || s.len()>64{return None}
     // Leave capacity for a full 22x7 grid even at high display scales.
     let side=width.min(height).min(96);
     Some((s.to_owned(),size.min(side*4/5).max(8),side))
 }
 unsafe fn format(&mut self,size:i32)->Option<H>{
     if let Some(fmt)=self.formats.get(&size){return Some(fmt.0)}
     let mut fmt=Com(0);
     if com!(self.write.0,15,W=>w("Segoe UI Emoji").as_ptr(),H=>0,u32=>400,u32=>0,u32=>5,f32=>size as f32,W=>w("en-US").as_ptr(),&mut H=>&mut fmt.0)<0{return None}
     com!(fmt.0,3,u32=>2);com!(fmt.0,4,u32=>2);com!(fmt.0,5,u32=>1);
     let handle=fmt.0;
     self.formats.insert(size,fmt);
     Some(handle)
 }
 // Bind and flush Direct2D once per batch, not once per visible symbol.
 unsafe fn populate(&mut self,dc:H,keys:&[Key])->bool{
     if self.target.0==0{
         let Some(renderer)=Self::new() else{return false};
         self.target=renderer.target;self.brush=renderer.brush;self.write=renderer.write;
     }
     let Some(side)=keys.iter().map(|k|k.2).max() else{return true};
     let cols=(keys.len() as i32).min(12);
     let rows=(keys.len() as i32+cols-1)/cols;
     let bounds=R(0,0,cols*side,rows*side);
     let Some(atlas)=crate::surface::Surface::tile(dc,bounds.2,bounds.3) else{return false};
     let rt=self.target.0;
     if com!(rt,57,H=>atlas.dc,&R=>&bounds)<0{return false}
     let begin:unsafe extern "system" fn(H)=std::mem::transmute(slot(rt,48));
     let text:unsafe extern "system" fn(H,W,u32,H,*const f32,H,u32,u32)=std::mem::transmute(slot(rt,27));
     let clear:unsafe extern "system" fn(H,*const f32)=std::mem::transmute(slot(rt,47));
     begin(rt);clear(rt,[0f32;4].as_ptr());
     for (i,(glyph,size,d)) in keys.iter().enumerate(){
         let (x,y)=(i as i32%cols*side,i as i32/cols*side);
         if let Some(fmt)=self.format(*size){
             let chars=w(glyph);
             let rect=[x as f32,y as f32,(x+d) as f32,(y+d) as f32];
             text(rt,chars.as_ptr(),(chars.len()-1) as u32,fmt,rect.as_ptr(),self.brush.0,6,0);
         }else{let _=com!(rt,49,H=>0,H=>0);return false}
     }
     if com!(rt,49,H=>0,H=>0)<0{return false}
     for (i,key) in keys.iter().enumerate(){
         let d=key.2;
         let Some(tile)=crate::surface::Surface::tile(dc,d,d) else{return false};
         if BitBlt(tile.dc,0,0,d,d,atlas.dc,i as i32%cols*side,i as i32/cols*side,0xcc0020)==0{return false}
         self.insert(key,tile);
     }
     true
 }
 fn insert(&mut self,key:&Key,tile:crate::surface::Surface){
     let d=key.2;
         while self.tiles.len()>=256 || self.used+d*d>1_572_864{
             let Some(old)=self.order.pop_front() else{break};
             self.used-=old.2*old.2;
             self.tiles.remove(&old);
         }
         self.used+=d*d;
         self.order.push_back(key.clone());
         self.tiles.insert(key.clone(),tile);
 }
 pub fn pending(&self)->bool{self.busy}
 pub unsafe fn prime(&mut self,dc:H,hwnd:H,glyphs:&[(R,&str,i32)]){
     if let Some(worker)=&self.worker{
         match worker.recv.try_recv(){
             Ok(tiles)=>{
                 self.busy=false;
                 if tiles.is_empty(){self.failed=true;}
                 for (key,bytes) in tiles{
                     if self.tiles.contains_key(&key){continue}
                     let d=key.2;
                     if let Some(mut tile)=crate::surface::Surface::tile(dc,d,d){
                         tile.rgba().copy_from_slice(&bytes);
                         self.insert(&key,tile);
                     }else{self.failed=true;}
                 }
             }
             Err(std::sync::mpsc::TryRecvError::Disconnected)=>{self.busy=false;self.worker=None;}
             _=>{}
         }
     }
     if self.busy{return}
     let mut unique=std::collections::HashSet::new();
     let keys:Vec<_>=glyphs.iter().filter_map(|&(r,s,size)|Self::key(r,s,size))
         .filter(|k|!self.tiles.contains_key(k)&&unique.insert(k.clone())).take(80).collect();
     if keys.is_empty(){return}
     if hwnd!=0 && !self.failed{
         if self.worker.is_none(){self.worker=worker(hwnd);}
         if self.worker.as_ref().is_some_and(|w|w.send.try_send(keys.clone()).is_ok()){
             self.busy=true;return;
         }
         self.worker=None;
     }
     self.populate(dc,&keys);
 }
 pub unsafe fn cached(&self,dc:H,r:R,s:&str,size:i32)->bool{
     let Some(key)=Self::key(r,s,size) else{return false};
     self.tiles.get(&key).is_some_and(|tile|tile.blend_label(dc,(r.0+r.2-key.2)/2,(r.1+r.3-key.2)/2))
 }
 pub unsafe fn draw(&mut self,dc:H,r:R,s:&str,size:i32)->bool{
     let Some(key)=Self::key(r,s,size) else{return false};
     if !self.tiles.contains_key(&key) && !self.populate(dc,std::slice::from_ref(&key)){return false}
     self.tiles.get(&key).is_some_and(|tile|tile.blend_label(dc,(r.0+r.2-key.2)/2,(r.1+r.3-key.2)/2))
 }
}

#[test]
fn reused_glyph_is_transparent_and_position_independent(){
    unsafe{
        let screen=GetDC(0);
        let dst=crate::surface::Surface::tile(screen,160,70).unwrap();
        ReleaseDC(0,screen);
        let mut renderer=ColorText::new().unwrap();
        for x in [0,80]{
            assert!(renderer.draw(dst.dc,R(x,0,x+60,60),"😀",32));
        }
        assert_eq!(renderer.tiles.len(),1);
        let tile=renderer.tiles.values().next().unwrap().sample();
        assert_eq!(tile[0],0);
        assert!(tile.iter().filter(|v|**v>>24>100).count()>100);
        for row in dst.sample().chunks_exact(160){assert_eq!(&row[..60],&row[80..140]);}
    }
}
