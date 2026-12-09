//! Thin macOS FFI: a global keyboard event tap (to catch the hotkey) and
//! keystroke synthesis using real virtual key codes (so remote desktop /
//! VNC / VM clients, which read key codes rather than text, receive them).

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::thread;
use std::time::{Duration, Instant};

type CFTypeRef = *mut c_void;

const K_CG_HID_EVENT_TAP: u32 = 0;
const K_CG_SESSION_EVENT_TAP: u32 = 1;
const K_CG_HEAD_INSERT: u32 = 0;
const K_CG_TAP_DEFAULT: u32 = 0;
const K_CG_HID_SYSTEM_STATE: i32 = 1;

const EV_KEY_DOWN: u32 = 10;
const EV_KEY_UP: u32 = 11;
const EV_FLAGS_CHANGED: u32 = 12;
const EV_TAP_DISABLED_TIMEOUT: u32 = 0xFFFF_FFFE;
const EV_TAP_DISABLED_USER: u32 = 0xFFFF_FFFF;

const FIELD_AUTOREPEAT: u32 = 8;
const FIELD_KEYCODE: u32 = 9;
const FIELD_USER_DATA: u32 = 42;

pub const FLAG_SHIFT: u64 = 0x0002_0000;
pub const FLAG_CTRL: u64 = 0x0004_0000;
pub const FLAG_ALT: u64 = 0x0008_0000;
pub const FLAG_CMD: u64 = 0x0010_0000;
pub const MOD_MASK: u64 = FLAG_SHIFT | FLAG_CTRL | FLAG_ALT | FLAG_CMD;

/// Tag placed on events we synthesize so our own tap ignores them.
const OUR_MAGIC: i64 = 0x4B45_5953; // "KEYS"

type TapCallback =
    extern "C" fn(proxy: *mut c_void, ty: u32, event: CFTypeRef, user: *mut c_void) -> CFTypeRef;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: TapCallback,
        user_info: *mut c_void,
    ) -> CFTypeRef;
    fn CGEventTapEnable(tap: CFTypeRef, enable: bool);
    fn CGEventGetIntegerValueField(event: CFTypeRef, field: u32) -> i64;
    fn CGEventSetIntegerValueField(event: CFTypeRef, field: u32, value: i64);
    fn CGEventGetFlags(event: CFTypeRef) -> u64;
    fn CGEventSetFlags(event: CFTypeRef, flags: u64);
    fn CGEventSetType(event: CFTypeRef, ty: u32);
    fn CGEventSourceCreate(state: i32) -> CFTypeRef;
    fn CGEventSourceFlagsState(state: i32) -> u64;
    fn CGEventCreateKeyboardEvent(src: CFTypeRef, keycode: u16, down: bool) -> CFTypeRef;
    fn CGEventKeyboardSetUnicodeString(event: CFTypeRef, len: usize, s: *const u16);
    fn CGEventPost(tap: u32, event: CFTypeRef);
    fn CGPreflightPostEventAccess() -> bool;
    fn CGRequestPostEventAccess() -> bool;
    fn AXIsProcessTrusted() -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopCommonModes: CFTypeRef;
    fn CFMachPortCreateRunLoopSource(alloc: CFTypeRef, port: CFTypeRef, order: isize) -> CFTypeRef;
    fn CFRunLoopGetCurrent() -> CFTypeRef;
    fn CFRunLoopAddSource(rl: CFTypeRef, src: CFTypeRef, mode: CFTypeRef);
    fn CFRunLoopRun();
    fn CFRelease(cf: CFTypeRef);
}

pub fn has_permission() -> bool {
    unsafe { AXIsProcessTrusted() || CGPreflightPostEventAccess() }
}

/// Shows the system "allow accessibility" prompt (once per launch at most).
pub fn request_permission() {
    unsafe {
        CGRequestPostEventAccess();
    }
}

pub fn open_accessibility_settings() {
    let _ = std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
        .spawn();
}

// ---------------------------------------------------------------------------
// Hotkey listener
// ---------------------------------------------------------------------------

/// What the tap should do with a key-down. Called on the tap thread; must be fast.
pub enum KeyAction {
    PassThrough,
    /// Swallow this key (and its key-up) so it never reaches the focused app.
    Swallow,
}

static TAP_PORT: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static TAP_RUNNING: AtomicBool = AtomicBool::new(false);
type Handler = Box<dyn Fn(u16, u64, bool) -> KeyAction + Send + Sync>;
static HANDLER: std::sync::OnceLock<Handler> = std::sync::OnceLock::new();
static SWALLOW_UP: std::sync::Mutex<Option<u16>> = std::sync::Mutex::new(None);

pub fn tap_running() -> bool {
    TAP_RUNNING.load(Ordering::Relaxed)
}

extern "C" fn tap_cb(_p: *mut c_void, ty: u32, event: CFTypeRef, _u: *mut c_void) -> CFTypeRef {
    unsafe {
        if ty == EV_TAP_DISABLED_TIMEOUT || ty == EV_TAP_DISABLED_USER {
            let port = TAP_PORT.load(Ordering::Relaxed);
            if !port.is_null() {
                CGEventTapEnable(port, true);
            }
            return event;
        }
        if CGEventGetIntegerValueField(event, FIELD_USER_DATA) == OUR_MAGIC {
            return event;
        }
        let keycode = CGEventGetIntegerValueField(event, FIELD_KEYCODE) as u16;
        if ty == EV_KEY_UP {
            let mut s = SWALLOW_UP.lock().unwrap();
            if *s == Some(keycode) {
                *s = None;
                return std::ptr::null_mut();
            }
            return event;
        }
        if ty != EV_KEY_DOWN {
            return event;
        }
        let mods = CGEventGetFlags(event) & MOD_MASK;
        let repeat = CGEventGetIntegerValueField(event, FIELD_AUTOREPEAT) != 0;
        let action = match HANDLER.get() {
            Some(h) => h(keycode, mods, repeat),
            None => KeyAction::PassThrough,
        };
        match action {
            KeyAction::PassThrough => event,
            KeyAction::Swallow => {
                *SWALLOW_UP.lock().unwrap() = Some(keycode);
                std::ptr::null_mut()
            }
        }
    }
}

/// Starts the global key listener on a background thread. Retries until
/// accessibility permission is granted.
pub fn start_listener(handler: impl Fn(u16, u64, bool) -> KeyAction + Send + Sync + 'static) {
    let _ = HANDLER.set(Box::new(handler));
    thread::spawn(|| unsafe {
        let mask = (1u64 << EV_KEY_DOWN) | (1u64 << EV_KEY_UP);
        let port = loop {
            let p = CGEventTapCreate(
                K_CG_SESSION_EVENT_TAP,
                K_CG_HEAD_INSERT,
                K_CG_TAP_DEFAULT,
                mask,
                tap_cb,
                std::ptr::null_mut(),
            );
            if !p.is_null() {
                break p;
            }
            thread::sleep(Duration::from_secs(2));
        };
        TAP_PORT.store(port, Ordering::Relaxed);
        let src = CFMachPortCreateRunLoopSource(std::ptr::null_mut(), port, 0);
        CFRunLoopAddSource(CFRunLoopGetCurrent(), src, kCFRunLoopCommonModes);
        CGEventTapEnable(port, true);
        TAP_RUNNING.store(true, Ordering::Relaxed);
        CFRunLoopRun();
    });
}

// ---------------------------------------------------------------------------
// Typing
// ---------------------------------------------------------------------------

const KC_SHIFT: u16 = 56;
/// Flags a real keyboard sets: "non-coalesced" bit on every event, plus the
/// device-specific left-Shift bit when Shift is down. Remote desktop clients
/// use the device bits to decide which Shift key to send to the remote PC,
/// and ignore a Shift without them.
const BASE_FLAGS: u64 = 0x100;
const SHIFT_FLAGS: u64 = FLAG_SHIFT | 0x2 | BASE_FLAGS;

/// US-layout (ANSI) key code + whether Shift is needed. Remote machines map
/// these scan codes through their own layout, so a US layout is assumed.
fn us_key(c: char) -> Option<(u16, bool)> {
    let lower = c.to_ascii_lowercase();
    let letter = |k| Some((k, c.is_ascii_uppercase()));
    match lower {
        'a' => return letter(0),
        's' => return letter(1),
        'd' => return letter(2),
        'f' => return letter(3),
        'h' => return letter(4),
        'g' => return letter(5),
        'z' => return letter(6),
        'x' => return letter(7),
        'c' => return letter(8),
        'v' => return letter(9),
        'b' => return letter(11),
        'q' => return letter(12),
        'w' => return letter(13),
        'e' => return letter(14),
        'r' => return letter(15),
        'y' => return letter(16),
        't' => return letter(17),
        'o' => return letter(31),
        'u' => return letter(32),
        'i' => return letter(34),
        'p' => return letter(35),
        'l' => return letter(37),
        'j' => return letter(38),
        'k' => return letter(40),
        'n' => return letter(45),
        'm' => return letter(46),
        _ => {}
    }
    Some(match c {
        '1' => (18, false), '!' => (18, true),
        '2' => (19, false), '@' => (19, true),
        '3' => (20, false), '#' => (20, true),
        '4' => (21, false), '$' => (21, true),
        '5' => (23, false), '%' => (23, true),
        '6' => (22, false), '^' => (22, true),
        '7' => (26, false), '&' => (26, true),
        '8' => (28, false), '*' => (28, true),
        '9' => (25, false), '(' => (25, true),
        '0' => (29, false), ')' => (29, true),
        '-' => (27, false), '_' => (27, true),
        '=' => (24, false), '+' => (24, true),
        '[' => (33, false), '{' => (33, true),
        ']' => (30, false), '}' => (30, true),
        '\\' => (42, false), '|' => (42, true),
        ';' => (41, false), ':' => (41, true),
        '\'' => (39, false), '"' => (39, true),
        ',' => (43, false), '<' => (43, true),
        '.' => (47, false), '>' => (47, true),
        '/' => (44, false), '?' => (44, true),
        '`' => (50, false), '~' => (50, true),
        ' ' => (49, false),
        '\n' => (36, false),
        '\t' => (48, false),
        _ => return None,
    })
}

pub fn key_name(code: u16) -> String {
    let named = match code {
        36 => "Return", 48 => "Tab", 49 => "Space", 51 => "Delete", 53 => "Esc",
        122 => "F1", 120 => "F2", 99 => "F3", 118 => "F4", 96 => "F5", 97 => "F6",
        98 => "F7", 100 => "F8", 101 => "F9", 109 => "F10", 103 => "F11", 111 => "F12",
        105 => "F13", 107 => "F14", 113 => "F15", 106 => "F16", 64 => "F17",
        79 => "F18", 80 => "F19", 90 => "F20",
        123 => "←", 124 => "→", 125 => "↓", 126 => "↑",
        115 => "Home", 119 => "End", 116 => "PgUp", 121 => "PgDn", 117 => "Fwd Del",
        _ => "",
    };
    if !named.is_empty() {
        return named.into();
    }
    for c in (33u8..127).map(char::from) {
        if let Some((k, false)) = us_key(c) {
            if k == code {
                return c.to_ascii_uppercase().to_string();
            }
        }
    }
    format!("Key {code}")
}

pub fn hotkey_label(code: u16, mods: u64) -> String {
    let mut s = String::new();
    if mods & FLAG_CTRL != 0 { s.push('⌃'); }
    if mods & FLAG_ALT != 0 { s.push('⌥'); }
    if mods & FLAG_SHIFT != 0 { s.push('⇧'); }
    if mods & FLAG_CMD != 0 { s.push('⌘'); }
    s + &key_name(code)
}

struct Poster {
    src: CFTypeRef,
    delay: Duration,
}

impl Poster {
    unsafe fn post(&self, ev: CFTypeRef) {
        unsafe {
            CGEventSetIntegerValueField(ev, FIELD_USER_DATA, OUR_MAGIC);
            CGEventPost(K_CG_HID_EVENT_TAP, ev);
            CFRelease(ev);
        }
    }

    unsafe fn shift(&self, down: bool) {
        unsafe {
            let ev = CGEventCreateKeyboardEvent(self.src, KC_SHIFT, down);
            CGEventSetType(ev, EV_FLAGS_CHANGED);
            CGEventSetFlags(ev, if down { SHIFT_FLAGS } else { BASE_FLAGS });
            self.post(ev);
        }
        // Give remote clients time to register the modifier change before
        // the next key arrives.
        thread::sleep(self.delay.max(Duration::from_millis(20)));
    }

    unsafe fn key(&self, code: u16, shift: bool, c: char) {
        let mut buf = [0u16; 2];
        let utf16 = c.encode_utf16(&mut buf);
        unsafe {
            for down in [true, false] {
                let ev = CGEventCreateKeyboardEvent(self.src, code, down);
                CGEventSetFlags(ev, if shift { SHIFT_FLAGS } else { BASE_FLAGS });
                // Also attach the exact character, for clients that read the
                // text of the key event rather than key code + modifiers.
                CGEventKeyboardSetUnicodeString(ev, utf16.len(), utf16.as_ptr());
                self.post(ev);
                thread::sleep(self.delay);
            }
        }
    }

    /// Fallback for characters with no US key: sends the text itself.
    /// Works for local apps; most remote clients will drop it.
    unsafe fn unicode(&self, c: char) {
        let mut buf = [0u16; 2];
        let utf16 = c.encode_utf16(&mut buf);
        unsafe {
            for down in [true, false] {
                let ev = CGEventCreateKeyboardEvent(self.src, 0, down);
                CGEventSetFlags(ev, 0);
                CGEventKeyboardSetUnicodeString(ev, utf16.len(), utf16.as_ptr());
                self.post(ev);
                thread::sleep(self.delay);
            }
        }
    }
}

/// Types `text` as real keystrokes. Blocks; call from a worker thread.
pub fn type_text(text: &str, delay_ms: u64) {
    // Wait (up to 3s) for the user to let go of the hotkey's modifiers,
    // otherwise they would combine with what we type.
    let start = Instant::now();
    while unsafe { CGEventSourceFlagsState(K_CG_HID_SYSTEM_STATE) } & MOD_MASK != 0
        && start.elapsed() < Duration::from_secs(3)
    {
        thread::sleep(Duration::from_millis(15));
    }
    thread::sleep(Duration::from_millis(60));

    let src = unsafe { CGEventSourceCreate(K_CG_HID_SYSTEM_STATE) };
    let p = Poster { src, delay: Duration::from_millis(delay_ms.max(1)) };
    let mut shift_down = false;
    unsafe {
        for c in text.chars().filter(|&c| c != '\r') {
            match us_key(c) {
                Some((code, shift)) => {
                    if shift != shift_down {
                        p.shift(shift);
                        shift_down = shift;
                    }
                    p.key(code, shift, c);
                }
                None => {
                    if shift_down {
                        p.shift(false);
                        shift_down = false;
                    }
                    p.unicode(c);
                }
            }
        }
        if shift_down {
            p.shift(false);
        }
        if !src.is_null() {
            CFRelease(src);
        }
    }
}
