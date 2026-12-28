//! Ordered selection and history operations shared by mouse, menu and hotkey actions.
use crate::model::*;
use std::cell::{Cell, RefCell};

/// Folded search text for one card: (source fingerprint, haystack, packed).
/// Rebuilt only when the shelf generation moves or a fingerprint disagrees,
/// so painting/searching never re-folds every card (or re-strips HTML).
#[derive(Default)]
pub(crate) struct SearchCache {
    gen: u64,
    entries: Vec<(u64, String, String)>,
}

#[derive(Default)]
pub struct Shelf {
    pub cards: Vec<Card>,
    pub selected: Vec<usize>,
    pub query: String,
    pub filter: usize,
    pub collapsed: bool,
    /// Bumped by `touch()` on every card mutation; the search cache is
    /// valid only for the generation it was built at.
    pub(crate) gen: Cell<u64>,
    pub(crate) cache: RefCell<SearchCache>,
}

fn pack(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect()
}
fn searchable(s: &str) -> String {
    fold(s).chars().filter(|c| !matches!(c, '\u{300}'..='\u{36f}')).map(|c| match c {
        'é'|'è'|'ë'|'ê'=>'e', 'ä'|'á'|'à'|'â'|'ã'|'å'=>'a', 'î'|'í'|'ï'|'ì'=>'i',
        'ô'|'ö'|'ó'|'ò'|'õ'=>'o','ü'|'ú'|'ù'|'û'=>'u','ç'=>'c','ñ'=>'n',_=>c,
    }).collect()
}
fn fingerprint(c: &Card) -> u64 {
    // FNV-1a over exactly the strings the haystack is folded from, so a
    // mutation that forgot `touch()` still invalidates its own entry.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes { h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3); }
        h = (h ^ 0xff).wrapping_mul(0x100_0000_01b3);
    };
    mix(c.note.as_bytes());
    mix(c.name.as_bytes());
    for t in &c.tags { mix(t.as_bytes()); }
    for p in &c.parts {
        match p {
            Part::Text(s) => { mix(b"T"); mix(s.as_bytes()); }
            Part::File(s) => { mix(b"F"); mix(s.as_bytes()); }
            Part::Html(s) => { mix(b"H"); mix(s.as_bytes()); }
            Part::Png(_) => mix(b"P"),
            Part::PngRef(n) => { mix(b"R"); mix(n.as_bytes()); }
        }
    }
    h
}
fn haystack(c: &Card) -> String {
    let mut hay = searchable(&c.note); hay.push(' '); hay.push_str(&searchable(&c.name));
    for t in &c.tags { hay.push(' '); hay.push_str(&searchable(t)); }
    for p in &c.parts {
        hay.push(' ');
        if let Part::Text(s)|Part::File(s)=p {hay.push_str(&searchable(s))}
        if let Part::Html(s)=p {hay.push_str(&searchable(&crate::rich::html_to_text(s)))}
    }
    hay
}
impl Shelf {
    /// Mark the cards changed: the next search rebuilds its folded text.
    pub fn touch(&self) { self.gen.set(self.gen.get().wrapping_add(1)); }
    pub fn visible(&self) -> Vec<usize> {
        let q = searchable(&self.query);
        let mut ids = vec![];
        if q.is_empty() {
            for (i,c) in self.cards.iter().enumerate() {
                if self.filter != 0 && c.kind()!=self.filter || c.pin && self.collapsed { continue }
                ids.push(i)
            }
        } else {
            let words: Vec<(&str,String)> = q.split_whitespace().map(|w| (w, pack(w))).collect();
            let mut cache = self.cache.borrow_mut();
            if cache.gen != self.gen.get() || cache.entries.len() != self.cards.len() {
                cache.entries = self.cards.iter().map(|c| {
                    let hay = haystack(c);
                    let packed = pack(&hay);
                    (fingerprint(c), hay, packed)
                }).collect();
                cache.gen = self.gen.get();
            }
            for (i,c) in self.cards.iter().enumerate() {
                if self.filter != 0 && c.kind()!=self.filter { continue }
                let fp = fingerprint(c);
                if cache.entries[i].0 != fp {
                    let hay = haystack(c);
                    let packed = pack(&hay);
                    cache.entries[i] = (fp, hay, packed);
                    self.touch();
                    cache.gen = self.gen.get();
                }
                let (_, hay, packed) = &cache.entries[i];
                if words.iter().all(|(word,w)| hay.contains(word) || !w.is_empty() && packed.contains(w.as_str())) {
                    ids.push(i)
                }
            }
        }
        ids.sort_by_key(|&i| !self.cards[i].pin);
        ids
    }
    pub fn toggle(&mut self, i:usize)->bool {
        if let Some(pos)=self.selected.iter().position(|&n| n==i) {
            self.selected.remove(pos);
        } else {
            let Some(c)=self.cards.get(i) else {return false};
            if !matches!(c.kind(),3|4) || c.parts.len()+self.selected.iter().map(|&n|self.cards[n].parts.len()).sum::<usize>()>10 {return false}
            self.selected.push(i);
        }
        true
    }
    pub fn payload(&self,i:usize)->Option<Card>{
        if self.selected.contains(&i) && self.selected.len()>1 {merge(&self.cards,&self.selected)}
        else {self.cards.get(i).cloned()}
    }
    pub fn stack(&mut self)->bool {
        if self.selected.len()<2 {return false}
        let Some(card)=merge(&self.cards,&self.selected) else {return false};
        let mut ids=self.selected.clone();
        ids.sort_unstable();
        ids.dedup();
        if ids.len()!=self.selected.len(){return false}
        for i in ids.into_iter().rev(){self.cards.remove(i);}
        self.cards.insert(0,card);
        self.selected.clear();
        self.touch();
        true
    }
    pub fn extract(&mut self,i:usize,part:Option<usize>) {
        let Some(c)=self.cards.get_mut(i) else {return};
        if c.parts.len()<2 {return}
        if let Some(j)=part {
            if j>=c.parts.len(){return}
            let p=c.parts.remove(j);
            c.refresh_title();
            self.cards.insert(i,Card::new(vec![p]));
        } else {
            let mut c=self.cards.remove(i);
            let parts=std::mem::take(&mut c.parts);
            self.cards.splice(i..i,parts.into_iter().map(|p|{
                let mut card=Card{parts:vec![p],..c.clone()};
                card.refresh_title();
                card
            }));
        }
        self.selected.clear();
        self.touch();
    }
    pub fn insert(&mut self, c:Card, limit:usize) {
        // Track selected cards through deduplication and capacity eviction without copying PNGs.
        let mut keys=Vec::new();
        for &i in &self.selected {
            if let Some(a)=self.cards.get(i) {keys.push((a.parts.as_ptr(),a.parts.len()))}
        }
        add(&mut self.cards,c,limit);
        self.selected=keys.into_iter().filter_map(|key|
            self.cards.iter().position(|a| (a.parts.as_ptr(),a.parts.len())==key)).collect();
        self.touch();
    }
    pub fn prune(&mut self, hours: u64, recent:bool, time:u64) {
        // hours == 0 means "no expiry window": never wipe the shelf.
        // Callers that really mean "clear everything unkept" do so explicitly.
        if hours==0 {return}
        let window=hours.saturating_mul(3600);
        self.cards.retain(|c| c.keep() || (time.saturating_sub(c.at)<window)!=recent);
        self.selected.clear();
        self.touch();
    }
}
pub fn clean_link(s:&str)->String{
    let (base,fragment)=s.split_once('#').map_or((s,String::new()),|(b,f)|(b,format!("#{f}")));
    let Some((path,query))=base.split_once('?') else {return s.into()};
    let mut out=path.to_owned();
    for part in query.split('&') {
        let k=part.split('=').next().unwrap_or("").to_ascii_lowercase();
        if k.starts_with("utm_") || matches!(k.as_str(),"fbclid"|"gclid"|"msclkid"|"mc_cid"|"mc_eid"|"igshid"|"dclid"){continue}
        out.push(if out.len()==path.len(){'?'}else{'&'});
        out.push_str(part)
    }
    out+&fragment
}

pub fn colors(s:&str)->Option<[String;3]> {
    let h=s.strip_prefix('#')?;
    if !h.bytes().all(|b|b.is_ascii_hexdigit()) || !matches!(h.len(),3|6|8){return None}
    let h=if h.len()==3{h.chars().flat_map(|c|[c,c]).collect::<String>()}else{h.to_string()};
    let n=u32::from_str_radix(&h[..6],16).ok()?;
    let (r,g,b)=(n>>16,n>>8&255,n&255);
    let (x,y,z)=(r as f32/255.,g as f32/255.,b as f32/255.);
    let high=x.max(y).max(z);let low=x.min(y).min(z);let l=(high+low)/2.;let d=high-low;
    let hue=if d==0.{0.}else if high==x{((y-z)/d).rem_euclid(6.)}else if high==y{(z-x)/d+2.}else{(x-y)/d+4.};
    let sat=if d==0.{0.}else{d/(1.-(2.*l-1.).abs())};
    Some([format!("#{}",h.to_ascii_uppercase()),format!("rgb({r}, {g}, {b})"),
        format!("hsl({:.0}, {:.0}%, {:.0}%)",hue*60.,sat*100.,l*100.)])
}

#[cfg(test)]
mod tests {
    use super::*;
    fn image(i:u8)->Card{Card::new(vec![Part::Png(vec![i])])}
    #[test]
    fn ordered_selection_survives_new_copy_and_split(){
        let mut s=Shelf::default();
        for i in 0..4{s.insert(image(i),250)}
        for i in [3,1,2,0]{assert!(s.toggle(i))}
        s.insert(image(9),250);
        let want=vec![0,2,1,3].into_iter().map(|i|Part::Png(vec![i])).collect::<Vec<_>>();
        assert_eq!(s.payload(2).unwrap().parts,want);
        assert!(s.stack());
        assert_eq!(s.cards[0].parts,want);
        s.extract(0,None);
        assert_eq!(s.cards.len(),5);
        assert_eq!(s.cards[2].parts,image(1).parts)
    }
    #[test]
    fn full_stack_is_atomic(){
        let mut s=Shelf::default();
        for i in 0..11{s.insert(image(i),250)}
        for i in 0..10{assert!(s.toggle(i))}
        assert!(!s.toggle(10));
        s.selected.push(10);
        let before=s.cards.clone();
        assert!(!s.stack());
        assert_eq!(s.cards,before);
    }
    #[test]
    fn mixed_query_and_cleanup(){
        let mut s=Shelf::default();
        let mut c=Card::new(vec![Part::Text("Wi-Fi Résumé".into())]);
        c.note="إِمتحان".into();
        s.insert(c,250);
        s.query="resume امتحان wifi".into();
        assert_eq!(s.visible(),[0]);
        s.insert(image(2),250);
        s.prune(1,true,now());
        assert_eq!(s.cards.len(),1);
        assert!(s.cards[0].keep())
    }
    #[test]
    fn arabic_fold_and_digit_search(){
        let mut s=Shelf::default();
        let mut c=Card::new(vec![Part::Text("امرأة على الشاطئ ٢٠٢٦".into())]);
        c.note="قهوة".into();
        s.insert(c,250);
        s.query="امراه شاطئ 2026".into();
        assert_eq!(s.visible(),[0]);
        s.query="قهوه غائب".into();
        assert!(s.visible().is_empty());
    }
    #[test]
    fn search_cache_invalidates_on_edit_and_untouched_mutation(){
        let mut s=Shelf::default();
        s.insert(Card::new(vec![Part::Text("alpha".into())]),250);
        s.query="alpha".into();
        assert_eq!(s.visible(),[0]);
        // Repeat search hits the cache and stays correct.
        assert_eq!(s.visible(),[0]);
        // External mutation without touch(): fingerprint must catch it.
        s.cards[0].note="beta".into();
        s.query="beta".into();
        assert_eq!(s.visible(),[0]);
        s.query="gamma".into();
        assert!(s.visible().is_empty());
        // Explicit touch after a parts swap rebuilds too.
        s.cards[0].parts=vec![Part::Text("gamma ray".into())];
        s.touch();
        assert_eq!(s.visible(),[0]);
    }
    #[test]
    fn prune_zero_hours_is_a_no_op_and_huge_hours_do_not_overflow(){
        let mut s=Shelf::default();
        s.insert(image(1),250);
        s.prune(0,false,now());
        assert_eq!(s.cards.len(),1);
        s.prune(0,true,now());
        assert_eq!(s.cards.len(),1);
        // Saturating window: nothing is older than ~forever, recent=false keeps it.
        s.prune(u64::MAX,false,now());
        assert_eq!(s.cards.len(),1);
    }
    #[test]
    fn link_and_colour(){
        assert_eq!(clean_link("https://example.org/?utm_a=2&id=3#hi"),"https://example.org/?id=3#hi");
        assert_eq!(colors("#f00").unwrap()[2],"hsl(0, 100%, 50%)");
    }
}
