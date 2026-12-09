//! rbb-keystroke: press a hotkey and the selected snippet is typed out as real key presses, so it
//! reaches remote desktops, VNC and VMs. Several snippets can be saved; pick the one the hotkey
//! types in the window, from the menu bar icon, or with the hotkey's modifiers + 1–9.

mod gfx;
mod mac;
mod ui;

use rune::credentials::Credentials;
use rune::{App, AppHandle, AppSpec, KeyEvent, SecretCopy, TextEdit, Tray, TrayEvent, TrayItem, TraySpec, Tx};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

// ---------------------------------------------------------------------------
// Saved settings
// ---------------------------------------------------------------------------

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Snippet {
    pub name: String,
    /// Kept in the Keychain, not in the settings file (see `Saved::save`). Only written to the
    /// file if the Keychain can't be used.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Shown as dots in the window until revealed.
    #[serde(default)]
    pub hidden: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub key_code: u16,
    pub modifiers: u64,
    pub delay_ms: u64,
    pub enabled: bool,
    /// No Dock icon; the window opens from the menu bar icon.
    pub menu_bar_only: bool,
    pub snippets: Vec<Snippet>,
    pub active: usize,
    /// The single text of version 1, moved into the first snippet on load.
    #[serde(skip_serializing)]
    text: Option<String>,
}

impl Default for Saved {
    fn default() -> Self {
        // Ctrl + Option + Shift + V. No Cmd, so a remote Windows session never sees a lone
        // Win-key tap.
        Self {
            key_code: 9,
            modifiers: DEFAULT_MODS,
            delay_ms: 8,
            enabled: true,
            menu_bar_only: false,
            snippets: Vec::new(),
            active: 0,
            text: None,
        }
    }
}

pub const DEFAULT_MODS: u64 = mac::FLAG_CTRL | mac::FLAG_ALT | mac::FLAG_SHIFT;

pub const APP_NAME: &str = "rbb-keystroke";
pub const BUNDLE_ID: &str = "xyz.robboborben.rbb-keystroke";

fn config_path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join(APP_NAME).join("config.json")
}

/// Where versions before the rename (when the app was called Keystroke) kept their settings.
fn old_config_path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("keystroke").join("config.json")
}

/// The Keychain item holding every snippet's text, as a JSON list in snippet order.
const KEYCHAIN_SERVICE: &str = "xyz.robboborben.rbb-keystroke.snippets";
/// The Keychain item from before the rename.
const OLD_KEYCHAIN_SERVICE: &str = "local.keystroke.snippets";
/// Settings or texts were read from the pre-rename places; remove those once saved anew.
static FROM_OLD: AtomicBool = AtomicBool::new(false);
/// The Keychain couldn't be read at launch.
static KEYCHAIN_UNREAD: AtomicBool = AtomicBool::new(false);

impl Saved {
    /// Reads the settings file and the snippet texts from the Keychain. Blocks (the Keychain may
    /// ask), so it runs before the window starts.
    fn load() -> Saved {
        let mut file = std::fs::read_to_string(config_path()).ok();
        if file.is_none() {
            file = std::fs::read_to_string(old_config_path()).ok();
            FROM_OLD.store(file.is_some(), Ordering::Relaxed);
        }
        let mut s: Saved = file
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        if s.snippets.is_empty() {
            let text = s.text.take().unwrap_or_default();
            s.snippets.push(Snippet { name: "Snippet 1".into(), text, hidden: false });
        }
        // Texts still in the file (from an older version, or a Keychain failure) win, so nothing
        // is lost; the next save moves them into the Keychain.
        let in_file = s.snippets.iter().any(|sn| !sn.text.is_empty());
        if !in_file {
            let store = Credentials::system();
            let mut found = store.read(KEYCHAIN_SERVICE);
            if matches!(found, Ok(None)) {
                found = store.read(OLD_KEYCHAIN_SERVICE);
                if matches!(found, Ok(Some(_))) {
                    FROM_OLD.store(true, Ordering::Relaxed);
                }
            }
            match found {
                Ok(Some(found)) => {
                    if let Ok(texts) = serde_json::from_slice::<Vec<String>>(found.secret()) {
                        for (sn, text) in s.snippets.iter_mut().zip(texts) {
                            sn.text = text;
                        }
                    }
                }
                Ok(None) => {}
                // Denied or locked: leave the Keychain item alone this run so it isn't
                // overwritten with empty texts.
                Err(_) => KEYCHAIN_UNREAD.store(true, Ordering::Relaxed),
            }
        }
        s.active = s.active.min(s.snippets.len() - 1);
        s
    }

    /// Texts go to the Keychain and everything else to the settings file. If the Keychain write
    /// fails, the texts stay in the file (readable only by you) so nothing is lost.
    fn save(&self) {
        let texts: Vec<&str> = self.snippets.iter().map(|sn| sn.text.as_str()).collect();
        let json = serde_json::to_vec(&texts).unwrap_or_default();
        let in_keychain = !KEYCHAIN_UNREAD.load(Ordering::Relaxed)
            && Credentials::system().write(KEYCHAIN_SERVICE, "snippets", &json).is_ok();
        let mut file = self.clone();
        if in_keychain {
            for sn in &mut file.snippets {
                sn.text.clear();
            }
        }
        let path = config_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string_pretty(&file) {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            let tmp = path.with_extension("json.tmp");
            let written = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)
                .and_then(|mut f| std::io::Write::write_all(&mut f, json.as_bytes()));
            if written.is_ok() {
                let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
                let saved = std::fs::rename(&tmp, &path).is_ok();
                // Everything is in its new place: remove the copies from before the rename.
                if saved && in_keychain && FROM_OLD.swap(false, Ordering::Relaxed) {
                    let _ = Credentials::system().delete(OLD_KEYCHAIN_SERVICE);
                    let _ = std::fs::remove_file(old_config_path());
                }
            }
        }
    }
}

/// Saves off the UI thread (the Keychain can block), keeping only the newest settings when
/// edits come faster than saves. Headless runs (snapshots) never save.
fn save_later(saved: &Saved) {
    static SAVER: OnceLock<std::sync::mpsc::Sender<Saved>> = OnceLock::new();
    if rune::is_headless() {
        return;
    }
    let tx = SAVER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Saved>();
        std::thread::spawn(move || {
            while let Ok(mut s) = rx.recv() {
                std::thread::sleep(Duration::from_millis(250));
                while let Ok(newer) = rx.try_recv() {
                    s = newer;
                }
                s.save();
            }
        });
        tx
    });
    let _ = tx.send(saved.clone());
}

/// Loaded in `main` before the window starts, taken by `init`.
static LOADED: Mutex<Option<Saved>> = Mutex::new(None);

/// How long a copied snippet stays on the clipboard.
pub const CLEAR_AFTER: Duration = Duration::from_secs(30);

// ---------------------------------------------------------------------------
// What the key listener thread reads
// ---------------------------------------------------------------------------

struct Live {
    key_code: u16,
    modifiers: u64,
    enabled: bool,
    delay_ms: u64,
    text: String,
    count: usize,
}

static LIVE: Mutex<Live> =
    Mutex::new(Live { key_code: 0, modifiers: 0, enabled: false, delay_ms: 8, text: String::new(), count: 0 });
static RECORDING: AtomicBool = AtomicBool::new(false);
static TYPING: AtomicBool = AtomicBool::new(false);
static HANDLE: OnceLock<AppHandle<State>> = OnceLock::new();
static TRAY: Mutex<Option<Tray>> = Mutex::new(None);

fn with_app(f: impl FnOnce(&mut State, &mut Tx) + Send + 'static) {
    if let Some(h) = HANDLE.get() {
        h.update(f);
    }
}

/// Key codes of 1–9 on the top row.
const DIGITS: [u16; 9] = [18, 19, 20, 21, 23, 22, 26, 28, 25];

/// Whether the hotkey's modifiers + 1–9 can pick a snippet: they need Ctrl, Option or Cmd, or
/// plain digits (or Shift + digits) would be taken over.
pub fn digits_usable(mods: u64) -> bool {
    mods & (mac::FLAG_CTRL | mac::FLAG_ALT | mac::FLAG_CMD) != 0
}

/// Runs on the listener thread for every key-down anywhere on the system.
fn on_global_key(code: u16, mods: u64, repeat: bool) -> mac::KeyAction {
    if RECORDING.load(Ordering::Relaxed) {
        if !repeat {
            RECORDING.store(false, Ordering::Relaxed);
            let cancel = code == 53 && mods == 0; // Esc
            with_app(move |s, _| {
                s.recording = false;
                if !cancel {
                    s.saved.key_code = code;
                    s.saved.modifiers = mods;
                    s.publish();
                }
            });
        }
        return mac::KeyAction::Swallow;
    }

    let live = LIVE.lock().unwrap();
    if !live.enabled || mods != live.modifiers {
        return mac::KeyAction::PassThrough;
    }
    if code == live.key_code {
        if !repeat && !live.text.is_empty() && !TYPING.swap(true, Ordering::SeqCst) {
            let (text, delay) = (live.text.clone(), live.delay_ms);
            std::thread::spawn(move || {
                mac::type_text(&text, delay);
                TYPING.store(false, Ordering::SeqCst);
            });
        }
        return mac::KeyAction::Swallow;
    }
    if digits_usable(mods) {
        if let Some(n) = DIGITS.iter().position(|&d| d == code).filter(|&n| n < live.count) {
            if !repeat {
                with_app(move |s, _| s.select(n));
            }
            return mac::KeyAction::Swallow;
        }
    }
    mac::KeyAction::PassThrough
}

// ---------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------

pub struct State {
    pub saved: Saved,
    /// Editors for the selected snippet's name and text.
    pub name: TextEdit,
    pub body: TextEdit,
    /// Narrows a long snippet list by name.
    pub filter: TextEdit,
    pub recording: bool,
    pub permitted: bool,
    /// A hidden snippet's text is showing in the editor.
    pub revealed: bool,
    /// Rune's clock (seconds), for effect timing.
    pub t: f64,
    /// The last snippet copied by a click: which one, when, and its clipboard handle.
    pub copied: Option<(usize, f64, SecretCopy)>,
    /// Seconds left before the clipboard clears, as last drawn.
    pub clears_in: u64,
}

fn init() -> State {
    let saved = LOADED.lock().unwrap().take().unwrap_or_else(Saved::load);
    let sn = &saved.snippets[saved.active];
    let mut s = State {
        name: TextEdit::new(sn.name.clone()),
        body: TextEdit::new(sn.text.clone()),
        filter: TextEdit::new(String::new()),
        saved,
        recording: false,
        permitted: mac::has_permission() && mac::tap_running(),
        revealed: false,
        t: 0.0,
        copied: None,
        clears_in: 0,
    };
    s.publish();
    s
}

/// Each frame: keep the clock for effects, and redraw while the "Copied" mark and the
/// clipboard countdown change.
fn poll(s: &mut State, t: f64, _: &mut Tx) -> bool {
    s.t = t;
    let Some((_, at, clip)) = &s.copied else { return false };
    let since = t - at;
    let on_clipboard = matches!(clip.state(), rune::SecretState::Pending | rune::SecretState::Holding);
    let left = if on_clipboard { CLEAR_AFTER.as_secs_f64() - since } else { 0.0 };
    let shown = left.max(0.0).ceil() as u64;
    if shown == 0 && since > ui::COPIED_FOR {
        s.copied = None;
        s.clears_in = 0;
        return true;
    }
    let changed = shown != s.clears_in || since < ui::COPIED_FOR + 0.1;
    s.clears_in = shown;
    changed
}

impl State {
    pub fn active(&self) -> &Snippet {
        &self.saved.snippets[self.saved.active]
    }

    /// Hands the current settings to the key listener and the menu bar, and saves them.
    pub fn publish(&mut self) {
        {
            let mut live = LIVE.lock().unwrap();
            live.key_code = self.saved.key_code;
            live.modifiers = self.saved.modifiers;
            live.enabled = self.saved.enabled;
            live.delay_ms = self.saved.delay_ms;
            live.text = self.active().text.clone();
            live.count = self.saved.snippets.len();
        }
        if let Some(tray) = TRAY.lock().unwrap().as_ref() {
            tray.set_menu(tray_menu(&self.saved));
            tray.set_tooltip(format!("{APP_NAME}: {}", ui::display_name(self.active(), self.saved.active)));
        }
        save_later(&self.saved);
    }

    pub fn select(&mut self, i: usize) {
        if i >= self.saved.snippets.len() {
            return;
        }
        if i != self.saved.active {
            self.revealed = false;
        }
        self.saved.active = i;
        let sn = self.saved.snippets[i].clone();
        self.name.replace_text(sn.name);
        self.body.replace_text(sn.text);
        self.publish();
    }

    /// Picks snippet `i` and copies its text. The copy is kept out of clipboard history apps
    /// and cleared after `CLEAR_AFTER` if nothing else was copied since.
    pub fn pick_and_copy(&mut self, i: usize, tx: &mut Tx) {
        self.select(i);
        let text = self.active().text.clone();
        if text.is_empty() {
            return;
        }
        if let Some((_, _, old)) = self.copied.take() {
            old.clear_now();
        }
        let clip = tx.copy_secret(text, CLEAR_AFTER);
        self.copied = Some((i, self.t, clip));
        self.clears_in = CLEAR_AFTER.as_secs();
    }

    pub fn clear_clipboard(&mut self) {
        if let Some((_, _, clip)) = self.copied.take() {
            clip.clear_now();
        }
        self.clears_in = 0;
    }

    pub fn add(&mut self) {
        let n = self.saved.snippets.len() + 1;
        self.saved.snippets.push(Snippet { name: format!("Snippet {n}"), text: String::new(), hidden: false });
        self.filter.replace_text(String::new());
        self.select(n - 1);
    }

    pub fn set_menu_bar_only(&mut self, on: bool) {
        self.saved.menu_bar_only = on;
        if let Some(h) = HANDLE.get() {
            h.set_dock_icon(!on);
            // Leaving the Dock can drop the window behind others; bring it back.
            h.focus();
        }
        self.publish();
    }

    pub fn delete_active(&mut self) {
        if self.saved.snippets.len() > 1 {
            if self.copied.as_ref().is_some_and(|c| c.0 == self.saved.active) {
                self.clear_clipboard();
            }
            self.saved.snippets.remove(self.saved.active);
            self.select(self.saved.active.min(self.saved.snippets.len() - 1));
        }
    }

    pub fn edited(&mut self) {
        let a = self.saved.active;
        self.saved.snippets[a].name = self.name.text.clone();
        self.saved.snippets[a].text = self.body.text.clone();
        self.publish();
    }

    pub fn toggle_recording(&mut self) {
        self.recording = !self.recording;
        RECORDING.store(self.recording, Ordering::Relaxed);
    }
}

// ---------------------------------------------------------------------------
// Menu bar icon
// ---------------------------------------------------------------------------

fn tray_menu(saved: &Saved) -> Vec<TrayItem> {
    let mut items: Vec<TrayItem> = saved
        .snippets
        .iter()
        .enumerate()
        .map(|(i, sn)| TrayItem::check(format!("snip:{i}"), ui::display_name(sn, i), i == saved.active))
        .collect();
    items.push(TrayItem::Separator);
    items.push(TrayItem::check("enabled", "Hotkey on", saved.enabled));
    items.push(TrayItem::action("open", "Open rbb-keystroke…"));
    items.push(TrayItem::action("quit", "Quit"));
    items
}

/// The menu bar icon: a keycap with a K (assets/tray.svg, rasterised to 36×36 RGBA), used as a
/// template image so macOS tints it for the menu bar.
fn tray_icon() -> rune::TrayIcon {
    const N: u32 = 36;
    rune::TrayIcon::rgba(N, N, include_bytes!("../assets/tray.rgba").to_vec()).template(true)
}

fn install_tray(app: AppHandle<State>) {
    let spec = TraySpec::new(BUNDLE_ID, APP_NAME, tray_icon()).tooltip(APP_NAME);
    let tray = Tray::new(spec, move |event| match event {
        TrayEvent::Activate { .. } => {
            app.open();
            app.focus();
        }
        TrayEvent::Menu(id) => match id.as_str() {
            "open" => {
                app.open();
                app.focus();
            }
            "quit" => app.quit(),
            "enabled" => app.update(|s, _| {
                s.saved.enabled = !s.saved.enabled;
                s.publish();
            }),
            id => {
                if let Some(i) = id.strip_prefix("snip:").and_then(|n| n.parse().ok()) {
                    app.update(move |s, tx| s.pick_and_copy(i, tx));
                }
            }
        },
        _ => {}
    });
    if let Ok(tray) = tray {
        *TRAY.lock().unwrap() = Some(tray);
    }
}

// ---------------------------------------------------------------------------

/// Cmd-W closes the window (the app keeps running in the menu bar), Cmd-Q quits.
fn on_key(_: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match ev.key {
        rune::Key::Command('w') => tx.close_window(),
        rune::Key::Command('q') => tx.quit(),
        _ => return false,
    }
    true
}

fn main() {
    let headless = rune::is_headless();
    let permitted = mac::has_permission();
    if !headless && !permitted {
        mac::request_permission();
    }
    let saved = Saved::load();
    let menu_bar_only = saved.menu_bar_only && !headless;
    *LOADED.lock().unwrap() = Some(saved);
    let mut app = App::new(AppSpec {
        on_key: Some(on_key),
        min_size: Some((460.0, 560.0)),
        scenes: ui::SCENES,
        poll: Some(poll),
        ..AppSpec::new(APP_NAME, ui::SIZE, init, ui::view)
    })
    .compositor(gfx::Gfx::default())
    // The slow background effects don't need the display's full rate.
    .ambient_fps(30.0)
    .keep_running();
    if menu_bar_only {
        app = app.accessory();
        // Start in the menu bar only, unless the window has something to ask for.
        if permitted {
            app = app.windowless();
        }
    }
    if headless {
        app.run();
        return;
    }
    let handle = app.handle();
    let _ = HANDLE.set(handle.clone());
    mac::start_listener(on_global_key);
    install_tray(handle.clone());
    // The window's own "Change" or the permission banner may wait on things outside the app.
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(800));
            let ok = mac::has_permission() && mac::tap_running();
            handle.update_if(move |s, _| {
                let changed = s.permitted != ok;
                s.permitted = ok;
                changed
            });
        }
    });
    app.run();
}
