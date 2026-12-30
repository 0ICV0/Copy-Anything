//! Offline, synthetic checks. Never calls OpenClipboard or opens an installed user's history.
#![allow(dead_code)]
#[path = "../src/io.rs"]
mod io;
#[path = "../src/drop.rs"]
mod drop;
#[path = "../src/lang.rs"]
mod lang;
#[path = "../src/model.rs"]
mod model;
#[path = "../src/rich.rs"]
mod rich;
#[path = "../src/win.rs"]
mod win;
use model::*;
use std::{
    fs,
    io::ErrorKind,
    sync::atomic::{AtomicU64, Ordering},
};

struct Fixture(std::path::PathBuf);
impl Fixture {
    fn new() -> Self {
        // Parallel tests can observe the same Windows clock tick.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir();
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = root.join(format!("edr-verify-{}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                // A prior process with the same PID may have left a directory.
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("Cannot create test directory {}: {e}", path.display()),
            }
        }
    }
}

#[test]
fn parallel_fixtures_have_distinct_directories() {
    let workers: Vec<_> = (0..8).map(|_| std::thread::spawn(Fixture::new)).collect();
    let dirs: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
    let paths: std::collections::HashSet<_> = dirs.iter().map(|d| &d.0).collect();
    assert_eq!(paths.len(), dirs.len());
    assert!(dirs.iter().all(|d| d.0.is_dir()));
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}
#[test]
fn native_layout() {
    assert_eq!(std::mem::size_of::<win::Tray>(), 976);
    assert_eq!(std::mem::size_of::<win::Medium>(), 24);
    assert_eq!(std::mem::size_of::<win::Format>(), 32);
}
#[test]
fn encrypted_snapshot_survives_restart() {
    let dir = Fixture::new();
    let p = dir.0.join("history.dat");
    let message = "ملف تجريبي test@local 🔖";
    let mut c = Card::new(vec![Part::Text(message.into())]);
    c.note = "إحصاء".into();
    c.refresh_meta();
    c.pin = true;
    let mut v = vec![c];
    assert!(io::store(&p, &v));
    let raw = fs::read(&p).unwrap();
    assert!(!raw.windows(message.len()).any(|x| x == message.as_bytes()));
    assert_eq!(io::load(&p), Some(v.clone()));
    v[0].note = "التحديث".into();
    v[0].refresh_meta();
    assert!(io::store(&p, &v));
    assert_eq!(io::load(&p), Some(v));
    fs::write(&p, &raw[..raw.len() / 2]).unwrap();
    // Corrupt primary is rescued from the .bak of the previous save.
    let rescued = io::load(&p).expect("backup rescue");
    assert_eq!(rescued.len(), 1);
    assert_eq!(fs::read(&p).unwrap(), &raw[..raw.len() / 2]);
    let _ = fs::remove_file(p.with_extension("bak"));
    fs::remove_file(p).unwrap()
}
#[test]
fn file_links_do_not_modify_originals() {
    let dir = Fixture::new();
    let p = dir.0.join("عربي English ٢٠٢٦.txt");
    fs::write(&p, b"unchanged").unwrap();
    let c = Card::new(vec![Part::File(p.to_string_lossy().into())]);
    let paths = io::staged(&c, &dir.0).unwrap();
    assert_eq!(paths[0], p.to_string_lossy());
    io::clean(&dir.0);
    assert_eq!(fs::read(&p).unwrap(), b"unchanged");
    fs::remove_file(p).unwrap();
    assert!(io::staged(&c, &dir.0).is_none())
}
#[test]
fn model_roundtrip_and_limits() {
    let mut cards = vec![];
    for n in 0..1200 {
        add(
            &mut cards,
            Card::new(vec![Part::Text(format!("مُحَاضَرَة {n}"))]),
            250,
        )
    }
    assert_eq!(cards.len(), 250);
    assert!(cards[0].matches("محاضرة 1199"));
    assert_eq!(decode(&encode(&cards)).unwrap(), cards);
    for s in [
        b"".as_slice(),
        b"EDR1\x00\xff",
        b"EDR1\x01\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff",
    ] {
        assert!(decode(s).is_none())
    }
}
#[test]
fn translated_core_labels() {
    assert_eq!(lang::LANG.len(), 31);
    assert!(lang::LANG
        .iter()
        .all(|(_, l)| l.iter().all(|s| !s.trim().is_empty())));
    assert_eq!(lang::LANG.iter().find(|a| a.0 == "ar").unwrap().1[3], "صور");
}
#[test]
fn reject_incomplete_bitmap() {
    for len in 0..=128 {
        let b = vec![0u8; len];
        assert!(unsafe { win::png(&b) }.is_none())
    }
}
