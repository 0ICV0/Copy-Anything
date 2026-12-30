//! UI Automation provider: the shelf root plus one fragment element
//! per visible card/button, with Invoke, Toggle, RangeValue, Value
//! (search boxes), SelectionItem (cards, filters, tabs, picks),
//! ExpandCollapse, Text + TextRange, ScrollItem, GridItem and
//! TableItem (children) and Selection, Scroll, Window, Grid, Table
//! and Transform (root) patterns,
//! AutomationFocusChanged and
//! AutomationPropertyChanged events. Hand-rolled COM vtables: no
//! dependencies, and zero work until a UIA client is listening (the
//! host checks `listening()` before building a snapshot).
#![allow(non_snake_case)]
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Mutex;
type H = isize;
/// Posted to the shelf window when a UIA client invokes an element:
/// wparam = hit index, lparam = snapshot generation.
pub const INVOKE_MSG: u32 = 0x8010;
/// Posted on UIA SetFocus (same params); host moves card focus.
pub const FOCUS_MSG: u32 = 0x8011;
/// Posted when a client arrives before any snapshot exists; the host
/// repaints once so the snapshot is built.
pub const REFRESH_MSG: u32 = 0x8012;
/// Posted on RangeValue SetValue (same params); the value itself is
/// queued in `take_range` (a double does not fit in lparam).
pub const RANGE_MSG: u32 = 0x8013;
/// Posted on Value SetValue (search); text queued in `take_value`.
pub const VALUE_MSG: u32 = 0x8014;
/// Posted on SelectionItem Select/Add/Remove; mode queued in
/// `take_select` (0 select, 1 add, 2 remove).
pub const SELECT_MSG: u32 = 0x8015;
/// Posted on Scroll SetScrollPercent/Scroll (root); the target
/// percents are queued in `take_scroll` (-1 = leave that axis).
pub const SCROLL_MSG: u32 = 0x8016;
/// Posted on ExpandCollapse Expand/Collapse; mode (1/0) queued in
/// `take_expand` (same params as INVOKE_MSG).
pub const EXPAND_MSG: u32 = 0x8017;
/// Posted on Window Close (root); host hides the shelf.
pub const WINDOW_MSG: u32 = 0x8018;
/// Posted on ScrollItem ScrollIntoView (same params as INVOKE_MSG).
pub const SCROLL_ITEM_MSG: u32 = 0x8019;
/// Posted on Transform Move/Resize (root); (mode, x, y) queued in
/// `take_transform` (0 = move to x/y, 1 = resize to width/height).
pub const TRANSFORM_MSG: u32 = 0x801a;
/// Posted on Transform Move/Resize (root); (mode, x, y) queued in
/// `take_transform` (0 = move to x/y, 1 = resize to width/height).

/// One visible card/button in a snapshot. `rect` is screen pixels,
/// `hit` indexes the host's current hit list, `kind` is a UIA
/// ControlType id (50000 button, 50007 list item, ...).
#[derive(Clone, PartialEq, Debug)]
pub struct Elem {
    pub name: String,
    pub id: String,
    pub kind: i32,
    pub rect: [i32; 4],
    pub hit: usize,
    pub status: String,
    pub help: String,
    /// Toggle pattern state when the element toggles (checkbox,
    /// pin, selected filter/pick, boolean setting).
    pub toggle: Option<bool>,
    /// RangeValue pattern: [min, max, value, small, large].
    pub range: Option<[f64; 5]>,
    /// Keyboard focus inside the shelf (AutomationFocusChanged).
    pub focused: bool,
    /// Value pattern text (search boxes); SetValue edits the query.
    pub value: Option<String>,
    /// SelectionItem pattern state (selectable cards, radio picks).
    pub selected: Option<bool>,
    /// PositionInSet / SizeOfSet for list-like groups.
    pub pos: Option<(i32, i32)>,
    /// ExpandCollapse pattern state (true = expanded).
    pub expand: Option<bool>,
    /// Text pattern document text (cards, search boxes).
    pub text: Option<String>,
    /// ScrollItem pattern (cards inside the scrollable shelf).
    pub scroll_item: bool,
    /// GridItem/TableItem cell (row, column), 0-based, for cards.
    pub grid: Option<(i32, i32)>,
}
/// Root Scroll pattern state: percents (-1 = axis not scrollable)
/// and view sizes as a percent of the whole content.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ScrollInfo {
    pub h_pct: f64,
    pub v_pct: f64,
    pub h_view: f64,
    pub v_view: f64,
}
impl ScrollInfo {
    pub const NONE: ScrollInfo = ScrollInfo { h_pct: -1.0, v_pct: -1.0, h_view: 100.0, v_view: 100.0 };
}
struct State {
    gen: u64,
    hwnd: H,
    elems: Vec<Elem>,
    focused_id: String,
    pending_range: Option<(usize, u64, f64)>,
    pending_value: Option<(usize, u64, String)>,
    pending_select: Option<(usize, u64, i32)>,
    pending_scroll: Option<(f64, f64)>,
    pending_expand: Option<(usize, u64, i32)>,
    pending_transform: Option<(i32, f64, f64)>,
    scroll: ScrollInfo,
}
static STATE: Mutex<State> = Mutex::new(State {
    gen: 0,
    hwnd: 0,
    elems: Vec::new(),
    focused_id: String::new(),
    pending_range: None,
    pending_value: None,
    pending_select: None,
    pending_scroll: None,
    pending_expand: None,
    pending_transform: None,
    scroll: ScrollInfo::NONE,
});
/// Drain a queued RangeValue SetValue: (hit, generation, value).
pub fn take_range() -> Option<(usize, u64, f64)> {
    STATE.lock().unwrap().pending_range.take()
}
/// Drain a queued Value SetValue: (hit, generation, text).
pub fn take_value() -> Option<(usize, u64, String)> {
    STATE.lock().unwrap().pending_value.take()
}
/// Drain a queued SelectionItem action: (hit, generation, mode).
pub fn take_select() -> Option<(usize, u64, i32)> {
    STATE.lock().unwrap().pending_select.take()
}
/// Drain a queued Scroll request: (horizontal %, vertical %),
/// -1 leaves that axis where it is.
pub fn take_scroll() -> Option<(f64, f64)> {
    STATE.lock().unwrap().pending_scroll.take()
}
/// Drain a queued ExpandCollapse action: (hit, generation, mode)
/// with mode 1 = expand, 0 = collapse.
pub fn take_expand() -> Option<(usize, u64, i32)> {
    STATE.lock().unwrap().pending_expand.take()
}
/// Pure Scroll percent for one axis (unit-tested): -1 when the
/// content fits, else scroll/max as 0..=100.
/// Drain a queued Transform Move/Resize: (mode, x, y).
pub fn take_transform() -> Option<(i32, f64, f64)> {
    STATE.lock().unwrap().pending_transform.take()
}
/// Grid dimensions from card cells (unit-tested): (rows, columns),
/// (0, 0) when no card is visible.
pub fn grid_dims(elems: &[Elem]) -> (i32, i32) {
    let mut dims = (0, 0);
    for e in elems {
        if let Some((r, c)) = e.grid {
            dims.0 = dims.0.max(r + 1);
            dims.1 = dims.1.max(c + 1);
        }
    }
    dims
}
/// Index of the element at a grid cell, if any (unit-tested).
pub fn grid_item(elems: &[Elem], row: i32, col: i32) -> Option<usize> {
    elems.iter().position(|e| e.grid == Some((row, col)))
}
/// Drain a queued Transform Move/Resize: (mode, x, y).
/// Grid dimensions from card cells (unit-tested): (rows, columns),
/// (0, 0) when no card is visible.
/// Index of the element at a grid cell, if any (unit-tested).
pub fn scroll_pct(scroll: i32, max: i32) -> f64 {
    if max <= 0 {
        -1.0
    } else {
        (scroll.clamp(0, max) as f64 / max as f64 * 100.0).clamp(0.0, 100.0)
    }
}
/// Pure view size percent (unit-tested): visible share of content.
pub fn view_pct(visible: i32, max: i32) -> f64 {
    if max <= 0 || visible <= 0 {
        100.0
    } else {
        (visible as f64 / (visible + max) as f64 * 100.0).clamp(1.0, 100.0)
    }
}
/// Pure ScrollAmount step (unit-tested): 0 large dec, 1 small dec,
/// 2 no amount, 3 large inc, 4 small inc, as a percent delta.
pub fn scroll_amount_delta(amount: i32, view: f64) -> f64 {
    match amount {
        0 => -view.max(1.0),
        1 => -5.0,
        3 => view.max(1.0),
        4 => 5.0,
        _ => 0.0,
    }
}
/// Cap a Value SetValue to the search box capacity (unit-tested).
pub fn cap_value(s: &str) -> String {
    s.chars().take(512).collect()
}

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);
const IID_UNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_SIMPLE: Guid = Guid(0xd6dd68d1, 0x86fd, 0x4332, [0x86, 0x66, 0x9a, 0xbe, 0xde, 0xa2, 0xd2, 0x4c]);
const IID_FRAGMENT: Guid = Guid(0xf7063da8, 0x8359, 0x439c, [0x92, 0x97, 0xbb, 0xc5, 0x29, 0x9a, 0x7d, 0x87]);
const IID_FRAGMENT_ROOT: Guid = Guid(0x620ce2a5, 0xab8f, 0x40a9, [0x86, 0xcb, 0xde, 0x3c, 0x75, 0x59, 0x9b, 0x58]);
const IID_INVOKE: Guid = Guid(0x54fcb24b, 0xe18e, 0x47a2, [0xb4, 0xd3, 0xec, 0xcb, 0xe7, 0x75, 0x99, 0xa2]);
const IID_TOGGLE: Guid = Guid(0x56d00bd0, 0xc4f4, 0x433c, [0xa8, 0x36, 0x1a, 0x52, 0xa5, 0x7e, 0x08, 0x92]);
const IID_RANGE: Guid = Guid(0x36dc7aef, 0x33e6, 0x4691, [0xaf, 0xe1, 0x2b, 0xe7, 0x27, 0x4b, 0x3d, 0x33]);
const IID_VALUE: Guid = Guid(0xc7935180, 0x6fb3, 0x4201, [0xb1, 0x74, 0x7d, 0xf7, 0x3a, 0xdb, 0xf6, 0x4a]);
const IID_SELECTION_ITEM: Guid = Guid(0x2acad808, 0xb2d4, 0x452d, [0xa4, 0x07, 0x91, 0xff, 0x1a, 0xd1, 0x67, 0xb2]);
const IID_SELECTION: Guid = Guid(0xfb8b03af, 0x3bdf, 0x48d4, [0xbd, 0x36, 0x1a, 0x65, 0x79, 0x3b, 0xe1, 0x68]);
// Pattern IIDs read from the Windows SDK UIAutomationCore.h
// MIDL_INTERFACE declarations on the build machine.
const IID_EXPAND: Guid = Guid(0xd847d3a5, 0xcab0, 0x4a98, [0x8c, 0x32, 0xec, 0xb4, 0x5c, 0x59, 0xad, 0x24]);
const IID_SCROLL_ITEM: Guid = Guid(0x2360c714, 0x4bf1, 0x4b26, [0xba, 0x65, 0x9b, 0x21, 0x31, 0x61, 0x27, 0xeb]);
const IID_SCROLL: Guid = Guid(0xb38b8077, 0x1fc3, 0x42a5, [0x8c, 0xae, 0xd4, 0x0c, 0x22, 0x15, 0x05, 0x5a]);
const IID_WINDOW: Guid = Guid(0x987df77b, 0xdb06, 0x4d77, [0x8f, 0x8a, 0x86, 0xa9, 0xc3, 0xbb, 0x90, 0xb9]);
const IID_TEXT_RANGE: Guid = Guid(0x5347ad7b, 0xc355, 0x46f8, [0xaf, 0xf5, 0x90, 0x90, 0x33, 0x58, 0x2f, 0x63]);
const IID_TEXT: Guid = Guid(0x3589c92c, 0x63f3, 0x4367, [0x99, 0xbb, 0xad, 0xa6, 0x53, 0xb7, 0x7c, 0xf2]);
const IID_GRID: Guid = Guid(0xb17d6187, 0x0907, 0x464b, [0xa1, 0x68, 0x0e, 0xf1, 0x7a, 0x15, 0x72, 0xb1]);
const IID_GRID_ITEM: Guid = Guid(0xd02541f1, 0xfb81, 0x4d64, [0xae, 0x32, 0xf5, 0x20, 0xf8, 0xa6, 0xdb, 0xd1]);
const IID_TABLE: Guid = Guid(0x9c860395, 0x97b3, 0x490a, [0xb5, 0x2a, 0x85, 0x8c, 0xc2, 0x2a, 0xf1, 0x66]);
const IID_TABLE_ITEM: Guid = Guid(0xb9734fa6, 0x771f, 0x4d78, [0x9c, 0x90, 0x25, 0x17, 0x99, 0x93, 0x49, 0xcd]);
const IID_TRANSFORM: Guid = Guid(0x6829ddc4, 0x4f91, 0x4ffa, [0xb8, 0x6f, 0xbd, 0x3e, 0x29, 0x87, 0xcb, 0x4c]);
const E_POINTER: i32 = -2147467261;
const E_NOINTERFACE: i32 = -2147467262;
const ROOT: usize = usize::MAX;

#[repr(C)]
#[derive(Clone, Copy)]
struct Variant {
    vt: u16,
    r1: u16,
    r2: u16,
    r3: u16,
    val: H,
    pad: H,
}
#[repr(C)]
struct UiaRect {
    left: f64,
    top: f64,
    width: f64,
    height: f64,
}
const VT_EMPTY: u16 = 0;
const VT_I4: u16 = 3;
const VT_BSTR: u16 = 8;
const VT_BOOL: u16 = 11;
const VT_R8: u16 = 5;
const VT_UNKNOWN: u16 = 13;
#[link(name = "oleaut32")]
extern "system" {
    fn SysAllocString(s: *const u16) -> H;
    fn SysFreeString(s: H);
    fn SafeArrayCreateVector(vt: u16, lbound: i32, count: u32) -> H;
    fn SafeArrayAccessData(sa: H, out: *mut *mut i32) -> i32;
    fn SafeArrayUnaccessData(sa: H) -> i32;
}
#[link(name = "uiautomationcore")]
extern "system" {
    fn UiaReturnRawElementProvider(hwnd: H, wparam: H, lparam: H, provider: H) -> H;
    fn UiaHostProviderFromHwnd(hwnd: H, provider: *mut H) -> i32;
    fn UiaClientsAreListening() -> i32;
    fn UiaRaiseStructureChangedEvent(provider: H, change: i32, runtime_id: *const i32, len: i32) -> i32;
    fn UiaRaiseAutomationEvent(provider: H, event_id: i32) -> i32;
    fn UiaRaiseAutomationPropertyChangedEvent(provider: H, prop: i32, old: Variant, new: Variant) -> i32;
}
#[link(name = "user32")]
extern "system" {
    fn PostMessageW(hwnd: H, msg: u32, wparam: H, lparam: H) -> i32;
    fn GetWindowRect(hwnd: H, rect: &mut crate::win::R) -> i32;
}

/// True only while a screen reader / UIA client is attached; the host
/// skips snapshot building entirely otherwise (idle cost zero).
pub fn listening() -> bool {
    unsafe { UiaClientsAreListening() != 0 }
}
/// Replace the snapshot. Rect-only changes update silently; a changed
/// element set bumps the generation (stale invokes are dropped by the
/// host) and raises ChildrenInvalidated so clients re-walk the tree.
/// One property change between snapshots (unit-tested diff).
#[derive(Clone, PartialEq, Debug)]
pub enum PropVal {
    S(String),
    B(bool),
    I(i32),
    R(f64),
}
/// Diff two versions of one element into UIA property changes:
/// name, help, status, value, selected, toggle state, range
/// value, keyboard focus.
pub fn prop_changes(old: &Elem, new: &Elem) -> Vec<(i32, PropVal, PropVal)> {
    let mut out = Vec::new();
    let s = |id: i32, a: &str, b: &str, out: &mut Vec<(i32, PropVal, PropVal)>| {
        if a != b {
            out.push((id, PropVal::S(a.into()), PropVal::S(b.into())));
        }
    };
    s(30005, &old.name, &new.name, &mut out);
    s(30013, &old.help, &new.help, &mut out);
    s(30026, &old.status, &new.status, &mut out);
    s(
        30045,
        old.value.as_deref().unwrap_or(""),
        new.value.as_deref().unwrap_or(""),
        &mut out,
    );
    if old.selected != new.selected {
        out.push((
            30079,
            PropVal::B(old.selected.unwrap_or(false)),
            PropVal::B(new.selected.unwrap_or(false)),
        ));
    }
    if old.toggle != new.toggle {
        out.push((
            30086,
            PropVal::I(old.toggle.map_or(2, |t| t as i32)),
            PropVal::I(new.toggle.map_or(2, |t| t as i32)),
        ));
    }
    if let (Some(a), Some(b)) = (old.range, new.range) {
        if a[2] != b[2] {
            out.push((30047, PropVal::R(a[2]), PropVal::R(b[2])));
        }
    }
    if old.expand != new.expand {
        out.push((
            30070,
            PropVal::I(old.expand.map_or(2, |e| e as i32)),
            PropVal::I(new.expand.map_or(2, |e| e as i32)),
        ));
    }
    if old.focused != new.focused {
        out.push((30008, PropVal::B(old.focused), PropVal::B(new.focused)));
    }
    out
}
pub fn publish(hwnd: H, elems: Vec<Elem>, scroll: ScrollInfo) -> u64 {
    let (gen, changed, focus_changed, prop_events) = {
        let mut st = STATE.lock().unwrap();
        let same_set = st.elems.len() == elems.len()
            && st.elems.iter().zip(&elems).all(|(a, b)| {
                a.name == b.name && a.id == b.id && a.kind == b.kind && a.hit == b.hit
                    && a.status == b.status && a.toggle == b.toggle && a.range == b.range
            });
        if st.elems == elems && st.hwnd == hwnd {
            st.scroll = scroll;
            return st.gen;
        }
        if !same_set {
            st.gen += 1;
        }
        let focus_id = elems.iter().find(|e| e.focused).map(|e| e.id.clone()).unwrap_or_default();
        let focus_changed = if focus_id != st.focused_id && !focus_id.is_empty() {
            elems.iter().position(|e| e.focused)
        } else {
            None
        };
        // Property changes matched by stable automation id; capped
        // so a bulk refresh cannot flood the client.
        let mut prop_events: Vec<(usize, i32, PropVal, PropVal)> = Vec::new();
        if st.hwnd == hwnd {
            for (i, new) in elems.iter().enumerate() {
                if prop_events.len() >= 96 {
                    break;
                }
                if let Some(old) = st.elems.iter().find(|e| e.id == new.id) {
                    for (prop, a, b) in prop_changes(old, new) {
                        prop_events.push((i, prop, a, b));
                    }
                }
            }
        }
        st.focused_id = focus_id;
        st.scroll = scroll;
        st.hwnd = hwnd;
        st.elems = elems;
        (st.gen, !same_set, focus_changed, prop_events)
    };
    if listening() {
        unsafe {
            if changed {
                let root = Provider::new(hwnd, ROOT, gen);
                let rid = [3, 0];
                UiaRaiseStructureChangedEvent(root as H, 2, rid.as_ptr(), 2);
                release(root);
            }
            for (i, prop, a, b) in &prop_events {
                let p = Provider::new(hwnd, *i, gen);
                let (old_v, new_v) = (variant_of(a), variant_of(b));
                UiaRaiseAutomationPropertyChangedEvent(p as H, *prop, old_v, new_v);
                free_variant(old_v);
                free_variant(new_v);
                // SelectionItem selected/removed events ride along.
                if *prop == 30079 {
                    let on = matches!(b, PropVal::B(true));
                    UiaRaiseAutomationEvent(p as H, if on { 20010 } else { 20012 });
                }
                release(p);
            }
            if let Some(i) = focus_changed {
                let p = Provider::new(hwnd, i, gen);
                UiaRaiseAutomationEvent(p as H, 20005); // AutomationFocusChanged
                release(p);
            }
        }
    }
    gen
}
/// Pure pattern availability (unit-tested): 10000 Invoke,
/// 10015 Toggle, 10003 RangeValue, 10002 Value,
/// 10010 SelectionItem, 10005 ExpandCollapse, 10014 Text,
/// 10017 ScrollItem, 10007 GridItem, 10013 TableItem. (Root
/// Selection 10001, Scroll 10004, Window 10009, Grid 10006,
/// Table 10012 and Transform 10016 are separate.)
#[allow(clippy::too_many_arguments)]
pub fn pattern_for(
    id: i32,
    toggle: bool,
    range: bool,
    value: bool,
    selected: bool,
    expand: bool,
    text: bool,
    scroll_item: bool,
    grid: bool,
) -> bool {
    match id {
        10000 => true,
        10015 => toggle,
        10003 => range,
        10002 => value,
        10010 => selected,
        10005 => expand,
        10014 => text,
        10017 => scroll_item,
        10007 | 10013 => grid,
        _ => false,
    }
}
/// Clamp + snap a RangeValue SetValue to its small-change grid.
pub fn snap_range(range: [f64; 5], v: f64) -> f64 {
    let [min, max, _, small, _] = range;
    if !v.is_finite() {
        return range[2];
    }
    let v = v.clamp(min, max);
    if small > 0.0 {
        (min + ((v - min) / small).round() * small).clamp(min, max)
    } else {
        v
    }
}
pub fn generation() -> u64 {
    STATE.lock().unwrap().gen
}
fn snapshot() -> (H, u64, Vec<Elem>) {
    let st = STATE.lock().unwrap();
    (st.hwnd, st.gen, st.elems.clone())
}

#[repr(C)]
struct SimpleVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    options: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    pattern: unsafe extern "system" fn(*mut Provider, i32, *mut H) -> i32,
    property: unsafe extern "system" fn(*mut Provider, i32, *mut Variant) -> i32,
    host: unsafe extern "system" fn(*mut Provider, *mut H) -> i32,
}
#[repr(C)]
struct FragmentVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    navigate: unsafe extern "system" fn(*mut Provider, i32, *mut H) -> i32,
    runtime_id: unsafe extern "system" fn(*mut Provider, *mut H) -> i32,
    bounds: unsafe extern "system" fn(*mut Provider, *mut UiaRect) -> i32,
    embedded: unsafe extern "system" fn(*mut Provider, *mut H) -> i32,
    set_focus: unsafe extern "system" fn(*mut Provider) -> i32,
    fragment_root: unsafe extern "system" fn(*mut Provider, *mut H) -> i32,
}
#[repr(C)]
struct RootVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    from_point: unsafe extern "system" fn(*mut Provider, f64, f64, *mut H) -> i32,
    get_focus: unsafe extern "system" fn(*mut Provider, *mut H) -> i32,
}
#[repr(C)]
struct InvokeVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    invoke: unsafe extern "system" fn(*mut Provider) -> i32,
}
#[repr(C)]
struct ToggleVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    toggle: unsafe extern "system" fn(*mut Provider) -> i32,
    state: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
}
#[repr(C)]
struct RangeVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    set_value: unsafe extern "system" fn(*mut Provider, f64) -> i32,
    value: unsafe extern "system" fn(*mut Provider, *mut f64) -> i32,
    read_only: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    maximum: unsafe extern "system" fn(*mut Provider, *mut f64) -> i32,
    minimum: unsafe extern "system" fn(*mut Provider, *mut f64) -> i32,
    large: unsafe extern "system" fn(*mut Provider, *mut f64) -> i32,
    small: unsafe extern "system" fn(*mut Provider, *mut f64) -> i32,
}
struct ValueVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    set_value: unsafe extern "system" fn(*mut Provider, *const u16) -> i32,
    value: unsafe extern "system" fn(*mut Provider, *mut H) -> i32,
    read_only: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
}
struct SelectionItemVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    select: unsafe extern "system" fn(*mut Provider) -> i32,
    add: unsafe extern "system" fn(*mut Provider) -> i32,
    remove: unsafe extern "system" fn(*mut Provider) -> i32,
    is_selected: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    container: unsafe extern "system" fn(*mut Provider, *mut H) -> i32,
}
struct SelectionVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    get_selection: unsafe extern "system" fn(*mut Provider, *mut H) -> i32,
    can_multiple: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    required: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
}
struct ExpandVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    expand: unsafe extern "system" fn(*mut Provider) -> i32,
    collapse: unsafe extern "system" fn(*mut Provider) -> i32,
    state: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
}
struct ScrollVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    scroll: unsafe extern "system" fn(*mut Provider, i32, i32) -> i32,
    set_percent: unsafe extern "system" fn(*mut Provider, f64, f64) -> i32,
    h_pct: unsafe extern "system" fn(*mut Provider, *mut f64) -> i32,
    h_view: unsafe extern "system" fn(*mut Provider, *mut f64) -> i32,
    v_pct: unsafe extern "system" fn(*mut Provider, *mut f64) -> i32,
    v_view: unsafe extern "system" fn(*mut Provider, *mut f64) -> i32,
    h_scrollable: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    v_scrollable: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
}
struct WindowVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    set_visual: unsafe extern "system" fn(*mut Provider, i32) -> i32,
    close: unsafe extern "system" fn(*mut Provider) -> i32,
    wait_idle: unsafe extern "system" fn(*mut Provider, i32, *mut i32) -> i32,
    can_max: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    can_min: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    is_modal: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    visual: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    interaction: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    is_topmost: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
}
struct TextVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    get_selection: unsafe extern "system" fn(*mut Provider, *mut H) -> i32,
    get_visible: unsafe extern "system" fn(*mut Provider, *mut H) -> i32,
    range_from_child: unsafe extern "system" fn(*mut Provider, H, *mut H) -> i32,
    range_from_point: unsafe extern "system" fn(*mut Provider, UiaPoint, *mut H) -> i32,
    document_range: unsafe extern "system" fn(*mut Provider, *mut H) -> i32,
    supported_selection: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
}
struct ScrollItemVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    scroll_into_view: unsafe extern "system" fn(*mut Provider) -> i32,
}
struct GridVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    get_item: unsafe extern "system" fn(*mut Provider, i32, i32, *mut H) -> i32,
    row_count: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    column_count: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
}
struct GridItemVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    row: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    column: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    row_span: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    column_span: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    containing_grid: unsafe extern "system" fn(*mut Provider, *mut H) -> i32,
}
struct TableVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    row_headers: unsafe extern "system" fn(*mut Provider, *mut H) -> i32,
    column_headers: unsafe extern "system" fn(*mut Provider, *mut H) -> i32,
    major: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
}
struct TableItemVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    row_header_items: unsafe extern "system" fn(*mut Provider, *mut H) -> i32,
    column_header_items: unsafe extern "system" fn(*mut Provider, *mut H) -> i32,
}
struct TransformVtbl {
    qi: unsafe extern "system" fn(*mut Provider, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut Provider) -> u32,
    release: unsafe extern "system" fn(*mut Provider) -> u32,
    move_: unsafe extern "system" fn(*mut Provider, f64, f64) -> i32,
    resize: unsafe extern "system" fn(*mut Provider, f64, f64) -> i32,
    rotate: unsafe extern "system" fn(*mut Provider, f64) -> i32,
    can_move: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    can_resize: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
    can_rotate: unsafe extern "system" fn(*mut Provider, *mut i32) -> i32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct UiaPoint {
    x: f64,
    y: f64,
}
/// Twelve interface slots: Simple, Fragment, FragmentRoot (root) or
/// Invoke (child), Toggle/RangeValue, Value, SelectionItem (child)
/// or Selection (root), ExpandCollapse (child) or Scroll (root),
/// Text (child) or Window (root), ScrollItem (child), Grid (root)
/// or GridItem (child), Table (root) or TableItem (child),
/// Transform (root). QI hands out base+8..+88; methods recover the
/// base by subtracting the offset.
#[repr(C)]
struct Provider {
    simple: *const SimpleVtbl,
    fragment: *const FragmentVtbl,
    third: *const RootVtbl,
    fourth: *const ToggleVtbl,
    fifth: *const ValueVtbl,
    sixth: *const SelectionItemVtbl,
    seventh: *const ExpandVtbl,
    eighth: *const TextVtbl,
    ninth: *const ScrollItemVtbl,
    tenth: *const GridVtbl,
    eleventh: *const TableVtbl,
    twelfth: *const TransformVtbl,
    refs: AtomicI32,
    hwnd: H,
    index: usize,
    gen: u64,
}
unsafe impl Send for Provider {}
unsafe impl Sync for Provider {}
impl Provider {
    fn new(hwnd: H, index: usize, gen: u64) -> *mut Provider {
        Box::into_raw(Box::new(Provider {
            simple: &SIMPLE_VTBL,
            fragment: &FRAGMENT_VTBL,
            third: if index == ROOT { &ROOT_VTBL } else { &INVOKE_VTBL as *const InvokeVtbl as *const RootVtbl },
            fourth: {
                let elems = STATE.lock().unwrap().elems.clone();
                match elems.get(index) {
                    Some(e) if e.range.is_some() => &RANGE_VTBL as *const RangeVtbl as *const ToggleVtbl,
                    _ => &TOGGLE_VTBL,
                }
            },
            fifth: &VALUE_VTBL,
            sixth: if index == ROOT {
                &SELECTION_VTBL as *const SelectionVtbl as *const SelectionItemVtbl
            } else {
                &SELECTION_ITEM_VTBL
            },
            seventh: if index == ROOT {
                &SCROLL_VTBL as *const ScrollVtbl as *const ExpandVtbl
            } else {
                &EXPAND_VTBL
            },
            eighth: if index == ROOT {
                &WINDOW_VTBL as *const WindowVtbl as *const TextVtbl
            } else {
                &TEXT_VTBL
            },
            ninth: &SCROLL_ITEM_VTBL,
            tenth: if index == ROOT {
                &GRID_VTBL
            } else {
                &GRID_ITEM_VTBL as *const GridItemVtbl as *const GridVtbl
            },
            eleventh: if index == ROOT {
                &TABLE_VTBL
            } else {
                &TABLE_ITEM_VTBL as *const TableItemVtbl as *const TableVtbl
            },
            twelfth: &TRANSFORM_VTBL,
            refs: AtomicI32::new(1),
            hwnd,
            index,
            gen,
        }))
    }
}
fn same(a: &Guid, b: &Guid) -> bool {
    a.0 == b.0 && a.1 == b.1 && a.2 == b.2 && a.3 == b.3
}
unsafe fn base(p: *mut Provider, offset: usize) -> *mut Provider {
    (p as *mut u8).sub(offset) as *mut Provider
}
unsafe extern "system" fn qi(p: *mut Provider, iid: *const Guid, out: *mut H) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    if iid.is_null() {
        return E_NOINTERFACE;
    }
    let offset = if same(&*iid, &IID_UNKNOWN) || same(&*iid, &IID_SIMPLE) {
        0
    } else if same(&*iid, &IID_FRAGMENT) {
        8
    } else if same(&*iid, &IID_FRAGMENT_ROOT) && (*p).index == ROOT {
        16
    } else if same(&*iid, &IID_INVOKE) && (*p).index != ROOT {
        16
    } else if same(&*iid, &IID_SELECTION) && (*p).index == ROOT {
        40
    } else if same(&*iid, &IID_SCROLL) && (*p).index == ROOT {
        48
    } else if same(&*iid, &IID_WINDOW) && (*p).index == ROOT {
        56
    } else if same(&*iid, &IID_GRID) && (*p).index == ROOT {
        72
    } else if same(&*iid, &IID_TABLE) && (*p).index == ROOT {
        80
    } else if same(&*iid, &IID_TRANSFORM) && (*p).index == ROOT {
        88
    } else if same(&*iid, &IID_GRID) && (*p).index == ROOT {
        72
    } else if same(&*iid, &IID_TABLE) && (*p).index == ROOT {
        80
    } else if same(&*iid, &IID_TRANSFORM) && (*p).index == ROOT {
        88
    } else if (*p).index != ROOT
        && (same(&*iid, &IID_TOGGLE)
            || same(&*iid, &IID_RANGE)
            || same(&*iid, &IID_VALUE)
            || same(&*iid, &IID_SELECTION_ITEM)
            || same(&*iid, &IID_EXPAND)
            || same(&*iid, &IID_TEXT)
            || same(&*iid, &IID_SCROLL_ITEM)
            || same(&*iid, &IID_GRID_ITEM)
            || same(&*iid, &IID_TABLE_ITEM))
    {
        // Only hand out the pattern the element actually has.
        let elems = STATE.lock().unwrap().elems.clone();
        match elems.get((*p).index) {
            Some(e) if same(&*iid, &IID_TOGGLE) && e.toggle.is_some() => 24,
            Some(e) if same(&*iid, &IID_RANGE) && e.range.is_some() => 24,
            Some(e) if same(&*iid, &IID_VALUE) && e.value.is_some() => 32,
            Some(e) if same(&*iid, &IID_SELECTION_ITEM) && e.selected.is_some() => 40,
            Some(e) if same(&*iid, &IID_EXPAND) && e.expand.is_some() => 48,
            Some(e) if same(&*iid, &IID_TEXT) && e.text.is_some() => 56,
            Some(e) if same(&*iid, &IID_SCROLL_ITEM) && e.scroll_item => 64,
            Some(e) if same(&*iid, &IID_GRID_ITEM) && e.grid.is_some() => 72,
            Some(e) if same(&*iid, &IID_TABLE_ITEM) && e.grid.is_some() => 80,
            Some(e) if same(&*iid, &IID_GRID_ITEM) && e.grid.is_some() => 72,
            Some(e) if same(&*iid, &IID_TABLE_ITEM) && e.grid.is_some() => 80,
            _ => return E_NOINTERFACE,
        }
    } else {
        return E_NOINTERFACE;
    };
    (*p).refs.fetch_add(1, Ordering::Relaxed);
    *out = (p as usize + offset) as H;
    0
}
unsafe extern "system" fn qi_frag(p: *mut Provider, iid: *const Guid, out: *mut H) -> i32 {
    qi(base(p, 8), iid, out)
}
unsafe extern "system" fn qi_third(p: *mut Provider, iid: *const Guid, out: *mut H) -> i32 {
    qi(base(p, 16), iid, out)
}
unsafe extern "system" fn qi_fourth(p: *mut Provider, iid: *const Guid, out: *mut H) -> i32 {
    qi(base(p, 24), iid, out)
}
unsafe extern "system" fn qi_fifth(p: *mut Provider, iid: *const Guid, out: *mut H) -> i32 {
    qi(base(p, 32), iid, out)
}
unsafe extern "system" fn qi_sixth(p: *mut Provider, iid: *const Guid, out: *mut H) -> i32 {
    qi(base(p, 40), iid, out)
}
unsafe extern "system" fn qi_seventh(p: *mut Provider, iid: *const Guid, out: *mut H) -> i32 {
    qi(base(p, 48), iid, out)
}
unsafe extern "system" fn qi_eighth(p: *mut Provider, iid: *const Guid, out: *mut H) -> i32 {
    qi(base(p, 56), iid, out)
}
unsafe extern "system" fn qi_ninth(p: *mut Provider, iid: *const Guid, out: *mut H) -> i32 {
    qi(base(p, 64), iid, out)
}
unsafe extern "system" fn qi_tenth(p: *mut Provider, iid: *const Guid, out: *mut H) -> i32 {
    qi(base(p, 72), iid, out)
}
unsafe extern "system" fn qi_eleventh(p: *mut Provider, iid: *const Guid, out: *mut H) -> i32 {
    qi(base(p, 80), iid, out)
}
unsafe extern "system" fn qi_twelfth(p: *mut Provider, iid: *const Guid, out: *mut H) -> i32 {
    qi(base(p, 88), iid, out)
}
unsafe extern "system" fn addref(p: *mut Provider) -> u32 {
    (*p).refs.fetch_add(1, Ordering::Relaxed) as u32 + 1
}
unsafe extern "system" fn addref_frag(p: *mut Provider) -> u32 {
    addref(base(p, 8))
}
unsafe extern "system" fn addref_third(p: *mut Provider) -> u32 {
    addref(base(p, 16))
}
unsafe extern "system" fn addref_fourth(p: *mut Provider) -> u32 {
    addref(base(p, 24))
}
unsafe extern "system" fn addref_fifth(p: *mut Provider) -> u32 {
    addref(base(p, 32))
}
unsafe extern "system" fn addref_sixth(p: *mut Provider) -> u32 {
    addref(base(p, 40))
}
unsafe extern "system" fn addref_seventh(p: *mut Provider) -> u32 {
    addref(base(p, 48))
}
unsafe extern "system" fn addref_eighth(p: *mut Provider) -> u32 {
    addref(base(p, 56))
}
unsafe extern "system" fn addref_ninth(p: *mut Provider) -> u32 {
    addref(base(p, 64))
}
unsafe extern "system" fn addref_tenth(p: *mut Provider) -> u32 {
    addref(base(p, 72))
}
unsafe extern "system" fn addref_eleventh(p: *mut Provider) -> u32 {
    addref(base(p, 80))
}
unsafe extern "system" fn addref_twelfth(p: *mut Provider) -> u32 {
    addref(base(p, 88))
}
unsafe extern "system" fn release(p: *mut Provider) -> u32 {
    let n = (*p).refs.fetch_sub(1, Ordering::Relaxed) - 1;
    if n == 0 {
        drop(Box::from_raw(p));
    }
    n.max(0) as u32
}
unsafe extern "system" fn release_frag(p: *mut Provider) -> u32 {
    release(base(p, 8))
}
unsafe extern "system" fn release_third(p: *mut Provider) -> u32 {
    release(base(p, 16))
}
unsafe extern "system" fn release_fourth(p: *mut Provider) -> u32 {
    release(base(p, 24))
}
unsafe extern "system" fn release_fifth(p: *mut Provider) -> u32 {
    release(base(p, 32))
}
unsafe extern "system" fn release_sixth(p: *mut Provider) -> u32 {
    release(base(p, 40))
}
unsafe extern "system" fn release_seventh(p: *mut Provider) -> u32 {
    release(base(p, 48))
}
unsafe extern "system" fn release_eighth(p: *mut Provider) -> u32 {
    release(base(p, 56))
}
unsafe extern "system" fn release_ninth(p: *mut Provider) -> u32 {
    release(base(p, 64))
}
unsafe extern "system" fn release_tenth(p: *mut Provider) -> u32 {
    release(base(p, 72))
}
unsafe extern "system" fn release_eleventh(p: *mut Provider) -> u32 {
    release(base(p, 80))
}
unsafe extern "system" fn release_twelfth(p: *mut Provider) -> u32 {
    release(base(p, 88))
}
unsafe extern "system" fn provider_options(_p: *mut Provider, out: *mut i32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 2; // ProviderOptions_ServerSideProvider
    0
}
unsafe extern "system" fn pattern(p: *mut Provider, id: i32, out: *mut H) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    if (*p).index == ROOT {
        // Selection, Scroll and Window patterns on the shelf root.
        let offset = match id {
            10001 => Some(40),
            10004 => Some(48),
            10009 => Some(56),
            10006 => Some(72),
            10012 => Some(80),
            10016 => Some(88),
            _ => None,
        };
        if let Some(offset) = offset {
            (*p).refs.fetch_add(1, Ordering::Relaxed);
            *out = (p as usize + offset) as H;
        }
        return 0;
    }
    let elems = STATE.lock().unwrap().elems.clone();
    let flags = elems
        .get((*p).index)
        .map(|e| {
            (
                e.toggle.is_some(),
                e.range.is_some(),
                e.value.is_some(),
                e.selected.is_some(),
                e.expand.is_some(),
                e.text.is_some(),
                e.scroll_item,
                e.grid.is_some(),
            )
        })
        .unwrap_or_default();
    if pattern_for(id, flags.0, flags.1, flags.2, flags.3, flags.4, flags.5, flags.6, flags.7) {
        (*p).refs.fetch_add(1, Ordering::Relaxed);
        let offset = match id {
            10000 => 16,
            10002 => 32,
            10010 => 40,
            10005 => 48,
            10014 => 56,
            10017 => 64,
            10007 => 72,
            10013 => 80,
            _ => 24,
        };
        *out = (p as usize + offset) as H;
    }
    0
}
fn bstr(s: &str) -> Variant {
    let w: Vec<u16> = s.encode_utf16().chain([0]).collect();
    Variant { vt: VT_BSTR, r1: 0, r2: 0, r3: 0, val: unsafe { SysAllocString(w.as_ptr()) }, pad: 0 }
}
fn i4(v: i32) -> Variant {
    Variant { vt: VT_I4, r1: 0, r2: 0, r3: 0, val: v as H, pad: 0 }
}
fn boolean(v: bool) -> Variant {
    Variant { vt: VT_BOOL, r1: 0, r2: 0, r3: 0, val: if v { -1 } else { 0 }, pad: 0 }
}
fn r8(v: f64) -> Variant {
    Variant { vt: VT_R8, r1: 0, r2: 0, r3: 0, val: v.to_bits() as H, pad: 0 }
}
fn empty() -> Variant {
    Variant { vt: VT_EMPTY, r1: 0, r2: 0, r3: 0, val: 0, pad: 0 }
}
fn variant_of(v: &PropVal) -> Variant {
    match v {
        PropVal::S(s) => bstr(s),
        PropVal::B(b) => boolean(*b),
        PropVal::I(i) => i4(*i),
        PropVal::R(r) => r8(*r),
    }
}
unsafe fn free_variant(v: Variant) {
    if v.vt == VT_BSTR && v.val != 0 {
        SysFreeString(v.val);
    }
}
/// SAFEARRAY of providers for the currently selected elements.
unsafe fn selection_array(hwnd: H, gen: u64) -> H {
    let (_, _, elems) = snapshot();
    let sel: Vec<usize> = elems
        .iter()
        .enumerate()
        .filter(|(_, e)| e.selected == Some(true))
        .map(|(i, _)| i)
        .collect();
    let sa = SafeArrayCreateVector(VT_UNKNOWN, 0, sel.len() as u32);
    if sa == 0 {
        return 0;
    }
    let mut data: *mut H = std::ptr::null_mut();
    if SafeArrayAccessData(sa, &mut data as *mut *mut H as *mut *mut i32) == 0 && !data.is_null() {
        for (n, i) in sel.iter().enumerate() {
            *data.add(n) = Provider::new(hwnd, *i, gen) as H;
        }
        SafeArrayUnaccessData(sa);
    }
    sa
}
/// Empty SAFEARRAY of providers (Table/TableItem headers: the shelf
/// has no header row/column).
unsafe fn empty_array() -> H {
    SafeArrayCreateVector(VT_UNKNOWN, 0, 0)
}
fn array_variant(sa: H) -> Variant {
    Variant { vt: VT_UNKNOWN | 0x2000, r1: 0, r2: 0, r3: 0, val: sa, pad: 0 }
}
/// Empty SAFEARRAY of providers (Table/TableItem headers: the shelf
/// has no header row/column).
/// Pure property table for the root (unit-tested).
pub fn prop_kind(id: i32) -> Option<&'static str> {
    Some(match id {
        30005 => "Copy Everything",
        30011 => "CopyEverythingShelf",
        30012 => "CopyEverything",
        30024 => "Win32",
        30004 => "window",
        _ => return None,
    })
}
pub fn localized_type(kind: i32) -> &'static str {
    match kind {
        50000 => "button",
        50002 => "check box",
        50004 => "edit",
        50007 => "list item",
        50011 => "menu item",
        50013 => "radio button",
        50015 => "slider",
        50019 => "tab item",
        _ => "button",
    }
}
fn scroll_state() -> ScrollInfo {
    STATE.lock().unwrap().scroll
}
unsafe extern "system" fn property(p: *mut Provider, id: i32, out: *mut Variant) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    let index = (*p).index;
    if index == ROOT {
        *out = match id {
            30003 => i4(50032),
            30016 | 30017 | 30010 => boolean(true),
            30009 | 30022 => boolean(false),
            30037 => boolean(true), // IsSelectionPatternAvailable
            30034 => boolean(true), // IsScrollPatternAvailable
            30044 => boolean(true), // IsWindowPatternAvailable
            30030 => boolean(true), // IsGridPatternAvailable
            30038 => boolean(true), // IsTablePatternAvailable
            30042 => boolean(true), // IsTransformPatternAvailable
            30062 => i4(grid_dims(&snapshot().2).0),
            30063 => i4(grid_dims(&snapshot().2).1),
            30081 | 30082 => array_variant(empty_array()),
            // RowOrColumnMajor: cards stack vertically (row-major)
            // unless the grid is a single row (top dock).
            30083 => i4(if grid_dims(&snapshot().2).0 <= 1 && grid_dims(&snapshot().2).1 > 1 { 1 } else { 0 }),
            30087 | 30088 => boolean(true),  // Transform CanMove/CanResize
            30089 => boolean(false), // Transform CanRotate
            // RowOrColumnMajor: cards stack vertically (row-major)
            // unless the grid is a single row (top dock).
            30053 => r8(scroll_state().h_pct),
            30054 => r8(scroll_state().h_view),
            30055 => r8(scroll_state().v_pct),
            30056 => r8(scroll_state().v_view),
            30057 => boolean(scroll_state().h_pct >= 0.0),
            30058 => boolean(scroll_state().v_pct >= 0.0),
            30073 | 30074 | 30077 => boolean(false), // CanMaximize/Minimize, IsModal
            30075 => i4(0), // WindowVisualState Normal
            30076 => i4(2), // WindowInteractionState ReadyForUserInteraction
            30078 => boolean(true), // IsTopmost (shelf floats above)
            30059 => Variant {
                vt: VT_UNKNOWN | 0x2000,
                r1: 0,
                r2: 0,
                r3: 0,
                val: selection_array((*p).hwnd, (*p).gen),
                pad: 0,
            },
            30060 => boolean(true),  // CanSelectMultiple
            30061 => boolean(false), // IsSelectionRequired
            _ => match prop_kind(id) {
                Some(s) => bstr(s),
                None => empty(),
            },
        };
        return 0;
    }
    let (_, _, elems) = snapshot();
    let Some(e) = elems.get(index) else {
        *out = empty();
        return 0;
    };
    *out = match id {
        30003 => i4(e.kind),
        30005 => bstr(&e.name),
        30011 => bstr(&e.id),
        30012 => bstr(if e.kind == 50007 { "CopyEverythingCard" } else { "CopyEverythingButton" }),
        30004 => bstr(localized_type(e.kind)),
        30024 => bstr("Win32"),
        30013 if !e.help.is_empty() => bstr(&e.help),
        30026 if !e.status.is_empty() => bstr(&e.status),
        30016 | 30017 | 30010 => boolean(true),
        30009 => boolean(matches!(e.kind, 50004 | 50007 | 50011)),
        30008 => boolean(e.focused),
        30019 | 30022 => boolean(false),
        30028 => boolean(e.expand.is_some()),
        30031 => boolean(true), // IsInvokePatternAvailable
        30033 => boolean(e.range.is_some()),
        30035 => boolean(e.scroll_item),
        30036 => boolean(e.selected.is_some()),
        30040 => boolean(e.text.is_some()),
        30041 => boolean(e.toggle.is_some()),
        30043 => boolean(e.value.is_some()),
        30029 => boolean(e.grid.is_some()), // IsGridItemPatternAvailable
        30039 => boolean(e.grid.is_some()), // IsTableItemPatternAvailable
        30042 => boolean(false),            // IsTransformPatternAvailable
        30064 => match e.grid { Some((r, _)) => i4(r), None => empty() },
        30065 => match e.grid { Some((_, c)) => i4(c), None => empty() },
        30066 | 30067 => match e.grid { Some(_) => i4(1), None => empty() },
        30068 => match e.grid {
            Some(_) => Variant { vt: VT_UNKNOWN, r1: 0, r2: 0, r3: 0, val: Provider::new((*p).hwnd, ROOT, (*p).gen) as H, pad: 0 },
            None => empty(),
        },
        30084 | 30085 => match e.grid { Some(_) => array_variant(empty_array()), None => empty() },
        30070 => match e.expand {
            Some(on) => i4(if on { 1 } else { 0 }),
            None => empty(),
        },
        30045 => match &e.value {
            Some(v) => bstr(v),
            None => empty(),
        },
        30046 => boolean(false),
        30079 => match e.selected {
            Some(on) => boolean(on),
            None => empty(),
        },
        30080 => match e.selected {
            Some(_) => Variant {
                vt: VT_UNKNOWN,
                r1: 0,
                r2: 0,
                r3: 0,
                val: Provider::new((*p).hwnd, ROOT, (*p).gen) as H,
                pad: 0,
            },
            None => empty(),
        },
        30152 => match e.pos {
            Some((n, _)) => i4(n),
            None => empty(),
        },
        30153 => match e.pos {
            Some((_, n)) => i4(n),
            None => empty(),
        },
        30086 => match e.toggle {
            Some(on) => i4(if on { 1 } else { 0 }),
            None => empty(),
        },
        30047..=30052 => match e.range {
            Some(r) => match id {
                30047 => r8(r[2]),
                30048 => boolean(false),
                30049 => r8(r[0]),
                30050 => r8(r[1]),
                30051 => r8(r[4]),
                _ => r8(r[3]),
            },
            None => empty(),
        },
        _ => empty(),
    };
    0
}
unsafe extern "system" fn host(p: *mut Provider, out: *mut H) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    if (*p).index == ROOT {
        UiaHostProviderFromHwnd((*p).hwnd, out)
    } else {
        *out = 0;
        0
    }
}
/// Pure navigation (unit-tested): Some(None) root, Some(Some(i))
/// element i, None no such relative. 0 parent 1 next 2 prev
/// 3 first child 4 last child.
pub fn navigate_target(count: usize, index: usize, dir: i32) -> Option<Option<usize>> {
    match (index, dir) {
        (ROOT, 3) if count > 0 => Some(Some(0)),
        (ROOT, 4) if count > 0 => Some(Some(count - 1)),
        (ROOT, _) => None,
        (_, 0) => Some(None),
        (i, 1) if i + 1 < count => Some(Some(i + 1)),
        (i, 2) if i > 0 => Some(Some(i - 1)),
        _ => None,
    }
}
unsafe extern "system" fn navigate(p: *mut Provider, dir: i32, out: *mut H) -> i32 {
    let p = base(p, 8);
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    let count = STATE.lock().unwrap().elems.len();
    if let Some(target) = navigate_target(count, (*p).index, dir) {
        *out = Provider::new((*p).hwnd, target.unwrap_or(ROOT), (*p).gen) as H;
    }
    0
}
unsafe extern "system" fn runtime_id(p: *mut Provider, out: *mut H) -> i32 {
    let p = base(p, 8);
    if out.is_null() {
        return E_POINTER;
    }
    let sa = SafeArrayCreateVector(VT_I4, 0, 2);
    if sa == 0 {
        *out = 0;
        return E_POINTER;
    }
    let mut data: *mut i32 = std::ptr::null_mut();
    if SafeArrayAccessData(sa, &mut data) == 0 && !data.is_null() {
        *data = 3;
        *data.add(1) = if (*p).index == ROOT { 0 } else { (*p).index as i32 + 1 };
        SafeArrayUnaccessData(sa);
    }
    *out = sa;
    0
}
unsafe extern "system" fn bounds(p: *mut Provider, out: *mut UiaRect) -> i32 {
    let p = base(p, 8);
    if out.is_null() {
        return E_POINTER;
    }
    let rect = if (*p).index == ROOT {
        let mut r = crate::win::R::default();
        GetWindowRect((*p).hwnd, &mut r);
        [r.0, r.1, r.2, r.3]
    } else {
        let (_, _, elems) = snapshot();
        elems.get((*p).index).map(|e| e.rect).unwrap_or([0; 4])
    };
    *out = UiaRect {
        left: rect[0] as f64,
        top: rect[1] as f64,
        width: (rect[2] - rect[0]).max(0) as f64,
        height: (rect[3] - rect[1]).max(0) as f64,
    };
    0
}
unsafe extern "system" fn embedded(_p: *mut Provider, out: *mut H) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    0
}
unsafe fn post(p: *mut Provider, msg: u32) -> i32 {
    let (_, _, elems) = snapshot();
    if let Some(e) = elems.get((*p).index) {
        PostMessageW((*p).hwnd, msg, e.hit as H, (*p).gen as H);
    }
    0
}
unsafe extern "system" fn set_focus(p: *mut Provider) -> i32 {
    post(base(p, 8), FOCUS_MSG)
}
unsafe extern "system" fn fragment_root(p: *mut Provider, out: *mut H) -> i32 {
    let p = base(p, 8);
    if out.is_null() {
        return E_POINTER;
    }
    *out = Provider::new((*p).hwnd, ROOT, (*p).gen) as H;
    0
}
/// Pure hit test (unit-tested): topmost element containing the point.
pub fn elem_at(elems: &[Elem], x: f64, y: f64) -> Option<usize> {
    elems.iter().rposition(|e| {
        x >= e.rect[0] as f64 && x < e.rect[2] as f64 && y >= e.rect[1] as f64 && y < e.rect[3] as f64
    })
}
unsafe extern "system" fn from_point(p: *mut Provider, x: f64, y: f64, out: *mut H) -> i32 {
    let p = base(p, 16);
    if out.is_null() {
        return E_POINTER;
    }
    let (_, _, elems) = snapshot();
    let index = elem_at(&elems, x, y).unwrap_or(ROOT);
    *out = Provider::new((*p).hwnd, index, (*p).gen) as H;
    0
}
unsafe extern "system" fn get_focus(p: *mut Provider, out: *mut H) -> i32 {
    let p = base(p, 16);
    if out.is_null() {
        return E_POINTER;
    }
    let (_, _, elems) = snapshot();
    *out = match elems.iter().position(|e| e.focused) {
        Some(i) => Provider::new((*p).hwnd, i, (*p).gen) as H,
        None => 0,
    };
    0
}
unsafe extern "system" fn invoke(p: *mut Provider) -> i32 {
    post(base(p, 16), INVOKE_MSG)
}
unsafe extern "system" fn toggle(p: *mut Provider) -> i32 {
    // Toggling is the same host action as invoking the element.
    post(base(p, 24), INVOKE_MSG)
}
unsafe extern "system" fn toggle_state(p: *mut Provider, out: *mut i32) -> i32 {
    let p = base(p, 24);
    if out.is_null() {
        return E_POINTER;
    }
    let (_, _, elems) = snapshot();
    *out = match elems.get((*p).index).and_then(|e| e.toggle) {
        Some(true) => 1,
        Some(false) => 0,
        None => 2,
    };
    0
}
unsafe fn range_part(p: *mut Provider, out: *mut f64, part: usize) -> i32 {
    let p = base(p, 24);
    if out.is_null() {
        return E_POINTER;
    }
    let (_, _, elems) = snapshot();
    *out = elems.get((*p).index).and_then(|e| e.range).map(|r| r[part]).unwrap_or(0.0);
    0
}
unsafe extern "system" fn range_set(p: *mut Provider, v: f64) -> i32 {
    let p = base(p, 24);
    let (_, _, elems) = snapshot();
    if let Some(e) = elems.get((*p).index) {
        if let Some(r) = e.range {
            STATE.lock().unwrap().pending_range = Some((e.hit, (*p).gen, snap_range(r, v)));
            PostMessageW((*p).hwnd, RANGE_MSG, e.hit as H, (*p).gen as H);
        }
    }
    0
}
unsafe extern "system" fn range_value(p: *mut Provider, out: *mut f64) -> i32 {
    range_part(p, out, 2)
}
unsafe extern "system" fn range_read_only(_p: *mut Provider, out: *mut i32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    0
}
unsafe extern "system" fn range_max(p: *mut Provider, out: *mut f64) -> i32 {
    range_part(p, out, 1)
}
unsafe extern "system" fn range_min(p: *mut Provider, out: *mut f64) -> i32 {
    range_part(p, out, 0)
}
unsafe extern "system" fn range_large(p: *mut Provider, out: *mut f64) -> i32 {
    range_part(p, out, 4)
}
unsafe extern "system" fn range_small(p: *mut Provider, out: *mut f64) -> i32 {
    range_part(p, out, 3)
}
unsafe extern "system" fn value_set(p: *mut Provider, val: *const u16) -> i32 {
    let p = base(p, 32);
    if val.is_null() {
        return E_POINTER;
    }
    let mut units = Vec::new();
    let mut q = val;
    while *q != 0 && units.len() < 1024 {
        units.push(*q);
        q = q.add(1);
    }
    let text = cap_value(&String::from_utf16_lossy(&units));
    let (_, _, elems) = snapshot();
    if let Some(e) = elems.get((*p).index) {
        if e.value.is_some() {
            STATE.lock().unwrap().pending_value = Some((e.hit, (*p).gen, text));
            PostMessageW((*p).hwnd, VALUE_MSG, e.hit as H, (*p).gen as H);
        }
    }
    0
}
unsafe extern "system" fn value_get(p: *mut Provider, out: *mut H) -> i32 {
    let p = base(p, 32);
    if out.is_null() {
        return E_POINTER;
    }
    let (_, _, elems) = snapshot();
    let v = elems
        .get((*p).index)
        .and_then(|e| e.value.clone())
        .unwrap_or_default();
    let w: Vec<u16> = v.encode_utf16().chain([0]).collect();
    *out = SysAllocString(w.as_ptr());
    0
}
unsafe extern "system" fn value_read_only(_p: *mut Provider, out: *mut i32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    0
}
unsafe fn select_mode(p: *mut Provider, mode: i32) -> i32 {
    let p = base(p, 40);
    let (_, _, elems) = snapshot();
    if let Some(e) = elems.get((*p).index) {
        if e.selected.is_some() {
            STATE.lock().unwrap().pending_select = Some((e.hit, (*p).gen, mode));
            PostMessageW((*p).hwnd, SELECT_MSG, e.hit as H, (*p).gen as H);
        }
    }
    0
}
unsafe extern "system" fn sel_select(p: *mut Provider) -> i32 {
    select_mode(p, 0)
}
unsafe extern "system" fn sel_add(p: *mut Provider) -> i32 {
    select_mode(p, 1)
}
unsafe extern "system" fn sel_remove(p: *mut Provider) -> i32 {
    select_mode(p, 2)
}
unsafe extern "system" fn sel_is_selected(p: *mut Provider, out: *mut i32) -> i32 {
    let p = base(p, 40);
    if out.is_null() {
        return E_POINTER;
    }
    let (_, _, elems) = snapshot();
    *out = elems
        .get((*p).index)
        .and_then(|e| e.selected)
        .map_or(0, |on| on as i32);
    0
}
unsafe extern "system" fn sel_container(p: *mut Provider, out: *mut H) -> i32 {
    let p = base(p, 40);
    if out.is_null() {
        return E_POINTER;
    }
    *out = Provider::new((*p).hwnd, ROOT, (*p).gen) as H;
    0
}
unsafe extern "system" fn selection_get(p: *mut Provider, out: *mut H) -> i32 {
    let p = base(p, 40);
    if out.is_null() {
        return E_POINTER;
    }
    *out = selection_array((*p).hwnd, (*p).gen);
    0
}
unsafe extern "system" fn selection_multiple(_p: *mut Provider, out: *mut i32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 1;
    0
}
unsafe extern "system" fn selection_required(_p: *mut Provider, out: *mut i32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    0
}

unsafe fn expand_mode(p: *mut Provider, mode: i32) -> i32 {
    let p = base(p, 48);
    let (_, _, elems) = snapshot();
    if let Some(e) = elems.get((*p).index) {
        if e.expand.is_some() {
            STATE.lock().unwrap().pending_expand = Some((e.hit, (*p).gen, mode));
            PostMessageW((*p).hwnd, EXPAND_MSG, e.hit as H, (*p).gen as H);
        }
    }
    0
}
unsafe extern "system" fn expand_expand(p: *mut Provider) -> i32 {
    expand_mode(p, 1)
}
unsafe extern "system" fn expand_collapse(p: *mut Provider) -> i32 {
    expand_mode(p, 0)
}
unsafe extern "system" fn expand_state(p: *mut Provider, out: *mut i32) -> i32 {
    let p = base(p, 48);
    if out.is_null() {
        return E_POINTER;
    }
    let (_, _, elems) = snapshot();
    *out = match elems.get((*p).index).and_then(|e| e.expand) {
        Some(true) => 1,
        Some(false) => 0,
        None => 2,
    };
    0
}
unsafe fn queue_scroll(p: *mut Provider, h: f64, v: f64) {
    let cur = scroll_state();
    let clamp_pct = |pct: f64, cur: f64| {
        if !pct.is_finite() || pct < 0.0 || cur < 0.0 {
            -1.0
        } else {
            pct.clamp(0.0, 100.0)
        }
    };
    let target = (clamp_pct(h, cur.h_pct), clamp_pct(v, cur.v_pct));
    if target.0 >= 0.0 || target.1 >= 0.0 {
        STATE.lock().unwrap().pending_scroll = Some(target);
        PostMessageW((*p).hwnd, SCROLL_MSG, 0, (*p).gen as H);
    }
}
unsafe extern "system" fn scroll_scroll(p: *mut Provider, h_amount: i32, v_amount: i32) -> i32 {
    let p = base(p, 48);
    let cur = scroll_state();
    let h = if cur.h_pct < 0.0 { -1.0 } else { cur.h_pct + scroll_amount_delta(h_amount, cur.h_view) };
    let v = if cur.v_pct < 0.0 { -1.0 } else { cur.v_pct + scroll_amount_delta(v_amount, cur.v_view) };
    queue_scroll(p, h, v);
    0
}
unsafe extern "system" fn scroll_set_percent(p: *mut Provider, h: f64, v: f64) -> i32 {
    queue_scroll(base(p, 48), h, v);
    0
}
unsafe fn scroll_part(p: *mut Provider, out: *mut f64, part: usize) -> i32 {
    let _ = base(p, 48);
    if out.is_null() {
        return E_POINTER;
    }
    let cur = scroll_state();
    *out = [cur.h_pct, cur.h_view, cur.v_pct, cur.v_view][part];
    0
}
unsafe extern "system" fn scroll_h_pct(p: *mut Provider, out: *mut f64) -> i32 {
    scroll_part(p, out, 0)
}
unsafe extern "system" fn scroll_h_view(p: *mut Provider, out: *mut f64) -> i32 {
    scroll_part(p, out, 1)
}
unsafe extern "system" fn scroll_v_pct(p: *mut Provider, out: *mut f64) -> i32 {
    scroll_part(p, out, 2)
}
unsafe extern "system" fn scroll_v_view(p: *mut Provider, out: *mut f64) -> i32 {
    scroll_part(p, out, 3)
}
unsafe extern "system" fn scroll_h_scrollable(_p: *mut Provider, out: *mut i32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = (scroll_state().h_pct >= 0.0) as i32;
    0
}
unsafe extern "system" fn scroll_v_scrollable(_p: *mut Provider, out: *mut i32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = (scroll_state().v_pct >= 0.0) as i32;
    0
}
unsafe extern "system" fn window_set_visual(_p: *mut Provider, _state: i32) -> i32 {
    // The shelf has one visual state; maximizing/minimizing is a
    // no-op rather than an error so clients do not fault.
    0
}
unsafe extern "system" fn window_close(p: *mut Provider) -> i32 {
    let p = base(p, 56);
    PostMessageW((*p).hwnd, WINDOW_MSG, 0, (*p).gen as H);
    0
}
unsafe extern "system" fn window_wait_idle(_p: *mut Provider, _ms: i32, out: *mut i32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 1;
    0
}
unsafe fn window_flag(out: *mut i32, v: i32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = v;
    0
}
unsafe extern "system" fn window_can_max(_p: *mut Provider, out: *mut i32) -> i32 {
    window_flag(out, 0)
}
unsafe extern "system" fn window_can_min(_p: *mut Provider, out: *mut i32) -> i32 {
    window_flag(out, 0)
}
unsafe extern "system" fn window_is_modal(_p: *mut Provider, out: *mut i32) -> i32 {
    window_flag(out, 0)
}
unsafe extern "system" fn window_visual(_p: *mut Provider, out: *mut i32) -> i32 {
    window_flag(out, 0)
}
unsafe extern "system" fn window_interaction(_p: *mut Provider, out: *mut i32) -> i32 {
    window_flag(out, 2)
}
unsafe extern "system" fn window_is_topmost(_p: *mut Provider, out: *mut i32) -> i32 {
    window_flag(out, 1)
}
unsafe extern "system" fn scroll_item_into_view(p: *mut Provider) -> i32 {
    post(base(p, 64), SCROLL_ITEM_MSG)
}

/// One ITextRangeProvider over an element's document text.
/// Offsets are char indices into that text.
#[repr(C)]
struct TextRange {
    vtbl: *const TextRangeVtbl,
    refs: AtomicI32,
    hwnd: H,
    index: usize,
    gen: u64,
    start: usize,
    end: usize,
}
struct TextRangeVtbl {
    qi: unsafe extern "system" fn(*mut TextRange, *const Guid, *mut H) -> i32,
    addref: unsafe extern "system" fn(*mut TextRange) -> u32,
    release: unsafe extern "system" fn(*mut TextRange) -> u32,
    clone: unsafe extern "system" fn(*mut TextRange, *mut H) -> i32,
    compare: unsafe extern "system" fn(*mut TextRange, H, *mut i32) -> i32,
    compare_endpoints: unsafe extern "system" fn(*mut TextRange, i32, H, i32, *mut i32) -> i32,
    expand_to_unit: unsafe extern "system" fn(*mut TextRange, i32) -> i32,
    find_attribute: unsafe extern "system" fn(*mut TextRange, i32, Variant, i32, *mut H) -> i32,
    find_text: unsafe extern "system" fn(*mut TextRange, *const u16, i32, i32, *mut H) -> i32,
    attribute_value: unsafe extern "system" fn(*mut TextRange, i32, *mut Variant) -> i32,
    bounding_rects: unsafe extern "system" fn(*mut TextRange, *mut H) -> i32,
    enclosing: unsafe extern "system" fn(*mut TextRange, *mut H) -> i32,
    get_text: unsafe extern "system" fn(*mut TextRange, i32, *mut H) -> i32,
    move_unit: unsafe extern "system" fn(*mut TextRange, i32, i32, *mut i32) -> i32,
    move_endpoint_unit: unsafe extern "system" fn(*mut TextRange, i32, i32, i32, *mut i32) -> i32,
    move_endpoint_range: unsafe extern "system" fn(*mut TextRange, i32, H, i32) -> i32,
    select: unsafe extern "system" fn(*mut TextRange) -> i32,
    add_selection: unsafe extern "system" fn(*mut TextRange) -> i32,
    remove_selection: unsafe extern "system" fn(*mut TextRange) -> i32,
    scroll_into_view: unsafe extern "system" fn(*mut TextRange, i32) -> i32,
    children: unsafe extern "system" fn(*mut TextRange, *mut H) -> i32,
}
impl TextRange {
    fn new(hwnd: H, index: usize, gen: u64, start: usize, end: usize) -> *mut TextRange {
        Box::into_raw(Box::new(TextRange {
            vtbl: &TEXT_RANGE_VTBL,
            refs: AtomicI32::new(1),
            hwnd,
            index,
            gen,
            start,
            end,
        }))
    }
    unsafe fn text(&self) -> String {
        let (_, _, elems) = snapshot();
        elems.get(self.index).and_then(|e| e.text.clone()).unwrap_or_default()
    }
    unsafe fn len(&self) -> usize {
        self.text().chars().count()
    }
    unsafe fn clamp(&mut self) {
        let n = self.len();
        self.start = self.start.min(n);
        self.end = self.end.clamp(self.start, n);
    }
}
/// Pure text slice by char offsets (unit-tested), capped at
/// `max` chars when max >= 0.
pub fn text_slice(text: &str, start: usize, end: usize, max: i32) -> String {
    let mut out: String = text.chars().skip(start).take(end.saturating_sub(start)).collect();
    if max >= 0 {
        out = out.chars().take(max as usize).collect();
    }
    out
}
/// Pure word/unit boundary step (unit-tested): move `count`
/// words (unit 2), lines (3), paragraphs (4) or chars (else)
/// from `at`, returning the new char offset.
pub fn unit_step(text: &str, at: usize, unit: i32, count: i32) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut pos = at.min(n);
    let step = count.signum();
    for _ in 0..count.unsigned_abs() {
        pos = match unit {
            2 => {
                // Word: skip separators, then the word itself.
                let mut i = pos;
                if step > 0 {
                    while i < n && !chars[i].is_alphanumeric() {
                        i += 1;
                    }
                    while i < n && chars[i].is_alphanumeric() {
                        i += 1;
                    }
                } else {
                    while i > 0 && !chars[i - 1].is_alphanumeric() {
                        i -= 1;
                    }
                    while i > 0 && chars[i - 1].is_alphanumeric() {
                        i -= 1;
                    }
                }
                i
            }
            3 | 4 => {
                let mut i = pos;
                if step > 0 {
                    while i < n && chars[i] != '\n' {
                        i += 1;
                    }
                    if i < n {
                        i += 1;
                    }
                } else {
                    if i > 0 {
                        i -= 1;
                    }
                    while i > 0 && chars[i - 1] != '\n' {
                        i -= 1;
                    }
                }
                i
            }
            _ => (pos as i32 + step).clamp(0, n as i32) as usize,
        };
    }
    pos
}
unsafe extern "system" fn tr_qi(p: *mut TextRange, iid: *const Guid, out: *mut H) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    if iid.is_null() || !(same(&*iid, &IID_UNKNOWN) || same(&*iid, &IID_TEXT_RANGE)) {
        return E_NOINTERFACE;
    }
    (*p).refs.fetch_add(1, Ordering::Relaxed);
    *out = p as H;
    0
}
unsafe extern "system" fn tr_addref(p: *mut TextRange) -> u32 {
    (*p).refs.fetch_add(1, Ordering::Relaxed) as u32 + 1
}
unsafe extern "system" fn tr_release(p: *mut TextRange) -> u32 {
    let n = (*p).refs.fetch_sub(1, Ordering::Relaxed) - 1;
    if n == 0 {
        drop(Box::from_raw(p));
    }
    n.max(0) as u32
}
unsafe extern "system" fn tr_clone(p: *mut TextRange, out: *mut H) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = TextRange::new((*p).hwnd, (*p).index, (*p).gen, (*p).start, (*p).end) as H;
    0
}
unsafe extern "system" fn tr_compare(p: *mut TextRange, other: H, out: *mut i32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    let o = other as *const TextRange;
    *out = (!o.is_null()
        && (*o).index == (*p).index
        && (*o).start == (*p).start
        && (*o).end == (*p).end) as i32;
    0
}
unsafe extern "system" fn tr_compare_endpoints(
    p: *mut TextRange,
    endpoint: i32,
    other: H,
    other_endpoint: i32,
    out: *mut i32,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    let o = other as *const TextRange;
    let mine = if endpoint == 0 { (*p).start } else { (*p).end };
    let theirs = if o.is_null() {
        0
    } else if other_endpoint == 0 {
        (*o).start
    } else {
        (*o).end
    };
    *out = mine.cmp(&theirs) as i32;
    0
}
unsafe extern "system" fn tr_expand_to_unit(p: *mut TextRange, unit: i32) -> i32 {
    let text = (*p).text();
    match unit {
        2 => {
            (*p).start = unit_step(&text, (*p).start, 2, -1);
            // unit_step back lands at word start; forward from
            // there lands at word end (skipping separators first
            // when start sat on one, which only widens to the
            // next word — acceptable for a card document).
            (*p).end = unit_step(&text, (*p).start, 2, 1);
        }
        3 | 4 => {
            (*p).start = unit_step(&text, (*p).start, 3, -1);
            (*p).end = unit_step(&text, (*p).end, 3, 1);
        }
        5 => {
            (*p).start = 0;
            (*p).end = (*p).len();
        }
        _ => {
            if (*p).end == (*p).start {
                (*p).end = unit_step(&text, (*p).start, 1, 1);
            }
        }
    }
    (*p).clamp();
    0
}
unsafe extern "system" fn tr_find_attribute(
    _p: *mut TextRange,
    _attr: i32,
    _val: Variant,
    _backwards: i32,
    out: *mut H,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    0
}
unsafe extern "system" fn tr_find_text(
    p: *mut TextRange,
    needle: *const u16,
    backwards: i32,
    ignore_case: i32,
    out: *mut H,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    if needle.is_null() {
        return E_POINTER;
    }
    let mut units = Vec::new();
    let mut q = needle;
    while *q != 0 && units.len() < 1024 {
        units.push(*q);
        q = q.add(1);
    }
    let needle = String::from_utf16_lossy(&units);
    if needle.is_empty() {
        return 0;
    }
    let text = (*p).text();
    let hay = text_slice(&text, (*p).start, (*p).end, -1);
    let (hay_c, needle_c) = if ignore_case != 0 {
        (hay.to_lowercase(), needle.to_lowercase())
    } else {
        (hay, needle.clone())
    };
    let found = if backwards != 0 { hay_c.rfind(&needle_c) } else { hay_c.find(&needle_c) };
    if let Some(byte) = found {
        let start = (*p).start + hay_c[..byte].chars().count();
        *out = TextRange::new(
            (*p).hwnd,
            (*p).index,
            (*p).gen,
            start,
            start + needle.chars().count(),
        ) as H;
    }
    0
}
unsafe extern "system" fn tr_attribute_value(_p: *mut TextRange, _attr: i32, out: *mut Variant) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = empty();
    0
}
unsafe extern "system" fn tr_bounding_rects(p: *mut TextRange, out: *mut H) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    let (_, _, elems) = snapshot();
    let rect = elems.get((*p).index).map(|e| e.rect).unwrap_or([0; 4]);
    let sa = SafeArrayCreateVector(VT_R8, 0, 4);
    if sa == 0 {
        *out = 0;
        return E_POINTER;
    }
    let mut data: *mut f64 = std::ptr::null_mut();
    if SafeArrayAccessData(sa, &mut data as *mut *mut f64 as *mut *mut i32) == 0 && !data.is_null() {
        *data = rect[0] as f64;
        *data.add(1) = rect[1] as f64;
        *data.add(2) = (rect[2] - rect[0]).max(0) as f64;
        *data.add(3) = (rect[3] - rect[1]).max(0) as f64;
        SafeArrayUnaccessData(sa);
    }
    *out = sa;
    0
}
unsafe extern "system" fn tr_enclosing(p: *mut TextRange, out: *mut H) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = Provider::new((*p).hwnd, (*p).index, (*p).gen) as H;
    0
}
unsafe extern "system" fn tr_get_text(p: *mut TextRange, max: i32, out: *mut H) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    let text = (*p).text();
    let slice = text_slice(&text, (*p).start, (*p).end, max);
    let w: Vec<u16> = slice.encode_utf16().chain([0]).collect();
    *out = SysAllocString(w.as_ptr());
    0
}
unsafe extern "system" fn tr_move(p: *mut TextRange, unit: i32, count: i32, out: *mut i32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    let text = (*p).text();
    let old = (*p).start;
    let start = unit_step(&text, old, unit, count);
    let width = (*p).end.saturating_sub(old);
    (*p).start = start;
    (*p).end = start + width;
    (*p).clamp();
    *out = if start == old && count != 0 { 0 } else { count };
    0
}
unsafe extern "system" fn tr_move_endpoint_unit(
    p: *mut TextRange,
    endpoint: i32,
    unit: i32,
    count: i32,
    out: *mut i32,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    let text = (*p).text();
    if endpoint == 0 {
        let old = (*p).start;
        (*p).start = unit_step(&text, old, unit, count).min((*p).end);
        *out = if (*p).start == old && count != 0 { 0 } else { count };
    } else {
        let old = (*p).end;
        (*p).end = unit_step(&text, old, unit, count).max((*p).start);
        *out = if (*p).end == old && count != 0 { 0 } else { count };
    }
    (*p).clamp();
    0
}
unsafe extern "system" fn tr_move_endpoint_range(
    p: *mut TextRange,
    endpoint: i32,
    other: H,
    other_endpoint: i32,
) -> i32 {
    let o = other as *const TextRange;
    if o.is_null() {
        return E_POINTER;
    }
    let at = if other_endpoint == 0 { (*o).start } else { (*o).end };
    if endpoint == 0 {
        (*p).start = at.min((*p).end);
    } else {
        (*p).end = at.max((*p).start);
    }
    (*p).clamp();
    0
}
unsafe extern "system" fn tr_select(_p: *mut TextRange) -> i32 {
    0
}
unsafe extern "system" fn tr_add_selection(_p: *mut TextRange) -> i32 {
    0
}
unsafe extern "system" fn tr_remove_selection(_p: *mut TextRange) -> i32 {
    0
}
unsafe extern "system" fn tr_scroll_into_view(p: *mut TextRange, _align_top: i32) -> i32 {
    let (_, _, elems) = snapshot();
    if let Some(e) = elems.get((*p).index) {
        PostMessageW((*p).hwnd, SCROLL_ITEM_MSG, e.hit as H, (*p).gen as H);
    }
    0
}
unsafe extern "system" fn tr_children(_p: *mut TextRange, out: *mut H) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = SafeArrayCreateVector(VT_UNKNOWN, 0, 0);
    0
}
static TEXT_RANGE_VTBL: TextRangeVtbl = TextRangeVtbl {
    qi: tr_qi,
    addref: tr_addref,
    release: tr_release,
    clone: tr_clone,
    compare: tr_compare,
    compare_endpoints: tr_compare_endpoints,
    expand_to_unit: tr_expand_to_unit,
    find_attribute: tr_find_attribute,
    find_text: tr_find_text,
    attribute_value: tr_attribute_value,
    bounding_rects: tr_bounding_rects,
    enclosing: tr_enclosing,
    get_text: tr_get_text,
    move_unit: tr_move,
    move_endpoint_unit: tr_move_endpoint_unit,
    move_endpoint_range: tr_move_endpoint_range,
    select: tr_select,
    add_selection: tr_add_selection,
    remove_selection: tr_remove_selection,
    scroll_into_view: tr_scroll_into_view,
    children: tr_children,
};
unsafe fn range_array(ranges: &[*mut TextRange]) -> H {
    let sa = SafeArrayCreateVector(VT_UNKNOWN, 0, ranges.len() as u32);
    if sa == 0 {
        return 0;
    }
    let mut data: *mut H = std::ptr::null_mut();
    if SafeArrayAccessData(sa, &mut data as *mut *mut H as *mut *mut i32) == 0 && !data.is_null() {
        for (n, r) in ranges.iter().enumerate() {
            *data.add(n) = *r as H;
        }
        SafeArrayUnaccessData(sa);
    }
    sa
}
unsafe fn document_range(p: *mut Provider) -> *mut TextRange {
    let (_, _, elems) = snapshot();
    let len = elems
        .get((*p).index)
        .and_then(|e| e.text.as_ref())
        .map(|t| t.chars().count())
        .unwrap_or(0);
    TextRange::new((*p).hwnd, (*p).index, (*p).gen, 0, len)
}
unsafe extern "system" fn text_get_selection(p: *mut Provider, out: *mut H) -> i32 {
    let p = base(p, 56);
    if out.is_null() {
        return E_POINTER;
    }
    *out = range_array(&[document_range(p)]);
    0
}
unsafe extern "system" fn text_get_visible(p: *mut Provider, out: *mut H) -> i32 {
    text_get_selection(p, out)
}
unsafe extern "system" fn text_range_from_child(p: *mut Provider, _child: H, out: *mut H) -> i32 {
    let p = base(p, 56);
    if out.is_null() {
        return E_POINTER;
    }
    *out = document_range(p) as H;
    0
}
unsafe extern "system" fn text_range_from_point(p: *mut Provider, _pt: UiaPoint, out: *mut H) -> i32 {
    let p = base(p, 56);
    if out.is_null() {
        return E_POINTER;
    }
    *out = document_range(p) as H;
    0
}
unsafe extern "system" fn text_document_range(p: *mut Provider, out: *mut H) -> i32 {
    let p = base(p, 56);
    if out.is_null() {
        return E_POINTER;
    }
    *out = document_range(p) as H;
    0
}
unsafe extern "system" fn text_supported_selection(_p: *mut Provider, out: *mut i32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 1; // SupportedTextSelection_Single
    0
}

unsafe extern "system" fn grid_get_item(p: *mut Provider, row: i32, col: i32, out: *mut H) -> i32 {
    let p = base(p, 72);
    if out.is_null() {
        return E_POINTER;
    }
    *out = match grid_item(&snapshot().2, row, col) {
        Some(i) => Provider::new((*p).hwnd, i, (*p).gen) as H,
        None => 0,
    };
    0
}
unsafe extern "system" fn grid_row_count(_p: *mut Provider, out: *mut i32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = grid_dims(&snapshot().2).0;
    0
}
unsafe extern "system" fn grid_column_count(_p: *mut Provider, out: *mut i32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = grid_dims(&snapshot().2).1;
    0
}
unsafe fn grid_part(p: *mut Provider, out: *mut i32, part: usize) -> i32 {
    let p = base(p, 72);
    if out.is_null() {
        return E_POINTER;
    }
    let (_, _, elems) = snapshot();
    *out = match elems.get((*p).index).and_then(|e| e.grid) {
        Some((r, c)) => [r, c, 1, 1][part],
        None => 0,
    };
    0
}
unsafe extern "system" fn grid_item_row(p: *mut Provider, out: *mut i32) -> i32 {
    grid_part(p, out, 0)
}
unsafe extern "system" fn grid_item_column(p: *mut Provider, out: *mut i32) -> i32 {
    grid_part(p, out, 1)
}
unsafe extern "system" fn grid_item_row_span(p: *mut Provider, out: *mut i32) -> i32 {
    grid_part(p, out, 2)
}
unsafe extern "system" fn grid_item_column_span(p: *mut Provider, out: *mut i32) -> i32 {
    grid_part(p, out, 3)
}
unsafe extern "system" fn grid_item_containing(p: *mut Provider, out: *mut H) -> i32 {
    let p = base(p, 72);
    if out.is_null() {
        return E_POINTER;
    }
    *out = Provider::new((*p).hwnd, ROOT, (*p).gen) as H;
    0
}
unsafe extern "system" fn table_headers(_p: *mut Provider, out: *mut H) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = empty_array();
    0
}
unsafe extern "system" fn table_major(_p: *mut Provider, out: *mut i32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    let dims = grid_dims(&snapshot().2);
    *out = if dims.0 <= 1 && dims.1 > 1 { 1 } else { 0 };
    0
}
unsafe fn queue_transform(p: *mut Provider, mode: i32, x: f64, y: f64) -> i32 {
    let p = base(p, 88);
    STATE.lock().unwrap().pending_transform = Some((mode, x, y));
    PostMessageW((*p).hwnd, TRANSFORM_MSG, 0, (*p).gen as H);
    0
}
unsafe extern "system" fn transform_move(p: *mut Provider, x: f64, y: f64) -> i32 {
    queue_transform(p, 0, x, y)
}
unsafe extern "system" fn transform_resize(p: *mut Provider, w: f64, h: f64) -> i32 {
    queue_transform(p, 1, w, h)
}
unsafe extern "system" fn transform_rotate(_p: *mut Provider, _degrees: f64) -> i32 {
    -2147467263 // E_NOTIMPL: the shelf does not rotate
}
unsafe fn transform_flag(out: *mut i32, v: i32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = v;
    0
}
unsafe extern "system" fn transform_can_move(_p: *mut Provider, out: *mut i32) -> i32 {
    transform_flag(out, 1)
}
unsafe extern "system" fn transform_can_resize(_p: *mut Provider, out: *mut i32) -> i32 {
    transform_flag(out, 1)
}
unsafe extern "system" fn transform_can_rotate(_p: *mut Provider, out: *mut i32) -> i32 {
    transform_flag(out, 0)
}

static SIMPLE_VTBL: SimpleVtbl = SimpleVtbl {
    qi,
    addref,
    release,
    options: provider_options,
    pattern,
    property,
    host,
};
static FRAGMENT_VTBL: FragmentVtbl = FragmentVtbl {
    qi: qi_frag,
    addref: addref_frag,
    release: release_frag,
    navigate,
    runtime_id,
    bounds,
    embedded,
    set_focus,
    fragment_root,
};
static ROOT_VTBL: RootVtbl = RootVtbl { qi: qi_third, addref: addref_third, release: release_third, from_point, get_focus };
static INVOKE_VTBL: InvokeVtbl = InvokeVtbl { qi: qi_third, addref: addref_third, release: release_third, invoke };
static TOGGLE_VTBL: ToggleVtbl =
    ToggleVtbl { qi: qi_fourth, addref: addref_fourth, release: release_fourth, toggle, state: toggle_state };
static RANGE_VTBL: RangeVtbl = RangeVtbl {
    qi: qi_fourth,
    addref: addref_fourth,
    release: release_fourth,
    set_value: range_set,
    value: range_value,
    read_only: range_read_only,
    maximum: range_max,
    minimum: range_min,
    large: range_large,
    small: range_small,
};
static VALUE_VTBL: ValueVtbl = ValueVtbl {
    qi: qi_fifth,
    addref: addref_fifth,
    release: release_fifth,
    set_value: value_set,
    value: value_get,
    read_only: value_read_only,
};
static SELECTION_ITEM_VTBL: SelectionItemVtbl = SelectionItemVtbl {
    qi: qi_sixth,
    addref: addref_sixth,
    release: release_sixth,
    select: sel_select,
    add: sel_add,
    remove: sel_remove,
    is_selected: sel_is_selected,
    container: sel_container,
};
static SELECTION_VTBL: SelectionVtbl = SelectionVtbl {
    qi: qi_sixth,
    addref: addref_sixth,
    release: release_sixth,
    get_selection: selection_get,
    can_multiple: selection_multiple,
    required: selection_required,
};


static EXPAND_VTBL: ExpandVtbl = ExpandVtbl {
    qi: qi_seventh,
    addref: addref_seventh,
    release: release_seventh,
    expand: expand_expand,
    collapse: expand_collapse,
    state: expand_state,
};
static SCROLL_VTBL: ScrollVtbl = ScrollVtbl {
    qi: qi_seventh,
    addref: addref_seventh,
    release: release_seventh,
    scroll: scroll_scroll,
    set_percent: scroll_set_percent,
    h_pct: scroll_h_pct,
    h_view: scroll_h_view,
    v_pct: scroll_v_pct,
    v_view: scroll_v_view,
    h_scrollable: scroll_h_scrollable,
    v_scrollable: scroll_v_scrollable,
};
static WINDOW_VTBL: WindowVtbl = WindowVtbl {
    qi: qi_eighth,
    addref: addref_eighth,
    release: release_eighth,
    set_visual: window_set_visual,
    close: window_close,
    wait_idle: window_wait_idle,
    can_max: window_can_max,
    can_min: window_can_min,
    is_modal: window_is_modal,
    visual: window_visual,
    interaction: window_interaction,
    is_topmost: window_is_topmost,
};
static TEXT_VTBL: TextVtbl = TextVtbl {
    qi: qi_eighth,
    addref: addref_eighth,
    release: release_eighth,
    get_selection: text_get_selection,
    get_visible: text_get_visible,
    range_from_child: text_range_from_child,
    range_from_point: text_range_from_point,
    document_range: text_document_range,
    supported_selection: text_supported_selection,
};
static SCROLL_ITEM_VTBL: ScrollItemVtbl = ScrollItemVtbl {
    qi: qi_ninth,
    addref: addref_ninth,
    release: release_ninth,
    scroll_into_view: scroll_item_into_view,
};
static GRID_VTBL: GridVtbl = GridVtbl {
    qi: qi_tenth,
    addref: addref_tenth,
    release: release_tenth,
    get_item: grid_get_item,
    row_count: grid_row_count,
    column_count: grid_column_count,
};
static GRID_ITEM_VTBL: GridItemVtbl = GridItemVtbl {
    qi: qi_tenth,
    addref: addref_tenth,
    release: release_tenth,
    row: grid_item_row,
    column: grid_item_column,
    row_span: grid_item_row_span,
    column_span: grid_item_column_span,
    containing_grid: grid_item_containing,
};
static TABLE_VTBL: TableVtbl = TableVtbl {
    qi: qi_eleventh,
    addref: addref_eleventh,
    release: release_eleventh,
    row_headers: table_headers,
    column_headers: table_headers,
    major: table_major,
};
static TABLE_ITEM_VTBL: TableItemVtbl = TableItemVtbl {
    qi: qi_eleventh,
    addref: addref_eleventh,
    release: release_eleventh,
    row_header_items: table_headers,
    column_header_items: table_headers,
};
static TRANSFORM_VTBL: TransformVtbl = TransformVtbl {
    qi: qi_twelfth,
    addref: addref_twelfth,
    release: release_twelfth,
    move_: transform_move,
    resize: transform_resize,
    rotate: transform_rotate,
    can_move: transform_can_move,
    can_resize: transform_can_resize,
    can_rotate: transform_can_rotate,
};

/// WM_GETOBJECT handler; Some(lresult) only for UiaRootObjectId (-25).
pub unsafe fn get_object(hwnd: H, wparam: H, lparam: H) -> Option<H> {
    if lparam != -25 {
        return None;
    }
    let (snap_hwnd, gen, elems) = snapshot();
    if elems.is_empty() || snap_hwnd != hwnd {
        PostMessageW(hwnd, REFRESH_MSG, 0, 0);
    }
    let p = Provider::new(hwnd, ROOT, gen);
    let r = UiaReturnRawElementProvider(hwnd, wparam, lparam, p as H);
    release(p);
    Some(r)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn elem(x: i32) -> Elem {
        Elem { name: "n".into(), id: "i".into(), kind: 50000, rect: [x, 0, x + 10, 10], hit: 0, status: String::new(), help: String::new(), toggle: None, range: None, focused: false, value: None, selected: None, pos: None, expand: None, text: None, scroll_item: false, grid: None }
    }
    #[test]
    fn uia_properties_named() {
        assert_eq!(prop_kind(30005), Some("Copy Everything"));
        assert_eq!(prop_kind(30011), Some("CopyEverythingShelf"));
        assert_eq!(prop_kind(99999), None);
        assert_eq!(localized_type(50007), "list item");
    }
    #[test]
    fn grid_dims_and_item_lookup() {
        let mut a = elem(0);
        a.grid = Some((0, 0));
        let mut b = elem(20);
        b.grid = Some((2, 0));
        let c = elem(40);
        let elems = vec![a, b, c];
        assert_eq!(grid_dims(&elems), (3, 1));
        assert_eq!(grid_item(&elems, 2, 0), Some(1));
        assert_eq!(grid_item(&elems, 1, 0), None);
        assert_eq!(grid_dims(&[]), (0, 0));
    }
    #[test]
    fn navigation_walks_children() {
        assert_eq!(navigate_target(3, ROOT, 3), Some(Some(0)));
        assert_eq!(navigate_target(3, ROOT, 4), Some(Some(2)));
        assert_eq!(navigate_target(3, 0, 1), Some(Some(1)));
        assert_eq!(navigate_target(3, 2, 1), None);
        assert_eq!(navigate_target(3, 1, 2), Some(Some(0)));
        assert_eq!(navigate_target(3, 1, 0), Some(None));
        assert_eq!(navigate_target(0, ROOT, 3), None);
    }
    #[test]
    fn toggle_range_patterns_and_snap() {
        assert!(pattern_for(10000, false, false, false, false, false, false, false, false));
        assert!(pattern_for(10015, true, false, false, false, false, false, false, false));
        assert!(!pattern_for(10015, false, true, false, false, false, false, false, false));
        assert!(pattern_for(10003, false, true, false, false, false, false, false, false));
        assert!(!pattern_for(10003, true, false, false, false, false, false, false, false));
        assert!(pattern_for(10002, false, false, true, false, false, false, false, false));
        assert!(!pattern_for(10002, false, false, false, true, false, false, false, false));
        assert!(pattern_for(10010, false, false, false, true, false, false, false, false));
        assert!(!pattern_for(10010, true, true, true, false, false, false, false, false));
        assert!(pattern_for(10005, false, false, false, false, true, false, false, false));
        assert!(!pattern_for(10005, true, true, true, true, false, true, true, false));
        assert!(pattern_for(10014, false, false, false, false, false, true, false, false));
        assert!(pattern_for(10017, false, false, false, false, false, false, true, false));
        assert!(pattern_for(10007, false, false, false, false, false, false, false, true));
        assert!(pattern_for(10013, false, false, false, false, false, false, false, true));
        assert!(!pattern_for(10007, true, true, true, true, true, true, true, false));
        assert!(!pattern_for(10017, false, false, false, false, true, true, false, false));
        let r = [0.0, 100.0, 50.0, 5.0, 10.0];
        assert_eq!(snap_range(r, 52.0), 50.0);
        assert_eq!(snap_range(r, 53.0), 55.0);
        assert_eq!(snap_range(r, -9.0), 0.0);
        assert_eq!(snap_range(r, 999.0), 100.0);
        assert_eq!(snap_range(r, f64::NAN), 50.0);
    }
    #[test]
    fn property_diff_and_value_cap() {
        let mut a = elem(0);
        a.value = Some("old".into());
        a.selected = Some(false);
        a.toggle = Some(false);
        let mut b = a.clone();
        b.value = Some("new".into());
        b.selected = Some(true);
        b.focused = true;
        let changes = prop_changes(&a, &b);
        assert!(changes.contains(&(30045, PropVal::S("old".into()), PropVal::S("new".into()))));
        assert!(changes.contains(&(30079, PropVal::B(false), PropVal::B(true))));
        assert!(changes.contains(&(30008, PropVal::B(false), PropVal::B(true))));
        assert!(prop_changes(&a, &a).is_empty());
        assert_eq!(cap_value(&"x".repeat(600)).chars().count(), 512);
        assert_eq!(cap_value("abc"), "abc");
    }
    #[test]
    fn scroll_percents_and_amounts() {
        assert_eq!(scroll_pct(0, 0), -1.0);
        assert_eq!(scroll_pct(50, 200), 25.0);
        assert_eq!(scroll_pct(999, 200), 100.0);
        assert_eq!(view_pct(300, 0), 100.0);
        assert_eq!(view_pct(300, 300), 50.0);
        assert_eq!(scroll_amount_delta(0, 40.0), -40.0);
        assert_eq!(scroll_amount_delta(1, 40.0), -5.0);
        assert_eq!(scroll_amount_delta(2, 40.0), 0.0);
        assert_eq!(scroll_amount_delta(3, 40.0), 40.0);
        assert_eq!(scroll_amount_delta(4, 40.0), 5.0);
    }
    #[test]
    fn text_slice_and_unit_steps() {
        let t = "hello brave new world";
        assert_eq!(text_slice(t, 6, 11, -1), "brave");
        assert_eq!(text_slice(t, 0, 21, 5), "hello");
        assert_eq!(text_slice(t, 3, 3, -1), "");
        assert_eq!(unit_step(t, 0, 2, 1), 5);
        assert_eq!(unit_step(t, 5, 2, 1), 11);
        assert_eq!(unit_step(t, 11, 2, -1), 6);
        assert_eq!(unit_step("a\nb\nc", 0, 3, 1), 2);
        assert_eq!(unit_step("a\nb\nc", 4, 3, -1), 2);
        assert_eq!(unit_step(t, 0, 1, 3), 3);
        assert_eq!(unit_step(t, 2, 1, -9), 0);
    }
    #[test]
    fn point_hit_is_topmost() {
        let elems = vec![elem(0), elem(5)];
        assert_eq!(elem_at(&elems, 7., 5.), Some(1));
        assert_eq!(elem_at(&elems, 2., 5.), Some(0));
        assert_eq!(elem_at(&elems, 50., 5.), None);
    }
}
