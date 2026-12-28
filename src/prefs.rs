use crate::{lang::LANG,labels::{tr,NAMES},win::*};
use std::path::Path;

#[derive(Clone,Debug,PartialEq)]
pub struct Prefs {
    pub font_id:usize,pub lang:usize, pub edge:usize, pub monitor:usize, pub align:usize, pub align_h:usize, pub trigger:usize,
    pub height:usize, pub zone:usize, pub thickness:usize, pub delay:usize,
    pub hover:bool, pub pause:bool, pub fullscreen:bool, pub promote:bool,
    pub forget:bool, pub motion:bool, pub compact:bool, pub beacon:bool,
    pub hint:bool, pub sound:bool, pub style:usize, pub scale:usize, pub limit:usize,
    pub expiry:usize, pub mods:u32, pub key:u32, pub theme:usize, pub launch:bool, pub lang_system:bool,
    /// Chosen-display fingerprint (upstream stickDisplayWorkArea +
    /// scale): survives Windows reassigning display order/IDs after a
    /// reboot or replug, unlike the bare monitor index. Zero = unset.
    pub display_work:[i32;4], pub display_bounds:[i32;4],
    pub display_primary:bool, pub display_dpi:u32,
    /// Welcome-tour version finished (upstream onboardingVersion).
    pub onboarding:usize,
    /// Last What's New version seen, encoded major*10000+minor*100+patch.
    pub seen_version:usize,
}
impl Default for Prefs {
    fn default()->Self { Self{
        font_id:0,lang:0,edge:0,monitor:0,align:50,align_h:50,trigger:1,height:50,zone:25,thickness:3,delay:0,
        hover:true,pause:false,fullscreen:true,promote:true,forget:false,motion:true,
        compact:false,beacon:true,hint:false,sound:true,style:0,scale:100,limit:250,expiry:0,mods:1,key:67,theme:0,launch:true,lang_system:true,
        display_work:[0;4],display_bounds:[0;4],display_primary:false,display_dpi:0,
        onboarding:0,seen_version:0,
    }}
}
pub const SECTIONS:[&[&str];3]=[
    &["groups.language","behaviour.incognitoTitle","behaviour.hoverActivationTitle","behaviour.hoverDelayTitle",
      "behaviour.toggleHotkeyTitle","behaviour.fullscreenProtectionTitle","launch","behaviour.movePastedToTopTitle",
      "behaviour.clearUnpinnedTitle","behaviour.capacityTitle","behaviour.autoDeleteTitle","tray.tour","whatsnew","tray.quit"],
    &["position.edgePlacementTitle","groups.alignment","groups.panelHeight","groups.displayMonitor",
      "groups.triggerPosition","groups.hoverZoneLength","groups.triggerThickness","position.edgeLocationHintTitle"],
    &["theme","font","groups.textSize","appearance.cardViewTitle","groups.copyBeacon","groups.beaconStyle","motion","behaviour.soundEffectsTitle"]
];
pub fn cycle(val:&mut usize,choices:&[usize],back:bool) {
    let i=choices.iter().position(|v| v==val).unwrap_or(0);
    *val=choices[(i+if back{choices.len()-1}else{1})%choices.len()];
}
/// Hotkey keys the original recorder accepts: letters, digits, F1-F12,
/// Space, numpad digits and OEM punctuation. F-keys may stand alone;
/// every other key needs at least one modifier.
pub fn valid_hotkey(mods:u32, key:u32)->bool{
    if mods>15 {return false}
    let fkey=(112..=123).contains(&key);
    let plain=(65..=90).contains(&key)||(48..=57).contains(&key)||key==32
        ||(96..=105).contains(&key)||(186..=192).contains(&key)||(219..=222).contains(&key);
    fkey || plain && mods!=0
}
pub fn key_name(key:u32)->String{
    match key {
        112..=123=>format!("F{}",key-111),
        32=>"Space".into(),
        96..=105=>format!("Num{}",key-96),
        186=>";".into(),187=>"=".into(),188=>",".into(),189=>"-".into(),
        190=>".".into(),191=>"/".into(),192=>"`".into(),219=>"[".into(),
        220=>"\\".into(),221=>"]".into(),222=>"'".into(),
        _=>char::from_u32(key).unwrap_or('C').to_string(),
    }
}
/// Current app version encoded as major*10000+minor*100+patch.
pub fn version_code()->usize{
    let mut it=env!("CARGO_PKG_VERSION").split('.').map(|p|p.parse::<usize>().unwrap_or(0));
    it.next().unwrap_or(0)*10000+it.next().unwrap_or(0)*100+it.next().unwrap_or(0)
}
impl Prefs {
    pub fn display_fingerprint_empty(&self)->bool{
        self.display_work==[0;4]&&self.display_bounds==[0;4]
    }
    pub fn remember_display(&mut self,work:R,bounds:R,primary:bool,dpi:u32){
        self.display_work=[work.0,work.1,work.2,work.3];
        self.display_bounds=[bounds.0,bounds.1,bounds.2,bounds.3];
        self.display_primary=primary;
        self.display_dpi=dpi;
    }
    pub fn rtl(&self)->bool{matches!(LANG[self.lang].0,"ar"|"he"|"fa")}
    pub fn t(&self,k:&str)->&'static str{if k=="font"{tr(self.lang,"ca.fontTitle")}else if k=="theme"{tr(self.lang,"ca.theme")}else if k=="launch"{tr(self.lang,"behaviour.launchAtLoginTitle")}else if k=="whatsnew"{tr(self.lang,"header.whatsNew")}else{tr(self.lang,k)}}
    pub fn l(&self,k:usize)->&'static str{LANG[self.lang].1[k]}
    pub fn local<'a>(&self,ar:&'a str,en:&'a str)->&'a str{if self.lang==0{ar}else{en}}
    pub fn count(&self,k:&str,n:usize)->String{
        let f=match (LANG[self.lang].0,n) {
            (_ ,1)=>"one",("ar",2)=>"two",("ar",_) if (3..=10).contains(&(n%100))=>"few",
            ("ar",_) if (11..=99).contains(&(n%100))=>"many",_=>"other"
        };
        self.t(&format!("count.{k}.{f}")).replace("{count}",&n.to_string())
    }
    pub fn shortcut(&self)->String{
        let mut s=String::new();
        for (m,p) in [(2,"Ctrl+"),(1,"Alt+"),(4,"Shift+"),(8,"Win+")] {if self.mods&m!=0{s.push_str(p)}}
        s.push_str(&key_name(self.key));s
    }
    pub fn value(&self,k:&str)->String{
        let yes=|v:bool| if v {"✓"} else {"○"}.to_owned();
        match k{
            "groups.language"=>if self.lang_system{format!("{} · {}",tr(self.lang,"ca.systemLang"),NAMES[self.lang])}else{NAMES[self.lang].into()},
            "whatsnew"=>if self.seen_version<version_code(){
                format!("● v{}",env!("CARGO_PKG_VERSION"))
            }else{concat!("v",env!("CARGO_PKG_VERSION")).into()},
            "behaviour.incognitoTitle"=>yes(self.pause),
            "behaviour.hoverActivationTitle"=>yes(self.hover),
            "behaviour.hoverDelayTitle"=>format!("{} ms",self.delay),
            "behaviour.toggleHotkeyTitle"=>self.shortcut(),
            "behaviour.fullscreenProtectionTitle"=>yes(self.fullscreen),
            "launch"=>yes(self.launch),
            "behaviour.movePastedToTopTitle"=>yes(self.promote),
            "behaviour.clearUnpinnedTitle"=>yes(self.forget),
            "behaviour.capacityTitle"=>self.limit.to_string(),
            "behaviour.autoDeleteTitle"=>if self.expiry==0 {self.t("behaviour.never").into()}else{format!("{} h",self.expiry)},
            "position.edgePlacementTitle"=>self.t(["position.leftEdge","position.rightEdge","position.topEdge"][self.edge]).into(),
            "groups.displayMonitor"=>(self.monitor+1).to_string(),
            "groups.alignment"=>format!("{}%",if self.edge==2{self.align_h}else{self.align}),
            "groups.triggerPosition"=>self.t(if self.edge==2{["position.left","position.center","position.right"]}else{["position.top","position.center","position.bottom"]}[self.trigger]).into(),
            "groups.panelHeight"=>format!("{}%",self.height),
            "groups.hoverZoneLength"=>format!("{}%",self.zone),
            "groups.triggerThickness"=>format!("{} px",self.thickness),
            "position.edgeLocationHintTitle"=>yes(self.hint),
            "appearance.cardViewTitle"=>self.t(if self.compact{"appearance.compactRows"}else{"appearance.modernCards"}).into(),
            "groups.textSize"=>format!("{}%",self.scale),
            "groups.copyBeacon"=>yes(self.beacon),
            "groups.beaconStyle"=>self.t(["appearance.logoStyle","appearance.tickStyle","appearance.copyStyle","appearance.sparkleStyle"][self.style]).into(),
            "behaviour.soundEffectsTitle"=>yes(self.sound),
            "font"=>crate::fonts::name(self.font_id,self.lang==0).into(),
            "theme"=>tr(self.lang,["ca.themeDark","ca.themeLight","ca.themeMidnight","ca.themeForest","ca.themeRose"][self.theme.min(4)]).into(),
            "motion"=>yes(self.motion),
            _=>"›".into()
        }
    }
    fn serialize(&self)->String{
        // Named fields: future fields append safely, one bad value never
        // discards the rest (partial merge over defaults on parse).
        // Signed values: displays left of/above the primary have
        // negative coordinates.
        let v:[i64;43]=[self.lang as i64,self.edge as i64,self.monitor as i64,self.align as i64,self.trigger as i64,self.height as i64,self.zone as i64,self.thickness as i64,self.delay as i64,
         self.hover as i64,self.pause as i64,self.fullscreen as i64,self.promote as i64,self.forget as i64,
         self.motion as i64,self.compact as i64,self.beacon as i64,self.hint as i64,self.sound as i64,
         self.style as i64,self.scale as i64,self.limit as i64,self.expiry as i64,self.mods as i64,self.key as i64,self.font_id as i64,2,self.theme as i64,self.launch as i64,self.align_h as i64,self.lang_system as i64,
         self.display_work[0] as i64,self.display_work[1] as i64,self.display_work[2] as i64,self.display_work[3] as i64,
         self.display_bounds[0] as i64,self.display_bounds[1] as i64,self.display_bounds[2] as i64,self.display_bounds[3] as i64,
         self.display_primary as i64,self.display_dpi as i64,self.onboarding as i64,self.seen_version as i64];
        const NAMES:[&str;43]=["lang","edge","monitor","align","trigger","height","zone","thickness","delay","hover","pause","fullscreen","promote","forget","motion","compact","beacon","hint","sound","style","scale","limit","expiry","mods","key","font","version","theme","launch","align_h","lang_system","display_work_x","display_work_y","display_work_r","display_work_b","display_bounds_x","display_bounds_y","display_bounds_r","display_bounds_b","display_primary","display_dpi","onboarding","seen_version"];
        NAMES.iter().zip(v).map(|(n,x)|format!("{n}={x}")).collect::<Vec<_>>().join(" ")
    }
    pub fn parse(s:&str)->Option<Self>{
        const NAMES:[&str;43]=["lang","edge","monitor","align","trigger","height","zone","thickness","delay","hover","pause","fullscreen","promote","forget","motion","compact","beacon","hint","sound","style","scale","limit","expiry","mods","key","font","version","theme","launch","align_h","lang_system","display_work_x","display_work_y","display_work_r","display_work_b","display_bounds_x","display_bounds_y","display_bounds_r","display_bounds_b","display_primary","display_dpi","onboarding","seen_version"];
        let d=Self::default();
        let def:[i64;43]=[d.lang as i64,d.edge as i64,d.monitor as i64,d.align as i64,d.trigger as i64,d.height as i64,d.zone as i64,d.thickness as i64,d.delay as i64,d.hover as i64,d.pause as i64,d.fullscreen as i64,d.promote as i64,d.forget as i64,d.motion as i64,d.compact as i64,d.beacon as i64,d.hint as i64,d.sound as i64,d.style as i64,d.scale as i64,d.limit as i64,d.expiry as i64,d.mods as i64,d.key as i64,d.font_id as i64,2,d.theme as i64,d.launch as i64,d.align as i64,0,0,0,0,0,0,0,0,0,0,0,0,0];
        let mut a=def;let mut seen=0;
        for (i,tok) in s.trim_start_matches('\u{feff}').split_whitespace().enumerate(){
            if let Some((k,v))=tok.split_once('='){
                if let Some(j)=NAMES.iter().position(|n|*n==k){if let Ok(x)=v.parse::<i64>(){a[j]=x;seen+=1;}}
            }else if i<28{
                if let Ok(x)=tok.parse::<i64>(){a[i]=x;seen+=1;}
            }
        }
        if seen<10{return None}
        if !s.contains("align_h="){a[29]=a[3];}
        Some(Self{
            lang:if a[0]>=0&&(a[0] as usize)<LANG.len(){a[0] as usize}else{d.lang},
            edge:a[1].clamp(0,2) as usize,monitor:a[2].clamp(0,63) as usize,align:a[3].clamp(0,100) as usize,
            trigger:a[4].clamp(0,2) as usize,height:a[5].clamp(30,100) as usize,
            zone:a[6].clamp(5,100) as usize,thickness:a[7].clamp(1,20) as usize,delay:a[8].clamp(0,1000) as usize,
            hover:a[9]!=0,pause:a[10]!=0,fullscreen:a[11]!=0,promote:a[12]!=0,forget:a[13]!=0,
            motion:a[14]!=0,compact:a[15]!=0,beacon:a[16]!=0,hint:a[17]!=0,sound:a[18]!=0,
            style:a[19].clamp(0,3) as usize,scale:a[20].clamp(80,125) as usize,limit:a[21].clamp(10,1000) as usize,
            expiry:a[22].clamp(0,8760) as usize,
            mods:if valid_hotkey(a[23] as u32,a[24] as u32){a[23] as u32}else{d.mods},
            key:if valid_hotkey(a[23] as u32,a[24] as u32){a[24] as u32}else{d.key},
            font_id:a[25].clamp(0,11) as usize,theme:a[27].clamp(0,4) as usize,launch:a[28]!=0,
            align_h:a[29].clamp(0,100) as usize,lang_system:a[30]!=0,
            display_work:[a[31].clamp(-100000,100000) as i32,a[32].clamp(-100000,100000) as i32,
                          a[33].clamp(-100000,100000) as i32,a[34].clamp(-100000,100000) as i32],
            display_bounds:[a[35].clamp(-100000,100000) as i32,a[36].clamp(-100000,100000) as i32,
                            a[37].clamp(-100000,100000) as i32,a[38].clamp(-100000,100000) as i32],
            display_primary:a[39]!=0,display_dpi:a[40].clamp(0,1000) as u32,
            onboarding:a[41].clamp(0,1000) as usize,seen_version:a[42].clamp(0,1000000) as usize,
        })
    }
    pub fn save(&self,path:&Path)->bool{
        let tmp=path.with_extension("new");
        std::fs::write(&tmp,self.serialize()).is_ok() && unsafe{
            MoveFileExW(w(&tmp.to_string_lossy()).as_ptr(),w(&path.to_string_lossy()).as_ptr(),9)!=0
        }
    }
}
#[test]
fn hotkey_keys_match_original_recorder(){
    assert!(valid_hotkey(1,67));          // Alt+C (default)
    assert!(valid_hotkey(0,120));         // F9 alone
    assert!(valid_hotkey(4,53));          // Shift+5
    assert!(valid_hotkey(2,32));          // Ctrl+Space
    assert!(valid_hotkey(8,186));         // Win+;
    assert!(!valid_hotkey(0,67));         // bare letter
    assert!(!valid_hotkey(0,32));         // bare Space
    assert!(!valid_hotkey(16,67));        // unknown modifier bit
    assert!(!valid_hotkey(2,27));         // Esc
    assert_eq!(key_name(120),"F9");
    assert_eq!(key_name(32),"Space");
    assert_eq!(key_name(186),";");
    let mut p=Prefs::default(); p.mods=0; p.key=120;
    assert_eq!(p.shortcut(),"F9");
    // Saved F-key/no-modifier survives a round trip.
    let q=Prefs::parse(&p.serialize()).unwrap();
    assert_eq!((q.mods,q.key),(0,120));
}
#[test]
fn settings_roundtrip_and_locales(){
    let mut p=Prefs::default();
    assert!(p.launch);
    p.launch=false;
    let old=p.serialize().split_whitespace().filter(|t|!t.starts_with("launch=")).collect::<Vec<_>>().join(" ");
    assert!(Prefs::parse(&old).unwrap().launch);
    assert!(p.rtl());
    assert_eq!(p.count("images",4),"4 صور");
    for i in 0..LANG.len(){
        p.lang=i;
        assert_eq!(Prefs::parse(&p.serialize()),Some(p.clone()));
        for k in SECTIONS.iter().flat_map(|a|a.iter()) {assert!(!p.t(k).is_empty(),"missing label {k} for lang {i}")}
    }
    assert!(Prefs::parse("1 2").is_none());
    let mut sys=Prefs::default();sys.lang_system=true;sys.lang=6;
    assert_eq!(Prefs::parse(&sys.serialize()),Some(sys.clone()));
    let legacy_lang=sys.serialize().split_whitespace().filter(|t|!t.starts_with("lang_system=")).collect::<Vec<_>>().join(" ");
    assert!(!Prefs::parse(&legacy_lang).unwrap().lang_system);
    assert_eq!(crate::win::map_locale("ar-EG"),0);
    assert_eq!(crate::win::map_locale("en-GB"),6);
    assert_eq!(crate::win::map_locale("zh-Hant-TW"),30);
    assert_eq!(crate::win::map_locale("zh-CN"),29);
    assert_eq!(crate::win::map_locale("nb-NO"),19);
    assert_eq!(crate::win::map_locale("xx-YY"),6);
    let mut q=Prefs::default();q.align=20;q.align_h=80;
    assert_eq!(Prefs::parse(&q.serialize()),Some(q.clone()));
    let legacy=q.serialize().split_whitespace().filter(|t|!t.starts_with("align_h=")).collect::<Vec<_>>().join(" ");
    assert_eq!(Prefs::parse(&legacy).unwrap().align_h,20);
    // Display fingerprint: negative coordinates (display left of the
    // primary) and onboarding/seen versions round-trip; settings files
    // from before these fields parse with them unset.
    let mut m=Prefs::default();
    m.remember_display(R(-1920,0,0,1040),R(-1920,0,0,1080),false,144);
    m.onboarding=1;m.seen_version=version_code();
    assert_eq!(Prefs::parse(&m.serialize()),Some(m.clone()));
    assert!(!m.display_fingerprint_empty());
    assert!(Prefs::default().display_fingerprint_empty());
    let old=m.serialize().split_whitespace()
        .filter(|t|!t.starts_with("display_")&&!t.starts_with("onboarding=")&&!t.starts_with("seen_version="))
        .collect::<Vec<_>>().join(" ");
    let parsed=Prefs::parse(&old).unwrap();
    assert!(parsed.display_fingerprint_empty());
    assert_eq!((parsed.onboarding,parsed.seen_version),(0,0));
    assert!(version_code()>=304);
}
