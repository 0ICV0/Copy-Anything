use crate::{native::*, win::*};
use std::sync::OnceLock;
#[link(name = "gdi32")]
extern "system" {
    fn GetTextFaceW(dc: H, n: i32, out: *mut u16) -> i32;
}
pub const FACES: [(&str, &str); 12] = [
    ("thmanyah sans", "ثمانية سانس"),
    ("Dubai", "دبي"),
    ("Noto Sans Arabic", "نوتو سانس"),
    ("Noto Kufi Arabic", "نوتو كوفي"),
    ("Noto Naskh Arabic", "نوتو نسخ"),
    ("Cairo", "القاهرة"),
    ("Tajawal", "تجوّل"),
    ("Almarai", "المراعي"),
    ("Alexandria", "الإسكندرية"),
    ("Segoe UI", "Segoe UI"),
    ("thmanyah serif text", "ثمانية نص"),
    ("thmanyah serif display", "ثمانية عرض"),
];
/// Map a requested CSS-style weight onto the weights Thmanyah actually ships,
/// so every size/role lands on a real face instead of a synthesized one:
/// Light 300, Regular 400, Medium 500, Bold 700, Black 900.
pub fn weight(requested: i32) -> i32 {
    match requested {
        ..=300 => 300,
        301..=450 => 400,
        451..=550 => 500,
        551..=800 => 700,
        _ => 900,
    }
}
pub fn available() -> &'static Vec<usize> {
    static LIST: OnceLock<Vec<usize>> = OnceLock::new();
    LIST.get_or_init(|| unsafe {
        let dc = CreateCompatibleDC(0);
        let mut list = vec![];
        for (i, (face, _)) in FACES.iter().enumerate() {
            let f = font(18, 400, face);
            let old = SelectObject(dc, f);
            let mut buf = [0u16; 64];
            GetTextFaceW(dc, 64, buf.as_mut_ptr());
            let actual = String::from_utf16_lossy(&buf);
            if actual.trim_end_matches('\0').eq_ignore_ascii_case(face) || i == 9 {
                list.push(i)
            }
            SelectObject(dc, old);
            DeleteObject(f);
        }
        DeleteDC(dc);
        list.sort_by_key(|&i| match i {
            0 => 0,
            10 => 1,
            11 => 2,
            _ => i + 2,
        });
        list
    })
}
pub fn chosen(i: usize) -> usize {
    if available().contains(&i) {
        i
    } else {
        available()[0]
    }
}
pub fn face(i: usize) -> &'static str {
    FACES[chosen(i)].0
}
pub fn name(i: usize, ar: bool) -> &'static str {
    let f = FACES[chosen(i)];
    if ar {
        f.1
    } else {
        f.0
    }
}
#[cfg(test)]
mod tests {
    use super::weight;
    #[test]
    fn system_font_fallback(){assert!(super::available().contains(&9));assert!(super::available().contains(&super::chosen(usize::MAX)));}
    #[test]
    fn weights_land_on_real_thmanyah_faces() {
        assert_eq!(weight(300), 300);
        assert_eq!(weight(400), 400);
        assert_eq!(weight(500), 500);
        assert_eq!(weight(600), 700);
        assert_eq!(weight(700), 700);
        assert_eq!(weight(900), 900);
    }
}
