//! Owned, selectable text preview. Never resize or replace the shelf window.
use crate::{canvas::Canvas,native::*,win::*};
use std::{cell::Cell,time::Instant};
pub const EVENT:u32=0x8000+382;
#[derive(Clone,Copy)]
struct State{
    h:H,edit:H,owner:H,font:H,face:&'static str,dpi:i32,edge:usize,
    work:R,shelf:R,anchor:P,target:R,px:i32,sig:u64,
    pin:bool,mark:bool,rtl:bool,light:bool,motion:bool,started:Instant,
    glass:Option<(usize,usize)>,
}
thread_local!{static PANE:std::cell::RefCell<crate::glass_frame::Backdrop>=Default::default();}
thread_local!{static WHEEL:std::cell::RefCell<(crate::app::Wheel,i32)>=Default::default();}
thread_local!{static ACTIVE:Cell<Option<State>>=const{Cell::new(None)};}
pub fn active()->bool{ACTIVE.get().is_some()}
pub fn owns(h:H)->bool{ACTIVE.get().is_some_and(|s|s.h==h||s.edit==h)}
pub fn signature()->Option<u64>{ACTIVE.get().map(|s|s.sig)}
pub unsafe fn close(){
    if let Some(s)=ACTIVE.take(){
        PANE.with_borrow_mut(|pane|*pane=Default::default());
        KillTimer(s.h,1);DestroyWindow(s.h);DeleteObject(s.font);
    }
}
pub unsafe fn selection()->Option<(u32,u32)>{
    let s=ACTIVE.get()?;
    let (mut a,mut b)=(0u32,0u32);
    SendMessageW(s.edit,0xb0,&mut a as *mut _ as H,&mut b as *mut _ as H);
    (a<b).then_some((a,b))
}
pub unsafe fn sync(pin:bool,mark:bool){
    if let Some(mut s)=ACTIVE.get(){
        s.pin=pin;s.mark=mark;ACTIVE.set(Some(s));InvalidateRect(s.h,0,0);
    }
}
fn px(v:i32,d:i32)->i32{crate::canvas::dpi_px(v,d)}
fn dock(work:R,shelf:R,anchor:P,edge:usize,width:i32,height:i32,gap:i32)->R{
    let w=width.min(work.2-work.0);let h=height.min(work.3-work.1);
    let (x,y)=match edge{
        0=>(shelf.2+gap,anchor.1-h/2),
        1=>(shelf.0-gap-w,anchor.1-h/2),
        _=>(anchor.0-w/2,shelf.3+gap)
    };
    let x=x.clamp(work.0,work.2-w);let y=y.clamp(work.1,work.3-h);
    R(x,y,x+w,y+h)
}
unsafe fn position(s:State,t:f64){
    let r=s.target;
    let offset=(px(20,s.dpi) as f64*(1.-t).powi(3)).round() as i32;
    let (dx,dy)=match s.edge{0=>(-offset,0),1=>(offset,0),_=>(0,-offset)};
    SetWindowPos(s.h,-1,r.0+dx,r.1+dy,r.2-r.0,r.3-r.1,0x50);
}
unsafe fn layout(mut s:State,animate:bool){
    let d=s.dpi;
    let new_font=font(px(s.px,d),400,s.face);
    if new_font==0{return}
    SendMessageW(s.edit,0x30,new_font,0);
    if s.font!=0{DeleteObject(s.font);}
    s.font=new_font;
    let dc=GetDC(s.edit);let old=SelectObject(dc,s.font);
    let mut line=P(0,0);
    let sample=w("Ag يَجْ");
    GetTextExtentPoint32W(dc,sample.as_ptr(),(sample.len()-1) as i32,&mut line);
    SelectObject(dc,old);ReleaseDC(s.edit,dc);
    let margin=px(20,d);let header=px(58,d);
    let avail=if s.edge==2{s.work.2-s.work.0}else if s.edge==0{s.work.2-s.shelf.2}else{s.shelf.0-s.work.0};
    let maxw=(avail-px(22,d)).max(px(250,d)).min(px(456,d)).min(s.work.2-s.work.0);
    let nch=SendMessageW(s.edit,0xe,0,0).min(100) as i32;
    let width=(px(52,d)+nch*px(s.px,d)*3/5).max(px(300,d)).min(maxw);
    let ew=(width-2*margin).max(1);
    SetWindowPos(s.edit,0,margin,header,ew,px(60,d),0x14);
    let lines=SendMessageW(s.edit,0xba,0,0).clamp(1,50000) as i32;
    let lh=line.1.max(px(s.px,d));
    let available=if s.edge==2{s.work.3-s.shelf.3}else{s.work.3-s.work.1};
    let content_limit=available.min(px(352,d)+px(8,d))-px(8,d)-header-margin-px(5,d);
    let limit=content_limit.max(lh);
    let rows=lines.min((limit/lh).max(1));
    let eh=rows*lh+px(5,d);
    SetWindowPos(s.edit,0,margin,header,ew,eh,0x14);
    s.target=dock(s.work,s.shelf,s.anchor,s.edge,width,header+eh+margin,px(8,d));
    if s.glass.is_some(){
        PANE.with_borrow_mut(|pane|{
            if animate{
                // Sample once before showing the reader. Zoom only crops this field.
                let bounds=dock(s.work,s.shelf,s.anchor,s.edge,maxw,px(360,d),px(8,d));
                pane.open(bounds,s.target,d,s.edge);
            }else if !pane.covers(s.target,s.edge){
                pane.select_area(s.target,s.edge);
            }
        });
    }
    let dia=px(34,d);
    let region=CreateRoundRectRgn(0,0,width+1,header+eh+margin+1,dia,dia);
    if SetWindowRgn(s.h,region,0)==0{DeleteObject(region);}
    ACTIVE.set(Some(s));KillTimer(s.h,1);
    position(s,if animate&&s.motion{0.}else{1.});
    if animate&&s.motion{SetTimer(s.h,1,16,0);}
    InvalidateRect(s.h,0,0);InvalidateRect(s.edit,0,0);
}
fn tool(i:i32,width:i32,rtl:bool)->R{
    // Match the close and copy positions of the other preview panes.
    let x=match i{
        0=>width-46,5=>width-84,
        1=>14,2=>50,3=>92,_=>128,
    };
    let x=if rtl{width-x-32}else{x};
    R(x,10,x+32,42)
}
// The native RTL edit may split a joined Arabic word between two letters.
// Keep native selection indices and CR/LF intact, and break at whitespace.
unsafe extern "system" fn arabic_break(p:*const u16,index:i32,len:i32,code:i32)->i32{
    if p.is_null()||len<=0{return 0}
    let s=std::slice::from_raw_parts(p,len as usize);
    let mut i=index.clamp(0,len) as usize;
    let space=|c:u16|matches!(c,9|10|13|32|0x200b|0x3000);
    match code{
        0=>{
            while i>0&&space(s[i-1]){i-=1}
            while i>0&&!space(s[i-1]){i-=1}
        }
        1=>{
            while i<s.len()&&!space(s[i]){i+=1}
            while i<s.len()&&space(s[i]){i+=1}
        }
        2=>return s.get(i).is_some_and(|&c|space(c)) as i32,
        _=>return 0,
    }
    i as i32
}
unsafe extern "system" fn window(h:H,m:u32,a:H,b:H)->H{
    let Some(mut s)=ACTIVE.get().filter(|s|s.h==h) else{return DefWindowProcW(h,m,a,b)};
    let width=(s.target.2-s.target.0)*96/s.dpi;
    let bg=if s.light{0xf9f9f9}else{0x222326};
    let ink=if s.light{0x17181b}else{0xf7f7f7};
    match m{
        crate::glass_frame::READY=>{
            if PANE.with_borrow_mut(|pane|pane.receive()){InvalidateRect(h,0,0);}
            return 0
        }
        0x10=>{close();return 0}
        0x14=>return 1,
        0x113=>{
            let t=(s.started.elapsed().as_secs_f64()/0.17).min(1.);
            position(s,t);if t>=1.{KillTimer(h,1);}return 0
        }
        0x133|0x138=>{
            SetTextColor(a,rgb(ink));SetBkColor(a,rgb(bg));SetDCBrushColor(a,rgb(bg));return GetStockObject(18)
        }
        0x20a=>{
            // Scroll lines directly. Forwarding WM_MOUSEWHEEL back to an
            // edit at its boundary can propagate it up to the parent again.
            let lines=WHEEL.with_borrow_mut(|(wheel,rest)|{
                let amount=wheel.delta((a>>16) as i16 as i32,Instant::now());
                if amount.signum()!=rest.signum(){*rest=0;}
                *rest+=3*amount;
                let lines=*rest/120;*rest%=120;lines
            });
            if lines!=0{SendMessageW(s.edit,0xb6,0,-(lines as isize));}
            return 0
        }
        0x201=>{
            let P(x,y)=xy(b);let pt=P(x*96/s.dpi,y*96/s.dpi);
            for i in 0..6{
                let r=tool(i,width,s.rtl);
                if pt.0<r.0||pt.0>=r.2||pt.1<r.1||pt.1>=r.3{continue}
                match i{
                    0=>close(),
                    1|2=>{s.px=(s.px+if i==1{2}else{-2}).clamp(12,32);layout(s,false);}
                    _=>{PostMessageW(s.owner,EVENT,i as H,h);}
                }
                break
            }
            return 0
        }
        15=>{
            let mut ps=[0isize;12];let ptr=ps.as_mut_ptr() as H;
            let dc=BeginPaint(h,ptr);
            if dc!=0{
                let mut r=R::default();GetClientRect(h,&mut r);
                let mut g=Canvas::new(dc,r.2,r.3,s.dpi);
                g.round_raw(R(0,0,width+2,r.3*96/s.dpi+2),0,bg);
                if let Some((style,tint))=s.glass{
                    let buttons=std::array::from_fn(|i|tool(i as i32,width,s.rtl));
                    PANE.with_borrow_mut(|pane|{
                        if let Some(frame)=pane.frame(h,P(r.2,r.3),s.dpi,style,tint,None,None,buttons){
                            crate::surface::Surface::blit_frame(g.dc,r.2,r.3,frame);
                        }
                    });
                    // Keep the native EDIT and its selection on a stable reading surface.
                    g.round_raw(R(10,51,width-10,r.3*96/s.dpi-10),12,bg);
                }
                for i in 0..6{
                    let boxr=tool(i,width,s.rtl);
                    let selected=(i==3&&s.pin)||(i==4&&s.mark);
                    let fg=if selected{0x252224}else{ink};
                    if selected{g.round_raw(boxr,12,0xffce83);}
                    else if s.glass.is_none() && matches!(i,0|1|2|5){g.round_raw(boxr,13,if s.light{0xededf0}else{0x36383d});}
                    match i{
                        1|2=>g.label(boxr,if i==1{"A+"}else{"A−"},14,600,fg,1),
                        4=>g.label(boxr,if s.rtl{"علّم"}else{"Mark"},12,600,fg,1),
                        _=>g.glyph(boxr,match i{0=>"x",3=>"pushPin",_=>"copy"},16,fg)
                    }
                }
                if width>=336{
                    let bounds=if s.rtl{R(90,10,width-168,42)}else{R(168,10,width-90,42)};
                    g.label(bounds,&format!("{}%",s.px*100/16),12,500,if s.light{0x55555b}else{0xbcbec4},1);
                }
                g.border(R(0,0,width,r.3*96/s.dpi),17,if s.light{0x33000000}else{0x50ffffff});
            }
            EndPaint(h,ptr);return 0
        }
        _=>{}
    }
    DefWindowProcW(h,m,a,b)
}
pub unsafe fn show(owner:H,work:R,shelf:R,anchor:P,dpi:i32,p:&crate::prefs::Prefs,c:&crate::model::Card,text:&str,demo:bool)->bool{
    close();
    WHEEL.with_borrow_mut(|s|*s=Default::default());
    let name=w("CopyEverything.TextPreview");let instance=GetModuleHandleW(0);
    let wc=WC(0,window,0,0,instance,0,LoadCursorW(0,32512),0,std::ptr::null(),name.as_ptr());
    RegisterClassW(&wc);
    let h=CreateWindowExW(0x88,name.as_ptr(),w("Copy Everything").as_ptr(),0x82000000,0,0,1,1,owner,0,instance,0);
    if h==0{return false}
    let rtl=text.chars().find(|c|c.is_alphabetic()).is_some_and(|c|matches!(c as u32,0x590..=0x8ff|0xfb1d..=0xfefc));
    let edit=CreateWindowExW(if rtl{0x2000}else{0},w("EDIT").as_ptr(),w("").as_ptr(),
        0x50000000|0x4|0x40|0x100|0x800|if rtl{2}else{0},0,0,1,1,h,1,instance,0);
    if edit==0 || (demo&&!crate::app::guard_demo(edit)){DestroyWindow(h);return false}
    if rtl{SendMessageW(edit,0xd0,0,arabic_break as *const () as H);}
    let content=text.replace("\r\n","\n").replace('\r',"\n").replace('\n',"\r\n");
    SetWindowTextW(edit,w(&content).as_ptr());
    layout(State{h,edit,owner,font:0,face:crate::fonts::face(p.font_id),dpi,edge:p.edge,work,shelf,anchor,target:R::default(),
        glass:(p.theme==2).then_some((p.glass_style,p.glass_amount)),
        px:(16*p.scale/100) as i32,sig:c.sig,pin:c.pin,mark:c.mark.is_some(),light:p.theme==1,rtl:p.rtl(),motion:p.motion,started:Instant::now()},true);
    if let Some((a,z))=c.mark{SendMessageW(edit,0xb1,a as H,z as H);SendMessageW(edit,0xb7,0,0);}
    true
}
pub fn sender(h:H)->bool{ACTIVE.get().is_some_and(|s|s.h==h)}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn preview_fits_monitor_and_attaches_to_correct_edge(){
        let area=R(-1920,0,0,1040);
        for (edge,shelf) in [(0,R(-1920,10,-1650,540)),(1,R(-270,10,0,540)),(2,R(-1500,0,-420,320))]{
            for anchor in [P(-1920,0),P(-930,370),P(-8,1000)]{
                let r=dock(area,shelf,anchor,edge,370,152,8);
                assert!(r.0>=area.0&&r.1>=area.1&&r.2<=area.2&&r.3<=area.3);
                assert!(match edge{0=>r.0==shelf.2+8,1=>r.2==shelf.0-8,_=>r.1==shelf.3+8});
            }
        }
    }
}

#[test]
fn arabic_words_and_line_endings_stay_together(){
    let run:Vec<_>="صباح الخير\r\nاليوم".encode_utf16().collect();
    let pos=|i,code|unsafe{arabic_break(run.as_ptr(),i,run.len() as i32,code)};
    assert_eq!(pos(8,0),5);
    assert_eq!(pos(6,1),12);
    assert_eq!(pos(4,2),1);
    assert_eq!(pos(6,2),0);
    assert_eq!(pos(0,0),0);
    assert_eq!(pos(17,1),17);
}

#[test]
fn native_selection_and_size(){
    use crate::model::{Card,Part};
    unsafe{
        let work=R(-30000,-30000,-28000,-29000);
        let shelf=R(-29800,-30000,-28400,-29700);
        let mut p=crate::prefs::Prefs::default();p.motion=false;p.edge=2;
        let text="تجربة تحديد النص والعودة إليه";
        let mut c=Card::new(vec![Part::Text(text.into())]);c.mark=Some((2,7));
        assert!(show(0,work,shelf,P(-29200,-29900),120,&p,&c,text,true));
        let st=ACTIVE.get().unwrap();
        assert_eq!(selection(),Some((2,7)));
        let r=st.target;
        assert!(r.3-r.1<215 && r.2-r.0<=570);
        let size=(r.2-r.0)*96/120;
        let t=tool(1,size,p.rtl());
        SendMessageW(st.h,0x201,0,((px(t.1+8,120)<<16)|px(t.0+8,120)) as H);
        assert_eq!(ACTIVE.get().unwrap().px,st.px+2);
        close();assert!(!active());
        let long=text.repeat(100);
        assert!(show(0,work,shelf,P(-29200,-29900),120,&p,&c,&long,true));
        let big=ACTIVE.get().unwrap().target;
        assert!(big.3-big.1>r.3-r.1 && big.3-big.1<=440);
        close();
    }
}
