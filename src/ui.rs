use crate::{canvas::Canvas,model::*,native::*,prefs::*,shelf::*,win::*};

const WHITE:u32=0xffffff;
const ACCENT:u32=0x020202;
const ON:u32=0x030303;
const MUTED:u32=0xc7c7c7;
const VIOLET:u32=0x8b5cf6;
const PAPER:u32=0x141414;
const HOVER:u32=0x1c1c1c;
const CHIP:u32=0x262626;
const DANGER:u32=0xff6b6b;
/// Emoji catalog entry: (glyph, search keywords, accepts a skin tone).
/// Glyphs may be multi-codepoint sequences (ZWJ, flags, VS16); the picker
/// pastes the whole sequence, never a single char.
pub type EmojiEntry=(&'static str,&'static str,bool);
pub const SKIN_TONES:[&str;6]=["","\u{1f3fb}","\u{1f3fc}","\u{1f3fd}","\u{1f3fe}","\u{1f3ff}"];
pub const SKIN_COLORS:[u32;6]=[0xffcc4d,0xf7d7c4,0xe0bb95,0xbf8f68,0x9b643d,0x5a4637];
pub fn apply_skin(glyph:&str,tone:usize)->String{
    if tone==0||tone>=SKIN_TONES.len(){return glyph.into()}
    let mut chars=glyph.chars();
    let Some(first)=chars.next() else{return glyph.into()};
    let rest: String=chars.collect();
    // Drop a variation selector right after the base so ✌️ becomes ✌🏽.
    let rest=rest.strip_prefix('\u{fe0f}').unwrap_or(&rest);
    format!("{first}{}{rest}",SKIN_TONES[tone])
}
pub fn push_recent(recents:&mut Vec<String>,glyph:&str){
    recents.retain(|g|g!=glyph);
    recents.insert(0,glyph.into());
    recents.truncate(77);
}
/// Multi-word AND emoji search with the same Arabic folding as card
/// search ("امراه" finds امرأة, "red heart" needs both words).
/// Duplicate catalog entries are returned once.
pub fn emoji_search(query:&str,tone:usize)->Vec<String>{
    let q=fold(query);
    let words:Vec<&str>=q.split_whitespace().collect();
    if words.is_empty(){return Vec::new()}
    let arabic=query.chars().any(|c|matches!(c as u32,0x600..=0x6ff));
    let mut out:Vec<String>=Vec::new();
    let mut seen=std::collections::HashSet::new();
    for (_,items) in EMOJI.iter().skip(1){
        for (glyph,keys,skin) in *items{
            let folded=if arabic&&keys.chars().any(|c|matches!(c as u32,0x600..=0x6ff)){fold(keys)}else{String::new()};
            let hay:&str=if folded.is_empty(){keys}else{&folded};
            if words.iter().all(|w|hay.contains(w)||glyph.contains(w)){
                let g=if *skin{apply_skin(glyph,tone)}else{glyph.to_string()};
                if seen.insert(g.clone()){out.push(g)}
            }
        }
    }
    out
}
/// Emoji grid rows are 36px; only the rows intersecting the viewport
/// (plus one spare row) are drawn/hit-tested per paint.
pub fn emoji_visible_range(len:usize,cols:i32,scroll:i32,room:i32)->std::ops::Range<usize>{
    emoji_rows(len,cols,scroll,room,36)
}
fn emoji_rows(len:usize,cols:i32,scroll:i32,room:i32,row:i32)->std::ops::Range<usize>{
    let cols=cols.max(1) as usize;
    let first=(scroll.max(0)/row) as usize;
    let last=((scroll.max(0)+room.max(0)+row-1)/row+1) as usize;
    (first*cols).min(len)..(last*cols).min(len)
}
/// Human file size for file cards/preview (binary units, 1 decimal
/// above bytes, trailing ".0" trimmed).
pub fn human_size(n:u64)->String{
    const UNITS:[&str;5]=["B","KB","MB","GB","TB"];
    let mut v=n as f64;let mut u=0;
    while v>=1024.&&u<UNITS.len()-1{v/=1024.;u+=1}
    if u==0{format!("{n} B")}
    else if v.fract()<0.05{format!("{v:.0} {}",UNITS[u])}
    else{format!("{v:.1} {}",UNITS[u])}
}
// Offline file metadata via one stat: size, folder marker, or a
// missing marker. No model/storage change; called only for visible
// file cards and the preview.
// Returns (label, is_folder); the folder marker is drawn as a glyph
// by the caller, never as an emoji prefix (that would route the
// whole label through the emoji renderer).
thread_local!{
    /// Paint-loop metadata cache: path -> (checked_at, size, is_folder).
    /// A stat per visible file card per frame is pure jank; 30s TTL
    /// matches the REFRESH cadence that repaints age labels anyway.
    static FILE_META:std::cell::RefCell<std::collections::HashMap<String,(std::time::Instant,Option<(u64,bool)>)>>
        =std::cell::RefCell::new(std::collections::HashMap::new());
}
fn file_stat(path:&str)->Option<(u64,bool)>{
    FILE_META.with(|c|{
        let mut c=c.borrow_mut();
        if let Some((at,v))=c.get(path){
            if at.elapsed()<std::time::Duration::from_secs(30){return *v}
        }
        let v=std::fs::metadata(path).ok().map(|m|(m.len(),m.is_dir()));
        if c.len()>512{c.clear();}
        c.insert(path.to_string(),(std::time::Instant::now(),v));
        v
    })
}
pub fn file_meta(path:&str,arabic:bool)->(String,bool){
    match file_stat(path){
        Some((_,true))=>(if arabic{"مجلد".into()}else{"Folder".into()},true),
        Some((len,false))=>(human_size(len),false),
        None=>(if arabic{"غير موجود".into()}else{"Missing".into()},false),
    }
}
/// Glyphs whose original presentation is text, not color emoji.
pub fn text_symbol(g:&str)->bool{
    matches!(g.chars().next(),Some('\u{260e}'|'\u{2615}'|'\u{2618}'|'\u{2626}'|'\u{262a}'|'\u{262e}'|'\u{262f}'|'\u{2638}'|'\u{2648}'..='\u{2653}'|'\u{2660}'|'\u{2663}'|'\u{2665}'|'\u{2666}'|'\u{267b}'|'\u{267f}'|'\u{2695}'|'\u{2696}'|'\u{26a0}'|'\u{26a1}'|'\u{26aa}'|'\u{26ab}'|'\u{26bd}'|'\u{26be}'|'\u{26c4}'|'\u{26c5}'|'\u{26ce}'|'\u{26d4}'|'\u{26ea}'|'\u{26f2}'|'\u{26f3}'|'\u{26f5}'|'\u{26fa}'|'\u{26fd}'|'\u{2702}'|'\u{2705}'|'\u{2708}'|'\u{2709}'|'\u{270c}'|'\u{270d}'|'\u{2712}'|'\u{2714}'|'\u{2716}'|'\u{271d}'|'\u{2721}'|'\u{2733}'|'\u{2734}'|'\u{2744}'|'\u{2747}'|'\u{274c}'|'\u{274e}'|'\u{2753}'|'\u{2754}'|'\u{2755}'|'\u{2757}'|'\u{2795}'|'\u{2796}'|'\u{2797}'|'\u{27a1}'|'\u{27b0}'|'\u{27bf}'|'\u{2934}'|'\u{2935}'|'\u{2b05}'|'\u{2b06}'|'\u{2b07}'|'\u{2b1b}'|'\u{2b1c}'|'\u{2b50}'|'\u{2b55}'|'\u{3030}'|'\u{303d}'|'\u{3297}'|'\u{3299}'))
}
macro_rules! e {($g:literal,$k:literal)=>{($g,$k,false)};($g:literal,$k:literal,skin)=>{($g,$k,true)}}
// Full base catalog in Unicode CLDR order (emoji-test 15.1 plus
// Emoji 16 additions): 1,906 base sequences across the eight
// picker categories. Skin-tone variants are generated by
// apply_skin instead of stored, so the static table stays lean;
// curated Arabic search keywords from earlier rounds are merged
// into each entry. Flags live in Symbols, as upstream.
pub const EMOJI:[(&str,&[EmojiEntry]);9]=[
    ("recents",&[]),
    ("smileys",&[
        e!("😀","grinning face grin smile happy وجه ابتسامة"),e!("😃","grinning face with big eyes smile happy"),e!("😄","grinning face with smiling eyes laugh smile"),e!("😁","beaming face with smiling eyes grin teeth"),e!("😆","grinning squinting face laugh squint"),e!("😅","grinning face with sweat smile"),
        e!("🤣","rolling on the floor laughing rofl laugh ضحك"),e!("😂","face with tears of joy laugh ضحك"),e!("🙂","slightly smiling face slight smile"),e!("🙃","upside-down face upside down"),e!("🫠","melting face"),e!("😉","winking face wink"),
        e!("😊","smiling face with smiling eyes blush smile"),e!("😇","smiling face with halo angel"),e!("🥰","smiling face with hearts love"),e!("😍","smiling face with heart-eyes heart eyes love حب"),e!("🤩","star-struck star struck"),e!("😘","face blowing a kiss"),
        e!("😗","kissing face"),e!("☺️","smiling face"),e!("😚","kissing face with closed eyes"),e!("😙","kissing face with smiling eyes"),e!("🥲","smiling face with tear"),e!("😋","face savoring food yum tongue"),
        e!("😛","face with tongue"),e!("😜","winking face with tongue wink"),e!("🤪","zany face crazy"),e!("😝","squinting face with tongue squint"),e!("🤑","money-mouth face money mouth مال"),e!("🤗","smiling face with open hands hug"),
        e!("🤭","face with hand over mouth giggle oops"),e!("🫢","face with open eyes and hand over mouth"),e!("🫣","face with peeking eye"),e!("🤫","shushing face shush quiet"),e!("🤔","thinking face think تفكير"),e!("🫡","saluting face salute"),
        e!("🤐","zipper-mouth face"),e!("🤨","face with raised eyebrow"),e!("😐","neutral face"),e!("😑","expressionless face"),e!("😶","face without mouth"),e!("🫥","dotted line face invisible"),
        e!("😶‍🌫️","face in clouds"),e!("😏","smirking face smirk"),e!("😒","unamused face"),e!("🙄","face with rolling eyes eye roll"),e!("😬","grimacing face"),e!("😮‍💨","face exhaling"),
        e!("🤥","lying face pinocchio كذب"),e!("🫨","shaking face"),e!("🙂‍↔️","head shaking horizontally no لا"),e!("🙂‍↕️","head shaking vertically nodding yes نعم"),e!("😌","relieved face calm"),e!("😔","pensive face"),
        e!("😪","sleepy face"),e!("🤤","drooling face"),e!("😴","sleeping face sleep tired نوم"),e!("😷","face with medical mask"),e!("🤒","face with thermometer"),e!("🤕","face with head-bandage"),
        e!("🤢","nauseated face"),e!("🤮","face vomiting sick"),e!("🤧","sneezing face sick"),e!("🥵","hot face sweating حر"),e!("🥶","cold face freezing برد"),e!("🥴","woozy face drunk"),
        e!("😵","face with crossed-out eyes"),e!("😵‍💫","face with spiral eyes dizzy"),e!("🤯","exploding head mind blown"),e!("🤠","cowboy hat face"),e!("🥳","partying face party celebrate احتفال"),e!("🥸","disguised face disguise"),
        e!("😎","smiling face with sunglasses cool"),e!("🤓","nerd face glasses"),e!("🧐","face with monocle"),e!("😕","confused face"),e!("🫤","face with diagonal mouth"),e!("😟","worried face"),
        e!("🙁","slightly frowning face"),e!("☹️","frowning face"),e!("😮","face with open mouth surprise wow"),e!("😯","hushed face"),e!("😲","astonished face"),e!("😳","flushed face"),
        e!("🥺","pleading face puppy"),e!("🥹","face holding back tears"),e!("😦","frowning face with open mouth"),e!("😧","anguished face"),e!("😨","fearful face خوف"),e!("😰","anxious face with sweat"),
        e!("😥","sad but relieved face"),e!("😢","crying face cry sad حزن"),e!("😭","loudly crying face sob cry بكاء"),e!("😱","face screaming in fear scream خوف"),e!("😖","confounded face"),e!("😣","persevering face"),
        e!("😞","disappointed face"),e!("😓","downcast face with sweat"),e!("😩","weary face"),e!("😫","tired face"),e!("🥱","yawning face tired"),e!("😤","face with steam from nose triumph"),
        e!("😡","enraged face angry mad غضب"),e!("😠","angry face"),e!("🤬","face with symbols on mouth"),e!("😈","smiling face with horns devil"),e!("👿","angry face with horns"),e!("💀","skull death"),
        e!("☠️","skull and crossbones"),e!("💩","pile of poo poop"),e!("🤡","clown face"),e!("👹","ogre"),e!("👺","goblin"),e!("👻","ghost"),
        e!("👽","alien"),e!("👾","alien monster"),e!("🤖","robot"),e!("😺","grinning cat"),e!("😸","grinning cat with smiling eyes"),e!("😹","cat with tears of joy"),
        e!("😻","smiling cat with heart-eyes"),e!("😼","cat with wry smile"),e!("😽","kissing cat"),e!("🙀","weary cat"),e!("😿","crying cat"),e!("😾","pouting cat"),
        e!("🙈","see-no-evil monkey see no evil"),e!("🙉","hear-no-evil monkey"),e!("🙊","speak-no-evil monkey"),e!("💌","love letter"),e!("💘","heart with arrow"),e!("💝","heart with ribbon"),
        e!("💖","sparkling heart"),e!("💗","growing heart"),e!("💓","beating heart heartbeat"),e!("💞","revolving hearts"),e!("💕","two hearts"),e!("💟","heart decoration قلب"),
        e!("❣️","heart exclamation قلب"),e!("💔","broken heart"),e!("❤️‍🔥","heart on fire love نار قلب"),e!("❤️‍🩹","mending heart"),e!("❤️","red heart love قلب حب"),e!("🩷","pink heart"),
        e!("🧡","orange heart"),e!("💛","yellow heart"),e!("💚","green heart"),e!("💙","blue heart"),e!("🩵","light blue heart"),e!("💜","purple heart قلب"),
        e!("🤎","brown heart"),e!("🖤","black heart"),e!("🩶","grey heart"),e!("🤍","white heart"),e!("💋","kiss mark"),e!("💯","hundred points perfect"),
        e!("💢","anger symbol"),e!("💥","collision boom explosion"),e!("💫","dizzy star"),e!("💦","sweat droplets"),e!("💨","dashing away"),e!("🕳️","hole"),
        e!("💬","speech balloon"),e!("👁️‍🗨️","eye in speech bubble"),e!("🗨️","left speech bubble"),e!("🗯️","right anger bubble"),e!("💭","thought balloon"),e!("💤","zzz"),
        e!("🫩","face with bags under eyes tired"),
    ]),
    ("people",&[
        e!("👋","waving hand wave hello مرحبا",skin),e!("🤚","raised back of hand",skin),e!("🖐️","hand with fingers splayed",skin),e!("✋","raised hand stop",skin),e!("🖖","vulcan salute",skin),e!("🫱","rightwards hand",skin),
        e!("🫲","leftwards hand",skin),e!("🫳","palm down hand",skin),e!("🫴","palm up hand",skin),e!("🫷","leftwards pushing hand",skin),e!("🫸","rightwards pushing hand",skin),e!("👌","ok hand perfect تمام",skin),
        e!("🤌","pinched fingers",skin),e!("🤏","pinching hand",skin),e!("✌️","victory hand peace",skin),e!("🤞","crossed fingers luck",skin),e!("🫰","hand with index finger and thumb crossed heart حب",skin),e!("🤟","love-you gesture love you hand",skin),
        e!("🤘","sign of the horns rock",skin),e!("🤙","call me hand",skin),e!("👈","backhand index pointing left point",skin),e!("👉","backhand index pointing right point",skin),e!("👆","backhand index pointing up point",skin),e!("🖕","middle finger",skin),
        e!("👇","backhand index pointing down point",skin),e!("☝️","index pointing up",skin),e!("🫵","index pointing at the viewer",skin),e!("👍","thumbs up yes like موافق",skin),e!("👎","thumbs down no",skin),e!("✊","raised fist",skin),
        e!("👊","oncoming fist",skin),e!("🤛","left-facing fist",skin),e!("🤜","right-facing fist",skin),e!("👏","clapping hands clap applause تصفيق",skin),e!("🙌","raising hands celebrate",skin),e!("🫶","heart hands love",skin),
        e!("👐","open hands",skin),e!("🤲","palms up together",skin),e!("🤝","handshake deal اتفاق",skin),e!("🙏","folded hands pray please thanks شكرا",skin),e!("✍️","writing hand",skin),e!("💅","nail polish",skin),
        e!("🤳","selfie",skin),e!("💪","flexed biceps muscle strong قوة",skin),e!("🦾","mechanical arm"),e!("🦿","mechanical leg"),e!("🦵","leg",skin),e!("🦶","foot قدم",skin),
        e!("👂","ear أذن",skin),e!("🦻","ear with hearing aid",skin),e!("👃","nose أنف",skin),e!("🧠","brain عقل"),e!("🫀","anatomical heart organ قلب"),e!("🫁","lungs رئة"),
        e!("🦷","tooth سن"),e!("🦴","bone عظم"),e!("👀","eyes look عيون"),e!("👁️","eye عين"),e!("👅","tongue لسان"),e!("👄","mouth فم"),
        e!("🫦","biting lip"),e!("👶","baby طفل",skin),e!("🧒","child",skin),e!("👦","boy",skin),e!("👧","girl",skin),e!("🧑","person شخص",skin),
        e!("👱","person blond hair",skin),e!("👨","man رجل",skin),e!("🧔","person beard",skin),e!("🧔‍♂️","man beard",skin),e!("🧔‍♀️","woman beard",skin),e!("👨‍🦰","man red hair",skin),
        e!("👨‍🦱","man curly hair",skin),e!("👨‍🦳","man white hair",skin),e!("👨‍🦲","man bald",skin),e!("👩","woman امرأة",skin),e!("👩‍🦰","woman red hair",skin),e!("🧑‍🦰","person red hair",skin),
        e!("👩‍🦱","woman curly hair",skin),e!("🧑‍🦱","person curly hair",skin),e!("👩‍🦳","woman white hair",skin),e!("🧑‍🦳","person white hair",skin),e!("👩‍🦲","woman bald",skin),e!("🧑‍🦲","person bald",skin),
        e!("👱‍♀️","woman blond hair",skin),e!("👱‍♂️","man blond hair",skin),e!("🧓","older person",skin),e!("👴","old man",skin),e!("👵","old woman",skin),e!("🙍","person frowning",skin),
        e!("🙍‍♂️","man frowning",skin),e!("🙍‍♀️","woman frowning",skin),e!("🙎","person pouting",skin),e!("🙎‍♂️","man pouting",skin),e!("🙎‍♀️","woman pouting",skin),e!("🙅","person gesturing no",skin),
        e!("🙅‍♂️","man gesturing no",skin),e!("🙅‍♀️","woman gesturing no",skin),e!("🙆","person gesturing ok",skin),e!("🙆‍♂️","man gesturing ok",skin),e!("🙆‍♀️","woman gesturing ok",skin),e!("💁","person tipping hand",skin),
        e!("💁‍♂️","man tipping hand",skin),e!("💁‍♀️","woman tipping hand",skin),e!("🙋","person raising hand",skin),e!("🙋‍♂️","man raising hand",skin),e!("🙋‍♀️","woman raising hand",skin),e!("🧏","deaf person",skin),
        e!("🧏‍♂️","deaf man",skin),e!("🧏‍♀️","deaf woman",skin),e!("🙇","person bowing",skin),e!("🙇‍♂️","man bowing",skin),e!("🙇‍♀️","woman bowing",skin),e!("🤦","person facepalming",skin),
        e!("🤦‍♂️","man facepalming",skin),e!("🤦‍♀️","woman facepalming",skin),e!("🤷","person shrugging",skin),e!("🤷‍♂️","man shrugging",skin),e!("🤷‍♀️","woman shrugging",skin),e!("🧑‍⚕️","health worker طبيب",skin),
        e!("👨‍⚕️","man health worker",skin),e!("👩‍⚕️","woman health worker doctor طبيبة",skin),e!("🧑‍🎓","student طالب",skin),e!("👨‍🎓","man student",skin),e!("👩‍🎓","woman student",skin),e!("🧑‍🏫","teacher معلم",skin),
        e!("👨‍🏫","man teacher",skin),e!("👩‍🏫","woman teacher",skin),e!("🧑‍⚖️","judge",skin),e!("👨‍⚖️","man judge",skin),e!("👩‍⚖️","woman judge",skin),e!("🧑‍🌾","farmer",skin),
        e!("👨‍🌾","man farmer",skin),e!("👩‍🌾","woman farmer",skin),e!("🧑‍🍳","cook chef طباخ",skin),e!("👨‍🍳","man cook",skin),e!("👩‍🍳","woman cook",skin),e!("🧑‍🔧","mechanic",skin),
        e!("👨‍🔧","man mechanic",skin),e!("👩‍🔧","woman mechanic",skin),e!("🧑‍🏭","factory worker",skin),e!("👨‍🏭","man factory worker",skin),e!("👩‍🏭","woman factory worker",skin),e!("🧑‍💼","office worker",skin),
        e!("👨‍💼","man office worker",skin),e!("👩‍💼","woman office worker",skin),e!("🧑‍🔬","scientist عالم",skin),e!("👨‍🔬","man scientist",skin),e!("👩‍🔬","woman scientist",skin),e!("🧑‍💻","technologist coder برمجة",skin),
        e!("👨‍💻","man technologist coder",skin),e!("👩‍💻","woman technologist coder برمجة",skin),e!("🧑‍🎤","singer",skin),e!("👨‍🎤","man singer",skin),e!("👩‍🎤","woman singer",skin),e!("🧑‍🎨","artist فنان",skin),
        e!("👨‍🎨","man artist",skin),e!("👩‍🎨","woman artist",skin),e!("🧑‍✈️","pilot",skin),e!("👨‍✈️","man pilot",skin),e!("👩‍✈️","woman pilot",skin),e!("🧑‍🚀","astronaut space فضاء",skin),
        e!("👨‍🚀","man astronaut",skin),e!("👩‍🚀","woman astronaut",skin),e!("🧑‍🚒","firefighter",skin),e!("👨‍🚒","man firefighter",skin),e!("👩‍🚒","woman firefighter",skin),e!("👮","police officer",skin),
        e!("👮‍♂️","man police officer",skin),e!("👮‍♀️","woman police officer",skin),e!("🕵️","detective",skin),e!("🕵️‍♂️","man detective",skin),e!("🕵️‍♀️","woman detective",skin),e!("💂","guard",skin),
        e!("💂‍♂️","man guard",skin),e!("💂‍♀️","woman guard",skin),e!("🥷","ninja",skin),e!("👷","construction worker",skin),e!("👷‍♂️","man construction worker",skin),e!("👷‍♀️","woman construction worker",skin),
        e!("🫅","person with crown",skin),e!("🤴","prince",skin),e!("👸","princess",skin),e!("👳","person wearing turban",skin),e!("👳‍♂️","man wearing turban",skin),e!("👳‍♀️","woman wearing turban",skin),
        e!("👲","person with skullcap",skin),e!("🧕","woman with headscarf",skin),e!("🤵","person in tuxedo",skin),e!("🤵‍♂️","man in tuxedo",skin),e!("🤵‍♀️","woman in tuxedo",skin),e!("👰","person with veil",skin),
        e!("👰‍♂️","man with veil",skin),e!("👰‍♀️","woman with veil",skin),e!("🤰","pregnant woman",skin),e!("🫃","pregnant man",skin),e!("🫄","pregnant person",skin),e!("🤱","breast-feeding",skin),
        e!("👩‍🍼","woman feeding baby",skin),e!("👨‍🍼","man feeding baby",skin),e!("🧑‍🍼","person feeding baby",skin),e!("👼","baby angel",skin),e!("🎅","santa claus",skin),e!("🤶","mrs claus",skin),
        e!("🧑‍🎄","mx claus",skin),e!("🦸","superhero",skin),e!("🦸‍♂️","man superhero",skin),e!("🦸‍♀️","woman superhero",skin),e!("🦹","supervillain",skin),e!("🦹‍♂️","man supervillain",skin),
        e!("🦹‍♀️","woman supervillain",skin),e!("🧙","mage",skin),e!("🧙‍♂️","man mage",skin),e!("🧙‍♀️","woman mage",skin),e!("🧚","fairy",skin),e!("🧚‍♂️","man fairy",skin),
        e!("🧚‍♀️","woman fairy",skin),e!("🧛","vampire",skin),e!("🧛‍♂️","man vampire",skin),e!("🧛‍♀️","woman vampire",skin),e!("🧜","merperson",skin),e!("🧜‍♂️","merman",skin),
        e!("🧜‍♀️","mermaid",skin),e!("🧝","elf",skin),e!("🧝‍♂️","man elf",skin),e!("🧝‍♀️","woman elf",skin),e!("🧞","genie"),e!("🧞‍♂️","man genie"),
        e!("🧞‍♀️","woman genie"),e!("🧟","zombie"),e!("🧟‍♂️","man zombie"),e!("🧟‍♀️","woman zombie"),e!("🧌","troll"),e!("💆","person getting massage",skin),
        e!("💆‍♂️","man getting massage",skin),e!("💆‍♀️","woman getting massage",skin),e!("💇","person getting haircut",skin),e!("💇‍♂️","man getting haircut",skin),e!("💇‍♀️","woman getting haircut",skin),e!("🚶","person walking",skin),
        e!("🚶‍♂️","man walking",skin),e!("🚶‍♀️","woman walking",skin),e!("🚶‍➡️","person walking facing right",skin),e!("🚶‍♀️‍➡️","woman walking facing right",skin),e!("🚶‍♂️‍➡️","man walking facing right",skin),e!("🧍","person standing",skin),
        e!("🧍‍♂️","man standing",skin),e!("🧍‍♀️","woman standing",skin),e!("🧎","person kneeling",skin),e!("🧎‍♂️","man kneeling",skin),e!("🧎‍♀️","woman kneeling",skin),e!("🧎‍➡️","person kneeling facing right",skin),
        e!("🧎‍♀️‍➡️","woman kneeling facing right",skin),e!("🧎‍♂️‍➡️","man kneeling facing right",skin),e!("🧑‍🦯","person with white cane",skin),e!("🧑‍🦯‍➡️","person with white cane facing right",skin),e!("👨‍🦯","man with white cane",skin),e!("👨‍🦯‍➡️","man with white cane facing right",skin),
        e!("👩‍🦯","woman with white cane",skin),e!("👩‍🦯‍➡️","woman with white cane facing right",skin),e!("🧑‍🦼","person in motorized wheelchair",skin),e!("🧑‍🦼‍➡️","person in motorized wheelchair facing right",skin),e!("👨‍🦼","man in motorized wheelchair",skin),e!("👨‍🦼‍➡️","man in motorized wheelchair facing right",skin),
        e!("👩‍🦼","woman in motorized wheelchair",skin),e!("👩‍🦼‍➡️","woman in motorized wheelchair facing right",skin),e!("🧑‍🦽","person in manual wheelchair",skin),e!("🧑‍🦽‍➡️","person in manual wheelchair facing right",skin),e!("👨‍🦽","man in manual wheelchair",skin),e!("👨‍🦽‍➡️","man in manual wheelchair facing right",skin),
        e!("👩‍🦽","woman in manual wheelchair",skin),e!("👩‍🦽‍➡️","woman in manual wheelchair facing right",skin),e!("🏃","person running run ركض",skin),e!("🏃‍♂️","man running",skin),e!("🏃‍♀️","woman running",skin),e!("🏃‍➡️","person running facing right",skin),
        e!("🏃‍♀️‍➡️","woman running facing right",skin),e!("🏃‍♂️‍➡️","man running facing right",skin),e!("💃","woman dancing dancer رقص",skin),e!("🕺","man dancing dancer",skin),e!("🕴️","person in suit levitating",skin),e!("👯","people with bunny ears"),
        e!("👯‍♂️","men with bunny ears"),e!("👯‍♀️","women with bunny ears"),e!("🧖","person in steamy room",skin),e!("🧖‍♂️","man in steamy room",skin),e!("🧖‍♀️","woman in steamy room",skin),e!("🧗","person climbing تسلق",skin),
        e!("🧗‍♂️","man climbing",skin),e!("🧗‍♀️","woman climbing",skin),e!("🤺","person fencing"),e!("🏇","horse racing",skin),e!("⛷️","skier"),e!("🏂","snowboarder",skin),
        e!("🏌️","person golfing",skin),e!("🏌️‍♂️","man golfing",skin),e!("🏌️‍♀️","woman golfing",skin),e!("🏄","person surfing",skin),e!("🏄‍♂️","man surfing",skin),e!("🏄‍♀️","woman surfing",skin),
        e!("🚣","person rowing boat",skin),e!("🚣‍♂️","man rowing boat",skin),e!("🚣‍♀️","woman rowing boat",skin),e!("🏊","person swimming سباحة",skin),e!("🏊‍♂️","man swimming",skin),e!("🏊‍♀️","woman swimming",skin),
        e!("⛹️","person bouncing ball",skin),e!("⛹️‍♂️","man bouncing ball",skin),e!("⛹️‍♀️","woman bouncing ball",skin),e!("🏋️","person lifting weights weight رياضة",skin),e!("🏋️‍♂️","man lifting weights",skin),e!("🏋️‍♀️","woman lifting weights",skin),
        e!("🚴","person biking cycling دراجة",skin),e!("🚴‍♂️","man biking",skin),e!("🚴‍♀️","woman biking",skin),e!("🚵","person mountain biking",skin),e!("🚵‍♂️","man mountain biking",skin),e!("🚵‍♀️","woman mountain biking",skin),
        e!("🤸","person cartwheeling cartwheel",skin),e!("🤸‍♂️","man cartwheeling",skin),e!("🤸‍♀️","woman cartwheeling",skin),e!("🤼","people wrestling"),e!("🤼‍♂️","men wrestling"),e!("🤼‍♀️","women wrestling"),
        e!("🤽","person playing water polo",skin),e!("🤽‍♂️","man playing water polo",skin),e!("🤽‍♀️","woman playing water polo",skin),e!("🤾","person playing handball",skin),e!("🤾‍♂️","man playing handball",skin),e!("🤾‍♀️","woman playing handball",skin),
        e!("🤹","person juggling",skin),e!("🤹‍♂️","man juggling",skin),e!("🤹‍♀️","woman juggling",skin),e!("🧘","person in lotus position yoga meditation",skin),e!("🧘‍♂️","man in lotus position",skin),e!("🧘‍♀️","woman in lotus position",skin),
        e!("🛀","person taking bath حمام",skin),e!("🛌","person in bed نوم",skin),e!("🧑‍🤝‍🧑","people holding hands",skin),e!("👭","women holding hands",skin),e!("👫","woman and man holding hands",skin),e!("👬","men holding hands",skin),
        e!("💏","kiss",skin),e!("👩‍❤️‍💋‍👨","kiss woman, man",skin),e!("👨‍❤️‍💋‍👨","kiss man, man",skin),e!("👩‍❤️‍💋‍👩","kiss woman, woman",skin),e!("💑","couple with heart",skin),e!("👩‍❤️‍👨","couple with heart woman, man",skin),
        e!("👨‍❤️‍👨","couple with heart man, man",skin),e!("👩‍❤️‍👩","couple with heart woman, woman",skin),e!("👨‍👩‍👦","family man, woman, boy"),e!("👨‍👩‍👧","family man, woman, girl عائلة"),e!("👨‍👩‍👧‍👦","family man, woman, girl, boy"),e!("👨‍👩‍👦‍👦","family man, woman, boy, boy"),
        e!("👨‍👩‍👧‍👧","family man, woman, girl, girl"),e!("👨‍👨‍👦","family man, man, boy"),e!("👨‍👨‍👧","family man, man, girl عائلة"),e!("👨‍👨‍👧‍👦","family man, man, girl, boy"),e!("👨‍👨‍👦‍👦","family man, man, boy, boy"),e!("👨‍👨‍👧‍👧","family man, man, girl, girl"),
        e!("👩‍👩‍👦","family woman, woman, boy عائلة"),e!("👩‍👩‍👧","family woman, woman, girl"),e!("👩‍👩‍👧‍👦","family woman, woman, girl, boy"),e!("👩‍👩‍👦‍👦","family woman, woman, boy, boy"),e!("👩‍👩‍👧‍👧","family woman, woman, girl, girl"),e!("👨‍👦","family man, boy"),
        e!("👨‍👦‍👦","family man, boy, boy"),e!("👨‍👧","family man, girl"),e!("👨‍👧‍👦","family man, girl, boy"),e!("👨‍👧‍👧","family man, girl, girl"),e!("👩‍👦","family woman, boy"),e!("👩‍👦‍👦","family woman, boy, boy"),
        e!("👩‍👧","family woman, girl"),e!("👩‍👧‍👦","family woman, girl, boy"),e!("👩‍👧‍👧","family woman, girl, girl"),e!("🗣️","speaking head"),e!("👤","bust in silhouette"),e!("👥","busts in silhouette"),
        e!("🫂","people hugging"),e!("👪","family"),e!("🧑‍🧑‍🧒","family adult, adult, child"),e!("🧑‍🧑‍🧒‍🧒","family adult, adult, child, child"),e!("🧑‍🧒","family adult, child"),e!("🧑‍🧒‍🧒","family adult, child, child"),
        e!("👣","footprints"),e!("🫆","fingerprint"),
    ]),
    ("animals",&[
        e!("🐵","monkey face قرد"),e!("🐒","monkey"),e!("🦍","gorilla"),e!("🦧","orangutan"),e!("🐶","dog face كلب"),e!("🐕","dog"),
        e!("🦮","guide dog"),e!("🐕‍🦺","service dog"),e!("🐩","poodle"),e!("🐺","wolf"),e!("🦊","fox ثعلب"),e!("🦝","raccoon"),
        e!("🐱","cat face قطة"),e!("🐈","cat"),e!("🐈‍⬛","black cat"),e!("🦁","lion أسد"),e!("🐯","tiger face نمر"),e!("🐅","tiger"),
        e!("🐆","leopard فهد"),e!("🐴","horse face حصان"),e!("🫎","moose"),e!("🫏","donkey"),e!("🐎","horse"),e!("🦄","unicorn"),
        e!("🦓","zebra حمار وحشي"),e!("🦌","deer غزال"),e!("🦬","bison"),e!("🐮","cow face بقرة"),e!("🐂","ox"),e!("🐃","water buffalo"),
        e!("🐄","cow"),e!("🐷","pig face"),e!("🐖","pig"),e!("🐗","boar"),e!("🐽","pig nose"),e!("🐏","ram"),
        e!("🐑","ewe"),e!("🐐","goat"),e!("🐪","camel جمل"),e!("🐫","two-hump camel"),e!("🦙","llama"),e!("🦒","giraffe زرافة"),
        e!("🐘","elephant فيل"),e!("🦣","mammoth"),e!("🦏","rhinoceros rhino"),e!("🦛","hippopotamus hippo"),e!("🐭","mouse face فأر"),e!("🐁","mouse"),
        e!("🐀","rat"),e!("🐹","hamster"),e!("🐰","rabbit face أرنب"),e!("🐇","rabbit"),e!("🐿️","chipmunk"),e!("🦫","beaver"),
        e!("🦔","hedgehog"),e!("🦇","bat"),e!("🐻","bear دب"),e!("🐻‍❄️","polar bear"),e!("🐨","koala"),e!("🐼","panda"),
        e!("🦥","sloth"),e!("🦦","otter"),e!("🦨","skunk"),e!("🦘","kangaroo"),e!("🦡","badger"),e!("🐾","paw prints"),
        e!("🦃","turkey"),e!("🐔","chicken"),e!("🐓","rooster"),e!("🐣","hatching chick"),e!("🐤","baby chick"),e!("🐥","front-facing baby chick"),
        e!("🐦","bird طائر"),e!("🐧","penguin بطريق"),e!("🕊️","dove"),e!("🦅","eagle نسر"),e!("🦆","duck بطة"),e!("🦢","swan بجعة"),
        e!("🦉","owl بومة"),e!("🦤","dodo"),e!("🪶","feather"),e!("🦩","flamingo"),e!("🦚","peacock طاووس"),e!("🦜","parrot ببغاء"),
        e!("🪽","wing"),e!("🐦‍⬛","black bird"),e!("🪿","goose"),e!("🐦‍🔥","phoenix"),e!("🐸","frog ضفدع"),e!("🐊","crocodile تمساح"),
        e!("🐢","turtle سلحفاة"),e!("🦎","lizard"),e!("🐍","snake ثعبان"),e!("🐲","dragon face"),e!("🐉","dragon"),e!("🦕","sauropod"),
        e!("🦖","t-rex"),e!("🐳","spouting whale حوت"),e!("🐋","whale حوت"),e!("🐬","dolphin"),e!("🦭","seal"),e!("🐟","fish"),
        e!("🐠","tropical fish سمك"),e!("🐡","blowfish سمك"),e!("🦈","shark قرش"),e!("🐙","octopus أخطبوط"),e!("🐚","spiral shell"),e!("🪸","coral"),
        e!("🪼","jellyfish"),e!("🐌","snail حلزون"),e!("🦋","butterfly فراشة"),e!("🐛","bug حشرة"),e!("🐜","ant نملة"),e!("🐝","honeybee bee نحلة"),
        e!("🪲","beetle"),e!("🐞","lady beetle"),e!("🦗","cricket"),e!("🪳","cockroach"),e!("🕷️","spider عنكبوت"),e!("🕸️","spider web"),
        e!("🦂","scorpion عقرب"),e!("🦟","mosquito"),e!("🪰","fly"),e!("🪱","worm"),e!("🦠","microbe"),e!("💐","bouquet"),
        e!("🌸","cherry blossom"),e!("💮","white flower"),e!("🪷","lotus"),e!("🏵️","rosette"),e!("🌹","rose وردة"),e!("🥀","wilted flower"),
        e!("🌺","hibiscus flower وردة"),e!("🌻","sunflower"),e!("🌼","blossom flower"),e!("🌷","tulip flower وردة"),e!("🪻","hyacinth"),e!("🌱","seedling نبتة"),
        e!("🪴","potted plant"),e!("🌲","evergreen tree pine شجرة"),e!("🌳","deciduous tree"),e!("🌴","palm tree نخلة"),e!("🌵","cactus صبار"),e!("🌾","sheaf of rice"),
        e!("🌿","herb عشب"),e!("☘️","shamrock"),e!("🍀","four leaf clover luck"),e!("🍁","maple leaf"),e!("🍂","fallen leaf leaves خريف"),e!("🍃","leaf fluttering in wind leaves ورق"),
        e!("🪹","empty nest"),e!("🪺","nest with eggs"),e!("🍄","mushroom"),e!("🪾","leafless tree"),
    ]),
    ("food",&[
        e!("🍇","grapes عنب"),e!("🍈","melon"),e!("🍉","watermelon بطيخ"),e!("🍊","tangerine orange برتقال"),e!("🍋","lemon ليمون"),e!("🍋‍🟩","lime"),
        e!("🍌","banana موز"),e!("🍍","pineapple أناناس"),e!("🥭","mango مانجو"),e!("🍎","red apple تفاح"),e!("🍏","green apple تفاح"),e!("🍐","pear"),
        e!("🍑","peach"),e!("🍒","cherries كرز"),e!("🍓","strawberry فراولة"),e!("🫐","blueberries"),e!("🥝","kiwi fruit كيوي"),e!("🍅","tomato طماطم"),
        e!("🫒","olive"),e!("🥥","coconut جوز الهند"),e!("🥑","avocado"),e!("🍆","eggplant باذنجان"),e!("🥔","potato بطاطس"),e!("🥕","carrot جزر"),
        e!("🌽","ear of corn ذرة"),e!("🌶️","hot pepper"),e!("🫑","bell pepper"),e!("🥒","cucumber"),e!("🥬","leafy green"),e!("🥦","broccoli بروكلي"),
        e!("🧄","garlic ثوم"),e!("🧅","onion بصل"),e!("🥜","peanuts فول سوداني"),e!("🫘","beans"),e!("🌰","chestnut"),e!("🫚","ginger root"),
        e!("🫛","pea pod"),e!("🍄‍🟫","brown mushroom"),e!("🍞","bread خبز"),e!("🥐","croissant"),e!("🥖","baguette bread"),e!("🫓","flatbread"),
        e!("🥨","pretzel"),e!("🥯","bagel"),e!("🥞","pancakes"),e!("🧇","waffle"),e!("🧀","cheese wedge جبن"),e!("🍖","meat on bone لحم"),
        e!("🍗","poultry leg chicken دجاج"),e!("🥩","cut of meat steak لحم"),e!("🥓","bacon"),e!("🍔","hamburger burger برجر"),e!("🍟","french fries بطاطس"),e!("🍕","pizza بيتزا"),
        e!("🌭","hot dog"),e!("🥪","sandwich ساندويتش"),e!("🌮","taco"),e!("🌯","burrito wrap"),e!("🫔","tamale"),e!("🥙","stuffed flatbread pita falafel فلافل"),
        e!("🧆","falafel فلافل"),e!("🥚","egg بيض"),e!("🍳","cooking fried egg بيض"),e!("🥘","shallow pan of food paella"),e!("🍲","pot of food stew"),e!("🫕","fondue"),
        e!("🥣","bowl with spoon"),e!("🥗","green salad سلطة"),e!("🍿","popcorn فشار"),e!("🧈","butter"),e!("🧂","salt"),e!("🥫","canned food"),
        e!("🍱","bento box"),e!("🍘","rice cracker"),e!("🍙","rice ball أرز"),e!("🍚","cooked rice أرز"),e!("🍛","curry rice كاري"),e!("🍜","steaming bowl noodles ramen نودلز"),
        e!("🍝","spaghetti pasta مكرونة"),e!("🍠","roasted sweet potato"),e!("🍢","oden"),e!("🍣","sushi سوشي"),e!("🍤","fried shrimp جمبري"),e!("🍥","fish cake with swirl"),
        e!("🥮","moon cake"),e!("🍡","dango"),e!("🥟","dumpling"),e!("🥠","fortune cookie"),e!("🥡","takeout box"),e!("🦀","crab سلطعون"),
        e!("🦞","lobster"),e!("🦐","shrimp جمبري"),e!("🦑","squid"),e!("🦪","oyster"),e!("🍦","soft ice cream آيس كريم"),e!("🍧","shaved ice"),
        e!("🍨","ice cream آيس كريم"),e!("🍩","doughnut donut"),e!("🍪","cookie"),e!("🎂","birthday cake كعكة"),e!("🍰","shortcake cake"),e!("🧁","cupcake"),
        e!("🥧","pie"),e!("🍫","chocolate bar شوكولاتة"),e!("🍬","candy حلوى"),e!("🍭","lollipop مصاصة"),e!("🍮","custard pudding كاسترد"),e!("🍯","honey pot عسل"),
        e!("🍼","baby bottle"),e!("🥛","glass of milk حليب"),e!("☕","hot beverage coffee قهوة"),e!("🫖","teapot شاي"),e!("🍵","teacup without handle tea شاي"),e!("🍶","sake"),
        e!("🍾","bottle with popping cork"),e!("🍷","wine glass"),e!("🍸","cocktail glass"),e!("🍹","tropical drink عصير"),e!("🍺","beer mug"),e!("🍻","clinking beer mugs"),
        e!("🥂","clinking glasses"),e!("🥃","tumbler glass"),e!("🫗","pouring liquid"),e!("🥤","cup with straw soda drink"),e!("🧋","bubble tea"),e!("🧃","beverage box juice عصير"),
        e!("🧉","mate"),e!("🧊","ice"),e!("🥢","chopsticks"),e!("🍽️","fork and knife with plate"),e!("🍴","fork and knife"),e!("🥄","spoon"),
        e!("🔪","kitchen knife"),e!("🫙","jar"),e!("🏺","amphora"),e!("🫜","root vegetable"),
    ]),
    ("travel",&[
        e!("🌍","globe showing europe-africa earth أرض"),e!("🌎","globe showing americas"),e!("🌏","globe showing asia-australia"),e!("🌐","globe with meridians"),e!("🗺️","world map خريطة"),e!("🗾","map of japan"),
        e!("🧭","compass بوصلة"),e!("🏔️","snow-capped mountain جبل"),e!("⛰️","mountain جبل"),e!("🌋","volcano"),e!("🗻","mount fuji"),e!("🏕️","camping تخييم"),
        e!("🏖️","beach with umbrella شاطئ"),e!("🏜️","desert صحراء"),e!("🏝️","desert island beach جزيرة"),e!("🏞️","national park"),e!("🏟️","stadium"),e!("🏛️","classical building"),
        e!("🏗️","building construction"),e!("🧱","brick"),e!("🪨","rock صخرة"),e!("🪵","wood"),e!("🛖","hut كوخ"),e!("🏘️","houses"),
        e!("🏚️","derelict house"),e!("🏠","house home بيت"),e!("🏡","house with garden"),e!("🏢","office building"),e!("🏣","japanese post office"),e!("🏤","post office"),
        e!("🏥","hospital"),e!("🏦","bank"),e!("🏨","hotel"),e!("🏩","love hotel"),e!("🏪","convenience store"),e!("🏫","school"),
        e!("🏬","department store"),e!("🏭","factory"),e!("🏯","japanese castle"),e!("🏰","castle قلعة"),e!("💒","wedding"),e!("🗼","tokyo tower برج"),
        e!("🗽","statue of liberty"),e!("⛪","church"),e!("🕌","mosque"),e!("🛕","hindu temple"),e!("🕍","synagogue"),e!("⛩️","shinto shrine"),
        e!("🕋","kaaba"),e!("⛲","fountain نافورة"),e!("⛺","tent"),e!("🌁","foggy"),e!("🌃","night with stars city ليل"),e!("🏙️","cityscape مدينة"),
        e!("🌄","sunrise over mountains شروق"),e!("🌅","sunrise شروق"),e!("🌆","cityscape at dusk city مدينة"),e!("🌇","sunset غروب"),e!("🌉","bridge at night جسر"),e!("♨️","hot springs"),
        e!("🎠","carousel horse"),e!("🛝","playground slide"),e!("🎡","ferris wheel"),e!("🎢","roller coaster"),e!("💈","barber pole"),e!("🎪","circus tent سيرك"),
        e!("🚂","locomotive train قطار"),e!("🚃","railway car"),e!("🚄","high-speed train bullet قطار"),e!("🚅","bullet train قطار"),e!("🚆","train"),e!("🚇","metro subway مترو"),
        e!("🚈","light rail"),e!("🚉","station"),e!("🚊","tram"),e!("🚝","monorail"),e!("🚞","mountain railway"),e!("🚋","tram car"),
        e!("🚌","bus حافلة"),e!("🚍","oncoming bus حافلة"),e!("🚎","trolleybus"),e!("🚐","minibus van"),e!("🚑","ambulance إسعاف"),e!("🚒","fire engine truck"),
        e!("🚓","police car"),e!("🚔","oncoming police car شرطة"),e!("🚕","taxi"),e!("🚖","oncoming taxi تاكسي"),e!("🚗","automobile car سيارة"),e!("🚘","oncoming automobile car سيارة"),
        e!("🚙","sport utility vehicle suv car سيارة"),e!("🛻","pickup truck"),e!("🚚","delivery truck شاحنة"),e!("🚛","articulated lorry"),e!("🚜","tractor"),e!("🏎️","racing car race"),
        e!("🏍️","motorcycle دراجة نارية"),e!("🛵","motor scooter"),e!("🦽","manual wheelchair"),e!("🦼","motorized wheelchair"),e!("🛺","auto rickshaw"),e!("🚲","bicycle دراجة"),
        e!("🛴","kick scooter"),e!("🛹","skateboard"),e!("🛼","roller skate"),e!("🚏","bus stop"),e!("🛣️","motorway"),e!("🛤️","railway track"),
        e!("🛢️","oil drum"),e!("⛽","fuel pump gas بنزين"),e!("🛞","wheel"),e!("🚨","police car light"),e!("🚥","horizontal traffic light"),e!("🚦","vertical traffic light إشارة"),
        e!("🛑","stop sign"),e!("🚧","construction بناء"),e!("⚓","anchor مرساة"),e!("🛟","ring buoy"),e!("⛵","sailboat قارب"),e!("🛶","canoe"),
        e!("🚤","speedboat قارب"),e!("🛳️","passenger ship cruise سفينة"),e!("⛴️","ferry"),e!("🛥️","motor boat"),e!("🚢","ship سفينة"),e!("✈️","airplane plane flight طائرة سفر"),
        e!("🛩️","small airplane plane طائرة"),e!("🛫","airplane departure إقلاع"),e!("🛬","airplane arrival هبوط"),e!("🪂","parachute مظلة"),e!("💺","seat"),e!("🚁","helicopter"),
        e!("🚟","suspension railway"),e!("🚠","mountain cableway تلفريك"),e!("🚡","aerial tramway cable car تلفريك"),e!("🛰️","satellite"),e!("🚀","rocket space صاروخ"),e!("🛸","flying saucer"),
        e!("🛎️","bellhop bell"),e!("🧳","luggage"),e!("⌛","hourglass done"),e!("⏳","hourglass not done"),e!("⌚","watch ساعة"),e!("⏰","alarm clock منبه"),
        e!("⏱️","stopwatch"),e!("⏲️","timer clock"),e!("🕰️","mantelpiece clock"),e!("🕛","twelve o’clock"),e!("🕧","twelve-thirty"),e!("🕐","one o’clock"),
        e!("🕜","one-thirty"),e!("🕑","two o’clock"),e!("🕝","two-thirty"),e!("🕒","three o’clock"),e!("🕞","three-thirty"),e!("🕓","four o’clock"),
        e!("🕟","four-thirty"),e!("🕔","five o’clock"),e!("🕠","five-thirty"),e!("🕕","six o’clock"),e!("🕡","six-thirty"),e!("🕖","seven o’clock"),
        e!("🕢","seven-thirty"),e!("🕗","eight o’clock"),e!("🕣","eight-thirty"),e!("🕘","nine o’clock"),e!("🕤","nine-thirty"),e!("🕙","ten o’clock"),
        e!("🕥","ten-thirty"),e!("🕚","eleven o’clock"),e!("🕦","eleven-thirty"),e!("🌑","new moon"),e!("🌒","waxing crescent moon"),e!("🌓","first quarter moon"),
        e!("🌔","waxing gibbous moon"),e!("🌕","full moon"),e!("🌖","waning gibbous moon"),e!("🌗","last quarter moon"),e!("🌘","waning crescent moon"),e!("🌙","crescent moon قمر"),
        e!("🌚","new moon face"),e!("🌛","first quarter moon face"),e!("🌜","last quarter moon face"),e!("🌡️","thermometer"),e!("☀️","sun شمس"),e!("🌝","full moon face"),
        e!("🌞","sun with face"),e!("🪐","ringed planet"),e!("⭐","star نجمة"),e!("🌟","glowing star"),e!("🌠","shooting star شهاب"),e!("🌌","milky way مجرة"),
        e!("☁️","cloud"),e!("⛅","sun behind cloud"),e!("⛈️","cloud with lightning and rain storm thunder مطر"),e!("🌤️","sun behind small cloud"),e!("🌥️","sun behind large cloud"),e!("🌦️","sun behind rain cloud"),
        e!("🌧️","cloud with rain"),e!("🌨️","cloud with snow"),e!("🌩️","cloud with lightning"),e!("🌪️","tornado"),e!("🌫️","fog"),e!("🌬️","wind face"),
        e!("🌀","cyclone"),e!("🌈","rainbow"),e!("🌂","closed umbrella مظلة"),e!("☂️","umbrella مظلة"),e!("☔","umbrella with rain drops"),e!("⛱️","umbrella on ground"),
        e!("⚡","high voltage"),e!("❄️","snowflake snow ثلج"),e!("☃️","snowman"),e!("⛄","snowman without snow"),e!("☄️","comet"),e!("🔥","fire نار"),
        e!("💧","droplet"),e!("🌊","water wave"),
    ]),
    ("activities",&[
        e!("🎃","jack-o-lantern"),e!("🎄","christmas tree"),e!("🎆","fireworks ألعاب نارية"),e!("🎇","sparkler fireworks ألعاب نارية"),e!("🧨","firecracker"),e!("✨","sparkles"),
        e!("🎈","balloon"),e!("🎉","party popper celebrate احتفال"),e!("🎊","confetti ball"),e!("🎋","tanabata tree"),e!("🎍","pine decoration"),e!("🎎","japanese dolls"),
        e!("🎏","carp streamer"),e!("🎐","wind chime"),e!("🎑","moon viewing ceremony"),e!("🧧","red envelope"),e!("🎀","ribbon"),e!("🎁","wrapped gift هدية"),
        e!("🎗️","reminder ribbon"),e!("🎟️","admission tickets ticket تذكرة"),e!("🎫","ticket تذكرة"),e!("🎖️","military medal"),e!("🏆","trophy win كأس"),e!("🏅","sports medal ميدالية"),
        e!("🥇","1st place medal gold"),e!("🥈","2nd place medal silver فضية"),e!("🥉","3rd place medal bronze برونزية"),e!("⚽","soccer ball football كرة قدم"),e!("⚾","baseball"),e!("🥎","softball"),
        e!("🏀","basketball"),e!("🏐","volleyball"),e!("🏈","american football"),e!("🏉","rugby football"),e!("🎾","tennis"),e!("🥏","flying disc frisbee"),
        e!("🎳","bowling بولينج"),e!("🏏","cricket game كريكيت"),e!("🏑","field hockey"),e!("🏒","ice hockey"),e!("🥍","lacrosse"),e!("🏓","ping pong"),
        e!("🏸","badminton"),e!("🥊","boxing glove ملاكمة"),e!("🥋","martial arts uniform كاراتيه"),e!("🥅","goal net مرمى"),e!("⛳","flag in hole golf جولف"),e!("⛸️","ice skate تزلج"),
        e!("🎣","fishing pole صيد"),e!("🤿","diving mask"),e!("🎽","running shirt"),e!("🎿","skis ski"),e!("🛷","sled زلاجة"),e!("🥌","curling stone"),
        e!("🎯","bullseye target dart هدف"),e!("🪀","yo-yo"),e!("🪁","kite طائرة ورقية"),e!("🔫","water pistol"),e!("🎱","pool 8 ball billiards"),e!("🔮","crystal ball"),
        e!("🪄","magic wand"),e!("🎮","video game controller لعبة"),e!("🕹️","joystick"),e!("🎰","slot machine"),e!("🎲","game die dice نرد"),e!("🧩","puzzle piece بازل"),
        e!("🧸","teddy bear دبدوب"),e!("🪅","piñata pinata"),e!("🪩","mirror ball disco"),e!("🪆","nesting dolls"),e!("♠️","spade suit spades"),e!("♥️","heart suit hearts"),
        e!("♦️","diamond suit diamonds"),e!("♣️","club suit clubs"),e!("♟️","chess pawn شطرنج"),e!("🃏","joker جوكر"),e!("🀄","mahjong red dragon"),e!("🎴","flower playing cards"),
        e!("🎭","performing arts theatre masks مسرح"),e!("🖼️","framed picture"),e!("🎨","artist palette art رسم"),e!("🧵","thread"),e!("🪡","sewing needle"),e!("🧶","yarn"),
        e!("🪢","knot"),e!("🪉","harp"),
    ]),
    ("objects",&[
        e!("👓","glasses نظارة"),e!("🕶️","sunglasses نظارة شمس"),e!("🥽","goggles"),e!("🥼","lab coat"),e!("🦺","safety vest"),e!("👔","necktie"),
        e!("👕","t-shirt tshirt قميص"),e!("👖","jeans بنطلون"),e!("🧣","scarf"),e!("🧤","gloves"),e!("🧥","coat معطف"),e!("🧦","socks شرابات"),
        e!("👗","dress فستان"),e!("👘","kimono"),e!("🥻","sari"),e!("🩱","one-piece swimsuit"),e!("🩲","briefs"),e!("🩳","shorts"),
        e!("👙","bikini"),e!("👚","woman’s clothes"),e!("🪭","folding hand fan"),e!("👛","purse"),e!("👜","handbag شنطة"),e!("👝","clutch bag"),
        e!("🛍️","shopping bags"),e!("🎒","backpack حقيبة"),e!("🩴","thong sandal"),e!("👞","man’s shoe"),e!("👟","running shoe sneaker حذاء"),e!("🥾","hiking boot بوت"),
        e!("🥿","flat shoe"),e!("👠","high-heeled shoe"),e!("👡","woman’s sandal"),e!("🩰","ballet shoes"),e!("👢","woman’s boot"),e!("🪮","hair pick"),
        e!("👑","crown تاج"),e!("👒","woman’s hat"),e!("🎩","top hat"),e!("🎓","graduation cap"),e!("🧢","billed cap قبعة"),e!("🪖","military helmet"),
        e!("⛑️","rescue worker’s helmet"),e!("📿","prayer beads سبحة"),e!("💄","lipstick روج"),e!("💍","ring خاتم"),e!("💎","gem stone diamond"),e!("🔇","muted speaker"),
        e!("🔈","speaker low volume"),e!("🔉","speaker medium volume"),e!("🔊","speaker high volume"),e!("📢","loudspeaker"),e!("📣","megaphone"),e!("📯","postal horn"),
        e!("🔔","bell"),e!("🔕","bell with slash"),e!("🎼","musical score music موسيقى"),e!("🎵","musical note"),e!("🎶","musical notes"),e!("🎙️","studio microphone"),
        e!("🎚️","level slider"),e!("🎛️","control knobs"),e!("🎤","microphone غناء"),e!("🎧","headphone headphones سماعات"),e!("📻","radio"),e!("🎷","saxophone"),
        e!("🪗","accordion"),e!("🎸","guitar"),e!("🎹","musical keyboard piano"),e!("🎺","trumpet بوق"),e!("🎻","violin"),e!("🪕","banjo"),
        e!("🥁","drum طبل"),e!("🪘","long drum طبل"),e!("🪇","maracas"),e!("🪈","flute"),e!("📱","mobile phone هاتف"),e!("📲","mobile phone with arrow"),
        e!("☎️","telephone هاتف"),e!("📞","telephone receiver هاتف"),e!("📟","pager"),e!("📠","fax machine"),e!("🔋","battery بطارية"),e!("🪫","low battery"),
        e!("🔌","electric plug فيشة"),e!("💻","laptop computer حاسوب"),e!("🖥️","desktop computer monitor"),e!("🖨️","printer طابعة"),e!("⌨️","keyboard لوحة مفاتيح"),e!("🖱️","computer mouse فأرة"),
        e!("🖲️","trackball"),e!("💽","computer disk"),e!("💾","floppy disk حفظ"),e!("💿","optical disk cd disc قرص"),e!("📀","dvd قرص"),e!("🧮","abacus"),
        e!("🎥","movie camera كاميرا"),e!("🎞️","film frames"),e!("📽️","film projector"),e!("🎬","clapper board movie film فيلم"),e!("📺","television tv"),e!("📷","camera كاميرا"),
        e!("📸","camera with flash"),e!("📹","video camera"),e!("📼","videocassette"),e!("🔍","magnifying glass tilted left"),e!("🔎","magnifying glass tilted right"),e!("🕯️","candle"),
        e!("💡","light bulb idea فكرة"),e!("🔦","flashlight"),e!("🏮","red paper lantern"),e!("🪔","diya lamp"),e!("📔","notebook with decorative cover"),e!("📕","closed book"),
        e!("📖","open book كتاب"),e!("📗","green book"),e!("📘","blue book"),e!("📙","orange book"),e!("📚","books كتب"),e!("📓","notebook"),
        e!("📒","ledger"),e!("📃","page with curl"),e!("📜","scroll"),e!("📄","page facing up"),e!("📰","newspaper"),e!("🗞️","rolled-up newspaper"),
        e!("📑","bookmark tabs"),e!("🔖","bookmark"),e!("🏷️","label"),e!("💰","money bag مال"),e!("🪙","coin"),e!("💴","yen banknote"),
        e!("💵","dollar banknote"),e!("💶","euro banknote"),e!("💷","pound banknote"),e!("💸","money with wings"),e!("💳","credit card"),e!("🧾","receipt"),
        e!("💹","chart increasing with yen"),e!("✉️","envelope"),e!("📧","e-mail email mail بريد"),e!("📨","incoming envelope"),e!("📩","envelope with arrow"),e!("📤","outbox tray"),
        e!("📥","inbox tray"),e!("📦","package box صندوق"),e!("📫","closed mailbox with raised flag"),e!("📪","closed mailbox with lowered flag"),e!("📬","open mailbox with raised flag"),e!("📭","open mailbox with lowered flag"),
        e!("📮","postbox"),e!("🗳️","ballot box with ballot"),e!("✏️","pencil"),e!("✒️","black nib"),e!("🖋️","fountain pen"),e!("🖊️","pen"),
        e!("🖌️","paintbrush"),e!("🖍️","crayon"),e!("📝","memo note ملاحظة"),e!("💼","briefcase شنطة"),e!("📁","file folder"),e!("📂","open file folder"),
        e!("🗂️","card index dividers"),e!("📅","calendar"),e!("📆","tear-off calendar"),e!("🗒️","spiral notepad"),e!("🗓️","spiral calendar"),e!("📇","card index"),
        e!("📈","chart increasing"),e!("📉","chart decreasing"),e!("📊","bar chart"),e!("📋","clipboard"),e!("📌","pushpin pin"),e!("📍","round pushpin"),
        e!("📎","paperclip"),e!("🖇️","linked paperclips"),e!("📏","straight ruler"),e!("📐","triangular ruler"),e!("✂️","scissors مقص"),e!("🗃️","card file box"),
        e!("🗄️","file cabinet"),e!("🗑️","wastebasket"),e!("🔒","locked lock قفل"),e!("🔓","unlocked"),e!("🔏","locked with pen"),e!("🔐","locked with key"),
        e!("🔑","key مفتاح"),e!("🗝️","old key"),e!("🔨","hammer"),e!("🪓","axe"),e!("⛏️","pick"),e!("⚒️","hammer and pick"),
        e!("🛠️","hammer and wrench"),e!("🗡️","dagger"),e!("⚔️","crossed swords"),e!("💣","bomb"),e!("🪃","boomerang"),e!("🏹","bow and arrow archery"),
        e!("🛡️","shield"),e!("🪚","carpentry saw"),e!("🔧","wrench tool"),e!("🪛","screwdriver"),e!("🔩","nut and bolt"),e!("⚙️","gear"),
        e!("🗜️","clamp"),e!("⚖️","balance scale"),e!("🦯","white cane"),e!("🔗","link"),e!("⛓️‍💥","broken chain"),e!("⛓️","chains"),
        e!("🪝","hook"),e!("🧰","toolbox صندوق عدة"),e!("🧲","magnet"),e!("🪜","ladder سلم"),e!("⚗️","alembic"),e!("🧪","test tube أنبوب"),
        e!("🧫","petri dish"),e!("🧬","dna"),e!("🔬","microscope مجهر"),e!("🔭","telescope تلسكوب"),e!("📡","satellite antenna dish"),e!("💉","syringe حقنة"),
        e!("🩸","drop of blood دم"),e!("💊","pill دواء"),e!("🩹","adhesive bandage ضمادة"),e!("🩼","crutch"),e!("🩺","stethoscope سماعة طبيب"),e!("🩻","x-ray"),
        e!("🚪","door باب"),e!("🛗","elevator"),e!("🪞","mirror"),e!("🪟","window"),e!("🛏️","bed سرير"),e!("🛋️","couch and lamp sofa كنبة"),
        e!("🪑","chair كرسي"),e!("🚽","toilet حمام"),e!("🪠","plunger"),e!("🚿","shower دش"),e!("🛁","bathtub بانيو"),e!("🪤","mouse trap"),
        e!("🪒","razor موس حلاقة"),e!("🧴","lotion bottle"),e!("🧷","safety pin"),e!("🧹","broom مكنسة"),e!("🧺","basket سلة"),e!("🧻","roll of paper toilet مناديل"),
        e!("🪣","bucket جردل"),e!("🧼","soap صابون"),e!("🫧","bubbles"),e!("🪥","toothbrush فرشاة أسنان"),e!("🧽","sponge إسفنجة"),e!("🧯","fire extinguisher طفاية"),
        e!("🛒","shopping cart تسوق"),e!("🚬","cigarette"),e!("⚰️","coffin"),e!("🪦","headstone"),e!("⚱️","funeral urn"),e!("🧿","nazar amulet"),
        e!("🪬","hamsa"),e!("🗿","moai"),e!("🪧","placard"),e!("🪪","identification card"),e!("🪏","shovel"),e!("🫟","splatter paint"),
    ]),
    ("symbols",&[
        e!("🏧","atm sign"),e!("🚮","litter in bin sign"),e!("🚰","potable water"),e!("♿","wheelchair symbol"),e!("🚹","men’s room"),e!("🚺","women’s room"),
        e!("🚻","restroom"),e!("🚼","baby symbol"),e!("🚾","water closet"),e!("🛂","passport control"),e!("🛃","customs"),e!("🛄","baggage claim"),
        e!("🛅","left luggage"),e!("⚠️","warning تحذير"),e!("🚸","children crossing"),e!("⛔","no entry"),e!("🚫","prohibited"),e!("🚳","no bicycles"),
        e!("🚭","no smoking"),e!("🚯","no littering"),e!("🚱","non-potable water"),e!("🚷","no pedestrians"),e!("📵","no mobile phones"),e!("🔞","no one under eighteen minors"),
        e!("☢️","radioactive"),e!("☣️","biohazard"),e!("⬆️","up arrow"),e!("↗️","up-right arrow"),e!("➡️","right arrow"),e!("↘️","down-right arrow"),
        e!("⬇️","down arrow"),e!("↙️","down-left arrow"),e!("⬅️","left arrow"),e!("↖️","up-left arrow"),e!("↕️","up-down arrow"),e!("↔️","left-right arrow"),
        e!("↩️","right arrow curving left"),e!("↪️","left arrow curving right"),e!("⤴️","right arrow curving up"),e!("⤵️","right arrow curving down"),e!("🔃","clockwise vertical arrows"),e!("🔄","counterclockwise arrows button"),
        e!("🔙","back arrow"),e!("🔚","end arrow"),e!("🔛","on! arrow"),e!("🔜","soon arrow"),e!("🔝","top arrow"),e!("🛐","place of worship عبادة"),
        e!("⚛️","atom symbol"),e!("🕉️","om"),e!("✡️","star of david نجمة"),e!("☸️","wheel of dharma"),e!("☯️","yin yang"),e!("✝️","latin cross صليب"),
        e!("☦️","orthodox cross"),e!("☪️","star and crescent هلال"),e!("☮️","peace symbol سلام"),e!("🕎","menorah"),e!("🔯","dotted six-pointed star"),e!("🪯","khanda"),
        e!("♈","aries برج"),e!("♉","taurus برج"),e!("♊","gemini برج"),e!("♋","cancer برج"),e!("♌","leo برج"),e!("♍","virgo برج"),
        e!("♎","libra برج"),e!("♏","scorpio برج"),e!("♐","sagittarius برج"),e!("♑","capricorn برج"),e!("♒","aquarius برج"),e!("♓","pisces برج"),
        e!("⛎","ophiuchus"),e!("🔀","shuffle tracks button"),e!("🔁","repeat button"),e!("🔂","repeat single button"),e!("▶️","play button"),e!("⏩","fast-forward button"),
        e!("⏭️","next track button"),e!("⏯️","play or pause button"),e!("◀️","reverse button"),e!("⏪","fast reverse button"),e!("⏮️","last track button"),e!("🔼","upwards button"),
        e!("⏫","fast up button"),e!("🔽","downwards button"),e!("⏬","fast down button"),e!("⏸️","pause button"),e!("⏹️","stop button"),e!("⏺️","record button"),
        e!("⏏️","eject button"),e!("🎦","cinema"),e!("🔅","dim button"),e!("🔆","bright button"),e!("📶","antenna bars"),e!("🛜","wireless"),
        e!("📳","vibration mode"),e!("📴","mobile phone off"),e!("♀️","female sign"),e!("♂️","male sign"),e!("⚧️","transgender symbol"),e!("✖️","multiply ضرب"),
        e!("➕","plus زائد"),e!("➖","minus ناقص"),e!("➗","divide قسمة"),e!("🟰","heavy equals sign"),e!("♾️","infinity لا نهاية"),e!("‼️","double exclamation mark"),
        e!("⁉️","exclamation question mark"),e!("❓","red question mark سؤال"),e!("❔","white question mark"),e!("❕","white exclamation mark"),e!("❗","red exclamation mark"),e!("〰️","wavy dash"),
        e!("💱","currency exchange عملة"),e!("💲","heavy dollar sign دولار"),e!("⚕️","medical symbol"),e!("♻️","recycling symbol recycle"),e!("⚜️","fleur-de-lis"),e!("🔱","trident emblem"),
        e!("📛","name badge"),e!("🔰","japanese symbol for beginner"),e!("⭕","hollow red circle"),e!("✅","check mark button yes done صح"),e!("☑️","check box with check ballot صح"),e!("✔️","check mark صح"),
        e!("❌","cross mark no خطأ"),e!("❎","cross mark button"),e!("➰","curly loop"),e!("➿","double curly loop"),e!("〽️","part alternation mark"),e!("✳️","eight-spoked asterisk"),
        e!("✴️","eight-pointed star"),e!("❇️","sparkle"),e!("©️","copyright"),e!("®️","registered"),e!("™️","trade mark trademark"),e!("#️⃣","keycap #"),
        e!("*️⃣","keycap *"),e!("0️⃣","keycap 0"),e!("1️⃣","keycap 1"),e!("2️⃣","keycap 2"),e!("3️⃣","keycap 3"),e!("4️⃣","keycap 4"),
        e!("5️⃣","keycap 5"),e!("6️⃣","keycap 6"),e!("7️⃣","keycap 7"),e!("8️⃣","keycap 8"),e!("9️⃣","keycap 9"),e!("🔟","keycap 10"),
        e!("🔠","input latin uppercase"),e!("🔡","input latin lowercase"),e!("🔢","input numbers"),e!("🔣","input symbols"),e!("🔤","input latin letters"),e!("🅰️","a button (blood type)"),
        e!("🆎","ab button (blood type)"),e!("🅱️","b button (blood type)"),e!("🆑","cl button"),e!("🆒","cool button"),e!("🆓","free button"),e!("ℹ️","information"),
        e!("🆔","id button"),e!("Ⓜ️","circled m"),e!("🆕","new button"),e!("🆖","ng button"),e!("🅾️","o button (blood type)"),e!("🆗","ok button"),
        e!("🅿️","p button"),e!("🆘","sos button"),e!("🆙","up! button"),e!("🆚","vs button"),e!("🈁","japanese “here” button"),e!("🈂️","japanese “service charge” button"),
        e!("🈷️","japanese “monthly amount” button"),e!("🈶","japanese “not free of charge” button"),e!("🈯","japanese “reserved” button"),e!("🉐","japanese “bargain” button"),e!("🈹","japanese “discount” button"),e!("🈚","japanese “free of charge” button"),
        e!("🈲","japanese “prohibited” button"),e!("🉑","japanese “acceptable” button"),e!("🈸","japanese “application” button"),e!("🈴","japanese “passing grade” button"),e!("🈳","japanese “vacancy” button"),e!("㊗️","japanese “congratulations” button"),
        e!("㊙️","japanese “secret” button"),e!("🈺","japanese “open for business” button"),e!("🈵","japanese “no vacancy” button"),e!("🔴","red circle"),e!("🟠","orange circle"),e!("🟡","yellow circle"),
        e!("🟢","green circle"),e!("🔵","blue circle"),e!("🟣","purple circle"),e!("🟤","brown circle"),e!("⚫","black circle"),e!("⚪","white circle"),
        e!("🟥","red square"),e!("🟧","orange square"),e!("🟨","yellow square"),e!("🟩","green square"),e!("🟦","blue square"),e!("🟪","purple square"),
        e!("🟫","brown square"),e!("⬛","black large square"),e!("⬜","white large square"),e!("◼️","black medium square"),e!("◻️","white medium square"),e!("◾","black medium-small square"),
        e!("◽","white medium-small square"),e!("▪️","black small square"),e!("▫️","white small square"),e!("🔶","large orange diamond"),e!("🔷","large blue diamond"),e!("🔸","small orange diamond"),
        e!("🔹","small blue diamond"),e!("🔺","red triangle pointed up"),e!("🔻","red triangle pointed down"),e!("💠","diamond with a dot"),e!("🔘","radio button"),e!("🔳","white square button"),
        e!("🔲","black square button"),e!("🏁","chequered flag"),e!("🚩","triangular flag"),e!("🎌","crossed flags"),e!("🏴","black flag"),e!("🏳️","white flag"),
        e!("🏳️‍🌈","rainbow flag علم"),e!("🏳️‍⚧️","transgender flag"),e!("🏴‍☠️","pirate flag"),e!("🇦🇨","flag ascension island"),e!("🇦🇩","flag andorra"),e!("🇦🇪","flag united arab emirates الإمارات"),
        e!("🇦🇫","flag afghanistan"),e!("🇦🇬","flag antigua and barbuda"),e!("🇦🇮","flag anguilla"),e!("🇦🇱","flag albania"),e!("🇦🇲","flag armenia"),e!("🇦🇴","flag angola"),
        e!("🇦🇶","flag antarctica"),e!("🇦🇷","flag argentina"),e!("🇦🇸","flag american samoa"),e!("🇦🇹","flag austria"),e!("🇦🇺","flag australia أستراليا علم"),e!("🇦🇼","flag aruba"),
        e!("🇦🇽","flag åland islands"),e!("🇦🇿","flag azerbaijan"),e!("🇧🇦","flag bosnia and herzegovina"),e!("🇧🇧","flag barbados"),e!("🇧🇩","flag bangladesh"),e!("🇧🇪","flag belgium"),
        e!("🇧🇫","flag burkina faso"),e!("🇧🇬","flag bulgaria"),e!("🇧🇭","flag bahrain البحرين علم"),e!("🇧🇮","flag burundi"),e!("🇧🇯","flag benin"),e!("🇧🇱","flag st barthélemy"),
        e!("🇧🇲","flag bermuda"),e!("🇧🇳","flag brunei"),e!("🇧🇴","flag bolivia"),e!("🇧🇶","flag caribbean netherlands"),e!("🇧🇷","flag brazil"),e!("🇧🇸","flag bahamas"),
        e!("🇧🇹","flag bhutan"),e!("🇧🇻","flag bouvet island"),e!("🇧🇼","flag botswana"),e!("🇧🇾","flag belarus"),e!("🇧🇿","flag belize"),e!("🇨🇦","flag canada كندا علم"),
        e!("🇨🇨","flag cocos (keeling) islands"),e!("🇨🇩","flag congo - kinshasa"),e!("🇨🇫","flag central african republic"),e!("🇨🇬","flag congo - brazzaville"),e!("🇨🇭","flag switzerland"),e!("🇨🇮","flag côte d’ivoire"),
        e!("🇨🇰","flag cook islands"),e!("🇨🇱","flag chile"),e!("🇨🇲","flag cameroon"),e!("🇨🇳","flag china"),e!("🇨🇴","flag colombia"),e!("🇨🇵","flag clipperton island"),
        e!("🇨🇷","flag costa rica"),e!("🇨🇺","flag cuba"),e!("🇨🇻","flag cape verde"),e!("🇨🇼","flag curaçao"),e!("🇨🇽","flag christmas island"),e!("🇨🇾","flag cyprus"),
        e!("🇨🇿","flag czechia"),e!("🇩🇪","flag germany"),e!("🇩🇬","flag diego garcia"),e!("🇩🇯","flag djibouti"),e!("🇩🇰","flag denmark"),e!("🇩🇲","flag dominica"),
        e!("🇩🇴","flag dominican republic"),e!("🇩🇿","flag algeria الجزائر علم"),e!("🇪🇦","flag ceuta and melilla"),e!("🇪🇨","flag ecuador"),e!("🇪🇪","flag estonia"),e!("🇪🇬","flag egypt مصر"),
        e!("🇪🇭","flag western sahara"),e!("🇪🇷","flag eritrea"),e!("🇪🇸","flag spain إسبانيا علم"),e!("🇪🇹","flag ethiopia"),e!("🇪🇺","flag european union"),e!("🇫🇮","flag finland"),
        e!("🇫🇯","flag fiji"),e!("🇫🇰","flag falkland islands"),e!("🇫🇲","flag micronesia"),e!("🇫🇴","flag faroe islands"),e!("🇫🇷","flag france"),e!("🇬🇦","flag gabon"),
        e!("🇬🇧","flag united kingdom uk britain"),e!("🇬🇩","flag grenada"),e!("🇬🇪","flag georgia"),e!("🇬🇫","flag french guiana"),e!("🇬🇬","flag guernsey"),e!("🇬🇭","flag ghana"),
        e!("🇬🇮","flag gibraltar"),e!("🇬🇱","flag greenland"),e!("🇬🇲","flag gambia"),e!("🇬🇳","flag guinea"),e!("🇬🇵","flag guadeloupe"),e!("🇬🇶","flag equatorial guinea"),
        e!("🇬🇷","flag greece"),e!("🇬🇸","flag south georgia and south sandwich islands"),e!("🇬🇹","flag guatemala"),e!("🇬🇺","flag guam"),e!("🇬🇼","flag guinea-bissau"),e!("🇬🇾","flag guyana"),
        e!("🇭🇰","flag hong kong sar china"),e!("🇭🇲","flag heard and mcdonald islands"),e!("🇭🇳","flag honduras"),e!("🇭🇷","flag croatia"),e!("🇭🇹","flag haiti"),e!("🇭🇺","flag hungary"),
        e!("🇮🇨","flag canary islands"),e!("🇮🇩","flag indonesia"),e!("🇮🇪","flag ireland"),e!("🇮🇱","flag israel"),e!("🇮🇲","flag isle of man"),e!("🇮🇳","flag india"),
        e!("🇮🇴","flag british indian ocean territory"),e!("🇮🇶","flag iraq العراق"),e!("🇮🇷","flag iran"),e!("🇮🇸","flag iceland"),e!("🇮🇹","flag italy إيطاليا علم"),e!("🇯🇪","flag jersey"),
        e!("🇯🇲","flag jamaica"),e!("🇯🇴","flag jordan الأردن"),e!("🇯🇵","flag japan"),e!("🇰🇪","flag kenya"),e!("🇰🇬","flag kyrgyzstan"),e!("🇰🇭","flag cambodia"),
        e!("🇰🇮","flag kiribati"),e!("🇰🇲","flag comoros"),e!("🇰🇳","flag st kitts and nevis"),e!("🇰🇵","flag north korea"),e!("🇰🇷","flag south korea كوريا علم"),e!("🇰🇼","flag kuwait الكويت علم"),
        e!("🇰🇾","flag cayman islands"),e!("🇰🇿","flag kazakhstan"),e!("🇱🇦","flag laos"),e!("🇱🇧","flag lebanon لبنان"),e!("🇱🇨","flag st lucia"),e!("🇱🇮","flag liechtenstein"),
        e!("🇱🇰","flag sri lanka"),e!("🇱🇷","flag liberia"),e!("🇱🇸","flag lesotho"),e!("🇱🇹","flag lithuania"),e!("🇱🇺","flag luxembourg"),e!("🇱🇻","flag latvia"),
        e!("🇱🇾","flag libya ليبيا علم"),e!("🇲🇦","flag morocco المغرب علم"),e!("🇲🇨","flag monaco"),e!("🇲🇩","flag moldova"),e!("🇲🇪","flag montenegro"),e!("🇲🇫","flag st martin"),
        e!("🇲🇬","flag madagascar"),e!("🇲🇭","flag marshall islands"),e!("🇲🇰","flag north macedonia"),e!("🇲🇱","flag mali"),e!("🇲🇲","flag myanmar (burma)"),e!("🇲🇳","flag mongolia"),
        e!("🇲🇴","flag macao sar china"),e!("🇲🇵","flag northern mariana islands"),e!("🇲🇶","flag martinique"),e!("🇲🇷","flag mauritania"),e!("🇲🇸","flag montserrat"),e!("🇲🇹","flag malta"),
        e!("🇲🇺","flag mauritius"),e!("🇲🇻","flag maldives"),e!("🇲🇼","flag malawi"),e!("🇲🇽","flag mexico"),e!("🇲🇾","flag malaysia"),e!("🇲🇿","flag mozambique"),
        e!("🇳🇦","flag namibia"),e!("🇳🇨","flag new caledonia"),e!("🇳🇪","flag niger"),e!("🇳🇫","flag norfolk island"),e!("🇳🇬","flag nigeria"),e!("🇳🇮","flag nicaragua"),
        e!("🇳🇱","flag netherlands"),e!("🇳🇴","flag norway"),e!("🇳🇵","flag nepal"),e!("🇳🇷","flag nauru"),e!("🇳🇺","flag niue"),e!("🇳🇿","flag new zealand"),
        e!("🇴🇲","flag oman عمان علم"),e!("🇵🇦","flag panama"),e!("🇵🇪","flag peru"),e!("🇵🇫","flag french polynesia"),e!("🇵🇬","flag papua new guinea"),e!("🇵🇭","flag philippines"),
        e!("🇵🇰","flag pakistan"),e!("🇵🇱","flag poland"),e!("🇵🇲","flag st pierre and miquelon"),e!("🇵🇳","flag pitcairn islands"),e!("🇵🇷","flag puerto rico"),e!("🇵🇸","flag palestinian territories palestine فلسطين علم"),
        e!("🇵🇹","flag portugal"),e!("🇵🇼","flag palau"),e!("🇵🇾","flag paraguay"),e!("🇶🇦","flag qatar قطر علم"),e!("🇷🇪","flag réunion"),e!("🇷🇴","flag romania"),
        e!("🇷🇸","flag serbia"),e!("🇷🇺","flag russia روسيا علم"),e!("🇷🇼","flag rwanda"),e!("🇸🇦","flag saudi arabia السعودية"),e!("🇸🇧","flag solomon islands"),e!("🇸🇨","flag seychelles"),
        e!("🇸🇩","flag sudan السودان علم"),e!("🇸🇪","flag sweden"),e!("🇸🇬","flag singapore"),e!("🇸🇭","flag st helena"),e!("🇸🇮","flag slovenia"),e!("🇸🇯","flag svalbard and jan mayen"),
        e!("🇸🇰","flag slovakia"),e!("🇸🇱","flag sierra leone"),e!("🇸🇲","flag san marino"),e!("🇸🇳","flag senegal"),e!("🇸🇴","flag somalia"),e!("🇸🇷","flag suriname"),
        e!("🇸🇸","flag south sudan"),e!("🇸🇹","flag são tomé and príncipe"),e!("🇸🇻","flag el salvador"),e!("🇸🇽","flag sint maarten"),e!("🇸🇾","flag syria سوريا"),e!("🇸🇿","flag eswatini"),
        e!("🇹🇦","flag tristan da cunha"),e!("🇹🇨","flag turks and caicos islands"),e!("🇹🇩","flag chad"),e!("🇹🇫","flag french southern territories"),e!("🇹🇬","flag togo"),e!("🇹🇭","flag thailand"),
        e!("🇹🇯","flag tajikistan"),e!("🇹🇰","flag tokelau"),e!("🇹🇱","flag timor-leste"),e!("🇹🇲","flag turkmenistan"),e!("🇹🇳","flag tunisia تونس علم"),e!("🇹🇴","flag tonga"),
        e!("🇹🇷","flag türkiye turkey تركيا علم"),e!("🇹🇹","flag trinidad and tobago"),e!("🇹🇻","flag tuvalu"),e!("🇹🇼","flag taiwan"),e!("🇹🇿","flag tanzania"),e!("🇺🇦","flag ukraine أوكرانيا علم"),
        e!("🇺🇬","flag uganda"),e!("🇺🇲","flag us outlying islands"),e!("🇺🇳","flag united nations"),e!("🇺🇸","flag united states usa america"),e!("🇺🇾","flag uruguay"),e!("🇺🇿","flag uzbekistan"),
        e!("🇻🇦","flag vatican city"),e!("🇻🇨","flag st vincent and grenadines"),e!("🇻🇪","flag venezuela"),e!("🇻🇬","flag british virgin islands"),e!("🇻🇮","flag us virgin islands"),e!("🇻🇳","flag vietnam"),
        e!("🇻🇺","flag vanuatu"),e!("🇼🇫","flag wallis and futuna"),e!("🇼🇸","flag samoa"),e!("🇽🇰","flag kosovo"),e!("🇾🇪","flag yemen اليمن علم"),e!("🇾🇹","flag mayotte"),
        e!("🇿🇦","flag south africa"),e!("🇿🇲","flag zambia"),e!("🇿🇼","flag zimbabwe"),e!("🏴󠁧󠁢󠁥󠁮󠁧󠁿","flag england"),e!("🏴󠁧󠁢󠁳󠁣󠁴󠁿","flag scotland"),e!("🏴󠁧󠁢󠁷󠁬󠁳󠁿","flag wales"),
        e!("🇨🇶","flag sark"),
    ]),
];
pub const TOUR:[&str;8]=["welcome","collect","dropIn","drag","stacks","preview","find","config"];
/// Upstream onboarding autoplay (autoplay.ts): a step stays for its
/// demo plus a reading rest (2.4-6s), then the tour advances itself.
/// The last step never auto-advances; pausing freezes the countdown.
pub fn reading_ms(title:&str,body:&str)->f64{
    // Han/kana/Hangul carry about a word per character (upstream DENSE).
    let weight=|s:&str|s.chars().map(|c|if matches!(c,'\u{1100}'..='\u{11ff}'|'\u{3040}'..='\u{30ff}'|'\u{3400}'..='\u{9fff}'|'\u{ac00}'..='\u{d7af}'|'\u{f900}'..='\u{faff}'){3}else{1}).sum::<usize>() as f64;
    1000.+25.*weight(title)+45.*weight(body)
}
pub fn tour_step_ms(step:usize,title:&str,body:&str)->f64{
    let demo=[4100.,8950.,10850.,3750.,7500.,6000.,9200.].get(step).copied().unwrap_or(5000.);
    demo+(reading_ms(title,body)-demo/2.).clamp(2400.,6000.)
}
#[derive(Copy,Clone,Debug,PartialEq,Eq,Default)]
pub enum View {#[default] Main, Settings(usize), Preview(usize), Emoji(usize), Tour(usize), WhatsNew}
#[derive(Copy,Clone,Debug,PartialEq,Eq,Default)]
pub enum Action{
    #[default] Idle, Close, Back, Settings, Search, Reset, Clear, Filter(usize), Emoji(usize),
    Body(usize), Piece(usize,usize), Select(usize), Stack, Deselect, SelectAll, Preview(usize),
    Copy(usize),Pin(usize),Menu(usize),Remove(usize),Split(usize),SaveNote,CancelNote,
    Category(usize),Symbol(usize),SkinTone(usize),EmojiSearch,ClearRecents,Tab(usize),Guide,Pick(&'static str,usize),Slide(&'static str),Setting(&'static str),Collapse,Top,Next,Prev,Skip,TourPlay,
    MenuItem(usize),ColorFormat(usize),Batch(bool),BatchDelete,Tag(usize,usize),FolderItem(usize,usize),HotkeyCancel,HotkeyReset,
}
/// One row of the in-panel glass menu (upstream CardMenu): id 0 is a
/// separator, danger rows paint soft-red, `on` rows carry a check.
#[derive(Clone,Debug,PartialEq)]
pub struct MenuRow{pub id:usize,pub label:String,pub on:bool,pub danger:bool,pub icon:&'static str}
impl MenuRow{
    pub fn new(id:usize,label:String,icon:&'static str)->Self{Self{id,label,on:false,danger:false,icon}}
    pub fn sep()->Self{Self{id:0,label:String::new(),on:false,danger:false,icon:""}}
    pub fn height(&self)->i32{if self.id==0{11}else{32}}
}
/// Custom glass context menu replacing the native popup inside the
/// panel (upstream cardMenu.css): 272 wide (Arabic labels fit whole), radius 18, raised #1c1c1c
/// surface, 32px rows, 120ms scale .96->1 entrance. Long menus (the
/// language picker) cap at the panel height and scroll.
#[derive(Clone,Debug,PartialEq)]
pub struct GlassMenu{pub rows:Vec<MenuRow>,pub x:i32,pub y:i32,pub t:f64,pub v:f64,pub closing:bool,pub scroll:i32,pub focus:usize}
impl GlassMenu{
    pub fn content_height(&self)->i32{self.rows.iter().map(|r|r.height()).sum::<i32>()+12}
    pub fn rect(&self,w:i32,h:i32)->R{
        let mw=272.min(w-16).max(200);
        let mh=self.content_height().min(h-16).max(44);
        let x=self.x.clamp(8,(w-mw-8).max(8));
        let y=if self.y+mh>h-8{(h-mh-8).max(8)}else{self.y.max(8)};
        R(x,y,x+mw,y+mh)
    }
    pub fn max_scroll(&self,h:i32)->i32{(self.content_height()-(h-16)).max(0)}
    /// Move keyboard focus by `step` rows, skipping separators and
    /// wrapping; scrolls just enough to keep the row visible.
    pub fn move_focus(&mut self,step:i32,panel_h:i32){
        let n=self.rows.len();if n==0{return}
        let mut i=self.focus.min(n-1);
        for _ in 0..n{
            i=((i as i32+step).rem_euclid(n as i32)) as usize;
            if self.rows[i].id!=0{break}
        }
        self.focus=i;
        let top:i32=self.rows[..i].iter().map(|r|r.height()).sum();
        let room=(panel_h-16-12).max(32);
        if top<self.scroll{self.scroll=top;}
        else if top+32>self.scroll+room{self.scroll=top+32-room;}
        self.scroll=self.scroll.clamp(0,self.max_scroll(panel_h));
    }
}
/// Paint one glass menu surface + rows into `r` (logical coords).
/// Shared by the in-panel menu and the tray popup window so both
/// look and behave identically. Returns (row rect, row index) hits.
pub fn paint_menu_rows(g:&mut Canvas,p:&Prefs,rows:&[MenuRow],r:R,scroll:i32,hot:Option<usize>,focus:Option<usize>,rtl:bool)->Vec<(R,usize)>{
    let align=if rtl{2}else{0};
    g.glass(r,18,g.palette()[2]);
    g.clip(R(r.0+2,r.1+4,r.2-2,r.3-4));
    let mut hits=Vec::new();
    let mut y=r.1+6-scroll;
    for (idx,row) in rows.iter().enumerate(){
        let rh=row.height();
        if y+rh>r.1 && y<r.3{
            if row.id==0{
                g.round(R(r.0+16,y+5,r.2-16,y+6),1,0x333333);
            }else{
                let rr=R(r.0+6,y,r.2-6,y+32);
                if hot==Some(idx)||focus==Some(idx){
                    if row.danger{g.fade_rect(rr,12,42,0xff4d4d);}
                    else{g.glass_flat(rr,12,g.palette()[3]);}
                }
                let ink=if row.danger{DANGER}else{WHITE};
                let icon_r=if rtl{R(rr.2-36,rr.1,rr.2-8,rr.3)}else{R(rr.0+8,rr.1,rr.0+36,rr.3)};
                if !row.icon.is_empty(){g.glyph(icon_r,row.icon,15,if row.danger{DANGER}else{MUTED});}
                let label_r=if rtl{R(rr.0+34,rr.1,rr.2-40,rr.3)}else{R(rr.0+40,rr.1,rr.2-34,rr.3)};
                g.label(label_r,&row.label,13,500,ink,align);
                if row.on{
                    let check_r=if rtl{R(rr.0+6,rr.1,rr.0+32,rr.3)}else{R(rr.2-32,rr.1,rr.2-6,rr.3)};
                    g.glyph(check_r,"check",14,ink);
                }
                hits.push((rr,idx));
            }
        }
        y+=rh;
    }
    g.restore();
    let _=p;
    hits
}
/// How big to draw a preview image (upstream previewImageFit):
/// contain-fit inside (max_w, max_h), never enlarged past 2 image
/// px per screen px, and a tall image that would shrink to an
/// unreadable sliver is drawn at full width and scrolls instead.
/// Returns (width, height) in logical px.
pub fn fit_preview_image(img_w:i32,img_h:i32,max_w:i32,max_h:i32,dpi:i32)->(i32,i32){
    let (max_w,max_h)=(max_w.max(1),max_h.max(1));
    if img_w<=0||img_h<=0{return (max_w,max_h.min(max_w));}
    let dpr=(dpi.max(96) as f64)/96.;
    let upscale_cap=if img_w as f64/dpr>400.{1./dpr}else{2./dpr};
    let mut scale=upscale_cap.min(max_w as f64/img_w as f64).min(max_h as f64/img_h as f64);
    // Tall + would-be-sliver: full width, body scrolls (height may
    // exceed max_h; the caller caps the reserved height).
    if scale<0.6 && img_h as f64/img_w as f64>=1.8 && (max_h as f64/img_h as f64)<(max_w as f64/img_w as f64){
        scale=upscale_cap.min(max_w as f64/img_w as f64);
    }
    (((img_w as f64*scale).round() as i32).max(1),((img_h as f64*scale).round() as i32).max(1))
}
/// Settings groups per tab, shared by side and top layouts
/// (upstream groupsFor: same groups, only the layout changes).
pub fn settings_groups(tab:usize)->&'static [(usize,&'static str)]{
    match tab{
        1=>&[(0,"groups.placement"),(4,"position.triggerZone")],
        2=>&[(0,"tabs.appearance"),(5,"groups.feedback")],
        _=>&[(0,"groups.general"),(7,"groups.clipboardBehaviour"),(11,"")],
    }
}
/// Top-dock wide control (upstream RowSpec.below: pills, slider,
/// recorder, dropdown): fills a whole column. Everything else is a
/// trailing toggle/value and stacks two to a column (columnsOf).
pub const FONT_STOPS:[usize;5]=[80,90,100,110,125];
pub fn top_is_wide(key:&str)->bool{
    matches!(key,"theme"|"glass.style"|"font"|"groups.language"|"behaviour.toggleHotkeyTitle"
        |"groups.beaconStyle"|"behaviour.autoDeleteTitle"
        |"position.edgePlacementTitle"|"groups.panelHeight"|"groups.triggerPosition"
        |"appearance.cardViewTitle"|"groups.alignment"|"groups.hoverZoneLength"
        |"groups.triggerThickness"|"glass.amount"|"groups.textSize"|"behaviour.hoverDelayTitle")
}
/// One top-dock column: 1 wide row, or 1-2 trailing rows.
#[derive(Clone,Debug,PartialEq)]
pub struct TopCol{pub keys:Vec<&'static str>,pub width:i32}
#[derive(Clone,Debug,PartialEq)]
pub struct TopGroup{pub heading:&'static str,pub cols:Vec<TopCol>,pub width:i32}
fn top_col_width(keys:&[&str],scale:usize)->i32{
    // Upstream .set-col: min-width 252, max-width 420, grows until
    // title/choices fit. Base widths per control kind, scaled with
    // the text-size setting so bigger text widens the column
    // instead of clipping (fitSettingsColumns).
    let base=if keys.contains(&"behaviour.toggleHotkeyTitle"){264}
        else if keys.contains(&"groups.beaconStyle"){300}
        else if keys.iter().any(|k|matches!(*k,"theme"|"font"|"groups.language"|"groups.alignment")){244}
        else if keys.iter().any(|k|top_is_wide(k)){232}
        else if keys.iter().any(|k|matches!(*k,"behaviour.hoverActivationTitle"|"behaviour.fullscreenProtectionTitle"|"behaviour.movePastedToTopTitle"|"behaviour.clearUnpinnedTitle"|"position.edgeLocationHintTitle"|"groups.copyBeacon"|"behaviour.incognitoTitle")){236}
        else{224};
    // These three neighbouring controls must not move as the user adjusts text.
    if keys.iter().any(|k|matches!(*k,"theme"|"glass.style"|"glass.amount"|"font"|"groups.textSize")){return base}
    (base*scale as i32/100).clamp(208,360)
}
/// Top-dock layout for a tab: group cards (146 tall, padding 10/14,
/// radius 18) in a horizontal track (padding 6/18/12, gap 10),
/// columns separated by hairlines. Returns (groups, track width).
pub fn top_settings_layout(tab:usize,scale:usize)->(Vec<TopGroup>,i32){
    let keys=SECTIONS[tab.min(2)];
    let groups=settings_groups(tab);
    let mut out=Vec::new();
    let mut total=36; // track padding 18 + 18
    for (gi,&(start,heading)) in groups.iter().enumerate(){
        let end=groups.get(gi+1).map_or(keys.len(),|a|a.0);
        let rows=&keys[start..end];
        let mut cols:Vec<TopCol>=Vec::new();
        for &key in rows{
            if !top_is_wide(key){
                if let Some(last)=cols.last_mut(){
                    if last.keys.len()==1&&!top_is_wide(last.keys[0]){
                        last.keys.push(key);
                        last.width=top_col_width(&last.keys,scale);
                        continue;
                    }
                }
            }
            cols.push(TopCol{keys:vec![key],width:top_col_width(&[key],scale)});
        }
        let width=28+cols.iter().map(|c|c.width).sum::<i32>();
        total+=width+if gi+1<groups.len(){10}else{0};
        out.push(TopGroup{heading,cols,width});
    }
    (out,total)
}
/// One wrapped top-settings cell: its keys and content rect in
/// logical LTR panel coords (paint mirrors for RTL).
#[derive(Clone,Debug,PartialEq)]
pub struct TopCell{pub keys:Vec<&'static str>,pub rect:R,pub first:bool}
/// Edge-Drop's fixed-height horizontal settings shelf. Coordinates stay
/// in logical reading order until both paint and hit tests are mirrored.
pub fn top_settings_cells(tab:usize,scale:usize,_panel_w:i32)->(Vec<(&'static str,R,Vec<TopCell>)>,i32){
    let (groups,total)=top_settings_layout(tab,scale);
    let mut x=18;
    let mut out=Vec::new();
    for group in groups{
        let mut cells=Vec::new();
        let mut cx=x+14;
        for (i,col) in group.cols.iter().enumerate(){
            cells.push(TopCell{keys:col.keys.clone(),rect:R(cx+if i==0{0}else{12},78,cx+col.width-12,192),first:i==0});
            cx+=col.width;
        }
        out.push((group.heading,R(x,52,x+group.width,198),cells));
        x+=group.width+10;
    }
    (out,total)
}
pub fn top_settings_height(_:usize,_:usize,_:i32)->i32{210}
/// Slider bar span (x,width) in panel coords for a top-dock slider,
/// shared by paint and drag so the bars and the pointer agree.
/// Vertical scroll does not move x; RTL mirrors the cell.
pub fn top_slider_span(tab:usize,scale:usize,key:&str,panel_w:i32,rtl:bool)->Option<(i32,i32)>{
    let (groups,_)=top_settings_cells(tab,scale,panel_w);
    for (_,_,cells) in &groups{
        for cell in cells{
            if cell.keys.contains(&key){
                let w=cell.rect.2-cell.rect.0;
                return Some((if rtl{panel_w-cell.rect.2}else{cell.rect.0},w));
            }
        }
    }
    None
}
/// Relative age label shared by cards and the preview header.
pub fn age_label(p:&Prefs,at:u64)->String{
    let age=now().saturating_sub(at);
    match age{0..=59=>p.t("item.justNow").into(),60..=3599=>format!("{}{}",age/60,p.t("ca.ageMinute")),3600..=86399=>format!("{}{}",age/3600,p.t("ca.ageHour")),_=>format!("{}{}",age/86400,p.t("ca.ageDay"))}
}
use Action::*;
pub struct Ui {
    pub view:View,pub width:i32,pub height:i32,pub hover:Action,pub scroll:i32,pub scroll_target:f64,pub max:i32,
    pub hits:Vec<(R,Action)>,pub toast:String,pub demo:bool,pub editing:bool,pub note:Option<usize>,
    pub recording:bool,pub recording_mods:u32,pub prev:i32,pub edit_kind:usize,pub preview_anchor:Option<i32>,pub main_scroll:i32,pub drag:Option<usize>,pub blocked:bool,pub copied:Option<usize>,pub pressed:Option<Action>,
    // Emoji picker state (recents/tone persist via the host).
    pub emoji_recents:Vec<String>,pub emoji_tone:usize,pub emoji_query:String,pub emoji_edit:bool,pub emoji_items:Vec<String>,pub emoji_key:String,
    pub filter_scroll:[i32;7],
    // Micro-animation state, advanced by tick() on the host's ANIM timer.
    pub filter_x:f64,pub filter_v:f64,pub filter_target:f64,
    pub cat_x:f64,pub cat_v:f64,pub cat_target:f64,
    pub read_manual:bool,pub read_pitch:f64,pub read_y:f64,pub read_limit:i32,pub read_id:Option<usize>,pub lift:f64,pub lift_card:Option<usize>,pub contact:Option<(Action,P)>,pub pull:P,pub press_velocity:f32,pub press_amt:f64,pub hover_amt:f64,
    pub view_t:f64,pub view_v:f64,pub view_offset:i32,
    /// Elastic open rebound: content scale springing 0.93 -> 1 with a
    /// small overshoot (underdamped), advanced by tick().
    pub open_t:f64,pub open_v:f64,
    pub toast_t:f64,pub toast_v:f64,pub toast_out:bool,
    pub dirty:Option<R>,
    /// Keyboard-focused card index (arrow keys / Tab), ring drawn in card().
    pub focus:Option<usize>,
    /// Deletion particle burst (upstream particleEvents): x,y,vx,vy,life.
    pub particles:Vec<(f64,f64,f64,f64,f64)>,
    /// In-panel glass context menu overlay, when open.
    pub menu:Option<GlassMenu>,
    /// Onboarding demo loop phase 0..1 (advanced only in Tour view).
    pub tour_phase:f64,pub tour_playing:bool,pub tour_elapsed:f64,pub tour_total:f64,
    /// WakeSlider (upstream WakeSlider.tsx): spring head in percent,
    /// its velocity, and which settings slider it belongs to. Bars
    /// lift in a wake behind the moving head; idle = flat rest bars.
    pub drag_scale:Option<usize>,pub wake_key:&'static str,pub wake_head:f64,pub wake_vel:f64,pub wake_target:f64,
    /// FLIP slide on reorder (delete/pin/filter/collapse/insert):
    /// last painted content offsets per card id, live spring offsets
    /// (id, px, velocity), and whether the next layout may slide.
    /// Content coordinates (pre-scroll) so scrolling never slides.
    pub flip_prev:Vec<(u64,i32)>,pub flip_off:Vec<(u64,f64,f64)>,
    pub flip_armed:bool,pub flip_at:Option<std::time::Instant>,
    /// Inline-expanded stack/folder card (upstream open stack):
    /// pieces/entries unfold inside the card instead of a flyout.
    /// expand_t springs 0..1; folder_items caches one directory
    /// listing (capped) so paint never touches the filesystem.
    pub expanded:Option<usize>,pub expand_t:f64,pub expand_v:f64,
    pub folder_items:Vec<String>,
    /// External drag journey: cursor point while an outside drag
    /// hovers the shelf (drop-zone highlight), and the piece being
    /// pulled toward the screen edge to detach it from its stack.
    pub drop_at:Option<P>,pub detach:Option<(usize,usize)>,pub detach_hot:bool,
    /// Back-to-spot (upstream backPill): `lead` is the card at the
    /// leading edge of the last painted list (id, px scrolled into
    /// it); `back` is that spot offered for 6s after a stale reopen
    /// (back_left counts down, held while the pointer is on Top).
    pub lead:Option<(u64,i32)>,pub back:Option<(u64,i32)>,pub back_left:f64,
}
impl Default for Ui{
    fn default()->Self{Self{
        view:View::default(),width:0,height:0,hover:Action::Idle,scroll:0,scroll_target:0.,max:0,
        hits:Vec::new(),toast:String::new(),demo:false,editing:false,note:None,recording:false,recording_mods:0,prev:0,
        drag:None,blocked:false,copied:None,pressed:None,edit_kind:0,preview_anchor:None,main_scroll:0,
        emoji_recents:Vec::new(),emoji_tone:0,emoji_query:String::new(),emoji_edit:false,emoji_items:Vec::new(),emoji_key:String::new(),filter_scroll:[0;7],
        filter_x:0.,filter_v:0.,filter_target:0.,cat_x:0.,cat_v:0.,cat_target:0.,
        read_manual:false,read_pitch:1.,read_y:0.,read_limit:0,read_id:None,lift:0.,lift_card:None,contact:None,pull:P(0,0),press_velocity:0.,press_amt:0.,hover_amt:0.,
        view_t:1.,view_v:0.,view_offset:0,open_t:1.,open_v:0.,toast_t:0.,toast_v:0.,toast_out:false,dirty:None,focus:None,particles:Vec::new(),menu:None,tour_phase:0.,tour_playing:true,tour_elapsed:0.,tour_total:0.,        drag_scale:None,wake_key:"",wake_head:0.,wake_vel:0.,wake_target:0.,
        flip_prev:Vec::new(),flip_off:Vec::new(),flip_armed:false,flip_at:None,
        expanded:None,expand_t:0.,expand_v:0.,folder_items:Vec::new(),drop_at:None,detach:None,detach_hot:false,lead:None,back:None,back_left:0.,
    }}
}
/// Analytic Rust Glass spring (stable across frame rates, including
/// large time steps). Upstream flyout/toast feel: stiffness 500, damping 32.
pub fn spring_step(x:&mut f64,v:&mut f64,target:f64,stiffness:f64,damping:f64,mass:f64,dt:f64){
    use rust_glass::animation::{Spring,Tuning};
    let omega=(stiffness/mass).sqrt();
    let tuning=Tuning::new((std::f64::consts::TAU/omega) as f32,
                           (damping/(2.*mass*omega)) as f32);
    let mut spring=Spring::new(*x as f32);
    spring.velocity=*v as f32;
    if spring.step_within(target as f32,tuning,dt as f32,0.0005){
        *x=spring.value as f64;*v=spring.velocity as f64;
        if (*x-target).abs()<=0.001 && v.abs()<0.05{*x=target;*v=0.;}
    }else{*x=target;*v=0.;}
}
fn approach(x:&mut f64,target:f64,dt:f64,rate:f64)->bool{
    let before=*x;
    *x+=(target-*x)*(1.-(-rate*dt).exp());
    if (*x-target).abs()<0.01{*x=target;}
    (*x-before).abs()>0.0005
}
pub fn union_rect(a:Option<R>,b:R)->Option<R>{
    Some(match a{None=>b,Some(r)=>R(r.0.min(b.0),r.1.min(b.1),r.2.max(b.2),r.3.max(b.3))})
}
/// Liquid selection blob stretch (rust-glass tab-bar blob +
/// article drop stretch): the moving selection pill elongates
/// along its travel by spring velocity, then settles round.
/// Velocity is in pill-widths/sec from the 500/32 spring.
pub fn blob_stretch(vel:f64)->i32{
    (vel.abs()*1.6).round().clamp(0.,12.) as i32
}
/// Upstream WakeSlider amplitude: smoothstep of |speed|/FULL_SPEED
/// (320 percent-points per second), speed from the head spring.
pub fn wake_amp(speed:f64)->f64{
    let s=(speed.abs()/320.).clamp(0.,1.);
    s*s*(3.-2.*s)
}
/// Upstream WakeSlider bar lift: cosine-squared wake, reach grows
/// 1.5 -> 6 bars with amplitude, skewed longer behind the head
/// (behind = reach*1.6, ahead = reach*0.7). `d` is bar - head.
pub fn wake_lift(d:f64,amp:f64,dir:f64)->f64{
    if amp<=0.002{return 0.}
    let reach=1.5+(6.-1.5)*amp;
    let r=if d*dir<0.{reach*1.6}else{reach*0.7};
    if d.abs()>=r{0.}else{amp*(std::f64::consts::PI*d/(2.*r)).cos().powi(2)}
}
/// A card that unfolds inline: a multi-part stack, or a single
/// folder whose entries list inside the card (upstream open stack
/// shows a photo grid for pictures and a list for files).
pub fn expandable(c:&crate::model::Card)->bool{
    c.content_parts()>1 || matches!(c.parts.first(),Some(crate::model::Part::File(p)) if file_meta(p,false).1)
}
/// Extra card height for the inline expansion at full open (side
/// docks; the top dock overlays a piece strip instead). Capped
/// rows keep paint bounded; the rest collapse into a +N row.
pub fn expand_extra(c:&crate::model::Card,folder_items:usize)->i32{
    let n=c.parts.iter().filter(|p|!matches!(p,crate::model::Part::Html(_))).count();
    if n>1{
        let images=c.parts.iter().all(|p|matches!(p,crate::model::Part::Png(_)|crate::model::Part::PngRef(_)|crate::model::Part::Html(_)));
        if images{((n.min(6)+1)/2) as i32*86+10}else{n.min(6) as i32*44+10}
    }else{folder_items.min(8) as i32*40+10}
}
/// Upstream REOPEN_AT_TOP_AFTER_MS: reopening after a minute closed
/// (or after a new copy landed while closed) starts at the top and
/// offers the way back instead of silently losing the spot.
pub fn reopen_at_top(closed_ms:u128,new_copy:bool)->bool{closed_ms>=60_000||new_copy}
/// Scroll target for the back offer: the anchored card's current
/// content offset plus how far into it the list was scrolled, so
/// new copies above it do not shift the landing spot. Falls back to
/// the remembered pixel scroll when the card is gone/filtered out.
pub fn back_target(placed:&[(u64,i32)],spot:(u64,i32),prev:i32,max:i32)->i32{
    placed.iter().find(|(k,_)|*k==spot.0).map_or(prev,|(_,o)|o+spot.1).clamp(0,max.max(0))
}
impl Ui {
    /// Point the wake spring at a slider value (percent 0..100).
    /// Switching sliders reseats the head so no wake jumps across rows.
    pub fn wake_to(&mut self,key:&'static str,pct:f64){
        if self.wake_key!=key{self.wake_key=key;self.wake_head=pct;self.wake_vel=0.;}
        self.wake_target=pct.clamp(0.,100.);
    }
    pub fn wake_active(&self)->bool{
        (self.wake_head-self.wake_target).abs()>0.01||self.wake_vel.abs()>0.5
    }
    // Keep hit testing at rest while the painted control stretches. The
    // contact survives mouse-up so even a very quick click has a release.
    pub fn press_start(&mut self,point:P){
        let Some(a)=self.pressed.filter(|&a|a!=Idle) else{return};
        self.contact=Some((a,point));
        self.pull=P(0,0);
        self.press_amt=0.25;
        self.press_velocity=6.;
    }
    pub fn pull_to(&mut self,p:P){
        if let Some((_,origin))=self.contact{
            let bend=|v:i32|rust_glass::widgets::press::rubber_band(v as f32,10.).round() as i32;
            self.pull=P(bend(p.0-origin.0),bend(p.1-origin.1));
        }
    }
    fn press_bounds(&self,a:Action,r:R)->R{
        if !self.contact.is_some_and(|c|c.0==a){return r}
        let k=self.press_amt.max(0.) as f32;
        let grow=((r.3-r.1) as f32*0.08).min(3.5)*k;
        let dx=self.pull.0 as f32*k;
        let dy=self.pull.1 as f32*k;
        let axis=|v:f32,other:f32|{
            let radius=grow+v.abs()*0.275-other.abs()*0.11;
            ((v*0.5-radius).round() as i32,(v*0.5+radius).round() as i32)
        };
        let (x,b)=axis(dx,dy);
        let (y,h)=axis(dy,dx);
        R(r.0+x,r.1+y,r.2+b,r.3+h)
    }
    fn touch_light(&self,g:&Canvas){
        let Some((action,point))=self.contact else{return};
        if !g.is_glass() || self.drag.is_some(){return}
        let Some(&(rest,_))=self.hits.iter().rev().find(|(_,a)|*a==action) else{return};
        let mut r=self.press_bounds(action,rest);
        if matches!(action,Slide(_)){
            let x=point.0.clamp(rest.0,rest.2);
            r.0=x-13;r.2=x+13;
        }
        let a=self.press_amt.clamp(0.,1.);
        let rad=if matches!(action,Tab(_)|Pick(_,_)|Setting(_)){10}else{((r.3-r.1)/2).clamp(2,16)};
        g.fade_rect(r,rad,(a*21.) as u32,0xffffff);
        g.border(r,rad,(((a*155.) as u32)<<24)|0xffffff);
    }
    pub fn hit(&self,p:P)->Action{
        self.hits.iter().rev().find(|(r,_)|contains(*r,p)).map_or(Action::Idle,|x|x.1)
    }
    pub fn go(&mut self,v:View){
        self.contact=None;self.press_amt=0.;self.press_velocity=0.;
        self.preview_anchor=if let View::Preview(i)=v{
            self.hits.iter().find(|(_,a)|*a==Action::Body(i)).map(|(r,_)|(r.0+r.2)/2)
        }else{None};
        if self.view==View::Main && v!=View::Main{self.main_scroll=self.scroll;}
        let within_emoji=matches!((self.view,v),(View::Emoji(_),View::Emoji(_)));
        self.reset_read();self.view=v;self.scroll=if v==View::Main{self.main_scroll}else{0};self.scroll_target=self.scroll as f64;self.max=0;self.hover=Action::Idle;self.hits.clear();self.recording=false;self.recording_mods=0;self.menu=None;self.tour_phase=0.;self.tour_elapsed=0.;self.tour_total=0.;
        if v!=View::Main{self.focus=None}
        // View switch: content slides 8px and fades in on the spring.
        self.view_t=if within_emoji{1.}else{0.};self.view_v=0.;
        if let View::Emoji(k)=v{self.cat_target=k as f64;}
    }
    /// Kick the elastic scale rebound (shelf just opened).
    pub fn rebound(&mut self){self.open_t=0.93;self.open_v=0.;self.flip_prev.clear();self.flip_off.clear();self.flip_armed=false;}
    /// Arm one FLIP slide for the next card layout. Only when a
    /// layout was painted recently: a mutation while the shelf was
    /// closed (capture, expiry prune) must not slide cards from
    /// stale positions on the next open.
    pub fn arm_flip(&mut self){
        if !self.flip_prev.is_empty()
            && self.flip_at.is_some_and(|t|t.elapsed().as_secs()<3)
            && matches!(self.view,View::Main|View::Preview(_))
        {self.flip_armed=true;}
    }
    /// Given this paint's (card id, content offset) placements,
    /// return the px offset to draw each card at. When armed, a
    /// card that moved starts at its previous visual position and
    /// springs to its new slot; unarmed layouts (scroll, resize)
    /// record positions silently. New cards never slide.
    pub fn flip_layout(&mut self,placed:&[(u64,i32)])->Vec<i32>{
        if self.flip_armed{
            self.flip_armed=false;
            for &(id,off) in placed{
                if let Some(&(_,prev))=self.flip_prev.iter().find(|(k,_)|*k==id){
                    let delta=(prev-off).clamp(-640,640) as f64;
                    if delta.abs()>1.{
                        match self.flip_off.iter_mut().find(|(k,_,_)|*k==id){
                            // Already sliding: keep visual continuity.
                            Some(e)=>e.1=(e.1+delta).clamp(-640.,640.),
                            None=>self.flip_off.push((id,delta,0.)),
                        }
                    }
                }
            }
        }
        // Drop offsets for cards no longer placed.
        self.flip_off.retain(|(id,_,_)|placed.iter().any(|(k,_)|k==id));
        self.flip_prev=placed.to_vec();
        self.flip_at=Some(std::time::Instant::now());
        placed.iter().map(|(id,_)|{
            self.flip_off.iter().find(|(k,_,_)|k==id).map_or(0,|(_,o,_)|o.round() as i32)
        }).collect()
    }
    pub fn flip_sig(&self)->u64{
        self.flip_off.iter().fold(0u64,|h,(id,o,_)|h^id.wrapping_add((*o*10.) as i64 as u64))
    }
    pub fn reset_read(&mut self){
        self.read_id=None;self.read_limit=0;self.read_y=0.;self.read_manual=false;
    }
    fn read_offset(&self)->i32{
        let pitch=self.read_pitch.max(1.);
        ((self.read_y.max(0.)/pitch).round()*pitch).round() as i32
    }
    pub fn wheel_text(&mut self,i:usize,delta:i32)->bool{
        if self.read_id!=Some(i)||self.read_limit<=0||self.hover!=Body(i)||delta==0{return false}
        let before=self.read_y.max(0.);
        let next=(before-delta as f64*0.6).clamp(0.,self.read_limit as f64);
        self.read_manual=true;
        self.read_y=next;
        (next-before).abs()>0.0001
    }
    fn reading(&self)->bool{
        !self.read_manual && self.read_id.is_some_and(|i|self.hover==Body(i)) && self.read_y<(self.read_limit as f64)
            && self.drag.is_none() && self.pressed.is_none() && self.view==View::Main && self.menu.is_none()
    }
    pub fn anim_active(&self)->bool{
        self.reading() ||
        (self.open_t-1.).abs()>0.001||self.open_v.abs()>0.01
        ||self.view_t!=1. || self.view_v!=0.||self.filter_x!=self.filter_target||self.filter_v!=0.
        ||self.cat_x!=self.cat_target||self.cat_v!=0.
        ||self.lift>0.01&&self.lift_card.is_none()||self.lift<0.99&&self.lift_card.is_some()
        ||self.contact.is_some()&&(self.pressed.is_none()||self.press_velocity!=0.)
        ||self.press_amt>0.01&&self.pressed.is_none()||self.press_amt<0.99&&self.pressed.is_some()
        ||self.hover_amt>0.01&&self.hover==Action::Idle||self.hover_amt<0.99&&self.hover!=Action::Idle
        ||!self.toast.is_empty()&&(self.toast_out&&self.toast_t>0.001||!self.toast_out&&self.toast_t<0.999)
        ||!self.particles.is_empty()
        ||self.menu.as_ref().is_some_and(|m|m.closing||m.t<0.999||m.v.abs()>0.01)
        ||matches!(self.view,View::Tour(_))
        ||self.wake_active()
        ||!self.flip_off.is_empty()
        ||(self.expand_t-(if self.expanded.is_some(){1.}else{0.})).abs()>0.001||self.expand_v.abs()>0.01
        ||self.back.is_some()&&self.hover!=Action::Top
    }
    pub fn snap_anims(&mut self){
        self.view_t=1.;self.view_v=0.;self.open_t=1.;self.open_v=0.;self.filter_x=self.filter_target;self.filter_v=0.;
        self.cat_x=self.cat_target;self.cat_v=0.;
        self.lift=if self.lift_card.is_some(){1.}else{0.};
        self.contact=None;self.press_velocity=0.;
        self.press_amt=if self.pressed.is_some(){1.}else{0.};
        self.hover_amt=if self.hover!=Action::Idle{1.}else{0.};
        if self.toast_out{self.toast.clear();self.toast_out=false;self.toast_t=0.;}
        else if !self.toast.is_empty(){self.toast_t=1.;}
        self.toast_v=0.;self.particles.clear();
        if self.menu.as_ref().is_some_and(|m|m.closing){self.menu=None;}
        else if let Some(m)=&mut self.menu{m.t=1.;m.v=0.;}
        self.tour_phase=0.45;self.expand_t=if self.expanded.is_some(){1.}else{0.};self.expand_v=0.;
        self.wake_head=self.wake_target;self.wake_vel=0.;
        self.flip_off.clear();self.flip_armed=false;self.flip_prev.clear();
    }
    /// Spawn the upstream deletion burst from a card rect: 26 dots
    /// flung outward with gravity, gone in ~0.55s. Deterministic
    /// pseudo-random spread so no RNG dependency is needed.
    pub fn burst(&mut self,r:R){
        let (cx,cy)=((r.0+r.2) as f64/2.,(r.1+r.3) as f64/2.);
        for i in 0..26{
            let a=(i as f64)*2.399963; // golden angle spread
            let sp=40.+((i*37)%70) as f64;
            let ox=((i*53)%((r.2-r.0).max(1) as usize)) as f64-(r.2-r.0) as f64/2.;
            self.particles.push((cx+ox*0.7,cy+((i*29)%40) as f64-20.,a.cos()*sp,a.sin()*sp-60.,1.));
        }
    }
    /// Advance micro-animations; returns true while any is still moving.
    /// Sets self.dirty to the union of the regions that changed.
    pub fn tick(&mut self,dt:f64)->bool{
        let dt=dt.clamp(0.001,0.05);
        let mut dirty:Option<R>=None;
        let full=R(0,0,self.width,self.height);
        if self.view_t!=1. || self.view_v!=0.{
            spring_step(&mut self.view_t,&mut self.view_v,1.,500.,32.,0.5,dt);
            dirty=union_rect(dirty,full);
        }
        if (self.open_t-1.).abs()>0.001||self.open_v.abs()>0.01{
            // Underdamped (ratio ~0.65): overshoots ~0.5% then settles,
            // the elastic rebound; spring_step snaps it exactly to 1.
            spring_step(&mut self.open_t,&mut self.open_v,1.,300.,16.,0.5,dt);
            dirty=union_rect(dirty,full);
        }
        if self.filter_x!=self.filter_target || self.filter_v!=0.{
            spring_step(&mut self.filter_x,&mut self.filter_v,self.filter_target,500.,32.,0.5,dt);
            dirty=union_rect(dirty,R(0,8,self.width,87));
        }
        if self.cat_x!=self.cat_target||self.cat_v!=0.{
            spring_step(&mut self.cat_x,&mut self.cat_v,self.cat_target,500.,32.,0.5,dt);
            dirty=union_rect(dirty,R(0,50,self.width,120));
        }
        let lift_target=if self.lift_card.is_some(){1.}else{0.};
        if approach(&mut self.lift,lift_target,dt,14.){
            let r=self.lift_card.and_then(|i|self.hits.iter().find(|(_,a)|*a==Body(i)).map(|(r,_)|*r)).unwrap_or(full);
            dirty=union_rect(dirty,R(r.0-4,r.1-8,r.2+4,r.3+6));
        }
        if let Some((action,_))=self.contact{
            use rust_glass::animation::{Spring,Tuning};
            let down=self.pressed==Some(action);
            let mut spring=Spring::new(self.press_amt as f32);
            spring.velocity=self.press_velocity;
            let tuning=if down{Tuning::new(0.24,0.78)}else{Tuning::new(0.40,0.80)};
            let moving=spring.step(if down{1.}else{0.},tuning,dt as f32);
            self.press_amt=spring.value as f64;
            self.press_velocity=spring.velocity;
            if !moving&&!down{self.contact=None;self.pull=P(0,0);}
            let r=self.hits.iter().find(|(_,x)|*x==action).map(|(r,_)|*r).unwrap_or(full);
            dirty=union_rect(dirty,R(r.0-16,r.1-16,r.2+16,r.3+16));
        }else{
            let press_target=if self.pressed.is_some(){1.}else{0.};
            if approach(&mut self.press_amt,press_target,dt,22.){
                dirty=union_rect(dirty,full);
            }
        }
        let hover_target=if self.hover!=Action::Idle{1.}else{0.};
        if approach(&mut self.hover_amt,hover_target,dt,18.){
            let r=self.hits.iter().find(|(_,x)|*x==self.hover).map(|(r,_)|*r).unwrap_or(full);
            dirty=union_rect(dirty,R(r.0-4,r.1-4,r.2+4,r.3+4));
        }
        if !self.toast.is_empty(){
            let target=if self.toast_out{0.}else{1.};
            if (self.toast_t-target).abs()>0.001{
                spring_step(&mut self.toast_t,&mut self.toast_v,target,500.,40.,0.5,dt);
                dirty=union_rect(dirty,R(0,self.height-64,self.width,self.height));
            }
            if self.toast_out&&self.toast_t<=0.02{
                self.toast.clear();self.toast_out=false;self.toast_t=0.;self.toast_v=0.;
                dirty=union_rect(dirty,R(0,self.height-64,self.width,self.height));
            }
        }
        if !self.particles.is_empty(){
            for p in &mut self.particles{p.4-=dt/0.55;p.0+=p.2*dt;p.1+=p.3*dt;p.3+=420.*dt;p.2*=1.-2.2*dt;}
            self.particles.retain(|p|p.4>0.);
            dirty=union_rect(dirty,full);
        }
        if self.menu.is_some(){
            // Spring entrance/exit (500/32, same family as the blade
            // and toast): scale+fade in, shrink+fade out, then drop.
            let (w,h)=(self.width,self.height);
            let m=self.menu.as_mut().unwrap();
            let target=if m.closing{0.}else{1.};
            if (m.t-target).abs()>0.001||m.v.abs()>0.01{
                spring_step(&mut m.t,&mut m.v,target,500.,32.,0.5,dt);
                let r=m.rect(w,h);
                dirty=union_rect(dirty,R(r.0-6,r.1-6,r.2+6,r.3+8));
            }
            if m.closing&&m.t<=0.02{
                let r=m.rect(w,h);
                dirty=union_rect(dirty,R(r.0-6,r.1-6,r.2+6,r.3+8));
                self.menu=None;
            }
        }
        if self.wake_active(){
            spring_step(&mut self.wake_head,&mut self.wake_vel,self.wake_target,947.,61.6,1.,dt);
            dirty=union_rect(dirty,full);
        }
        if !self.flip_off.is_empty(){
            for e in &mut self.flip_off{
                spring_step(&mut e.1,&mut e.2,0.,500.,32.,0.5,dt);
            }
            self.flip_off.retain(|(_,o,v)|o.abs()>=0.5||v.abs()>=5.);
            dirty=union_rect(dirty,full);
        }
        {
            let target=if self.expanded.is_some(){1.}else{0.};
            if (self.expand_t-target).abs()>0.001||self.expand_v.abs()>0.01{
                spring_step(&mut self.expand_t,&mut self.expand_v,target,500.,32.,0.5,dt);
                dirty=union_rect(dirty,full);
            }
        }
        if self.back.is_some()&&self.hover!=Action::Top{
            // 6s offer window (upstream BACK_BUTTON_MS); hovering the
            // button holds it. Header row only repaints (the ring).
            self.back_left-=dt;
            if self.back_left<=0.{self.back=None;self.back_left=0.;}
            dirty=union_rect(dirty,R(0,50,self.width,120));
        }
        if let View::Tour(k)=self.view{
            // Onboarding demo loop: 2.8s per cycle; autoplay counts
            // the step down only while playing (pause holds it, the
            // demo keeps looping like upstream playLooped).
            self.tour_phase=(self.tour_phase+dt/2.8)%1.;
            if k<7&&self.tour_playing&&self.tour_total>0.{
                self.tour_elapsed=(self.tour_elapsed+dt).min(self.tour_total);
            }
            dirty=union_rect(dirty,R(0,44,self.width,(self.height-110).max(60)));
            dirty=union_rect(dirty,R(0,(self.height-84).max(44),self.width,(self.height-44).max(60)));
        }
        if self.reading(){
            let before=self.read_offset();
            self.read_y=(self.read_y+dt*55.).min(self.read_limit as f64);
            if self.read_offset()>before{
                if let Some((r,_))=self.hits.iter().find(|(_,a)|*a==self.hover){
                    dirty=union_rect(dirty,*r);
                }
            }
        }
        self.dirty=dirty;
        self.anim_active()
    }
    /// Autoplay: the step's demo + reading rest are up; host advances.
    pub fn tour_due(&self)->bool{
        matches!(self.view,View::Tour(k) if k<7)&&self.tour_playing
            &&self.tour_total>0.&&self.tour_elapsed>=self.tour_total
    }
    /// Active progress dash fill 0..1 (last step simply full).
    pub fn tour_frac(&self)->f64{
        if matches!(self.view,View::Tour(7)){1.}
        else if self.tour_total>0.{(self.tour_elapsed/self.tour_total).clamp(0.,1.)}
        else{0.}
    }
    pub fn edit_rect(&self,p:&Prefs)->R{
        let bar=search_span(self.width)-if p.edge==2&&self.width>=640{156}else{0};
        if self.note.is_some(){R(16,52,self.width-16,82)}
        else if self.emoji_edit&&p.rtl(){R(60,50,self.width-48,76)} else if self.emoji_edit{R(48,50,self.width-60,76)}
        else if p.rtl(){R(self.width-bar+105,13,self.width-41,44)}
        else{R(41,13,bar-105,44)}
    }
    pub fn paint(&mut self,g:&mut Canvas,p:&Prefs,s:&Shelf){
        self.hits.clear();
        let (w,h)=(self.width,self.height);
        g.arabic=p.font_id;g.ui_arabic=p.lang==0;g.backdrop(w,h);
        // View-switch slide: offset content (and its hit rects) by up to
        // 8px, fading in behind a veil as the spring settles.
        let dx=((1.-self.view_t.clamp(0.,1.))*8.).round() as i32*if p.rtl(){-1}else{1};
        self.view_offset=dx;g.ox=dx;g.zoom=self.open_t;
        let mut f=Frame{g,p,s,u:self,w,h,rtl:p.rtl(),ox:0};
        if f.u.note.is_some() && f.u.menu.is_none(){
            f.g.label(R(14,7,w-14,40),match f.u.edit_kind{1=>p.t("ca.cardName"),2=>p.t("ca.tags"),_=>p.t("menu.note")},16,600,WHITE,1);
            f.g.glass(R(10,44,w-10,91),13,f.g.palette()[2]);
            f.button(R(12,104,w/2-4,141),p.t("menu.save"),SaveNote,true);
            f.button(R(w/2+4,104,w-12,141),p.t("menu.cancel"),CancelNote,false);
            return
        }
        match f.u.view{
            View::Main=>f.history(),
            View::Settings(tab)=>f.settings(tab),
            View::Preview(i)=>{
                if let Some(fly)=top_image(s,i,w,h,f.g.dpi(),f.u.preview_anchor).filter(|_|p.edge==2 && h>240){
                    let (scroll,max)=(f.u.scroll,f.u.max);
                    f.h=210;f.u.scroll=f.u.main_scroll;f.g.ox=0;f.u.view_offset=0;
                    f.g.clip(R(0,0,w,210));f.history();f.g.restore();
                    crate::art::release_surface(f.g.dc);
                    unsafe{SelectClipRgn(f.g.dc,0);}
                    f.g.clip_phys(f.g.blit);
                    f.h=h;f.u.scroll=scroll;f.u.max=max;
                    f.w=fly.2-fly.0;f.ox=fly.0;f.g.ox=fly.0;
                    f.g.clip(R(0,fly.1,f.w,fly.3));
                    f.quick_preview(i,fly.1,fly.3);
                    f.g.restore();
                }else if p.edge==2 {
                    // Anchor the preview to the shelf centre regardless of edge alignment or RTL.
                    let pane=w.min(720);
                    let left=(w-pane)/2;
                    f.ox=left;f.g.ox=left;f.u.view_offset=0;f.w=pane;
                    if simple_preview(s,i){f.quick_preview(i,0,h)}else{f.preview(i)}
                }else if w<552{if simple_preview(s,i){f.quick_preview(i,0,h)}else{f.preview(i)}}
                else{
                    let fly=flyout(s,i,w,h,p,f.g.dpi());
                    let shelf_x=if p.edge==1{w-270}else{0};
                    let keep_scroll=f.u.scroll;let keep_max=f.u.max;
                    f.w=270;f.ox=shelf_x;f.g.ox=shelf_x;f.u.view_offset=0;f.u.scroll=f.u.main_scroll;
                    f.g.clip(R(0,0,270,h));f.history();f.g.restore();
                    crate::art::release_surface(f.g.dc);
                    unsafe{SelectClipRgn(f.g.dc,0);}
                    f.g.clip_phys(f.g.blit);
                    f.u.scroll=keep_scroll;f.u.max=keep_max;
                    f.w=fly.2-fly.0;f.ox=fly.0;f.g.ox=fly.0+dx;f.u.view_offset=dx;
                    if simple_preview(s,i){f.quick_preview(i,fly.1,fly.3)}else{f.preview(i)}
                }
            }
            View::Emoji(k)=>f.emoji(k),
            View::Tour(k)=>f.tour(k),
            View::WhatsNew=>f.whats_new(),
        }
        f.g.ox=0;f.g.zoom=1.;f.u.view_offset=0;
        if !f.g.is_glass() && f.u.view_t<0.999{
            let alpha=((1.-f.u.view_t.clamp(0.,1.))*120.) as u32;
            if alpha>0{f.g.fade_rect(R(0,0,w,h),0,alpha,0);}
        }
        if !f.u.toast.is_empty() || f.u.blocked{
            let msg=if !f.u.toast.is_empty(){f.u.toast.clone()}else{p.t("ca.encUnavailable").into()};
            // Toast springs up 16px while fading in (upstream Toast.tsx).
            let t=if f.u.blocked{1.}else{f.u.toast_t.clamp(0.,1.)};
            let dy=((1.-t)*16.).round() as i32;
            let tw=((msg.chars().count() as i32*8+70).min(w-20).max(180) as f64*(0.96+0.04*t)) as i32;
            let tx=(w-tw)/2;
            f.g.glass(R(tx,h-52+dy,tx+tw,h-8+dy),22,f.g.palette()[2]);
            if f.u.copied.is_some(){f.g.glyph(R(tx+8,h-44+dy,tx+38,h-16+dy),"check",16,ACCENT);}
            f.g.label(R(tx+36,h-48+dy,tx+tw-10,h-12+dy),&msg,12,500,WHITE,5);
            let alpha=((1.-t)*200.) as u32;
            if alpha>0{let bg=f.g.palette()[0];f.g.fade_rect(R(tx,h-52+dy,tx+tw,h-8+dy),22,alpha,bg);}
        }
        for &(px,py,_,_,life) in &f.u.particles{
            let a=(life.clamp(0.,1.)*255.) as u32;
            f.g.fade_rect(R(px as i32-2,py as i32-2,px as i32+2,py as i32+2),2,a,0xf5f5f5);
        }
        if let Some(pt)=f.u.drop_at{
            // AetherDrop-style radial cue: accent ring + inner dot
            // tracking the drag cursor over the shelf.
            f.g.ring_color(R(pt.0-26,pt.1-26,pt.0+26,pt.1+26),1.,f.g.palette()[7]);
            f.g.fade_rect(R(pt.0-4,pt.1-4,pt.0+4,pt.1+4),4,220,f.g.palette()[7]);
        }
        if f.u.menu.is_some(){f.glass_menu();}
        f.u.touch_light(f.g);
    }
}
/// Final tour step controls: three physical edge cards (left/top/
/// right, in that order) then sound and launch-at-login toggles.
pub fn tour_choice_rects(w:i32,y:i32)->[(R,Action);5]{
    let cw=(w-40)/3;
    [
        (R(14,y,14+cw,y+56),Pick("position.edgePlacementTitle",0)),
        (R(20+cw,y,20+2*cw,y+56),Pick("position.edgePlacementTitle",1)),
        (R(26+2*cw,y,w-14,y+56),Pick("position.edgePlacementTitle",2)),
        (R(14,y+64,w/2-3,y+100),Setting("behaviour.soundEffectsTitle")),
        (R(w/2+3,y+64,w-14,y+100),Setting("launch")),
    ]
}
struct Frame<'a>{g:&'a mut Canvas,p:&'a Prefs,s:&'a Shelf,u:&'a mut Ui,w:i32,h:i32,rtl:bool,ox:i32}
impl Frame<'_>{
    fn mirror(&self,r:R)->R{if self.rtl{R(self.w-r.2,r.1,self.w-r.0,r.3)}else{r}}
    fn align(&self)->u32{if self.rtl{2}else{0}}
    /// Upstream DashedOutline: weighted dashes (7 on, 5 off, 2 thick)
    /// around a drop target instead of a solid CSS-style border.
    fn dashed(&self,r:R,color:u32){
        let R(x,y,b,h)=r;let mut px=x+10;
        while px<b-10{let e=(px+7).min(b-10);self.g.round(R(px,y,e,y+2),1,color);self.g.round(R(px,h-2,e,h),1,color);px+=12;}
        let mut py=y+10;
        while py<h-10{let e=(py+7).min(h-10);self.g.round(R(x,py,x+2,e),1,color);self.g.round(R(b-2,py,b,e),1,color);py+=12;}
    }
    fn hit(&mut self,r:R,a:Action){
        let r=R(r.0+self.ox,r.1,r.2+self.ox,r.3);
        let dx=self.u.view_offset;
        let z=self.u.open_t;
        let r=if (z-1.).abs()<0.0005{r}else{
            let (cx,cy)=(self.w as f64/2.,self.h as f64/2.);
            let f=|v:i32,c:f64|((v as f64-c)*z+c).round() as i32;
            R(f(r.0,cx),f(r.1,cy),f(r.2,cx),f(r.3,cy))
        };
        let (l,z)=((r.0+dx).max(0),(r.2+dx).min(self.u.width));
        if z>l{self.u.hits.push((R(l,r.1,z,r.3),a));}
    }
    /// Gradient masks at the scrollable list's edges: content dissolves
    /// into the panel bg where more cards wait, no hard cut line.
    fn scroll_masks(&mut self,region:R,len:i32,room:i32,horizontal:bool){
        let max=(len-room).max(0);
        if max<=0 || self.g.is_glass(){return}
        let depth=if horizontal{36}else{28};
        let R(x,y,b,h)=region;
        if horizontal{
            let (prev,next)=(self.u.scroll>0,self.u.scroll<max);
            if if self.rtl{next}else{prev}{self.g.fade_strip(R(x,y,x+depth,h),true,true);}
            if if self.rtl{prev}else{next}{self.g.fade_strip(R(b-depth,y,b,h),true,false);}
        }else{
            if self.u.scroll>0{self.g.fade_strip(R(x,y,b,y+depth),false,true);}
            if self.u.scroll<max{self.g.fade_strip(R(x,h-depth,b,h),false,false);}
        }
    }
    fn button(&mut self,r:R,t:&str,a:Action,on:bool){
        let r=self.mirror(r);
        // Press feedback (article + rust-glass): the glass lights
        // and expands under the finger, springs back on release —
        // not a shrink. press_amt is the springed 0..1 amount.
        let rest=r;let r=self.u.press_bounds(a,r);
        let grow=if !self.g.is_glass()&&self.u.pressed==Some(a){self.u.press_amt.round() as i32}else{0};
        let lift=if self.u.hover==a&&self.u.pressed!=Some(a){self.u.hover_amt.round() as i32}else{0};
        let r=R(r.0-grow,r.1-grow-lift,r.2+grow,r.3+grow-lift);
        let pal=self.g.palette();
        self.g.glass_flat(r,15,if on{pal[7]}else if self.u.pressed==Some(a){Canvas::mix(pal[4],pal[7],18)}else if self.u.hover==a{pal[4]}else{pal[3]});
        self.g.label(r,t,12,600,if on{ON}else{WHITE},1);
        self.hit(rest,a);
    }
    fn icon(&mut self,r:R,t:&str,a:Action){
        let r=self.mirror(r);
        let rest=r;let r=self.u.press_bounds(a,r);
        let grow=if !self.g.is_glass()&&self.u.pressed==Some(a){self.u.press_amt.round() as i32}else{0};
        let lift=if self.u.hover==a&&self.u.pressed!=Some(a){self.u.hover_amt.round() as i32}else{0};
        let r=R(r.0-grow,r.1-grow-lift,r.2+grow,r.3+grow-lift);
        let pal=self.g.palette();
        if self.u.pressed==Some(a){self.g.glass_flat(r,14,pal[4])}else if self.u.hover==a{self.g.glass_flat(r,14,pal[3])}
        self.g.glyph(r,t,16,WHITE);
        self.hit(rest,a);
    }
    fn title(&mut self,t:&str){
        self.icon(R(10,9,42,41),if self.rtl{"caretRight"}else{"caretLeft"},Back);
        self.g.label(R(46,7,self.w-46,43),t,16,600,WHITE,1);
        self.icon(R(self.w-42,9,self.w-10,41),"x",Close);
    }
    fn finish_scroll(&mut self,len:i32,room:i32,horizontal:bool){
        let max=(len-room).max(0);
        self.u.max=max;
        self.u.scroll=self.u.scroll.clamp(0,max);
        if max>0 {
            let n=(room*room/len).max(18);
            let start=self.u.scroll*(room-n)/max;
            let r=if horizontal{self.mirror(R(start+4,self.h-5,start+n-4,self.h-2))}
                else{let y=self.h-room+start;self.mirror(R(self.w-5,y,self.w-2,y+n))};
            self.g.round(r,2,MUTED);
        }
    }
    /// In-panel glass context menu (upstream CardMenu): raised surface
    /// one step lighter than cards, hairline rim, 32px rows with icon,
    /// label and check, soft-red danger row, scale-in entrance.
    fn glass_menu(&mut self){
        let Some(menu)=self.u.menu.take() else{return};
        let zoom=self.u.open_t;self.u.open_t=1.;
        let (w,h)=(self.w,self.h);
        let base=menu.rect(w,h);
        let t=menu.t.clamp(0.,1.08);
        let scale=0.96+0.04*t;
        let shrink=|v:i32,c:i32|((v-c) as f64*scale).round() as i32+c;
        let r=R(shrink(base.0,base.0),shrink(base.1,base.1),shrink(base.2,base.0),shrink(base.3,base.1));
        let hot=if menu.closing{None}else{match self.u.hover{MenuItem(k)=>Some(k),_=>None}};
        let hits=paint_menu_rows(self.g,self.p,&menu.rows,r,menu.scroll,hot,Some(menu.focus),self.rtl);
        if !menu.closing{
            for (rr,idx) in hits{
                if rr.1>=r.1 && rr.3<=r.3{self.hit(rr,MenuItem(idx));}
            }
        }
        let max=menu.max_scroll(h);
        if max>0{
            let room=r.3-r.1-12;
            let n=(room*room/menu.content_height()).max(18);
            let start=menu.scroll*(room-n)/max;
            self.g.round(R(r.2-5,r.1+6+start,r.2-2,r.1+6+start+n),2,MUTED);
        }
        if !self.g.is_glass() && t<0.999{self.g.fade_rect(r,18,((1.-t.clamp(0.,1.))*170.) as u32,0);}
        self.u.open_t=zoom;
        self.u.menu=Some(menu);
    }
    fn history(&mut self){
        let (w,h,p,s)=(self.w,self.h,self.p,self.s);
        let top=p.edge==2;
        let wide=w>=640;
        let bar=w;
        let span=search_span(w);
        let search_end=span-if top&&wide{232}else{76};
        let search=self.mirror(R(12,10,search_end,45));
        let pal=self.g.palette();
        self.g.glass_flat(search,17,if self.u.editing{pal[3]}else{pal[2]});
        self.hit(search,Search);
        self.g.glyph(self.mirror(R(14,11,42,44)),"magnifyingGlass",15,MUTED);
        if !self.u.editing{
            let q=if s.query.is_empty(){p.l(5)}else{&s.query};
            self.g.label(self.mirror(R(44,10,search_end-if s.query.is_empty(){8}else{28},45)),q,13,400,if s.query.is_empty(){MUTED}else{WHITE},self.align());
        }
        if !s.query.is_empty(){self.icon(R(search_end-27,13,search_end-1,42),"x",Reset)}
        self.icon(R(bar-74,11,bar-42,44),"gearSix",Settings);
        self.icon(R(bar-42,11,bar-10,44),"x",Close);
        let (left,right,y)=if wide{(span-66,w-78,10)}else{(12,w-12,51)};
        let size=(right-left-38)/6;
        self.g.glass_flat(self.mirror(R(left,y,right,y+35)),17,pal[2]);
        self.u.filter_target=s.filter.min(5) as f64;
        let x=left+3+(self.u.filter_x*size as f64).round() as i32;
        let st=blob_stretch(self.u.filter_v);
        let (bx,bb)=if self.u.filter_v>=0.{(x,x+size+st)}else{(x-st,x+size)};
        if s.filter!=6{self.g.glass_flat(self.mirror(R(bx,y+3,bb,y+32)),14,pal[7]);}
        for i in 0..6 {
            let x=left+3+i as i32*size;
            let a=Filter(i);let on=s.filter==i;
            let r=self.mirror(R(x,y+3,x+size,y+32));
            let rest=r;let r=self.u.press_bounds(a,r);
            if !on && self.u.hover==a{self.g.glass_flat(r,14,pal[3])}
            let ink=if on{ON}else{WHITE};
            if i==0{self.g.label(r,p.l(0),12,600,ink,1)}
            else{self.g.glyph(r,["","textT","link","image","files","palette"][i],15,ink)}
            self.hit(rest,a);
        }
        self.icon(R(right-33,y+1,right-1,y+34),"smiley",Emoji(0));
        let row=if wide{52}else{87};
        let ids=s.visible();
        let has_pins=s.cards.iter().any(|c|c.pin);
        let mut start=row+31;
        if !s.selected.is_empty(){
            let n=s.selected.len();
            self.button(R(12,row,bar-80,row+30),&format!("{}  ·  {n}",p.t("ca.stack")),Stack,n>=2);
            self.icon(R(bar-78,row,bar-46,row+30),"check",SelectAll);
            self.icon(R(bar-44,row,bar-12,row+30),"x",Deselect);
            start=row+38;
        }else if top && wide{
            start=52;
            let r=self.mirror(R(span-150,12,span-112,43));
            if s.filter==6{self.g.glass_flat(r,15,pal[7]);}
            self.g.glyph(r,"pushPin",14,if s.filter==6{ON}else{MUTED});
            self.hit(r,Filter(6));
            self.icon(R(span-188,12,span-153,43),"check",SelectAll);
            if s.filter!=6 && !ids.is_empty(){self.icon(R(span-225,12,span-190,43),"trash",Clear);}
        }else{
            let n=s.cards.iter().filter(|c|c.pin).count();
            let r=self.mirror(R(12,row,bar.min(278)-146,row+27));
            let active=s.filter==6;
            self.g.glass_flat(r,13,if active{pal[7]}else{pal[3]});
            let ink=if active{ON}else{WHITE};
            self.g.glyph(self.mirror(R(16,row,40,row+27)),"pushPin",13,ink);
            self.g.label(self.mirror(R(41,row,bar.min(278)-150,row+27)),&format!("{}  {n}",p.local("المثبّتات","Pinned")),12,600,ink,1);
            self.hit(r,Filter(6));
            if wide{
                let txt=if self.u.demo{p.t("ca.demo")}else if p.pause{p.t("behaviour.incognitoTitle")}else{p.t("item.recent")};
                let r=self.mirror(R(148,row,bar-150,row+28));
                self.g.label(r,txt,12,500,MUTED,self.align());
                if has_pins && !active{self.hit(r,Collapse)}
            }
            if ids.len()>1 {
                self.icon(R(bar-136,row,bar-106,row+28),"check",SelectAll)
            }
            if self.u.scroll>0 || self.u.prev>0 || self.u.back.is_some(){
                let r=R(bar-103,row,bar-73,row+28);
                self.icon(r,if self.u.back.is_some()||self.u.scroll==0{"caretDown"}else{"caretUp"},Top);
                // White ring around the button shrinking over the 6s
                // offer (upstream .back-btn-ring); reduced motion
                // hides the ring, the offer still expires.
                if self.u.back.is_some() && p.motion{
                    let lift=if self.u.hover==Top&&self.u.pressed!=Some(Top){self.u.hover_amt.round() as i32}else{0};
                    let m=self.mirror(r);
                    self.g.ring(R(m.0,m.1-lift,m.2,m.3-lift),self.u.back_left/6.);
                }
            }
            if !ids.is_empty() && s.filter!=6{
                let r=self.mirror(R(bar-70,row,bar-14,row+28));
                self.g.label(r,p.l(13),12,500,MUTED,1);self.hit(r,Clear);
            }
        }
        if ids.is_empty(){
            let empty=s.cards.is_empty();
            let y=start+((h-start)/2-64).max(0);
            self.g.glass_flat(R(w/2-25,y,w/2+25,y+50),24,pal[2]);
            self.g.glyph(R(0,y+6,w,y+44),"clipboardText",26,MUTED);
            self.g.label(R(12,y+55,w-12,y+91),if s.filter==6 && s.query.is_empty(){p.local("ما في عناصر مثبّتة","No pinned items")}else{p.t(if empty{"emptyState.shelfEmpty"}else{"emptyState.noResultsFound"})},15,600,WHITE,1);
            self.g.label(R(22,y+93,w-22,(y+158).min(h-4)),if s.filter==6 && s.query.is_empty(){p.local("اضغط على الدبوس في أي بطاقة لتظهر هنا","Pin a card to keep it here")}else{p.t(if empty{"emptyState.shelfEmptyHint"}else{"emptyState.noResultsHint"})},13,400,MUTED,5);
            self.u.max=0;self.u.lead=None;return
        }
        self.g.clip(R(0,start,w,h));
        let room=if top{w-24}else{h-start};
        // First pass: placements in content coordinates, so the FLIP
        // slide can compare against the previous paint exactly.
        let mut placed:Vec<(usize,i32,i32,bool)>=Vec::with_capacity(ids.len());
        let mut offset=0;
        let mut last_pin=false;
        for &i in &ids {
            let c=&s.cards[i];
            let sep=last_pin && !c.pin && !top;
            if sep{offset+=28;}
            last_pin=c.pin;
            let mut ch=if top{h-start-12}else{card_height(c,p,w)};
            if !top && self.u.expanded==Some(i){ch+=(expand_extra(c,self.u.folder_items.len()) as f64*self.u.expand_t).round() as i32;}
            placed.push((i,offset,ch,sep));
            offset+=if top{if self.u.expanded==Some(i){468}else{218}}else{ch+if p.compact{6}else{8}};
        }
        let keys:Vec<(u64,i32)>=placed.iter().map(|&(i,off,_,_)|(card_id(&s.cards[i]),off)).collect();
        let slides=self.u.flip_layout(&keys);
        // Leading-edge card for the back-to-spot anchor (upstream
        // captureSpot): first card still crossing the scroll origin.
        self.u.lead=placed.iter().find(|&&(_,off,ch,_)|off+(if top{218}else{ch})>self.u.scroll)
            .map(|&(i,off,_,_)|(card_id(&s.cards[i]),self.u.scroll-off));
        for (k,&(i,off,ch,sep)) in placed.iter().enumerate() {
            let slide=slides[k];
            if sep{
                let y=start+off-28+slide-self.u.scroll;
                self.g.label(R(15,y,w-15,y+25),p.t("item.recent"),12,600,MUTED,self.align());
            }
            let r=if top{
                let x=12+off-self.u.scroll;
                let cw=if self.u.expanded==Some(i){460}else{210};
                let r=self.mirror(R(x,start,x+cw,start+ch));
                let dx=if self.rtl{-slide}else{slide};
                R(r.0+dx,r.1,r.2+dx,r.3)
            }else{
                let y=start+off+slide-self.u.scroll;
                R(12,y,w-12,y+ch)
            };
            if r.3>start && r.1<h && r.2>0 && r.0<w{self.card(i,r,start)}
        }
        self.g.restore();
        self.scroll_masks(R(0,start,w,h),offset,room,top);
        self.finish_scroll(offset,room,top);
        if !s.selected.is_empty() && self.u.view==View::Main{
            // Bulk selection bar: count + copy/paste/delete/clear,
            // floating over the list like the preview batch pill.
            let bar_r=self.mirror(R(12,h-56,bar-12,h-12));
            self.g.glass(bar_r,22,self.g.palette()[2]);
            let n=s.selected.len();
            let count_r=if self.rtl{R(bar_r.2-104,bar_r.1,bar_r.2-14,bar_r.3)}else{R(bar_r.0+14,bar_r.1,bar_r.0+104,bar_r.3)};
            self.g.label(count_r,&p.count("selected",n),12,600,WHITE,self.align());
            self.icon(R(bar-196,h-50,bar-164,h-18),"copy",Batch(false));
            self.button(R(bar-160,h-50,bar-88,h-18),p.t("menu.paste"),Batch(true),true);
            self.icon(R(bar-84,h-50,bar-52,h-18),"trash",BatchDelete);
            self.icon(R(bar-48,h-50,bar-16,h-18),"x",Deselect);
        }
        // External drag journey: dashed drop zone over the shelf
        // while an outside drag hovers; the card under the cursor
        // lights up (drop_here) and dropping there stacks onto it.
        if self.u.drop_at.is_some() && self.u.view==View::Main{
            let zone=R(8,start+4,w-8,h-8);
            self.dashed(zone,ACCENT);
            self.g.glyph(R(w/2-16,start+10,w/2+16,start+42),"downloadSimple",20,ACCENT);
        }
        // Detach light: pulling a piece toward the screen edge
        // lights the edge strip; releasing there ungroups it.
        if self.u.detach.is_some(){
            let ink=if self.u.detach_hot{ACCENT}else{MUTED};
            let strip=match p.edge{0=>R(0,0,6,h),1=>R(w-6,0,w,h),_=>R(0,0,w,6)};
            self.g.round_raw(strip,3,ink);
        }
    }
    fn reading_area(&mut self,i:usize,area:R,text:&str,size:i32){
        let room=area.3-area.1;
        if room<1{return}
        let active=self.u.hover==Body(i) && self.u.view==View::Main;
        let width=area.2-area.0;
        // The mask is supersampled. Keep fractional line spacing until the
        // final placement, otherwise errors accumulate on long Arabic text.
        let line=self.g.wrapped_extent(text,width,size,500,true).max(1.);
        let rows=(((room-2) as f64/line).floor() as i32).max(1);
        let visible=((rows as f64*line).round() as i32+1).min(room);
        let mut offset=0;
        let mut height=visible;
        let clip=R(area.0,area.1,area.2,area.1+visible);
        if active{
            if self.u.read_id!=Some(i){
                self.u.reset_read();
                let full=self.g.wrapped_extent(text,width,size,500,false);
                let overflow=(full/line).round() as i32-rows;
                if overflow>0{
                    self.u.read_id=Some(i);
                    self.u.read_pitch=line;
                    self.u.read_limit=(overflow as f64*line).round() as i32;
                    self.u.read_y=-16.;self.u.read_manual=!self.p.motion;
                }
            }
            if self.u.read_id==Some(i){
                offset=self.u.read_offset();
                height=visible+self.u.read_limit+5;
            }
        }
        self.g.clip(clip);
        let y=area.1-offset;
        self.g.label(R(area.0,y,area.2,y+height),text,size,500,WHITE,self.align()|4);
        self.g.restore();
    }
    fn media_card(&mut self,i:usize,r:R,hover:bool){
        let R(x,y,b,h)=r;
        let p=self.p;
        let c=&self.s.cards[i];
        let top=p.edge==2;
        let file=c.kind()==4;
        // Give a saved image the full available width and one caption.
        // The source aspect ratio and the exported PNG stay untouched.
        if self.g.is_glass() && !file && c.parts.len()==1 {
            if let Part::Png(data)=&c.parts[0] {
                let margin=8;
                let foot=h-34;
                let area=R(x+margin,y+margin,b-margin,foot-2);
                let iw=crate::model::dim(data,16) as i32;
                let ih=crate::model::dim(data,20) as i32;
                if iw>0&&ih>0&&area.3>area.1{
                    let scale=((area.2-area.0) as f64/iw as f64).min((area.3-area.1) as f64/ih as f64);
                    let (w,height)=((iw as f64*scale).round() as i32,(ih as f64*scale).round() as i32);
                    let left=(x+b-w)/2;
                    let top=(area.1+area.3-height)/2;
                    let img=R(left,top,left+w,top+height);
                    self.g.fade_rect(R(left-1,top+1,img.2+1,img.3+3),13,75,0);
                    self.g.image(img,data,12,true);
                    self.g.border(img,12,0x50ffffff);
                }
                let title=if !c.img_name.is_empty(){&c.img_name}
                    else if c.img_source==2{p.local("صورة منسوخة","Copied image")}
                    else{p.t("item.screenshot")};
                let (name,time)=if self.rtl{
                    (R(x+67,foot,b-12,h-4),R(x+12,foot,x+63,h-4))
                }else{
                    (R(x+12,foot,b-67,h-4),R(b-63,foot,b-12,h-4))
                };
                self.g.label(name,title,12,600,WHITE,self.align());
                self.g.label(time,&age_label(p,c.at),10,500,MUTED,if self.rtl{0}else{2});
                return
            }
        }
        let frames:[&[u8];8]=[
            include_bytes!("../assets/edge/frame000.png"),
            include_bytes!("../assets/edge/frame001.png"),
            include_bytes!("../assets/edge/frame010.png"),
            include_bytes!("../assets/edge/frame011.png"),
            include_bytes!("../assets/edge/frame100.png"),
            include_bytes!("../assets/edge/frame101.png"),
            include_bytes!("../assets/edge/frame110.png"),
            include_bytes!("../assets/edge/frame111.png"),
        ];
        let frame=frames[4*top as usize+2*self.rtl as usize+(p.theme==1) as usize];
        self.g.decoration(R(x+5,y+5,b-5,h-5),frame,13);
        let flap=h-if top{52}else{63};
        if self.g.is_glass(){
            self.g.border(R(x+5,y+5,b-5,h-5),13,0x36ffffff);
        }
        let area=R(x+17,y+if top{10}else{17},b-17,flap-if top{4}else{12});
        let cx=(x+b)/2;
        let cy=(area.1+area.3)/2-if hover{(4.*self.u.lift).round() as i32}else{0};
        let count=c.content_parts().clamp(1,4) as i32;
        let mut label=String::new();let mut accent=if p.theme==1{0x007d91}else{0x06b6d4};
        for (j,part) in c.parts.iter().take(4).enumerate().rev(){
            let off=(2*j as i32-count+1)*if top{10}else{14};
            let (mw,mh)=if count==1{(area.2-area.0,area.3-area.1)}else if top{(86,56)}else{(128,86)};
            if mh<8{continue}
            let (u,v)=(cx+off,cy+off/6);
            match part{
                Part::Png(data)=>{
                    let iw=crate::model::dim(data,16) as f64;
                    let ih=crate::model::dim(data,20) as f64;
                    if iw<=0.||ih<=0.{continue}
                    let k=(mw as f64/iw).min(mh as f64/ih).min(1.);
                    let (a,d)=((iw*k).round() as i32,(ih*k).round() as i32);
                    let img=R(u-a/2,v-d/2,u+(a+1)/2,v+(d+1)/2);
                    for n in (1..=6).rev(){self.g.fade_rect(R(img.0-n,img.1+3-n,img.2+n,img.3+3+n),6+n,if p.theme==1{5}else{14},0);}
                    self.g.image(img,data,8,true);
                    self.g.border(img,8,0x42ffffff);
                }
                Part::File(path)=>{
                    let (_,folder)=file_meta(path,p.lang==0);
                    let (kind,color,title)=crate::model::file_kind(path,folder);
                    let icon=file_art(kind);
                    let sz=mh.min(if top{86}else{116});
                    let tile=R(u-sz/2,v-sz/2,u+(sz+1)/2,v+(sz+1)/2);
                    self.g.decoration(tile,icon,0);
                    if j==0{label=if folder{p.local("مجلد","Folder").into()}else{title.into()};accent=color;}
                }
                _=>{}
            }
        }
        let name=if file{match c.parts.first(){Some(Part::File(f))=>f.rsplit(['\\','/']).next().unwrap_or(f),_=>c.label_ref()}}else if !c.img_name.is_empty(){&c.img_name}else if c.img_source==2{p.local("صورة منسوخة","Copied image")}else{p.t("item.screenshot")};
        let badge=if count>1{p.count(if file{"files"}else{"images"},c.content_parts())}else if file{label}else{p.local("صورة","Image").to_owned()};
        let local=|a,t,d,z|if self.rtl{R(b-d,t,b-a,z)}else{R(x+a,t,x+d,z)};
        self.g.label(local(12,flap+1,(b-x)*36/100,flap+if top{21}else{24}),&badge,10,600,accent,self.align());
        self.g.label(local(13,flap+if top{20}else{25},b-x-68,h-6),name,12,600,WHITE,self.align());
        self.g.label(local(b-x-67,flap+if top{20}else{25},b-x-11,h-6),&age_label(p,c.at),10,400,MUTED,if self.rtl{0}else{2});
    }
    fn card(&mut self,i:usize,r:R,start:i32){
        // Hover lift: the hovered card rises 3px over a soft shadow.
        let lift=if self.u.lift_card==Some(i){(self.u.lift*3.).round() as i32}else{0};
        if lift>0{self.g.fade_rect(R(r.0+2,r.1+5-lift,r.2-2,r.3+3-lift),18,if self.g.theme==1{42}else{90},0);}
        let r=R(r.0,r.1-lift,r.2,r.3-lift);
        let R(x,y,b,h)=r;
        let c=&self.s.cards[i];let p=self.p;
        let local=|a:i32,t:i32,z:i32,d:i32|if p.rtl(){R(b-z,y+t,b-a,y+d)}else{R(x+a,y+t,x+z,y+d)};
        let width=b-x;
        let hover=matches!(self.u.view,View::Preview(n) if n==i)||matches!(self.u.hover,Body(j)|Select(j)|Preview(j)|Copy(j)|Pin(j)|Menu(j)|Remove(j) if i==j);
        let rank=self.s.selected.iter().position(|&n|n==i);
        let rad=if p.compact{14}else{18};
        let drag_ok=self.u.drag.is_some_and(|j|j!=i
            && self.s.cards.get(j).is_some_and(|d|d.is_textual()==c.is_textual()));
        let drop_here=hover && drag_ok
            || self.u.drop_at.is_some_and(|pt|contains(r,pt));
        let focused=self.u.focus==Some(i);
        let pal=self.g.palette();
        // Original card: flat #141414 (pinned #181818, hover #1c1c1c),
        // radius 18, NO border. Accent ring only for focus/selection/
        // drop state, never as decoration.
        let fill=if hover{pal[3]}else if c.pin{self.g.pal(0x181818)}else{pal[2]};
        if focused||rank.is_some()||drop_here{
            self.g.round_raw(r,rad,pal[7]);
            self.g.round_raw(R(x+2,y+2,b-2,h-2),(rad-2).max(0),fill);
        }else{
            if self.g.is_glass(){self.g.glass(r,rad,if hover||c.pin{pal[4]}else{pal[2]});}
            else{self.g.round_raw(r,rad,fill);}
        }
        if drop_here{self.dashed(r,ACCENT);}
        // Nothing a card draws may spill past its own rect.
        self.g.clip(r);

        self.hit(R(x,y.max(start),b,h),Body(i));
        let kind=c.kind();
        if kind!=3 && !self.g.is_glass(){self.g.clip(R(x+2,y+2,b-2,h-2));self.g.grain(r,(i as u32).wrapping_mul(2654435761)^0x51ab);self.g.restore();}
        let code_lang=c.code_lang;
        let msg=if c.content_parts()>1{p.count(if kind==3{"images"}else{"files"},c.content_parts())}
            else if let Some(lang)=code_lang{lang.into()}
            else if c.has_html(){p.t("ca.formattedText").into()}
            else if kind==3{
                // Copied image vs screenshot (upstream source badge);
                // the original file name rides along when known.
                let badge=if c.img_source==2{p.l(3)}else{p.t("item.screenshot")};
                if c.img_name.is_empty(){badge.into()}else{format!("{badge} · {}",c.img_name)}
            }else if kind==5{p.t("filters.colors").into()}else{p.l(kind).into()};
        let compact=p.compact || h-y<82;
        let meta_h=if c.note.is_empty()&&c.name.is_empty()&&c.tags.is_empty(){0}else{22};
        let is_exp=self.u.expanded==Some(i) && self.u.view==View::Main;
        let extra=if is_exp && p.edge!=2{(expand_extra(c,self.u.folder_items.len()) as f64*self.u.expand_t).round() as i32}else{0};
        let base=h-meta_h-extra;
        let time=age_label(p,c.at);
        let size=14; // canvas applies text scale once (was doubled)
        let media=matches!(kind,3|4)&&!compact&&!is_exp&&!(self.g.is_glass()&&kind==4&&c.parts.len()==1);
        if media{self.media_card(i,R(x,y,b,base),hover);}else{
        match c.parts.first(){
            Some(crate::model::Part::Png(data))=>{
                if compact{
                    self.g.image(local(10,10,62,base-y-10),data,10,true);
                    self.g.label(local(70,6,width-38,base-y-23),c.label_ref(),11,500,WHITE,self.align());
                }else if c.parts.len()==1{
                    // Original: padding 10 sides / 12 top / 4 above the
                    // footer, contain (never cropped), radius 10,
                    // fit the available height, centred by Canvas::image.
                    let ih=(base-36-(y+12)).max(40);
                    self.g.image(R(x+10,y+12,b-10,y+12+ih),data,10,true);
                }else{
                    let mid=(x+b)/2;let my=(y+base-26)/2;
                    for (j,part) in c.parts.iter().take(4).enumerate(){
                        let col=j%2==0;let row=j<2;
                        let span=c.parts.len()==3 && j==2;
                        let a=if span||col!=self.rtl{x+10}else{mid+2};
                        let z=if !span&&col!=self.rtl{mid-2}else{b-10};
                        let t=if row{y+12}else{my+2};let d=if c.parts.len()<3{base-36}else if row{my-2}else{base-36};
                        if let crate::model::Part::Png(bytes)=part{self.g.image(R(a,t,z,d),bytes,10,true)}
                        else{self.g.glyph(R(a,t,z,d),"folderOpen",22,WHITE)}
                    }
                }
            }
            Some(crate::model::Part::PngRef(_))=>{
                // Blob unreadable at load: keep the slot, show the
                // image glyph + size instead of a broken bitmap.
                self.g.glyph(R(x,y+6,b,base-26),"image",26,MUTED);
                self.g.label(R(x+10,base-30,b-10,base-6),c.label_ref(),11,500,MUTED,1);
            }
            Some(crate::model::Part::File(path))=>{
                let name=path.rsplit(['\\','/']).next().unwrap_or(path);
                let ext=name.rsplit_once('.').map(|a|a.1).unwrap_or("").chars().take(5).collect::<String>().to_uppercase();
                let (meta,folder)=file_meta(path,p.lang==0);
                // Upstream file-kind tint + label (fileKind.ts).
                let (_,col,kind_label)=crate::model::file_kind(path,folder);
                let open=if folder&&hover{self.u.lift}else{0.};
                // Image files show their own thumbnail in the tile;
                // anything else (or an undecodable image) keeps the
                // glass extension tile.
                if folder || !self.g.image_file(local(12,12,56,base-y-14),path,10){
                    self.g.glass_tile(local(12,12,56,base-y-14),col,open);
                    if folder{self.g.glyph(local(12,12-(open*4.)as i32,56,base-y-14-(open*4.)as i32),"folderOpen",22,WHITE)}
                    else{
                        // Extension over kind label, like the upstream
                        // frosted file-kind art's badge.
                        let tile_h=base-y-26;
                        self.g.label(local(12,14,56,14+tile_h*3/5),if ext.is_empty(){kind_label}else{&ext},11,700,WHITE,1);
                        if tile_h>=44{self.g.label(local(12,14+tile_h*3/5,56,base-y-16),kind_label,8,600,0xe8e8e8,1);}
                    }
                }
                self.g.label(local(65,8,width-36,36),c.label_ref(),size,600,WHITE,self.align());
                let detail=if c.parts.len()>1{
                    let total:u64=c.parts.iter().filter_map(|q|if let crate::model::Part::File(f)=q{file_stat(f).filter(|(_,d)|!d).map(|(len,_)|len)}else{None}).sum();
                    if total>0{format!("{meta} · {} {}",p.t("ca.total"),human_size(total))}else{meta}
                }else{meta};
                self.g.label(local(65,36,width-36,base-y-25),&detail,11,500,MUTED,self.align());
            }
            Some(crate::model::Part::Text(t))=>{
                let mut a=14;
                if kind==5 {
                    if let Some(v)=colors(t){
                        let n=u32::from_str_radix(&v[0][1..7],16).unwrap_or(0);
                        let side=(base-y-47).clamp(20,44);
                        let chip=local(12,10,12+side,10+side);
                        self.g.swatch(chip,10,n);self.g.border(chip,10,0x48ffffff);a=24+side
                    }
                }
                // Line-clamp: 3 lines side dock, 5 top dock.
                let line_h=20*p.scale as i32/100;
                let clamp_b=(base-y-28).min(10+if p.edge==2{5*line_h}else{4*line_h});
                if kind==2{
                    if let Some(title)=c.link_title(){
                        self.g.label(local(a,8,width-38,34),&title,size,600,WHITE,0);
                        self.g.label(local(a,34,width-14,clamp_b),t.trim(),11,400,0xc2adff,4);
                    }else{
                        self.g.label(local(a,10,width-14,clamp_b),t.trim(),size,500,0xc2adff,4);
                    }
                }else if let Some(lang)=code_lang{
                    // Highlighted code, LTR, clamped like text.
                    let area=local(a,10,width-14,clamp_b);
                    let rows=((area.3-area.1)/line_h).clamp(1,if p.edge==2{5}else{4});
                    for (n,line) in t.lines().take(rows as usize).enumerate(){
                        let end=line.char_indices().nth(90).map_or(line.len(),|(i,_)|i);
                        self.g.code_line(area.0,area.1+n as i32*line_h,&line[..end],lang,size-1);
                    }
                }else{
                    let area=local(a,8,width-38,base-y-36);
                    let text=if self.u.hover==Body(i){t.as_str()}else{&c.preview};
                    self.reading_area(i,area,text,size);
                }
            }
            Some(crate::model::Part::Html(_))=>{
                self.reading_area(i,local(14,8,width-38,base-y-36),&c.preview,size);
            }
            None=>{}
        }
        let indent=if kind==4 || kind==5 || compact && kind==3{66}else{13};
        if hover || focused || self.u.copied==Some(i){
            // The toolbar owns the first 129 points of this row.
            self.g.label(local(132,base-y-30,width-9,base-y-4),&time,11,400,MUTED,if self.rtl{0}else{2});
        }else{
            let meta=if c.count>1{format!("{time}  ×{}",c.count)}else if matches!(c.parts.first(),Some(crate::model::Part::Text(_))){format!("{time} · {} {}",c.text_chars,p.t("ca.chars"))}else{time};
            self.g.label(local(indent,base-y-30,width-101,base-y-4),&msg,11,600,0xc8c8c8,self.align());
            self.g.label(local(width-100,base-y-30,width-12,base-y-4),&meta,11,400,MUTED,if self.rtl{0}else{2});
        }
        }
        if base<h{
            // Meta row: name (bold) then tag chips (click = search tag),
            // note fills whatever room is left.
            let mut cx=if self.rtl{b-13}else{x+13};
            if !c.name.is_empty(){
                let nw=(c.name.chars().count() as i32*8+6).min(width-26);
                let r=if self.rtl{R(cx-nw,base-6,cx,h-1)}else{R(cx,base-6,cx+nw,h-1)};
                self.g.label(r,&c.name,12,700,WHITE,self.align());
                cx+=if self.rtl{-nw-8}else{nw+8};
            }
            for (j,t) in c.tags.iter().take(3).enumerate(){
                let tw=(t.chars().count() as i32*7+20).min(110);
                if (self.rtl&&cx-tw<x+13)||(!self.rtl&&cx+tw>b-13){break}
                let r=if self.rtl{R(cx-tw,base-4,cx,h-3)}else{R(cx,base-4,cx+tw,h-3)};
                self.g.glass_flat(r,9,self.g.palette()[3]);
                self.g.label(r,&format!("#{t}"),11,600,0xd4beff,1);
                self.hit(r,Tag(i,j));
                cx+=if self.rtl{-tw-6}else{tw+6};
            }
            if !c.note.is_empty(){
                let r=if self.rtl{R(x+13,base-6,cx,h-1)}else{R(cx,base-6,b-13,h-1)};
                if r.2-r.0>30{self.g.label(r,&c.note,12,500,0xd4beff,self.align());}
            }
        }
        if is_exp{
            // Inline open stack/folder: pieces (or folder entries)
            // unfold inside the card; each is its own hit so it can
            // paste on click and drag out / detach at the edge.
            let area=if p.edge==2{R(x+8,(h-150).max(y+44),b-8,h-8)}else{R(x+8,base+4,b-8,h-meta_h-4)};
            if area.3-area.1>24{
                self.g.glass_flat(area,12,self.g.palette()[1]);
                let pieces:Vec<usize>=c.parts.iter().enumerate()
                    .filter(|(_,q)|!matches!(q,crate::model::Part::Html(_))).map(|(j,_)|j).collect();
                if pieces.len()>1{
                    let images=c.parts.iter().all(|q|matches!(q,crate::model::Part::Png(_)|crate::model::Part::PngRef(_)|crate::model::Part::Html(_)));
                    let shown=pieces.len().min(if images{6}else{6});
                    for (n,&j) in pieces.iter().take(shown).enumerate(){
                        let cell=if images{
                            let cw=(area.2-area.0-12)/2;let chh=((area.3-area.1-8)/((shown+1)/2).max(1) as i32).max(30);
                            let cx=area.0+4+(n%2) as i32*(cw+4);let cy=area.1+4+(n/2) as i32*chh;
                            R(cx,cy,cx+cw,cy+chh-4)
                        }else{
                            let rh=((area.3-area.1-8)/shown.max(1) as i32).max(26);
                            R(area.0+4,area.1+4+n as i32*rh,area.2-4,area.1+4+(n as i32+1)*rh-4)
                        };
                        if self.u.hover==Piece(i,j){self.g.glass_flat(cell,10,self.g.palette()[3]);}
                        match &c.parts[j]{
                            crate::model::Part::Png(bytes)=>{self.g.image(cell,bytes,10,true);}
                            crate::model::Part::PngRef(_)=>{self.g.glyph(cell,"image",20,MUTED);}
                            crate::model::Part::File(path)=>{
                                let (m,folder)=file_meta(path,p.lang==0);
                                let (_,col,_)=crate::model::file_kind(path,folder);
                                if folder || !self.g.image_file(R(cell.0+4,cell.1+4,cell.0+40,cell.3-4),path,8){
                                    self.g.glass_tile(R(cell.0+4,cell.1+4,cell.0+40,cell.3-4),col,0.);
                                    if folder{self.g.glyph(R(cell.0+4,cell.1+4,cell.0+40,cell.3-4),"folderOpen",16,WHITE);}
                                }
                                let name=path.rsplit(['\\','/']).next().unwrap_or(path);
                                self.g.label(R(cell.0+48,cell.1+2,cell.2-6,cell.1+22),name,12,600,WHITE,self.align());
                                self.g.label(R(cell.0+48,cell.1+20,cell.2-6,cell.3-2),&m,11,500,MUTED,self.align());
                            }
                            crate::model::Part::Text(t)=>{
                                self.g.label(R(cell.0+10,cell.1+2,cell.2-8,cell.3-2),t.trim(),12,500,WHITE,self.align()|4);
                            }
                            crate::model::Part::Html(_)=>{}
                        }
                        self.hit(cell,Piece(i,j));
                    }
                    if pieces.len()>shown{
                        self.g.label(R(area.0+10,area.3-24,area.2-10,area.3-2),
                            &format!("+{}",pieces.len()-shown),11,600,MUTED,self.align());
                    }
                }else{
                    let shown=self.u.folder_items.len().min(8);
                    for n in 0..shown{let path=self.u.folder_items[n].clone();let path=&path;
                        let rh=((area.3-area.1-8)/shown.max(1) as i32).max(26);
                        let cell=R(area.0+4,area.1+4+n as i32*rh,area.2-4,area.1+4+(n as i32+1)*rh-4);
                        if self.u.hover==FolderItem(i,n){self.g.round(cell,10,CHIP);}
                        let (m,folder)=file_meta(path,p.lang==0);
                        let (_,col,_)=crate::model::file_kind(path,folder);
                        if folder || !self.g.image_file(R(cell.0+4,cell.1+4,cell.0+36,cell.3-4),path,8){
                            self.g.glass_tile(R(cell.0+4,cell.1+4,cell.0+36,cell.3-4),col,0.);
                            if folder{self.g.glyph(R(cell.0+4,cell.1+4,cell.0+36,cell.3-4),"folderOpen",15,WHITE);}
                        }
                        let name=path.rsplit(['\\','/']).next().unwrap_or(path);
                        self.g.label(R(cell.0+44,cell.1+2,cell.2-6,cell.1+22),name,12,600,WHITE,self.align());
                        self.g.label(R(cell.0+44,cell.1+20,cell.2-6,cell.3-2),&m,11,500,MUTED,self.align());
                        self.hit(cell,FolderItem(i,n));
                    }
                    if self.u.folder_items.len()>shown{
                        self.g.label(R(area.0+10,area.3-24,area.2-10,area.3-2),
                            &format!("+{}",self.u.folder_items.len()-shown),11,600,MUTED,self.align());
                    }
                }
            }
        }
        if expandable(c) && self.u.view==View::Main{
            let a=local(width-64,7,width-38,34);
            self.g.glyph(a,if is_exp{"caretUp"}else{"caretDown"},13,MUTED);
        }
        if matches!(kind,3|4) || rank.is_some() || hover || focused || !self.s.selected.is_empty(){
            let a=local(width-34,7,width-7,34);
            let pal=self.g.palette();
            self.g.glass_flat(a,14,if rank.is_some(){pal[7]}else{pal[10]});
            if let Some(n)=rank{self.g.label(a,&(n+1).to_string(),13,700,ON,1)}
            else{self.g.glyph(a,"stack",14,WHITE)}
            if a.1>=start{self.hit(a,Select(i))}
        }
        let lens=self.g.is_glass() && (hover || focused || self.u.copied==Some(i)) && kind==3 && !compact && !is_exp && base-y>=130;
        let tools_y=(base-y-if media{if p.edge==2{58}else{67}}else{35}).max(4).min((self.h-y-36).max(4));
        if y+tools_y>=start && self.u.drag.is_none() {
            let copied=self.u.copied==Some(i);
            let offset=if media{width-134}else{7};
            if hover || copied || focused{
                let bar=local(offset,tools_y,offset+122,tools_y+30);
                let phys=self.g.rect(bar);
                let clip=self.g.blit;
                let pad=(phys.3-phys.1)*8/30+1;
                let ready=lens && phys.0-pad>=clip.0 && phys.1-pad>=clip.1 && phys.2+pad<=clip.2 && phys.3+pad<=clip.3
                    && unsafe{crate::lens::lens(self.g.dc,phys)};
                if !ready{self.g.glass_flat(bar,15,self.g.palette()[3]);}
            }
            for (j,(symbol,action)) in [("copy",Copy(i)),("pushPin",Pin(i)),("arrowsOutSimple",Preview(i)),("dotsSixVertical",Menu(i))].into_iter().enumerate(){
                let a=offset+1+j as i32*30;let rect=local(a,tools_y+1,a+29,tools_y+29);
                if hover || copied || focused{
                    let rect=self.u.press_bounds(action,rect);
                    let pal=self.g.palette();
                    if self.u.pressed==Some(action){self.g.glass_flat(rect,14,pal[4])}
                    else if self.u.hover==action{self.g.glass_flat(rect,14,pal[3])}
                    let (sym,ink)=if copied && j==0{("check",ACCENT)}else{(symbol,if c.pin && j==1{ACCENT}else{MUTED})};
                    let active=matches!(self.u.view,View::Preview(n) if n==i)&&j==2 || self.u.hover==action;
                    if active{self.g.round_raw(rect,14,pal[5]);}
                    self.g.glyph(rect,sym,14,if active{ON}else{ink});
                }
                if hover || copied || focused{self.hit(rect,action)}
            }
        }
        self.g.restore();
    }
    /// All five copy-indicator styles at once (one cycling
    /// button alone in the middle was wrong): logo, copy icon, paste
    /// icon, the word, copied word — preview plus short name, the
    /// chosen one filled. Shared by top and side settings.
    fn beacon_buttons(&mut self,rect:R){
        let p=self.p;
        let pal=self.g.palette();
        let (act_fill,act_ink)=if self.g.theme==1{(pal[5],ON)}else{(0xffffff,ON)};
        let names=if p.lang==0{["شعار","نسخ","لصق","كلمة","تم النسخ"]}
            else{["Logo","Copy","Paste","Word","Copied"]};
        let n=5i32;
        let step=(rect.2-rect.0-(n-1)*4)/n;
        for i in 0..5usize{
            let x=rect.0+i as i32*(step+4);
            let r=if self.rtl{R(rect.2-(x-rect.0)-step,rect.1,rect.2-(x-rect.0),rect.3)}
                else{R(x,rect.1,x+step,rect.3)};
            let act=Pick("groups.beaconStyle",i);
            let on=p.style==i;
            if on{self.g.round_raw(r,10,act_fill);}
            else{self.g.glass_flat(r,10,if self.u.hover==act{pal[4]}else{pal[3]});}
            let ink=if on{act_ink}else{WHITE};
            let prev=R(r.0+4,r.1+2,r.2-4,r.3-13);
            match i{
                1=>self.g.glyph(prev,"copy",14,ink),
                2=>self.g.glyph(prev,"clipboard",14,ink),
                3=>self.g.label(prev,if p.lang==0{"نسخ"}else{"Copy"},11,700,ink,1),
                4=>self.g.label(prev,if p.lang==0{"تم النسخ"}else{"Copied"},10,700,ink,1),
                _=>self.g.image(prev,include_bytes!("../assets/layers.png"),0,true),
            }
            self.g.label(R(r.0+2,r.3-14,r.2-2,r.3-1),names[i],9,600,ink,1);
            let hit_r=R(r.0.clamp(0,self.w),r.1,r.2.clamp(0,self.w),r.3);
            if hit_r.2>hit_r.0{self.hit(hit_r,act);}
        }
    }
    /// Live preview inside the theme / copy-indicator value buttons:
    /// palette swatches for the selected theme, the indicator glyph itself.
    fn setting_preview(&mut self,key:&str,r:R){
        match key{
            "theme"=>{
                let pal=Canvas::palette_for(self.p.theme);
                for (i,c) in [pal[0],pal[2],pal[7],pal[5]].iter().enumerate(){
                    let x=r.0+10+i as i32*16;
                    self.g.round_raw(R(x,(r.1+r.3)/2-6,x+12,(r.1+r.3)/2+6),6,*c);
                }
            }
            "groups.beaconStyle"=>{
                // Preview the actual chosen style, all five.
                let ar=self.p.lang==0;
                match self.p.style{
                    1=>self.g.glyph(R(r.0+10,r.1+4,r.0+36,r.3-4),"copy",16,ACCENT),
                    2=>self.g.glyph(R(r.0+10,r.1+4,r.0+36,r.3-4),"clipboard",16,ACCENT),
                    3=>self.g.label(R(r.0+6,r.1+2,r.0+70,r.3-2),if ar{"نسخ"}else{"Copy"},13,700,ACCENT,1),
                    4=>self.g.label(R(r.0+6,r.1+2,r.0+78,r.3-2),if ar{"تم النسخ"}else{"Copied"},12,700,ACCENT,1),
                    _=>self.g.image(R(r.0+10,r.1+4,r.0+36,r.3-4),include_bytes!("../assets/layers.png"),0,true),
                }
            }
            _=>{}
        }
    }
    fn settings(&mut self,tab:usize){
        if self.p.edge==2{self.settings_top(tab);return}
        let (w,h,p)=(self.w,self.h,self.p);
        let tabs=["tabs.behaviour","tabs.position","tabs.appearance"];
        let mut y=86-self.u.scroll;
        self.g.clip(R(0,86,w,h));
        let keys=SECTIONS[tab];
        let groups=settings_groups(tab);
        for (gi,&(start,heading)) in groups.iter().enumerate(){
            let end=groups.get(gi+1).map_or(keys.len(),|a|a.0);
            let rows=&keys[start..end];
            let ts=p.scale as f64/100.;
            let size=|key:&str|((match key{
                "position.edgePlacementTitle"|"groups.panelHeight"|"groups.triggerPosition"|"glass.style"|"appearance.cardViewTitle"=>143,
                "groups.alignment"=>154,
                "groups.hoverZoneLength"|"groups.triggerThickness"|"glass.amount"|"groups.textSize"|"behaviour.hoverDelayTitle"=>128,
                "tray.quit"|"tray.tour"|"whatsnew"=>52,
                "theme"|"font"|"groups.language"|"behaviour.toggleHotkeyTitle"|"behaviour.autoDeleteTitle"=>119,
                "groups.beaconStyle"=>136,
                _=>101
            } as f64*ts).round() as i32).max(match key{
                "groups.alignment"=>144,
                "groups.hoverZoneLength"|"groups.triggerThickness"|"glass.amount"|"groups.textSize"|"behaviour.hoverDelayTitle"=>116,
                "position.edgePlacementTitle"|"groups.panelHeight"|"groups.triggerPosition"|"glass.style"|"appearance.cardViewTitle"=>119,
                "theme"|"font"|"groups.language"|"behaviour.toggleHotkeyTitle"|"behaviour.autoDeleteTitle"=>105,
                _=>0
            });
            if !heading.is_empty(){
                // Original group heading: small uppercase, tertiary.
                self.g.label(R(20,y+6,w-20,y+30),&p.t(heading).to_uppercase(),11,600,0x7a7a7a,self.align());
                y+=34;
            }
            let total=rows.iter().map(|k|size(k)).sum::<i32>();
            self.g.glass(R(13,y,w-13,y+total),14,self.g.palette()[2]);
            for &key in rows{
                let top=y;y+=size(key);
                if y<=86 || top>=h{continue}

                let mut title=if key=="theme"{p.t("ca.theme")}else{p.t(key)};
                let desc=match key{
                    "groups.alignment"=>{title=p.t(if p.edge==2{"position.horizontalPositionTitle"}else{"position.verticalPositionTitle"});p.t(if p.edge==2{"position.horizontalPositionDesc"}else{"position.verticalPositionDesc"})},
                    "groups.displayMonitor"=>p.t("position.displayDesc"),
                    "groups.triggerPosition"=>p.t("position.edgeTriggerPositionDesc"),
                    "groups.hoverZoneLength"=>p.t("position.hoverAreaSizeDesc"),
                    "groups.triggerThickness"=>p.t("position.edgeTriggerThicknessDesc"),
                    "groups.panelHeight"=>p.t("position.panelHeightDesc"),
                    "groups.language"=>p.t("behaviour.languageDesc"),
                    "groups.copyBeacon"=>p.t("appearance.copyIndicatorDesc"),
                    "groups.beaconStyle"=>p.t("appearance.indicatorStyleDesc"),
                    "glass.style"=>p.t("glass.hint"),"glass.amount"=>p.t("glass.range"),
                    "groups.textSize"=>p.t("appearance.textSizeDesc"),
                    "font"=>p.local("أبجد Aa 123 · اضغط لاختيار الخط","Sample Aa 123 · tap to choose a font"),
                    "motion"=>p.t("ca.motionDesc"),
                    "launch"=>p.t("behaviour.launchAtLoginDesc"),
                    "theme"=>p.local("أسود أصلي، أبيض، أو Glass بضبابية حقيقية","Original dark, light, or Glass with real backdrop blur"),
                    "behaviour.hoverActivationTitle"=>p.t("ca.hoverDesc"),
                    _=>p.t(&key.replace("Title","Desc"))
                };
                let val=if p.lang==0 && key=="behaviour.hoverDelayTitle"{format!("{} م ث",p.delay)}else if self.u.recording && key=="behaviour.toggleHotkeyTitle"{if self.u.recording_mods!=0{format!("{}\u{2026}",crate::prefs::mods_label(self.u.recording_mods))}else{p.t("behaviour.hotkeyRecording").to_owned()}}else{p.value(key)};
                let switch=val=="✓"||val=="○";
                let wide=matches!(key,"theme"|"font"|"groups.language"|"behaviour.toggleHotkeyTitle"|"groups.beaconStyle"|"behaviour.autoDeleteTitle");
                let choice=matches!(key,"position.edgePlacementTitle"|"groups.panelHeight"|"groups.triggerPosition"|"glass.style"|"appearance.cardViewTitle");
                let slider=matches!(key,"groups.alignment"|"groups.hoverZoneLength"|"groups.triggerThickness"|"glass.amount"|"groups.textSize"|"behaviour.hoverDelayTitle");
                let desc=if p.lang==0{match key{
                    "position.edgePlacementTitle"=>"اختر حافة الشاشة التي تظهر عندها اللوحة",
                    "groups.alignment" if p.edge!=2=>"اضبط موضع اللوحة على طول حافة الشاشة",
                    "groups.alignment"=>"اضبط موضع اللوحة على الحافة العلوية",
                    "groups.panelHeight"=>"اختر ارتفاع لوحة الحافظة",
                    "groups.displayMonitor"=>"اختر شاشة عرض اللوحة",
                    "groups.language"=>"اختر لغة القوائم والأزرار",
                    "behaviour.hoverActivationTitle"=>"افتح اللوحة بتمرير المؤشر على الحافة",
                    "behaviour.hoverDelayTitle"=>"مدة الانتظار قبل ظهور اللوحة",
                    "behaviour.incognitoTitle"=>"أوقف حفظ المنسوخات مؤقتًا",
                    "behaviour.fullscreenProtectionTitle"=>"أخفِ اللوحة أثناء عرض ملء الشاشة",
                    "launch"=>"شغّل التطبيق تلقائيًا عند تسجيل الدخول",
                    "behaviour.clearUnpinnedTitle"=>"امسح غير المثبّت عند بدء التشغيل",
                    "behaviour.capacityTitle"=>"أقصى عدد للعناصر المحفوظة",
                    "behaviour.movePastedToTopTitle"=>"انقل آخر عنصر لصقته إلى الأعلى",
                    "behaviour.toggleHotkeyTitle"=>"اضغط لتغيير اختصار فتح اللوحة",
                    "behaviour.autoDeleteTitle"=>"مدة الاحتفاظ بالعناصر غير المثبّتة",
                    "groups.textSize"=>"غيّر حجم النص داخل البطاقات",
                    "groups.hoverZoneLength"=>"طول منطقة تنشيط اللوحة",
                    "groups.triggerPosition"=>"مكان تنشيط اللوحة على الحافة",
                    "groups.triggerThickness"=>"عرض منطقة التنشيط بالبكسل",
                    "position.edgeLocationHintTitle"=>"أظهر مكان التنشيط عند لمس الحافة",
                    "groups.copyBeacon"=>"أظهر مؤشرًا عند النسخ",
                    "groups.beaconStyle"=>"اختر شكل مؤشر النسخ",
                    "appearance.cardViewTitle"=>"حديثة: بطاقات كبيرة بالصور. مدمجة: صفوف صغيرة وعدد أكبر",
                    "behaviour.soundEffectsTitle"=>"شغّل صوتًا عند تغيير الإعدادات",
                    _=>desc
                }}else{desc};
                let right=if choice||wide{w-26}else{w-94};
                // Row padding 12/14, title 14/600, desc 12 muted.
                self.g.label(self.mirror(R(27,top+10,right,top+38)),title,if title.chars().count()>19{13}else{14},600,if key=="tray.quit"{DANGER}else{WHITE},self.align());
                if !key.starts_with("tray."){self.g.label(R(27,top+40+(p.scale as i32-100).max(0)/5,w-27,if choice{y-51}else if slider{top+88}else if key=="groups.beaconStyle"{y-54}else if wide{y-43}else{y-5}),desc,12,400,MUTED,self.align()|4)}
                if choice{
                    let (names,on):(&[&str],usize)=match key{
                        "position.edgePlacementTitle"=>(&[p.t("position.left"),p.t("position.top"),p.t("position.right")],[0,2,1][p.edge]),
                        "groups.panelHeight"=>(&[p.t("appearance.small"),p.t("appearance.medium"),p.t("appearance.large")],if p.height<45{0}else if p.height<70{1}else{2}),
                        "glass.style"=>(&[p.t("glass.regular"),p.t("glass.clear"),p.t("glass.thick")],p.glass_style),
                        "appearance.cardViewTitle"=>(&[p.t("appearance.modernCards"),p.t("appearance.compactRows")],p.compact as usize),
                        _=>if p.edge==2{(&[p.t("position.left"),p.t("position.center"),p.t("position.right")],p.trigger)}else{(&[p.t("position.top"),p.t("position.center"),p.t("position.bottom")],p.trigger)}
                    };
                    let step=(w-46)/names.len() as i32;
                    for (i,label) in names.iter().enumerate(){
                        let x=27+i as i32*step;let r=self.mirror(R(x,y-49,x+step-8,y-16));let a=Pick(key,i);
                        let pal=self.g.palette();
                        let rest=r;let r=self.u.press_bounds(a,r);
                        // Active pill: white/black on original themes.
                        let (act_fill,act_ink)=if self.g.theme==1{(pal[5],ON)}else{(0xffffff,ON)};
                        if i==on{self.g.round_raw(r,if self.g.is_glass(){(r.3-r.1)/2}else{10},act_fill);}
                        else{self.g.glass_flat(r,10,if a==self.u.hover{pal[4]}else{pal[3]});}
                        self.g.label(r,label,if key=="glass.style"{11}else{13},600,if i==on{act_ink}else{WHITE},1);
                        self.hit(R(rest.0,rest.1.max(86),rest.2,rest.3),a);
                    }
                }else{
                    let a=Setting(key);
                    if !slider{self.hit(R(13,top.max(86),w-13,y),a)}else if key=="groups.textSize"{self.hit(self.mirror(R(w-87,top+10,w-22,top+40)),a)}
                    if switch{
                        let r=self.mirror(R(w-67,top+14,w-27,top+36));
                        let pal=self.g.palette();
                        if val=="✓"{let (f,_)=if self.g.theme==1{(pal[5],pal[0])}else{(0xffffff,0x000000)};self.g.round_raw(r,11,f);}
                        else{self.g.glass_flat(r,11,pal[10]);}
                        let x=if (val=="✓")^self.rtl{r.2-19}else{r.0+3};
                        self.g.round_raw(R(x,r.1+3,x+16,r.3-3),8,if val=="✓"{if self.g.theme==1{pal[0]}else{0x000000}}else{if self.g.theme==1{0x8a8a93}else{0xffffff}});
                    }else{
                        let r=if wide{R(27,y-42,w-27,y-10)}else{self.mirror(R(w-87,top+12,w-27,top+38))};
                        let pal=self.g.palette();
                        self.g.glass_flat(r,14,if self.u.hover==a{pal[4]}else{pal[3]});
                        // Hotkey recorder actions (upstream HotkeyRecorder):
                        // cancel chip while recording, reset-to-Alt+C chip
                        // only when the shortcut is not the default.
                        let chip=if key!="behaviour.toggleHotkeyTitle"{None}
                            else if self.u.recording{Some((HotkeyCancel,format!("\u{2715} {}",p.t("behaviour.hotkeyCancel")),92))}
                            else if p.mods!=1||p.key!=67{Some((HotkeyReset,"\u{21ba} Alt+C".to_owned(),82))}
                            else{None};
                        let label_r=match &chip{
                            Some((act,text,cw))=>{
                                let cr=self.mirror(R(w-31-cw,y-38,w-31,y-14));
                                let pal=self.g.palette();
                                self.g.glass_flat(cr,12,if self.u.hover==*act{pal[4]}else{pal[3]});
                                self.g.label(cr,text,12,600,WHITE,1);
                                self.hit(cr,*act);
                                self.mirror(R(27,y-42,w-39-cw,y-10))
                            }
                            None=>r
                        };
                        if key=="groups.beaconStyle"&&wide{
                            self.beacon_buttons(R(27,y-50,w-27,y-10));
                        }else{
                            self.g.label(label_r,&val,13,600,WHITE,1);
                            self.setting_preview(key,r);
                        }
                    }
                    if slider{
                        let (v,lo,hi)=match key{"groups.alignment"=>(if p.edge==2{p.align_h}else{p.align},0,100),"groups.hoverZoneLength"=>(p.zone,5,100),"groups.triggerThickness"=>(p.thickness,1,20),"glass.amount"=>(p.glass_amount,0,100),"groups.textSize"=>(p.scale,80,125),_=>(p.delay,0,1000)};
                        let pos=if key=="groups.alignment"{top+97}else{y-31};
                        let pct=if hi>lo{(v as f64-lo as f64)*100./(hi-lo) as f64}else{0.};
                        let (head,amp,dir)=if self.u.wake_key==key{
                            (self.u.wake_head/100.*27.,wake_amp(self.u.wake_vel),if self.u.wake_vel<0.{-1.}else{1.})
                        }else{(pct/100.*27.,0.,1.)};
                        for i in 0..28{
                            let x=27+i*(w-54)/28;
                            let lift=wake_lift(i as f64-head,amp,dir);
                            let bh=9.+(26.-9.)*lift;
                            let base=pos+18;
                            self.g.round(self.mirror(R(x+(w-54)/56-1,base-bh.round() as i32,x+(w-54)/56+2,base)),1,if i*(hi-lo)<(v as i32-lo)*28{ACCENT}else{0x303030});
                        }
                        self.hit(R(23,(pos-13).max(86),w-23,pos+22),Slide(key));
                        if key=="groups.alignment"{for (i,t) in ["0%",p.t("position.center"),"100%"].iter().enumerate(){
                            let x=28+i as i32*(w-104)/2;
                            self.hit(self.mirror(R(x,pos+23,x+48,pos+48)),Pick(key,i));
                            self.g.label(self.mirror(R(x,pos+20,x+48,pos+48)),t,11,500,MUTED,if i==1{1}else if self.rtl{2-i as u32}else{i as u32});
                        }}
                    }
                }
            }
            y+=10;
        }
        self.g.restore();
        self.g.backdrop_strip(R(0,0,w,86),w,h);
        self.g.label(self.mirror(R(14,8,w-89,46)),p.l(6),14,500,0xb9b9bb,self.align());
        self.icon(R(w-79,11,w-49,44),"info",Guide);
        self.icon(R(w-47,11,w-17,44),"x",Back);
        self.g.glass(R(13,50,w-13,85),18,self.g.palette()[2]);
        for (i,k) in tabs.iter().enumerate(){
            let x=16+i as i32*(w-32)/3;
            let r=self.mirror(R(x,53,x+(w-32)/3,82));
            let pal=self.g.palette();
            let (act_fill,act_ink)=if self.g.theme==1{(pal[5],ON)}else{(0xffffff,ON)};
            let rest=r;let r=self.u.press_bounds(Tab(i),r);
            if i==tab{self.g.round_raw(r,if self.g.is_glass(){15}else{10},act_fill);}
            else if self.u.hover==Tab(i){self.g.glass_flat(r,10,pal[3]);}
            self.g.label(r,p.t(k),14,600,if tab==i{act_ink}else{MUTED},1);
            self.hit(rest,Tab(i));
        }
        self.scroll_masks(R(0,86,w,h),y+self.u.scroll-86,h-86,false);
        self.finish_scroll(y+self.u.scroll-86,h-86,false)
    }
    /// Top-dock settings, upstream layout literally (Settings.tsx +
    /// settings.css .set-group.is-h): header pills, then a horizontal
    /// track of group cards 146 tall / radius 18 / padding 10x14,
    /// columns 252-420 wide separated by hairlines, wide controls
    /// filling a column, toggles stacked two to a column, title
    /// 13.5, description 11.5 clamped, control at the column foot.
    fn settings_top(&mut self,tab:usize){
        let (w,h,p)=(self.w,self.h,self.p);
        let tabs=["tabs.behaviour","tabs.position","tabs.appearance"];
        let (groups,total)=top_settings_cells(tab,self.u.drag_scale.unwrap_or(p.scale),w);
        self.g.clip(R(0,46,w,h));
        for (heading,card,cells) in &groups{
            let card=R(card.0-self.u.scroll,card.1,card.2-self.u.scroll,card.3);
            if card.2>0&&card.0<w{
                self.g.glass(self.mirror(card),18,self.g.palette()[2]);
                if !heading.is_empty(){
                    self.g.label(self.mirror(R(card.0+14,card.1+8,card.2-14,card.1+26)),
                        &p.t(heading).to_uppercase(),10,600,0x7a7a7a,self.align());
                }
                for cell in cells{
                    let content=R(cell.rect.0-self.u.scroll,cell.rect.1,cell.rect.2-self.u.scroll,cell.rect.3);
                    if content.2<=0||content.0>=w{continue}

                    let content=self.mirror(content);
                    if cell.keys.len()==2{
                        let mid=(content.1+content.3)/2;
                        self.top_row(cell.keys[0],R(content.0,content.1,content.2,mid-4));

                        self.top_row(cell.keys[1],R(content.0,mid+5,content.2,content.3));
                    }else{
                        self.top_row(cell.keys[0],content);
                    }
                }
            }
        }
        self.g.restore();
        // Drop the scrolling clip before the fixed header, including
        // the GDI+ clip cached during a partial repaint.
        unsafe{SelectClipRgn(self.g.dc,0);}
        self.g.clip_phys(self.g.blit);
        // Header (upstream .header + .settings-header-pill): title,
        // category pills 24 tall, info/close icon buttons 30.
        self.g.backdrop_strip(R(0,0,w,46),w,h);
        let narrow=w<540;
        if !narrow{self.g.label(self.mirror(R(14,8,150,38)),p.l(6),13,600,0xb9b9bb,self.align());}
        let mut tx=if narrow{8}else{160};
        let max_tab=((w-tx-96)/3).max(42);
        for (i,k) in tabs.iter().enumerate(){
            let label=p.t(k);
            let tw=(label.chars().count() as i32*7*p.scale as i32/100+26).clamp(76,150).min(max_tab);
            let r=self.mirror(R(tx,7,tx+tw,39));tx+=tw+5;
            let pal=self.g.palette();
            let (act_fill,act_ink)=if self.g.theme==1{(pal[5],ON)}else{(0xffffff,ON)};
            let rest=r;let r=self.u.press_bounds(Tab(i),r);
            if i==tab{self.g.round_raw(r,if self.g.is_glass(){16}else{10},act_fill);}
            else if self.u.hover==Tab(i){self.g.glass_flat(r,10,pal[3]);}
            self.g.label(r,label,11,600,if tab==i{act_ink}else{MUTED},1);
            self.hit(rest,Tab(i));
        }
        self.icon(R(w-82,8,w-52,38),"info",Guide);
        self.icon(R(w-48,8,w-18,38),"x",Back);
        self.scroll_masks(R(0,46,w,h),total,w,true);
        self.finish_scroll(total,w,true)
    }
    /// One top-dock setting row inside its column rect.
    fn top_row(&mut self,key:&'static str,rect:R){
        let p=self.p;
        let mut title=if key=="theme"{p.t("ca.theme")}else{p.t(key)};
        if key=="groups.alignment"{title=p.t("position.horizontalPositionTitle");}
        let desc=match key{
            "font"=>p.local("أبجد Aa 123 · اضغط لاختيار الخط","Sample Aa 123 · tap to choose a font"),
            "theme"=>p.local("أسود أصلي، أبيض، أو Glass بضبابية حقيقية","Original dark, light, or Glass with real backdrop blur"),
            "motion"=>p.t("ca.motionDesc"),
            "launch"=>p.t("behaviour.launchAtLoginDesc"),
            "behaviour.hoverActivationTitle"=>p.t("ca.hoverDesc"),
            "groups.alignment"=>p.t("position.horizontalPositionDesc"),
            "groups.displayMonitor"=>p.t("position.displayDesc"),
            "groups.triggerPosition"=>p.t("position.edgeTriggerPositionDesc"),
            "groups.hoverZoneLength"=>p.t("position.hoverAreaSizeDesc"),
            "groups.triggerThickness"=>p.t("position.edgeTriggerThicknessDesc"),
            "groups.panelHeight"=>p.t("position.panelHeightDesc"),
            "groups.language"=>p.t("behaviour.languageDesc"),
            "groups.copyBeacon"=>p.t("appearance.copyIndicatorDesc"),
            "groups.beaconStyle"=>p.t("appearance.indicatorStyleDesc"),
            "glass.style"=>p.t("glass.hint"),"glass.amount"=>p.t("glass.range"),
            "groups.textSize"=>p.t("appearance.textSizeDesc"),
            "appearance.cardViewTitle"=>p.local("حديثة: بطاقات كبيرة بالصور. مدمجة: صفوف صغيرة وعدد أكبر","Modern: large cards with images. Compact: small rows, more items"),
            _=>p.t(&key.replace("Title","Desc"))
        };
        let val=if self.u.recording && key=="behaviour.toggleHotkeyTitle"{
            if self.u.recording_mods!=0{format!("{}\u{2026}",crate::prefs::mods_label(self.u.recording_mods))}
            else{p.t("behaviour.hotkeyRecording").to_owned()}
        }else{p.value(key)};
        let switch=val=="✓"||val=="○";
        let choice=matches!(key,"position.edgePlacementTitle"|"groups.panelHeight"|"groups.triggerPosition"|"glass.style"|"appearance.cardViewTitle");
        let slider=matches!(key,"groups.alignment"|"groups.hoverZoneLength"|"groups.triggerThickness"|"glass.amount"|"groups.textSize"|"behaviour.hoverDelayTitle");
        let pal=self.g.palette();
        let (act_fill,act_ink)=if self.g.theme==1{(pal[5],ON)}else{(0xffffff,ON)};
        let hit=|f:&mut Self,r:R,a:Action|{
            let r=R(r.0.clamp(0,f.w),r.1,r.2.clamp(0,f.w),r.3);
            if r.2>r.0{f.hit(r,a);}
        };
        if !top_is_wide(key){
            // Trailing toggle/value beside the title (upstream
            // .set-row-main), description under both.
            let tw=rect.2-rect.0-52;
            let title_r=if self.rtl{R(rect.2-tw,rect.1,rect.2,rect.1+22)}else{R(rect.0,rect.1,rect.0+tw,rect.1+22)};
            self.g.label(title_r,title,13,600,if key=="tray.quit"{DANGER}else{WHITE},self.align());
            if !key.starts_with("tray."){
                self.g.label(R(rect.0,rect.1+24+(p.scale as i32-100).max(0)/4,rect.2,rect.3),desc,11,400,MUTED,self.align()|4);
            }
            let act=Setting(key);
            if switch{
                // Upstream toggle: 36x20, white track + black thumb
                // when on (inverted in light mode).
                let r=if self.rtl{R(rect.0,rect.1+1,rect.0+36,rect.1+21)}else{R(rect.2-36,rect.1+1,rect.2,rect.1+21)};
                if val=="✓"{self.g.round_raw(r,10,act_fill);}
                else{self.g.glass_flat(r,10,pal[10]);}
                let kx=if (val=="✓")^self.rtl{r.2-17}else{r.0+3};
                self.g.round_raw(R(kx,r.1+3,kx+14,r.3-3),7,if val=="✓"{if self.g.theme==1{pal[0]}else{0x000000}}else{if self.g.theme==1{0x8a8a93}else{0xffffff}});
            }else{
                let r=if self.rtl{R(rect.0,rect.1,rect.0+72,rect.1+28)}else{R(rect.2-72,rect.1,rect.2,rect.1+28)};
                self.g.glass_flat(r,10,if self.u.hover==act{pal[4]}else{pal[3]});
                self.g.label(r,&val,12,600,WHITE,1);
            }
            hit(self,rect,act);
            return;
        }
        // Wide control at the column foot.
        let heading=if matches!(key,"groups.textSize"|"groups.alignment"){format!("{title}  ·  {val}")}else{title.to_string()};
        self.g.label(R(rect.0,rect.1,rect.2,rect.1+22),&heading,13,600,WHITE,self.align());
        let control_h=if slider{54}else{32};
        self.g.label(R(rect.0,rect.1+24+(p.scale as i32-100).max(0)/4,rect.2,rect.3-control_h-4),desc,11,400,MUTED,self.align()|4);
        let by=rect.3;
        if key=="groups.beaconStyle"{
            self.beacon_buttons(R(rect.0,by-40,rect.2,by));
        }else if choice{
            let (names,on):(&[&str],usize)=match key{
                "position.edgePlacementTitle"=>(&[p.t("position.left"),p.t("position.top"),p.t("position.right")],[0,2,1][p.edge]),
                "groups.panelHeight"=>(&[p.t("appearance.small"),p.t("appearance.medium"),p.t("appearance.large")],if p.height<45{0}else if p.height<70{1}else{2}),
                "glass.style"=>(&[p.t("glass.regular"),p.t("glass.clear"),p.t("glass.thick")],p.glass_style),
                "appearance.cardViewTitle"=>(&[p.t("appearance.modernCards"),p.t("appearance.compactRows")],p.compact as usize),
                _=>(&[p.t("position.left"),p.t("position.center"),p.t("position.right")],p.trigger)
            };
            let n=names.len() as i32;
            let step=(rect.2-rect.0-(n-1)*6)/n;
            for (i,label) in names.iter().enumerate(){
                let x=rect.0+i as i32*(step+6);
                let r=if self.rtl{R(rect.2-(x-rect.0)-step,by-32,rect.2-(x-rect.0),by)}else{R(x,by-32,x+step,by)};
                let act=Pick(key,i);
                let rest=r;let r=self.u.press_bounds(act,r);
                if i==on{self.g.round_raw(r,if self.g.is_glass(){16}else{10},act_fill);}
                else{self.g.glass_flat(r,10,if self.u.hover==act{pal[4]}else{pal[3]});}
                self.g.label(r,label,11,600,if i==on{act_ink}else{WHITE},1);
                hit(self,rest,act);
            }
        }else if slider{
            let (v,lo,hi)=match key{"groups.alignment"=>(p.align_h,0,100),"groups.hoverZoneLength"=>(p.zone,5,100),"groups.triggerThickness"=>(p.thickness,1,20),"glass.amount"=>(p.glass_amount,0,100),"groups.textSize"=>(p.scale,80,125),_=>(p.delay,0,1000)};
            if matches!(key,"groups.textSize"|"groups.alignment"){
                let stops:&[usize]=if key=="groups.textSize"{&FONT_STOPS}else{&[0,50,100]};
                let n=stops.len() as i32;
                let span=rect.2-rect.0+4;
                for (i,&amount) in stops.iter().enumerate(){
                    let j=if self.rtl{n-1-i as i32}else{i as i32};
                    let r=R(rect.0+j*span/n,by-54,rect.0+(j+1)*span/n-4,by-29);
                    let act=Pick(key,i);
                    if amount==v{self.g.round_raw(r,if self.g.is_glass(){13}else{10},act_fill);}
                    else{self.g.glass_flat(r,10,if self.u.hover==act{pal[4]}else{pal[3]});}
                    self.g.label(r,&format!("{amount}%"),11,600,if amount==v{act_ink}else{WHITE},1);
                    hit(self,r,act);
                }
            }else{
                self.g.label(R(rect.0,by-51,rect.2,by-26),&val,12,600,WHITE,self.align());
            }
            let pct=if hi>lo{(v as f64-lo as f64)*100./(hi-lo) as f64}else{0.};
            let bars=28;
            let (head,amp,dir)=if self.u.wake_key==key{
                (self.u.wake_head/100.*(bars-1) as f64,wake_amp(self.u.wake_vel),if self.u.wake_vel<0.{-1.}else{1.})
            }else{(pct/100.*(bars-1) as f64,0.,1.)};
            let width=rect.2-rect.0;
            for i in 0..bars{
                let x=rect.0+i*width/bars;
                let lift=wake_lift(i as f64-head,amp,dir);
                let bh=(9.+(22.-9.)*lift).round() as i32;
                let r=R(x+width/bars/2-1,by-bh,x+width/bars/2+2,by);
                let r=if self.rtl{R(rect.2-(r.2-rect.0),r.1,rect.2-(r.0-rect.0),r.3)}else{r};
                self.g.round(r,2,if i*(hi-lo)<(v as i32-lo)*bars{ACCENT}else{0x303030});
            }
            hit(self,R(rect.0,by-28,rect.2,by+6),Slide(key));
        }else{
            let act=Setting(key);
            let r=R(rect.0,by-32,rect.2,by);
            self.g.glass_flat(r,10,if self.u.pressed==Some(act){pal[4]}else if self.u.hover==act{pal[4]}else{pal[3]});
            let chip=if key!="behaviour.toggleHotkeyTitle"{None}
                else if self.u.recording{Some((HotkeyCancel,format!("\u{2715} {}",p.t("behaviour.hotkeyCancel")),92))}
                else if p.mods!=1||p.key!=67{Some((HotkeyReset,"\u{21ba} Alt+C".to_owned(),82))}
                else{None};
            let label_r=match &chip{
                Some((cact,text,cw))=>{
                    let cr=if self.rtl{R(rect.0+4,by-28,rect.0+4+cw,by-4)}else{R(rect.2-4-cw,by-28,rect.2-4,by-4)};
                    self.g.glass_flat(cr,8,if self.u.hover==*cact{pal[4]}else{pal[3]});
                    self.g.label(cr,text,12,600,WHITE,1);
                    hit(self,cr,*cact);
                    if self.rtl{R(rect.0+8+cw,by-32,rect.2,by)}else{R(rect.0,by-32,rect.2-8-cw,by)}
                }
                None=>r
            };
            self.g.label(label_r,&val,12,600,WHITE,1);
            self.setting_preview(key,r);
            hit(self,r,act);
        }
    }
    /// Preview flyout (upstream PreviewFlyout): header with kind icon,
    /// title, detail and age; per-kind bodies (text, image grid, link
    /// title+chip, color swatch with copy-on-click format rows, code
    /// with line numbers, file list); floating batch bar while a
    /// multi-selection exists.
    fn quick_preview(&mut self,i:usize,top:i32,bottom:i32){
        let c=&self.s.cards[i];let w=self.w;
        let (title,detail)=match &c.parts[0]{
            Part::Png(data)=>(self.p.local("صورة","Image"),format!("{} × {}",dim(data,16),dim(data,20))),
            Part::Text(_) if c.kind()==5=>(self.p.t("filters.colors"),age_label(self.p,c.at)),
            _=>(self.p.l(c.kind()),age_label(self.p,c.at)),
        };
        let head=self.mirror(R(18,top+10,w-100,top+44));
        self.g.label(head,&format!("{title}   ·   {detail}"),13,600,WHITE,self.align());
        for (x,icon,a) in [(w-46,"x",Back),(w-84,if self.u.copied==Some(i){"check"}else{"copy"},Copy(i))]{
            let button=R(x,top+10,x+32,top+42);
            self.g.glass_flat(self.mirror(button),16,self.g.palette()[3]);
            self.icon(button,icon,a);
        }
        let area=R(20,top+58,w-20,bottom-20);
        if area.3<=area.1{return}
        self.hit(area,Body(i));
        if let Part::Png(bytes)=&c.parts[0]{
                let room=(area.3-area.1).max(1);
                let (iw,ih)=fit_preview_image(dim(bytes,16) as i32,dim(bytes,20) as i32,w-40,room,self.g.dpi());
                self.u.max=(ih-room).max(0);
                self.u.scroll=self.u.scroll.clamp(0,self.u.max);
                let y=area.1+((room-ih)/2).max(0)-self.u.scroll;
                self.g.clip(area);
                let image=R((w-iw)/2,y,(w+iw)/2,y+ih);
                self.g.image(image,bytes,10,true);
                self.g.border(image,10,0x36ffffff);
                self.g.restore();
                if ih>room{
                    let len=(room*room/ih).max(12);
                    let y=area.1+((room-len) as i64*self.u.scroll as i64/self.u.max as i64) as i32;
                    self.g.round(self.mirror(R(w-9,y,w-6,y+len)),2,MUTED);
                }
        }else if let Part::File(path)=&c.parts[0]{
            let (meta,dir)=file_meta(path,self.p.lang==0);
            let (kind,_,label)=file_kind(path,dir);
            let name=path.rsplit(['\\','/']).next().unwrap_or(path);
            let end=area.3-58;
            let side=(end-area.1-10).clamp(16,132);
            let x=(w-side)/2;
            let y=(area.1+end-side)/2;
            if !crate::io::is_image_path(path)||!self.g.image_file(R(20,area.1,w-20,end-6),path,10){
                self.g.decoration(R(x,y,x+side,y+side),file_art(kind),0);
            }
            self.g.label(R(20,end,w-20,end+32),name,14,600,WHITE,1);
            let detail=if dir{meta}else{format!("{label}   ·   {meta}")};
            self.g.label(R(20,end+32,w-20,area.3),&detail,12,400,MUTED,1);
            self.u.max=0;
        }else if let Part::Text(text)=&c.parts[0]{
            if let Some(values)=colors(text){
                self.u.max=0;
                let row=((area.3-area.1)/5).clamp(32,40);
                let y=area.3-3*row;
                let color=u32::from_str_radix(&values[0][1..7],16).unwrap_or(0);
                let chip=R(20,area.1,w-20,y-10);
                self.g.swatch(chip,12,color);
                self.g.border(chip,12,0x48ffffff);
                self.hit(chip,ColorFormat(0));
                for (k,label) in ["HEX","RGB","HSL"].into_iter().enumerate(){
                    let top=y+k as i32*row;
                    let rest=R(20,top,w-20,top+row-3);
                    let a=ColorFormat(k);
                    let r=self.u.press_bounds(a,rest);
                    self.g.glass_flat(r,14,self.g.palette()[if self.u.hover==a{4}else{3}]);
                    let R(l,t,b,d)=r;
                    self.g.label(self.mirror(R(l+12,t,l+50,d)),label,11,600,MUTED,self.align());
                    self.g.label(self.mirror(R(l+54,t,b-40,d)),&values[k],13,600,WHITE,self.align());
                    self.g.glyph(self.mirror(R(b-38,t,b-6,d)),"copy",14,WHITE);
                    self.hit(rest,a);
                }
                return
            }
            let mut content:String=text.chars().take(50001).collect();
            if content.chars().count()>50000{content.pop();content.push('…')}
            let room=area.3-area.1;
            let height=self.g.wrapped_height(&content,w-32,16,500)+6;
            self.u.max=(height-room).max(0);
            self.u.scroll=self.u.scroll.clamp(0,self.u.max);
            let y=area.1-self.u.scroll;
            self.g.clip(area);
            self.g.label(R(16,y,w-16,y+height),&content,16,500,WHITE,4|self.align());
            self.g.restore();
            if height>room{
                let len=(room*room/height).max(16);
                let y=area.1+(room-len)*self.u.scroll/self.u.max;
                self.g.round(self.mirror(R(w-7,y,w-4,y+len)),2,0x666666);
            }
        }
    }
    fn preview(&mut self,i:usize){
        let (w,h,p)=(self.w,self.h,self.p);
        self.title(p.t("menu.preview"));
        let Some(c)=self.s.cards.get(i) else{return};
        let kind=c.kind();
        let (icon,head,detail)=match c.parts.first(){
            Some(crate::model::Part::Png(b))=>("image",
                if !c.img_name.is_empty(){c.img_name.clone()}
                else if c.img_source==2{p.l(3).to_string()}
                else{p.t("item.screenshot").to_string()},
                format!("{} × {}   ·   {} KB",crate::model::dim(b,16),crate::model::dim(b,20),b.len().div_ceil(1024))),
            Some(crate::model::Part::PngRef(name))=>("image",
                if !c.img_name.is_empty(){c.img_name.clone()}
                else if c.img_source==2{p.l(3).to_string()}
                else{p.t("item.screenshot").to_string()},
                format!("{} KB",crate::model::blob_len(name).unwrap_or(0).div_ceil(1024))),
            Some(crate::model::Part::File(path))=>("files",path.rsplit(['\\','/']).next().unwrap_or(path).to_string(),
                format!("{} · {}",crate::model::file_kind(path,file_meta(path,p.lang==0).1).2,file_meta(path,p.lang==0).0)),
            Some(crate::model::Part::Text(t)) if kind==5=>("palette",t.trim().to_uppercase(),p.t("filters.colors").to_string()),
            Some(crate::model::Part::Text(t)) if kind==2=>("link",c.link_title().map(str::to_owned).unwrap_or_else(||t.trim().to_string()),String::new()),
            Some(crate::model::Part::Text(t))=>("textT",t.lines().next().unwrap_or("").trim().chars().take(48).collect::<String>(),
                format!("{} {}",c.text_chars,p.t("ca.chars"))),
            _=>("clipboardText",c.label(),String::new()),
        };
        // pf-head: icon, title, detail, age (12px, muted separators).
        let head_r=self.mirror(R(14,44,w-14,72));
        let icon_r=if self.rtl{R(head_r.2-22,head_r.1,head_r.2,head_r.3)}else{R(head_r.0,head_r.1,head_r.0+22,head_r.3)};
        self.g.glyph(icon_r,icon,14,MUTED);
        let time=age_label(p,c.at);
        let head_text=if !c.name.is_empty(){format!("{}  ·  {head}  ·  {time}",c.name)}else if detail.is_empty(){format!("{head}  ·  {time}")}else{format!("{head}  ·  {detail}  ·  {time}")};
        let text_r=if self.rtl{R(head_r.0,head_r.1,head_r.2-26,head_r.3)}else{R(head_r.0+26,head_r.1,head_r.2,head_r.3)};
        self.g.label(text_r,&head_text,12,600,WHITE,self.align());
        self.button(R(12,76,w/2-3,109),if self.u.copied==Some(i){"✓"}else{p.l(8)},Copy(i),true);
        if c.content_parts()>1{self.button(R(w/2+3,76,w-12,109),p.t("item.ungroup"),Split(i),false)}
        else {self.button(R(w/2+3,76,w-12,109),p.t("menu.paste"),Body(i),false)}
        let batch=!self.s.selected.is_empty();
        let bottom=if batch{h-64}else{h};
        self.g.clip(R(0,118,w,bottom));
        let mut height=0;
        let grid=c.parts.len()>1 && c.parts.iter().all(|p|matches!(p,crate::model::Part::Png(_)|crate::model::Part::PngRef(_)));
        for (j,part) in c.parts.iter().enumerate(){
            if matches!(part,crate::model::Part::Html(_)){continue}
            let y=118-self.u.scroll+if grid{j as i32/2*150}else{height};
            let mut r=R(12,y,w-12,y+64);
            match part{
                crate::model::Part::Png(b)=>{
                    if grid{
                        let x=12+j as i32%2*((w-16)/2);let end=if c.parts.len()%2==1 && j+1==c.parts.len(){w-12}else{x+(w-32)/2};r=self.mirror(R(x,y,end,y+143));
                        if r.3>118 && r.1<bottom{self.g.image(r,b,12,true)}
                    }else{
                        // Clear caps: at most pane-24 wide, 340 tall;
                        // fitted by aspect, centred on a card surface.
                        let (iw,ih)=(crate::model::dim(b,16) as i32,crate::model::dim(b,20) as i32);
                        let max_h=(bottom-118-16).clamp(120,340);
                        let (fw,fh)=fit_preview_image(iw,ih,w-40,max_h,self.g.dpi());
                        let fh=fh.min(max_h);
                        r=R(12,y,w-12,y+fh+16);
                        if r.3>118 && r.1<bottom{
                            self.g.glass(r,16,self.g.palette()[2]);
                            let ix=(w-fw)/2;
                            self.g.image(R(ix,y+8,ix+fw,y+8+fh),b,12,true);
                        }
                    }
                }
                crate::model::Part::PngRef(_)=>{
                    if grid{
                        let x=12+j as i32%2*((w-16)/2);let end=if c.parts.len()%2==1 && j+1==c.parts.len(){w-12}else{x+(w-32)/2};r=self.mirror(R(x,y,end,y+143));
                    }else{r.3=y+300}
                    if r.3>118 && r.1<bottom{
                        self.g.glass(r,16,self.g.palette()[2]);
                        self.g.glyph(r,"image",26,MUTED);
                    }
                }
                crate::model::Part::File(path)=>{
                    self.g.round(r,14,PAPER);
                    if crate::io::is_image_path(path){
                        // Image file: real thumbnail above name + meta.
                        // Height is reserved by extension alone so
                        // off-screen rows never decode; a visible row
                        // whose image cannot decode shrinks back.
                        r.3=y+(bottom-y-8).clamp(160,340);
                        if r.3>118 && y<bottom && !self.g.image_file(R(12,y,w-12,r.3-56),path,14){
                            r.3=y+64;
                        }
                    }
                    let ty=r.3-58;
                    self.g.label(R(25,ty,w-25,ty+28),path.rsplit(['\\','/']).next().unwrap_or(path),13,500,WHITE,0);
                    self.g.label(R(25,ty+28,w-25,ty+52),&format!("{} · {}",crate::model::file_kind(path,file_meta(path,p.lang==0).1).2,file_meta(path,p.lang==0).0),11,500,MUTED,self.align());
                }
                crate::model::Part::Html(_)=>{}
                crate::model::Part::Text(s)=>{
                    if let Some(v)=colors(s){
                        // pf-swatch + pf-format rows: each format copies.
                        let n=u32::from_str_radix(&v[0][1..7],16).unwrap_or(0);
                        let lum=((n>>16)*30+((n>>8)&255)*59+(n&255)*11)/100;
                        self.g.swatch(R(14,y,w-14,y+132),16,n);
                        self.g.label(R(14,y,w-14,y+132),&v[0],24,700,if lum>150{0x111111}else{0xffffff},1);
                        if y>=118 && y+132<=bottom{self.hit(R(14,y,w-14,y+132),ColorFormat(0));}
                        for (k,(name,value)) in ["HEX","RGB","HSL"].iter().zip(v.iter()).enumerate(){
                            let fy=y+144+k as i32*36;
                            let fr=R(14,fy,w-14,fy+34);
                            if self.u.hover==ColorFormat(k){self.g.round(fr,10,PAPER);}
                            self.g.label(R(26,fy,62,fy+34),name,10,700,MUTED,0);
                            self.g.label(R(66,fy,w-52,fy+34),value,12,500,WHITE,0);
                            if self.u.hover==ColorFormat(k){self.g.glyph(R(w-48,fy,w-20,fy+34),"copy",14,WHITE);}
                            if fr.1>=118 && fr.3<=bottom{self.hit(fr,ColorFormat(k));}
                        }
                        r.3=y+252;
                    }else if let Some(title)=c.link_title(){
                        let host=s.trim().split("://").nth(1).unwrap_or(s.trim()).split('/').next().unwrap_or("").to_uppercase();
                        self.g.label(R(20,y+2,w-20,y+52),&title,16,600,WHITE,4);
                        let chip_w=(host.chars().count() as i32*7+18).min(w-40);
                        let chip=self.mirror(R(20,y+54,20+chip_w,y+76));
                        self.g.glass_flat(chip,11,self.g.palette()[3]);
                        self.g.label(chip,&host,10,600,MUTED,1);
                        self.g.label(R(20,y+82,w-20,y+126),s.trim(),12,400,0xc2adff,4);
                        r.3=y+130;
                    }else if let Some(lang)=if j==0{c.code_lang}else{crate::rich::detect_code(s)}{
                        // Full highlighted code with line numbers; a
                        // notice row when lines/columns were cut.
                        let total=s.lines().count();
                        let lines:Vec<&str>=s.lines().take(400).collect();
                        let cut=total>400||lines.iter().any(|l|l.chars().count()>160);
                        let lh=(20.*p.scale as f64/100.).round() as i32;
                        r.3=y+lines.len() as i32*lh+28+if cut{26}else{0};
                        self.g.label(R(21,y+4,w-21,y+26),lang,12,700,ACCENT,0);
                        for (n,line) in lines.iter().enumerate(){
                            let ly=y+26+n as i32*lh;
                            if ly+lh<118 || ly>=bottom{continue}
                            self.g.label(R(14,ly,44,ly+lh),&(n+1).to_string(),11,400,MUTED,2);
                            let end=line.char_indices().nth(160).map_or(line.len(),|(i,_)|i);
                            self.g.code_line(50,ly,&line[..end],lang,13);
                        }
                        if cut{self.g.label(R(20,r.3-28,w-20,r.3-2),
                            &format!("… {} · {} {}",p.t("ca.showingPart"),total,p.t("ca.lines")),
                            11,500,MUTED,self.align());}
                    }else{
                        let total=if j==0{c.text_chars}else{s.chars().count()};
                        let end=s.char_indices().nth(50000).map_or(s.len(),|(i,_)|i);
                        let content=&s[..end];
                        let mut bounds=R(0,0,self.g.px(w-42),0);
                        unsafe{
                            let ar=content.chars().any(|c|matches!(c as u32,0x600..=0x6ff));let f=font(self.g.px(if ar{16}else{15})*p.scale as i32/100,400,crate::fonts::face(p.font_id));
                            let old=SelectObject(self.g.dc,f);
                            DrawTextW(self.g.dc,crate::win::w(content).as_ptr(),-1,&mut bounds,0xc10);
                            SelectObject(self.g.dc,old);DeleteObject(f);
                        }
                        r.3=y+bounds.3*96/self.g.px(96)+36+if total>50000{26}else{0};
                        self.g.label(R(20,y+6,w-20,r.3),content,14,400,WHITE,4|self.align());
                        if total>50000{self.g.label(R(20,r.3-28,w-20,r.3-2),
                            &format!("… {} · {} {}",p.t("ca.showingPart"),total,p.t("ca.chars")),
                            11,500,MUTED,self.align());}
                    }
                }
            }
            if r.3>118 && !matches!(part,crate::model::Part::Text(t) if colors(t).is_some()){self.hit(R(r.0,r.1.max(118),r.2,r.3.min(bottom)),Piece(i,j))}
            height=r.3+self.u.scroll-118+7;
        }
        self.g.restore();
        self.scroll_masks(R(0,118,w,bottom),height,bottom-118,false);
        if batch{
            // pf-batch: floating pill, count + copy/paste selection.
            let bar=R(12,h-56,w-12,h-12);
            self.g.glass(bar,22,self.g.palette()[2]);
            let n=self.s.selected.len();
            let count_r=if self.rtl{R(bar.2-120,bar.1,bar.2-16,bar.3)}else{R(bar.0+16,bar.1,bar.0+120,bar.3)};
            self.g.label(count_r,&p.count("selected",n),12,600,WHITE,self.align());
            self.button(R(w-196,h-50,w-108,h-18),p.l(8),Batch(false),false);
            self.button(R(w-102,h-50,w-18,h-18),p.t("menu.paste"),Batch(true),true);
        }
        self.finish_scroll(height,bottom-118,false)
    }
    fn emoji(&mut self,k:usize){
        // Upstream layout: search, segmented category pill, skin-tone row,
        // 7-column grid, 36px rows, 26px glyphs, hover lift, press shrink.
        let (w,h,p)=(self.w,self.h,self.p);
        let k=k.min(EMOJI.len()-1);
        self.u.cat_target=k as f64;
        let title=if k==0{p.t("ca.recents").to_string()}else{p.t(&format!("emoji.{}",EMOJI[k].0)).to_string()};
        self.title(&title);
        // Search box (native edit overlays it while editing).
        let search=self.mirror(R(14,47,w-14,79));
        let pal=self.g.palette();
        self.g.glass_flat(search,16,if self.u.emoji_edit{pal[3]}else{pal[2]});
        self.hit(search,EmojiSearch);
        self.g.glyph(self.mirror(R(16,48,44,78)),"magnifyingGlass",14,MUTED);
        if !self.u.emoji_edit{
            let q=if self.u.emoji_query.is_empty(){p.t("ca.searchEmoji")}else{&self.u.emoji_query};
            self.g.label(self.mirror(R(46,47,w-60,79)),q,12,400,if self.u.emoji_query.is_empty(){MUTED}else{WHITE},self.align());
        }
        // Category pill with sliding thumb (recents first, upstream order).
        let bar=R(14,83,w-14,115);
        self.g.glass(bar,16,self.g.palette()[1]);
        let size=(w-36)/EMOJI.len() as i32;
        {
            let x=18+(self.u.cat_x*size as f64).round() as i32;
            let st=blob_stretch(self.u.cat_v);
            let (bx,bb)=if self.u.cat_v>=0.{(x,x+size-4+st)}else{(x-st,x+size-4)};
            self.g.glass_flat(self.mirror(R(bx,86,bb,112)),13,self.g.palette()[7]);
        }
        let mut categories=Vec::with_capacity(EMOJI.len());
        for (i,(_,items)) in EMOJI.iter().enumerate(){
            let x=18+i as i32*size;
            let r=self.mirror(R(x,86,x+size-4,112));
            if k!=i&&self.u.hover==Category(i){self.g.glass_flat(r,13,self.g.palette()[3])}
            let icon=if i==0{"🕘"}else{items[0].0};
            categories.push((r,icon,17));
            self.hit(r,Category(i))
        }
        let _=self.g.emoji_grid(&categories);
        // Skin-tone selector: default + five tones (upstream colors).
        self.g.label(self.mirror(R(14,119,90,143)),p.t("ca.skinTone"),11,500,MUTED,self.align());
        for (i,color) in SKIN_COLORS.iter().enumerate(){
            let x=w-14-(SKIN_COLORS.len()-i) as i32*30;
            let r=self.mirror(R(x,119,x+26,143));
            if self.u.emoji_tone==i{self.g.round(R(r.0-2,r.1-2,r.2+2,r.3+2),14,ACCENT)}
            else if self.u.hover==SkinTone(i){self.g.round(R(r.0-2,r.1-2,r.2+2,r.3+2),14,CHIP)}
            self.g.round_raw(r,12,*color);
            self.hit(r,SkinTone(i));
        }
        // Items: search across the catalog, recents, or the category.
        let tone=self.u.emoji_tone;
        let key=format!("{k}|{tone}|{}|{}|{}",self.u.emoji_query,
            self.u.emoji_recents.len(),self.u.emoji_recents.first().map_or("",|s|s.as_str()));
        let mut items=std::mem::take(&mut self.u.emoji_items);
        if self.u.emoji_key!=key{
            items=if !self.u.emoji_query.trim().is_empty(){
                emoji_search(&self.u.emoji_query,tone)
            }else if k==0{
                self.u.emoji_recents.clone()
            }else{
                EMOJI[k].1.iter().map(|(g,_,skin)|if *skin{apply_skin(g,tone)}else{g.to_string()}).collect()
            };
            self.u.emoji_key=key;
        }
        if items.is_empty(){
            let msg=if k==0&&self.u.emoji_query.trim().is_empty(){
                p.t("ca.noRecents")
            }else{p.t("ca.noResults")};
            self.g.label(R(14,170,w-14,205),msg,13,500,MUTED,1);
            self.u.max=0;self.u.emoji_items=items;
            return;
        }
        let top=p.edge==2;
        let cols=if top{((w-28)/46).max(7)}else{7};
        let cell=(w-28)/cols;let row=if top{46}else{36};let grid_top=147;
        self.g.clip(R(0,grid_top-2,w,h));
        let mut glyphs=Vec::new();
        for i in emoji_rows(items.len(),cols,self.u.scroll,h-grid_top,row){
            let glyph=&items[i];
            let x=14+(i as i32%cols)*cell;
            let y=grid_top+i as i32/cols*row-self.u.scroll;if y+row<grid_top||y>=h{continue}
            let r=self.mirror(R(x+1,y,x+cell-1,y+row));
            let hover=self.u.hover==Symbol(i);
            let pressed=self.u.pressed==Some(Symbol(i));
            let lift=if hover&&!pressed{2}else{0};
            let r=R(r.0,r.1-lift,r.2,r.3-lift);
            if hover||pressed{let pal=self.g.palette();self.g.glass_flat(r,10,if pressed{pal[4]}else{pal[3]})}
            let size=if top{if pressed{30}else if hover{38}else{34}}else if pressed{24}else if hover{30}else{26};
            // Symbol-category glyphs with a text form (zodiac, peace,
            // recycle...) render as monochrome text (VS15 + Segoe UI
            // Symbol) like the original, not as color emoji. The pasted
            // value stays the catalog glyph.
            if text_symbol(glyph){
                let shown=format!("{}\u{fe0e}",glyph.trim_end_matches('\u{fe0f}'));
                self.g.face(r,&shown,size,400,WHITE,1,"Segoe UI Symbol");
            }else{
                glyphs.push((r,glyph.as_str(),size));
            }
            if y>=grid_top{self.hit(r,Symbol(i))}
        }
        let loading=self.g.emoji_grid(&glyphs);
        if !loading.is_empty(){
            self.u.hits.retain(|(r,a)|!matches!(a,Symbol(_))||!loading.contains(r));
        }
        self.g.restore();
        self.scroll_masks(R(0,grid_top,w,h),(items.len() as i32+cols-1)/cols*row,h-grid_top,false);
        if k==0&&self.u.emoji_query.trim().is_empty()&&!self.u.emoji_recents.is_empty(){
            let r=self.mirror(R(w-110,h-34,w-14,h-8));
            let pal=self.g.palette();self.g.glass_flat(r,13,if self.u.hover==ClearRecents{pal[3]}else{pal[2]});
            self.g.label(r,p.t("ca.clearRecents"),11,500,MUTED,1);
            self.hit(r,ClearRecents);
        }
        let total=(items.len() as i32+cols-1)/cols*row;
        self.u.emoji_items=items;
        self.finish_scroll(total,h-grid_top,false)
    }
    /// Onboarding (upstream tour): an animated mini-shelf demo per
    /// step — the blade swells, the panel springs in, sample cards
    /// stagger in — with progress dots. Phase loops in tick(); when
    /// motion is off the host snaps the phase to a held frame.
    fn whats_new(&mut self){
        // Local changelog (no network): version + recent changes, ar/en.
        let (w,p)=(self.w,self.p);
        self.g.label(self.mirror(R(14,8,w-89,46)),p.t("header.whatsNew"),16,700,WHITE,self.align());
        self.icon(R(w-47,11,w-17,44),"x",Back);
        self.g.label(self.mirror(R(20,52,w-20,80)),concat!("Copy Everything v",env!("CARGO_PKG_VERSION")),13,600,MUTED,self.align());
        let items=["ca.whatsNew1","ca.whatsNew2","ca.whatsNew3","ca.whatsNew4",
                   "ca.whatsNew5","ca.whatsNew6","ca.whatsNew7","ca.whatsNew8"];
        let mut y=92;
        self.g.glass(R(13,y,w-13,y+items.len() as i32*64+12),16,self.g.palette()[1]);
        for (n,key) in items.iter().enumerate(){
            let text=match (p.lang,n){
                (0,0)=>"رجعنا لتصميم الأصلي: أسود وأبيض نظيف بلا زجاج ولا لمعة، وبطاقات صور بلا قصّ",
                (0,1)=>"مؤشر النسخ ما عاد ينكتم بملء الشاشة، والشريط المغلق أسود واضح دائمًا، والخط أحدّ على كل الشاشات",
                (6,0)=>"Back to the original design: clean flat black/white, no glass or sheen, image cards never cropped",
                (6,1)=>"Copy indicator is never suppressed by fullscreen, the closed bar is solid black and always visible, text is sharp on every monitor",
                _=>p.t(key),
            };
            self.g.label(self.mirror(R(27,y+10,w-27,y+62)),text,13,500,WHITE,self.align()|4);
            y+=64;
        }
    }
    fn tour(&mut self,k:usize){
        let (w,h,p)=(self.w,self.h,self.p);
        self.title(&format!("{} / 8",k+1));
        let bottom=h-60;
        let size=if k==7{(h-352).clamp(84,128)}else{(h-260).clamp(90,190)};
        let scene=R(16,53,w-16,53+size);
        self.g.glass(scene,18,self.g.palette()[1]);
        self.g.clip(R(scene.0+2,scene.1+2,scene.2-2,scene.3-2));
        let ph=self.u.tour_phase;
        // Open 0-.30 (spring overshoot), hold, close .78-1.
        let open=if ph<0.30{
            let u=ph/0.30;let c=1.2;1.+(c+1.)*(u-1.).powi(3)+c*(u-1.).powi(2)
        }else if ph<0.78{1.}
        else{let u=(ph-0.78)/0.22;1.-u*u*(3.-2.*u)};
        let panel_w=(scene.2-scene.0)*62/100;
        let slide=((1.-open)*(panel_w+14) as f64).round() as i32;
        let panel=if self.rtl{R(scene.2-panel_w+slide,scene.1+10,scene.2-10+slide,scene.3-10)}
            else{R(scene.0+10-slide,scene.1+10,scene.0+10+panel_w-slide,scene.3-10)};
        // Edge bar: swells as the panel arrives.
        let bar_h=((scene.3-scene.1) as f64*(0.25+0.45*open.clamp(0.,1.))) as i32;
        let bar_y=(scene.1+scene.3-bar_h)/2;
        let bar=if self.rtl{R(scene.2-7,bar_y,scene.2-3,bar_y+bar_h)}else{R(scene.0+3,bar_y,scene.0+7,bar_y+bar_h)};
        self.g.round(bar,2,ACCENT);
        // Mini panel with search pill and staggered sample cards.
        self.g.glass_flat(panel,14,self.g.palette()[2]);
        let search=R(panel.0+10,panel.1+9,panel.2-10,panel.1+29);
        self.g.round(search,10,if k==6{ACCENT}else{CHIP});
        self.g.glyph(R(search.0+4,search.1,search.0+26,search.3),"magnifyingGlass",11,if k==6{ON}else{MUTED});
        let card_h=((panel.3-panel.1-48)/3).max(22);
        for n in 0..3{
            let stagger=((ph-0.18-n as f64*0.07)/0.18).clamp(0.,1.);
            let ease=1.-(1.-stagger).powi(3);
            let dy=((1.-ease)*14.).round() as i32;
            let cy=panel.1+36+n as i32*(card_h+6)+dy;
            if cy+card_h>panel.3-4{continue}
            // Step variations: drag pulls card 0 out, stacks offsets
            // card 1, preview enlarges card 0, config shows sliders.
            let mut card=R(panel.0+10,cy,panel.2-10,cy+card_h);
            if k==3&&n==0{let pull=(ease*36.) as i32;card=if self.rtl{R(card.0-pull,card.1,card.2-pull,card.3)}else{R(card.0+pull,card.1,card.2+pull,card.3)};}
            if k==4&&n==1{card=R(card.0+7,card.1-4,card.2-7,card.3-4);}
            if k==5&&n==0{card=R(card.0-3,card.1-3,card.2+3,card.3+7);}
            let pal=self.g.palette();
            self.g.glass_flat(card,10,if n==0{pal[4]}else{pal[3]});
            if k==7{
                // Settings sliders.
                let track=R(card.0+12,(card.1+card.3)/2-2,card.2-12,(card.1+card.3)/2+2);
                self.g.round(track,2,CHIP);
                let knob=track.0+(track.2-track.0)*(n as i32+1)/4;
                self.g.round(R(track.0,track.1,knob,track.3),2,ACCENT);
                self.g.round(R(knob-6,card.1+5,knob+6,card.3-5),6,WHITE);
            }else{
                self.g.round(R(card.0+10,card.1+8,card.2-34,card.1+14),3,0x494949);
                self.g.round(R(card.0+10,card.1+19,card.2-58,card.1+25),3,0x333333);
            }
            if n==0{
                let badge=if self.rtl{R(card.0+6,card.1+5,card.0+30,card.1+29)}else{R(card.2-30,card.1+5,card.2-6,card.1+29)};
                self.g.glyph(badge,["sparkle","copy","downloadSimple","arrowsClockwise","files","arrowsOutSimple","magnifyingGlass","gearSix"][k],15,0xc1a5ff);
            }
        }
        if k==1{
            // Copy beacon: liquid dot growing from the edge bar.
            let grow=((ph-0.35)/0.25).clamp(0.,1.);
            if grow>0.{
                let r=(4.+14.*grow) as i32;
                let cx=if self.rtl{scene.2-8-r}else{scene.0+8+r};
                let cy=(scene.1+scene.3)/2;
                self.g.round(R(cx-r,cy-r,cx+r,cy+r),r,ACCENT);
                self.g.glyph(R(cx-r,cy-r,cx+r,cy+r),"check",14,ON);
            }
        }
        self.g.restore();
        let title=p.t(&format!("onboarding.{}Title",TOUR[k]));
        let desc=p.t(&format!("onboarding.{}Desc",TOUR[k]));
        self.u.tour_total=if k<7{tour_step_ms(k,title,desc)/1000.}else{0.};
        self.g.label(R(12,size+62,w-12,size+102),title,17,600,WHITE,1);
        self.g.label(R(20,size+104,w-20,if k==7{size+158}else{bottom-22}),desc,14,400,0xdadada,5);
        if k==7{
            // Interactive last step (upstream demoEdges + toggles):
            // pick the shelf edge on a mini screen, toggle sound and
            // launch-at-login; every choice saves immediately through
            // the same Pick/Setting actions as Settings.
            let rects=tour_choice_rects(w,size+164);
            for (i,(r,a)) in rects[..3].iter().enumerate(){
                let selected=[0,2,1][i]==p.edge;
                if selected{self.g.round(*r,14,ACCENT);}
                let inner=if selected{R(r.0+2,r.1+2,r.2-2,r.3-2)}else{*r};
                self.g.round(inner,12,if self.u.hover==*a{CHIP}else{PAPER});
                let screen=R(r.0+12,r.1+8,r.2-12,r.3-24);
                self.g.round(screen,7,0x262626);
                let bar=match i{
                    0=>R(screen.0+3,screen.1+6,screen.0+7,screen.3-6),
                    1=>R(screen.0+8,screen.1+3,screen.2-8,screen.1+7),
                    _=>R(screen.2-7,screen.1+6,screen.2-3,screen.3-6),
                };
                self.g.round(bar,2,ACCENT);
                self.g.label(R(r.0,r.3-22,r.2,r.3-2),p.t(["position.left","position.top","position.right"][i]),11,600,if selected{WHITE}else{MUTED},1);
                self.hit(*r,*a);
            }
            self.button(rects[3].0,p.t("ca.sound"),rects[3].1,p.sound);
            self.button(rects[4].0,p.t("behaviour.launchAtLoginTitle"),rects[4].1,p.launch);
        }
        // Progress dots: the active dash fills evenly across the
        // whole step (upstream autoplay); the last one is full.
        let dots_w=8*14+10;
        let mut dx=(w-dots_w)/2;
        for n in 0..8{
            let dw=if n==k{22}else{7};
            self.g.round(R(dx,bottom-16,dx+dw,bottom-9),4,0x333333);
            if n==k{
                let fill=(dw as f64*self.u.tour_frac()).round() as i32;
                if fill>0{
                    let fr=if self.rtl{R(dx+dw-fill,bottom-16,dx+dw,bottom-9)}else{R(dx,bottom-16,dx+fill,bottom-9)};
                    self.g.round(fr,4,ACCENT);
                }
            }
            dx+=dw+7;
        }
        if k<7{
            // Pause/play beside the dots (upstream .ob-play).
            let r=R(dx+2,bottom-21,dx+26,bottom+3);
            if self.u.hover==TourPlay{self.g.round(r,12,CHIP);}
            if self.u.tour_playing{
                self.g.round(R(r.0+8,r.1+7,r.0+11,r.3-7),2,WHITE);
                self.g.round(R(r.0+13,r.1+7,r.0+16,r.3-7),2,WHITE);
            }else{
                self.g.glyph(r,if self.rtl{"caretLeft"}else{"caretRight"},13,WHITE);
            }
            self.hit(r,TourPlay);
        }
        self.button(R(14,bottom,w/2-3,bottom+40),p.t(if k==0{"onboarding.skip"}else{"onboarding.back"}),if k==0{Skip}else{Prev},false);
        self.button(R(w/2+3,bottom,w-14,bottom+40),p.t(if k==7{"onboarding.getStarted"}else{"onboarding.next"}),Next,true)
    }
}


#[cfg(test)]
mod emoji_tests{
    use super::*;
    #[test]
    fn single_files_and_colours_have_attached_previews_on_all_edges(){
        let mut p=Prefs::default();
        let s=Shelf{cards:vec![
            Card::new(vec![Part::File("ملف المشروع.pdf".into())]),
            Card::new(vec![Part::Text("#8B5CF6".into())]),
        ],..Default::default()};
        for i in 0..2 {
            assert!(simple_preview(&s,i));
            for anchor in [20,1050]{
                let f=top_image(&s,i,1080,640,120,Some(anchor)).unwrap();
                assert!(f.0>=12&&f.2<=1068&&f.1==222&&f.3<=640&&f.3-f.1>=240);
            }
            for edge in [0,1]{
                p.edge=edge;
                let f=flyout(&s,i,808,340,&p,120);
                assert!(f.1>=0&&f.3<=340&&f.3-f.1>=240);
                assert!(if edge==0{f.0>=282}else{f.2<=526});
            }
        }
    }
    #[test]
    fn inline_expand_geometry(){
        use crate::model::{Card,Part};
        let imgs=Card::new((0..4).map(|i|Part::Png(vec![i])).collect());
        assert!(expandable(&imgs));
        assert_eq!(expand_extra(&imgs,0),2*86+10);
        let files=Card::new((0..9).map(|i|Part::File(format!("C:\\f{i}.txt"))).collect());
        assert_eq!(expand_extra(&files,0),6*44+10);
        let single=Card::new(vec![Part::Text("hi".into())]);
        assert!(!expandable(&single));
        assert_eq!(expand_extra(&single,24),8*40+10);
    }
    #[test]
    fn catalog_has_sections_zwj_flags_and_skin_entries(){
        assert_eq!(EMOJI.len(),9);
        assert_eq!(EMOJI[0].0,"recents");
        let all:Vec<_>=EMOJI.iter().skip(1).flat_map(|(_,items)|items.iter()).collect();
        assert!(all.len()>1900,"catalog too small: {}",all.len());
        assert!(all.iter().any(|(g,_,_)|g.contains('\u{200d}')),"ZWJ sequence present");
        assert!(all.iter().any(|(g,_,_)|*g=="🇵🇸"),"flag present");
        assert!(all.iter().filter(|(_,_,skin)|*skin).count()>=300);
        assert!(all.iter().filter(|(g,_,_)|g.chars().next().is_some_and(|c|matches!(c as u32,0x1f1e6..=0x1f1ff))).count()>=259,"flags present");
    }
    #[test]
    fn skin_tone_applies_and_strips_variation_selector(){
        assert_eq!(apply_skin("👍",0),"👍");
        assert_eq!(apply_skin("👍",3),"👍🏽");
        assert_eq!(apply_skin("✌️",5),"✌🏿");
        assert_eq!(apply_skin("👩‍💻",1),"👩🏻‍💻");
        assert_eq!(apply_skin("😀",9),"😀");
    }
    #[test]
    fn symbol_text_presentation(){assert!(text_symbol("♈"));assert!(text_symbol("♻️"));assert!(!text_symbol("😀"));assert!(!text_symbol("🇵🇸"))} #[test] fn search_and_recents(){
        assert!(emoji_search("fire",0).iter().any(|g|g=="🔥"));
        assert!(emoji_search("نار",0).iter().any(|g|g=="🔥"));
        assert!(emoji_search("palestine",0).iter().any(|g|g=="🇵🇸"));
        assert!(emoji_search("قطر",0).iter().any(|g|g=="🇶🇦"));
        assert!(emoji_search("octopus",0).iter().any(|g|g=="🐙"));
        assert!(emoji_search("handshake",3).iter().any(|g|g=="🤝🏽"));
        assert!(emoji_search("فلافل",0).iter().any(|g|g=="🧆"));
        assert!(emoji_search("thumbs",2).iter().any(|g|g=="👍🏼"));
        assert!(emoji_search("  ",0).is_empty());
        assert!(emoji_search("red heart",0).iter().any(|g|g=="❤️"));
        assert!(!emoji_search("red banana",0).iter().any(|g|g=="❤️"));
        assert!(emoji_search("امراه",0).iter().any(|g|g=="👩"));
        assert!(emoji_search("england",0).iter().any(|g|g.starts_with('🏴')));
        assert!(emoji_search("fingerprint",0).iter().any(|g|g=="🫆"));
        assert!(emoji_search("levitating",3).iter().any(|g|g=="🕴🏽"));
        assert_eq!(emoji_search("sleep",0).iter().filter(|g|*g=="😴").count(),1);
        let mut r=Vec::new();
        for g in ["😀","🔥","😀"]{push_recent(&mut r,g)}
        assert_eq!(r,vec!["😀".to_string(),"🔥".to_string()]);
        for i in 0..90{push_recent(&mut r,&format!("x{i}"))}
        assert_eq!(r.len(),77);
    }
    #[test]
    fn emoji_visible_range_and_tour_choices(){
        assert_eq!(emoji_rows(900,15,460,92,46),150..195);
        assert_eq!(emoji_visible_range(1906,7,0,273),0..63);
        assert_eq!(emoji_visible_range(1906,7,3600,273),700..763);
        assert_eq!(emoji_visible_range(10,7,99999,273),10..10);
        let rects=tour_choice_rects(380,292);
        assert_eq!(rects[0].1,Pick("position.edgePlacementTitle",0));
        assert_eq!(rects[1].1,Pick("position.edgePlacementTitle",1));
        assert_eq!(rects[2].1,Pick("position.edgePlacementTitle",2));
        assert_eq!(rects[3].1,Setting("behaviour.soundEffectsTitle"));
        assert_eq!(rects[4].1,Setting("launch"));
        for (r,_) in rects{assert!(r.0>=14&&r.2<=366&&r.3>r.1,"inside panel {r:?}");}
    }
    #[test]
    fn glass_menu_geometry_focus_and_scroll(){
        let rows=vec![MenuRow::new(1,"a".into(),"copy"),MenuRow::sep(),MenuRow::new(2,"b".into(),"x")];
        let mut m=GlassMenu{rows,x:900,y:900,t:0.,v:0.,closing:false,scroll:0,focus:0};
        let r=m.rect(316,640);
        assert_eq!(r.2-r.0,272); // wide enough for Arabic labels whole
        assert!(r.0>=8&&r.2<=308&&r.1>=8&&r.3<=632,"clamped {r:?}");
        m.move_focus(1,640);assert_eq!(m.focus,2,"separator skipped");
        m.move_focus(1,640);assert_eq!(m.focus,0,"wraps");
        m.move_focus(-1,640);assert_eq!(m.focus,2,"wraps back");
        // Long menu caps at panel height and scrolls to focus.
        let rows=(1..=31).map(|i|MenuRow::new(i,format!("lang {i}"),"")).collect();
        let mut m=GlassMenu{rows,x:10,y:10,t:0.,v:0.,closing:false,scroll:0,focus:0};
        assert_eq!(m.rect(316,420).3-m.rect(316,420).1,404);
        assert!(m.max_scroll(420)>0);
        for _ in 0..30{m.move_focus(1,420);}
        assert_eq!(m.focus,30);
        assert!(m.scroll>0&&m.scroll<=m.max_scroll(420));
    }
    #[test]
    fn top_settings_layout_matches_upstream_columns(){
        for tab in 0..3{
            let (groups,total)=top_settings_layout(tab,100);
            assert!(total>600,"tab {tab} track {total}");
            for g in &groups{
                assert_eq!(g.width,28+g.cols.iter().map(|c|c.width).sum::<i32>());
                for c in &g.cols{
                    assert!((208..=360).contains(&c.width),"col {} {:?}",c.width,c.keys);
                    assert!(c.keys.len()<=2);
                    if c.keys.len()==2{assert!(!top_is_wide(c.keys[0])&&!top_is_wide(c.keys[1]));}
                    if top_is_wide(c.keys[0]){assert_eq!(c.keys.len(),1);}
                }
            }
            // Every setting key appears exactly once.
            let mut seen:Vec<&str>=groups.iter().flat_map(|g|g.cols.iter().flat_map(|c|c.keys.iter().copied())).collect();
            seen.sort();let mut want:Vec<&str>=crate::prefs::SECTIONS[tab].to_vec();want.sort();
            assert_eq!(seen,want,"tab {tab}");
        }
        // The size controls stay anchored. Other groups adapt to larger text.
        let (small,_)=top_settings_layout(2,85);
        let (big,_)=top_settings_layout(2,125);
        assert_eq!(big[0].width,small[0].width);
        assert!(big.iter().zip(&small).skip(1).any(|(b,s)|b.width>s.width));
        assert!(big.iter().flat_map(|g|&g.cols).all(|c|c.width<=360));
        // Slider span agrees with the painted column content.
        let (x,width)=top_slider_span(2,100,"groups.textSize",1080,false).unwrap();
        assert!(x>=18&&width>=200,"span {x} {width}");
        assert_eq!(top_slider_span(2,100,"groups.textSize",1080,true).unwrap().0,1080-x-width);
        // Each cell stays inside its scrolling group, any tab/scale.
        for tab in 0..3{for scale in [80,100,125]{
            let (groups,total)=top_settings_cells(tab,scale,1080);
            assert!(total>300);
            for (_,card,cells) in &groups{
                assert!(card.0>=0&&card.2<=total&&card.3<210);
                for c in cells{assert!(c.rect.0>=card.0&&c.rect.2<=card.2,"tab {tab} scale {scale} {:?}",c.keys);}
            }
        }}
    }

    #[test]
    fn preview_image_fit_caps_and_aspect(){
        // Full-screen screenshot: capped, aspect kept.
        let (w,h)=fit_preview_image(1920,1080,370,340,96);
        assert!(w<=370&&h<=340,"{w}x{h}");
        assert!((w as f64/h as f64-1920./1080.).abs()<0.02);
        // Small icon: never blown up past 2x.
        let (w,h)=fit_preview_image(32,32,370,340,96);
        assert_eq!((w,h),(64,64));
        // Tall phone screenshot: full width, scrolls (h>max_h).
        let (w,h)=fit_preview_image(390,2400,370,340,96);
        assert_eq!(w,370);assert!(h>340,"{w}x{h}");
        // Portrait photo fits whole.
        let (w,h)=fit_preview_image(800,1200,370,340,96);
        assert!(w<=370&&h<=340,"{w}x{h}");
    }
    #[test]
    fn menu_entrance_and_tour_loop_tick(){
        let mut u=Ui{width:316,height:640,..Default::default()};
        u.menu=Some(GlassMenu{rows:vec![MenuRow::new(1,"a".into(),"copy")],x:10,y:10,t:0.,v:0.,closing:false,scroll:0,focus:0});
        for _ in 0..30{if !u.tick(1./60.){break}}
        assert_eq!(u.menu.as_ref().unwrap().t,1.);
        u.menu=None;u.view=View::Tour(0);
        let before=u.tour_phase;
        assert!(u.tick(0.5),"tour keeps animating");
        assert!(u.tour_phase>before);
        u.snap_anims();assert_eq!(u.tour_phase,0.45);
    }
    #[test]
    fn tour_autoplay_timing_pause_and_due(){
        // Upstream readingMs: 1s + 25/char title + 45/char body,
        // dense scripts weigh triple.
        assert_eq!(reading_ms("",""),1000.);
        assert_eq!(reading_ms("abcd",""),1100.);
        assert_eq!(reading_ms("\u{6b22}\u{8fce}",""),1150.);
        // Step = demo + rest clamped to 2.4-6s (upstream autoplay).
        assert_eq!(tour_step_ms(0,"",""),4100.+2400.);
        assert_eq!(tour_step_ms(3,"",""),3750.+2400.);
        let long="x".repeat(400);
        assert_eq!(tour_step_ms(0,"",&long),4100.+6000.);
        let mut u=Ui{width:380,height:480,..Default::default()};
        u.go(View::Tour(0));
        u.tour_total=2.;
        for _ in 0..60{u.tick(1./60.);}
        assert!(u.tour_elapsed>0.9&&u.tour_elapsed<1.1,"counts while playing {}",u.tour_elapsed);
        assert!(!u.tour_due());
        // Pause freezes the countdown where it is; resume carries on.
        u.tour_playing=false;
        let held=u.tour_elapsed;
        for _ in 0..120{u.tick(1./60.);}
        assert_eq!(u.tour_elapsed,held);
        assert!(!u.tour_due());
        u.tour_playing=true;
        for _ in 0..90{u.tick(1./60.);}
        assert!(u.tour_due(),"due after the rest");
        assert_eq!(u.tour_frac(),1.);
        // A fresh step restarts the countdown; the last never dues.
        u.go(View::Tour(1));
        assert_eq!(u.tour_elapsed,0.);
        assert!(!u.tour_due());
        u.go(View::Tour(7));
        u.tour_total=0.1;u.tour_elapsed=0.1;
        assert!(!u.tour_due());
        assert_eq!(u.tour_frac(),1.);
    }
    #[test]
    fn human_sizes(){
        assert_eq!(human_size(0),"0 B");
        assert_eq!(human_size(512),"512 B");
        assert_eq!(human_size(1024),"1 KB");
        assert_eq!(human_size(1536),"1.5 KB");
        assert_eq!(human_size(5*1024*1024),"5 MB");
        assert_eq!(human_size(3*1024*1024*1024),"3 GB");
    }
    #[test]
    fn liquid_press_settles_without_moving_hit_target(){
        // Buttons use the same physical spring at any frame rate.
        let bounds=R(20,20,92,54);
        let mut u=Ui{hits:vec![(bounds,Settings)],pressed:Some(Settings),..Default::default()};
        u.press_start(P(35,36));
        for _ in 0..10{u.tick(1./60.);}
        let active=u.press_bounds(Settings,bounds);
        assert!(active.0<bounds.0&&active.3>bounds.3);
        assert_eq!(u.hit(P(bounds.0-1,33)),Idle);
        u.pressed=None;
        u.tick(1./60.);
        assert_ne!(u.press_bounds(Settings,bounds),bounds);
        for _ in 0..90{u.tick(1./60.);}
        assert_eq!(u.press_bounds(Settings,bounds),bounds);
        assert!(u.contact.is_none()&&!u.anim_active());
    }
    #[test]
    fn fractional_arabic_line_spacing_stays_aligned(){
        let mut u=Ui{read_pitch:21.6,..Default::default()};
        for (y,expected) in [(0.,0),(72.,65),(100.,108),(2160.,2160)]{
            u.read_y=y;assert_eq!(u.read_offset(),expected);
        }
    }
    #[test]
    fn micro_animations_settle_and_report_dirty(){
        let mut u=Ui{width:316,height:420,..Default::default()};
        u.filter_target=3.;u.view_t=0.;u.toast="hi".into();
        let mut active=true;
        for _ in 0..240{active=u.tick(1./60.);if !active{break}}
        assert!(!active);
        assert_eq!(u.filter_x,3.);
        assert_eq!(u.view_t,1.);
        assert_eq!(u.toast_t,1.);
        // Elastic rebound overshoots past 1, then settles exactly.
        u.rebound();let mut peak=0f64;
        for _ in 0..240{peak=peak.max(u.open_t);if !u.tick(1./60.){break}}
        assert!(peak>1.002,"peak {peak}");
        assert_eq!(u.open_t,1.);
        u.toast_out=true;
        for _ in 0..240{if !u.tick(1./60.){break}}
        assert!(u.toast.is_empty());
        assert!(u.dirty.is_some());
        // WakeSlider: head springs to the value, wake lifts bars
        // behind the head more than ahead, then settles flat.
        assert_eq!(blob_stretch(0.),0);
        assert!(blob_stretch(5.)>blob_stretch(1.));
        assert_eq!(blob_stretch(100.),12);
        assert_eq!(wake_amp(0.),0.);
        assert_eq!(wake_amp(320.),1.);
        assert!(wake_lift(-2.,1.,1.)>wake_lift(2.,1.,1.));
        assert_eq!(wake_lift(30.,1.,1.),0.);
        u.wake_to("groups.textSize",20.);
        u.wake_to("groups.textSize",90.);
        let mut peak_amp=0f64;
        for _ in 0..240{peak_amp=peak_amp.max(wake_amp(u.wake_vel));if !u.tick(1./60.){break}}
        assert!(peak_amp>0.3,"wake amp {peak_amp}");
        assert!((u.wake_head-90.).abs()<0.05);
        assert!(!u.wake_active());
        // Deletion burst spawns, moves and fully settles.
        u.burst(R(10,10,300,110));assert_eq!(u.particles.len(),26);
        for _ in 0..120{if !u.tick(1./60.){break}}
        assert!(u.particles.is_empty());
    }
    #[test]
    fn back_offer_window_hold_and_anchor(){
        assert!(!reopen_at_top(59_999,false));
        assert!(reopen_at_top(60_000,false));
        assert!(reopen_at_top(0,true));
        // Anchor lands on the same card after new copies shift it.
        assert_eq!(back_target(&[(9,0),(7,320),(5,640)],(7,40),0,900),360);
        assert_eq!(back_target(&[(9,0)],(7,40),555,900),555);
        assert_eq!(back_target(&[(7,320)],(7,40),0,200),200);
        let mut u=Ui{width:316,height:640,..Default::default()};
        u.back=Some((7,40));u.back_left=6.;
        assert!(u.anim_active());
        for _ in 0..120{u.tick(1./60.);}
        assert!(u.back.is_some()&&u.back_left<4.1&&u.back_left>3.9,"counts down {}",u.back_left);
        // Held while the pointer is on the button.
        u.hover=Action::Top;let held=u.back_left;
        for _ in 0..120{u.tick(1./60.);}
        assert_eq!(u.back_left,held);
        u.hover=Action::Idle;
        for _ in 0..400{if !u.tick(1./60.){break}}
        assert!(u.back.is_none()&&u.back_left==0.,"expires");
    }
    #[test]
    fn flip_slide_arms_settles_and_ignores_scroll() {
        let mut u=Ui{width:316,height:640,..Default::default()};
        // First layout records silently; unarmed relayout (scroll)
        // never slides.
        assert_eq!(u.flip_layout(&[(1,0),(2,104),(3,208)]),vec![0,0,0]);
        assert_eq!(u.flip_layout(&[(1,0),(2,104),(3,208)]),vec![0,0,0]);
        // Delete card 1 while armed: survivors start one slot low.
        u.arm_flip();
        assert_eq!(u.flip_layout(&[(2,0),(3,104)]),vec![104,104]);
        assert!(u.anim_active());
        let mut active=true;
        for _ in 0..240{active=u.tick(1./60.);if !active{break}}
        assert!(!active);
        assert_eq!(u.flip_layout(&[(2,0),(3,104)]),vec![0,0]);
        // Pin reorder: card 3 jumps to top, others slide down.
        u.arm_flip();
        assert_eq!(u.flip_layout(&[(3,0),(2,104)]),vec![104,-104]);
        u.snap_anims();
        assert!(u.flip_off.is_empty());
        assert_eq!(u.flip_layout(&[(3,0),(2,104)]),vec![0,0]);
        // New card appearing armed does not slide; existing does.
        u.arm_flip();
        assert_eq!(u.flip_layout(&[(9,0),(3,104),(2,208)]),vec![0,-104,-104]);
        // Rebound (reopen) forgets positions: no stale slide.
        u.rebound();
        u.arm_flip();
        assert_eq!(u.flip_layout(&[(3,0),(2,104)]),vec![0,0]);
    }

}


fn text_height(text:&str,width:i32,scale:i32,size:i32,limit:i32)->i32{
    let cols=(width*180/(size*scale.max(1))).max(1);
    let mut rows=1;
    let mut col=0;
    for c in text.chars().take(1024){
        if c=='\n'{rows+=1;col=0}
        else{if col>=cols{rows+=1;col=0}col+=1}
        if rows>=limit{break}
    }
    rows*(size+6)*scale/100
}
fn file_art(kind:&str)->&'static [u8]{match kind{
                        "archive"=>include_bytes!("../assets/edge/archive.png"),
                        "audio"=>include_bytes!("../assets/edge/audio.png"),
                        "code"=>include_bytes!("../assets/edge/code.png"),
                        "excel"=>include_bytes!("../assets/edge/excel.png"),
                        "executable"=>include_bytes!("../assets/edge/executable.png"),
                        "folder"=>include_bytes!("../assets/edge/folder.png"),
                        "image"=>include_bytes!("../assets/edge/image.png"),
                        "pdf"=>include_bytes!("../assets/edge/pdf.png"),
                        "powerpoint"=>include_bytes!("../assets/edge/powerpoint.png"),
                        "text"=>include_bytes!("../assets/edge/text.png"),
                        "video"=>include_bytes!("../assets/edge/video.png"),
                        "word"=>include_bytes!("../assets/edge/word.png"),
                        _=>include_bytes!("../assets/edge/file.png")
                    }}
fn simple_preview(s:&Shelf,i:usize)->bool{
    s.selected.is_empty() && s.cards.get(i).is_some_and(|c|c.content_parts()==1 &&
        match c.parts.first(){
            Some(Part::Png(_)|Part::File(_))=>true,
            Some(Part::Text(t))=>c.kind()==5 || c.kind()==1 && crate::rich::detect_code(t).is_none(),
            _=>false,
        })
}
pub fn top_image(s:&Shelf,i:usize,w:i32,h:i32,dpi:i32,anchor:Option<i32>)->Option<R>{
    if !simple_preview(s,i)||w<100||h<300{return None}
    let max_w=(w-24).min(760);
    let max_h=(h-222).min(460);
    let (dw,dh)=match s.cards[i].parts.first()?{
        Part::Png(data)=>fit_preview_image(dim(data,16) as i32,dim(data,20) as i32,max_w-40,max_h-78,dpi),
        Part::File(_)=>(400,200),
        Part::Text(_) if s.cards[i].kind()==5=>(400,222),
        _=>return None,
    };
    let width=(dw+40).max(440).min(max_w);
    let x=(anchor.unwrap_or(w/2)-width/2).clamp(12,w-12-width);
    Some(R(x,222,x+width,222+(dh+78).min(max_h)))
}
pub fn flyout(s:&Shelf,i:usize,w:i32,h:i32,p:&Prefs,dpi:i32)->R{
    if p.edge!=2 && simple_preview(s,i){
        if let Part::Png(data)=&s.cards[i].parts[0]{
            let (dw,dh)=fit_preview_image(dim(data,16) as i32,dim(data,20) as i32,w-322,h-102,dpi);
            let width=(dw+40).max(440).min(w-282);
            let height=(dh+78).min(h-24);
            let x=if p.edge==1{w-282-width}else{282};
            let y=(h-height)/2;
            return R(x,y,x+width,y+height)
        }
    }
    let height=if simple_preview(s,i){
        match &s.cards[i].parts[0]{
            Part::Text(_) if s.cards[i].kind()==5=>300,
            Part::Text(t)=>(text_height(t,w-314,p.scale as i32,16,30)+92).max(135),
            Part::File(_)=>278,
            _=>w-282+48,
        }.min(h)
    }else{h};
    let width=if simple_preview(s,i)&&matches!(s.cards[i].kind(),4|5){440.min(w-282)}else{w-282};
    let x=if p.edge==1{w-282-width}else{282};let y=(h-height)/2;
    R(x,y,x+width,y+height)
}

// Keep the edit HWND, pointer targets and painted toolbar on one grid.
fn search_span(width:i32)->i32 {
    if width>=640 {width-(width*43/100).clamp(290,420)+70} else {width}
}
pub fn card_height(c:&Card,p:&Prefs,w:i32)->i32{
    let meta=if c.note.is_empty()&&c.name.is_empty()&&c.tags.is_empty(){0}else{22};
    let scale=p.scale as i32;
    let body=if p.compact{(44+30*scale/100).max(74)}
        else if c.kind()==3{(w-24).max(120)}
        else if c.kind()==4{108*scale/100}
        else if c.kind()==1{(text_height(&c.preview,w-76,scale,14,4)+56).max(86*scale/100)}
        else{96*scale/100};
    body+meta
}

#[test]
fn exact_motion_retargets_consistently_across_refresh_rates(){
    let run=|hz:i32|{
        let (mut x,mut v)=(0.,0.);
        for _ in 0..hz/10{spring_step(&mut x,&mut v,1.,300.,16.,0.5,1./hz as f64);}
        let first=x;
        for _ in 0..hz/10{spring_step(&mut x,&mut v,0.,300.,16.,0.5,1./hz as f64);}
        (first,x)
    };
    let slow=run(30);
    for hz in [60,120,240]{
        let fast=run(hz);
        assert!((slow.0-fast.0).abs()<0.001 && (slow.1-fast.1).abs()<0.001);
    }
}

#[test]
fn wheel_reading_consumes_only_the_hovered_card(){
    let mut u=Ui{hover:Action::Body(2),read_id:Some(2),read_limit:190,read_y:-16.,..Default::default()};
    assert!(!u.wheel_text(1,-120));
    assert!(u.wheel_text(2,-120));assert_eq!(u.read_y,72.);
    u.tick(0.05);assert_eq!(u.read_y,72.);
    assert!(u.wheel_text(2,-30));assert_eq!(u.read_y,90.);
    assert!(u.wheel_text(2,-240));assert_eq!(u.read_y,190.);
    assert!(!u.wheel_text(2,-120));
    assert!(u.wheel_text(2,120));assert_eq!(u.read_y,118.);
    u.reset_read();assert!(!u.read_manual);
}
