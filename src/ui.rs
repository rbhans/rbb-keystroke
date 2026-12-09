//! The window, in the look of the rune.recipes apps (Clip's palette and setting cards).

use crate::gfx::{self, fx};
use crate::{DIGITS, State, digits_usable, mac};
use rune::tok::type_;
use rune::{Color, Cx, El, ScrollSpec, TextStyle, Transition, Tx, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, Kit, SegmentedControl, Switch, TextArea, TextInput};
use std::sync::OnceLock;

pub const SIZE: (f32, f32) = (540.0, 860.0);

// robboborben.xyz brand colours: paper, soft, line, green-bright, green, ink, and a warm
// warning tone lifted from the brand red so it reads on the dark background.
const BG: &str = "#181818";
const CARD: &str = "#202020";
const LINE: &str = "#303030";
const GREEN: &str = "#6d9b7f";
const DEEP_GREEN: &str = "#315c45";
const INK: &str = "#f0f0e9";
const AMBER: &str = "#d9805f";
const DISPLAY: TextStyle = TextStyle::new(28.0, 640.0);

/// Typing speeds: label and the pause after each key press or release.
const SPEEDS: [(&str, u64); 4] = [("Fast", 3), ("Normal", 8), ("Slow", 20), ("Slower", 50)];

/// Rows shown before the snippet list scrolls (and a filter field appears).
const VISIBLE_ROWS: usize = 5;
const ROW_H: f32 = 52.0;

/// Seconds the "Copied" mark stays on a row after a click.
pub const COPIED_FOR: f64 = 1.8;

/// A fixed mask for hidden snippets, so the length doesn't show.
const MASK: &str = "••••••••";

pub const SCENES: &[(&str, fn(&mut State))] = &[
    ("demo", demo),
    ("recording", |s| { demo(s); s.recording = true }),
    ("defaults", |s| { demo(s); s.saved.key_code = 9; s.saved.modifiers = crate::DEFAULT_MODS; s.saved.delay_ms = 8 }),
    ("copied", |s| {
        demo(s);
        s.copied = Some((1, s.t, rune::SecretCopy::pending()));
        s.clears_in = 24;
    }),
    ("long", |s| {
        demo(s);
        for (i, n) in ["VPN", "Router admin", "Wi-Fi guest", "BIOS", "Printer", "Backup NAS", "Old laptop", "Lab VM", "Jenkins"].iter().enumerate() {
            s.saved.snippets.push(crate::Snippet { name: n.to_string(), text: format!("example-{i}"), hidden: i % 2 == 0 });
        }
    }),
    ("filtered", |s| {
        demo(s);
        for n in ["VPN", "Router admin", "Wi-Fi guest", "BIOS", "Printer", "Backup NAS"] {
            s.saved.snippets.push(crate::Snippet { name: n.to_string(), text: "example".into(), hidden: true });
        }
        s.filter.replace_text("r");
    }),
    ("revealed", |s| { demo(s); s.revealed = true }),
];

fn demo(s: &mut State) {
    s.saved.snippets = vec![
        crate::Snippet { name: "Work login".into(), text: "jane.doe@example.com".into(), hidden: false },
        crate::Snippet { name: "Server password".into(), text: "correct-horse-battery-staple".into(), hidden: true },
        crate::Snippet { name: "Address".into(), text: "1 Infinite Loop\nCupertino, CA".into(), hidden: false },
    ];
    s.saved.active = 1;
    s.name.replace_text("Server password");
    s.body.replace_text("correct-horse-battery-staple");
    s.permitted = true;
}

fn hex(s: &str) -> Color {
    rune::color::hex(s).unwrap_or(Color::WHITE)
}

fn ink(a: f32) -> Color {
    hex(INK).alpha(a)
}

fn kit() -> &'static Kit {
    static KIT: OnceLock<Kit> = OnceLock::new();
    KIT.get_or_init(|| {
        // Rune's neutral dark kit, with the brand green as its accent (switches, focus rings).
        let mut k = Kit::neutral(true);
        let (green, deep) = (hex(GREEN), hex(DEEP_GREEN));
        k.c.bg_accent = deep;
        k.c.text_accent = green;
        k.c.icon_accent = green;
        k.c.border_focus = green;
        k.c.border_active = green;
        k
    })
}

pub fn display_name(sn: &crate::Snippet, i: usize) -> String {
    let name = sn.name.trim();
    if name.is_empty() { format!("Snippet {}", i + 1) } else { name.to_string() }
}

/// A small key label, as in Clip's hint rows.
fn keycap(label: &str) -> El {
    row().h(20.0).px(6.0).radius(5.0).center_y().fill(ink(0.1)).child(text(label.to_string()).font(type_::LABEL).color(ink(0.8)))
}

fn hint(k: &str, what: &str) -> El {
    row().gap(6.0).center_y().child(keycap(k)).child(text(what.to_string()).font(type_::LABEL).color(ink(0.45)))
}

fn section(title: &str) -> El {
    text(title.to_string()).font(type_::SECTION).color(ink(0.45))
}

fn card(key: &str, rows: Vec<El>) -> El {
    let mut c = col().key(key.to_string()).w_full().radius(12.0).fill(hex(CARD)).border(1.0, hex(LINE)).clip_rounded(12.0);
    let n = rows.len();
    for (i, r) in rows.into_iter().enumerate() {
        c = c.child(r);
        if i + 1 < n {
            c = c.child(el().key(format!("{key}-sep-{i}")).w_full().h(1.0).fill(hex(LINE)));
        }
    }
    c
}

fn setting_row(key: &str, title: &str, detail: &str, end: El) -> El {
    row().key(key.to_string()).w_full().h(58.0).px(16.0).gap(12.0).center_y()
        .child(col().gap(3.0).grow(1.0).shrink()
            .child(text(title.to_string()).font(type_::TITLE).color(ink(1.0)))
            .child(text(detail.to_string()).font(type_::BODY).color(ink(0.5)).truncate()))
        .child(end)
}

/// Pins an element over its parent's whole padding box.
fn cover(e: El) -> El {
    e.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
}

/// The header: title, status and what the hotkey will type, over a slow mesh gradient.
fn top(s: &State) -> El {
    let hotkey = mac::hotkey_label(s.saved.key_code, s.saved.modifiers);
    let (dot, tint, label) = if !s.permitted {
        (AMBER, gfx::AMBER, "Needs Accessibility".to_string())
    } else if !s.saved.enabled {
        (AMBER, gfx::AMBER, "Hotkey off".to_string())
    } else {
        (GREEN, gfx::GREEN, "Ready".to_string())
    };
    let status_dot = el().size(7.0, 7.0).radius(3.5).fill(hex(dot))
        .child(cover(fx(gfx::BREATHE, [tint, 0.0, 0.0, 0.0])).radius(3.5).effect_bleed(18.0));
    let badge = row().key("badge").h(26.0).px(10.0).gap(8.0).radius(13.0).center_y().fill(Color::BLACK.alpha(0.35)).border(1.0, ink(0.08))
        .child(status_dot)
        .child(text(label).font(type_::LABEL).color(ink(0.8)));
    let name = crate::ui::display_name(s.active(), s.saved.active);
    let line = row().gap(8.0).center_y()
        .child(keycap(&hotkey))
        .child(text("types").font(type_::BODY).color(ink(0.5)))
        .child(text(name).font(type_::BODY).color(ink(1.0)).truncate());
    col().key("hero").w_full().radius(14.0).border(1.0, ink(0.07)).px(20.0).pt(18.0).pb(16.0).gap(12.0)
        .child(cover(fx(gfx::MESH, [0.0; 4])).radius(14.0))
        .child(row().w_full().gap(12.0).center_y()
            .child(text(crate::APP_NAME).font(DISPLAY).color(ink(1.0)))
            .child(spacer())
            .child(badge))
        .child(line)
}

fn permission_banner() -> El {
    let open = Button::new("Open Settings").variant(ButtonVariant::Contrast)
        .on_press(|_: &mut State| mac::open_accessibility_settings()).build(kit());
    card("permission", vec![setting_row(
        "permission-row",
        "Allow Accessibility",
        "rbb-keystroke needs it to see the hotkey and type for you.",
        open,
    )])
}

fn snippet_row(s: &State, i: usize) -> El {
    let sn = &s.saved.snippets[i];
    let on = i == s.saved.active;
    let first_line: String = sn.text.lines().next().unwrap_or("").chars().take(80).collect();
    let preview = if sn.text.is_empty() {
        "Empty".to_string()
    } else if sn.hidden {
        MASK.to_string()
    } else {
        first_line
    };
    let copied_at = s.copied.as_ref().filter(|c| c.0 == i).map(|c| c.1).filter(|at| s.t - at < COPIED_FOR);
    let mut dot = el().size(8.0, 8.0).radius(4.0).fill(if on { hex(GREEN) } else { ink(0.18) });
    if on {
        dot = dot.child(cover(fx(gfx::GLOW, [gfx::GREEN, 0.7, 8.0, 0.0])).radius(4.0).effect_bleed(20.0));
    }
    let mut r = row().key(format!("snip-{i}")).w_full().h(ROW_H).px(16.0).gap(12.0).center_y()
        .fill(if on { ink(0.05) } else { Color::TRANSPARENT })
        .hover(ink(0.04))
        .role("radio").checked(on).label(display_name(sn, i)).focusable(true)
        .help("Click to pick and copy")
        .on_press_tx(move |s: &mut State, tx: &mut Tx| s.pick_and_copy(i, tx));
    if let Some(at) = copied_at {
        // A ripple from the dot, under the row's content.
        r = r.child(cover(fx(gfx::RIPPLE, [at as f32, gfx::GREEN, 20.0, 0.0])).key(format!("ripple-{i}")));
    }
    r = r.child(dot)
        .child(col().gap(3.0).grow(1.0).shrink()
            .child(text(display_name(sn, i)).font(type_::TITLE).color(if on { ink(1.0) } else { ink(0.8) }))
            .child(text(preview).font(type_::BODY).color(ink(0.45)).truncate()));
    if let Some(at) = copied_at {
        let pill = row().key(format!("copied-{i}")).h(20.0).px(8.0).radius(10.0).center_y().fill(hex(GREEN).alpha(0.16))
            .transition(Transition::opacity())
            .child(text("Copied").font(type_::LABEL).color(hex(GREEN)))
            .child(cover(fx(gfx::SPARKLES, [at as f32, gfx::GREEN, 0.0, 0.0])).radius(10.0).effect_bleed(30.0));
        r = r.child(pill);
    } else if i < DIGITS.len() && digits_usable(s.saved.modifiers) {
        r = r.child(keycap(&(i + 1).to_string()));
    }
    r
}

fn snippets(s: &State) -> El {
    let n = s.saved.snippets.len();
    let needle = s.filter.text.trim().to_lowercase();
    let shown: Vec<usize> = (0..n)
        .filter(|&i| needle.is_empty() || display_name(&s.saved.snippets[i], i).to_lowercase().contains(&needle))
        .collect();
    let mut out = col().key("snippet-list").w_full().gap(10.0);
    if n > VISIBLE_ROWS {
        out = out.child(TextInput::new(&s.filter).label("Filter snippets").placeholder(&format!("Filter {n} snippets"))
            .width(None)
            .on_edit(|s: &mut State| &mut s.filter)
            .build(kit()));
    }
    if shown.is_empty() {
        return out.child(card("snippets", vec![row().key("none").w_full().h(ROW_H).px(16.0).center_y()
            .child(text("No snippet names match.").font(type_::BODY).color(ink(0.45)))]));
    }
    let rows: Vec<El> = shown.iter().map(|&i| snippet_row(s, i)).collect();
    let many = rows.len() > VISIBLE_ROWS;
    let list = card("snippets", rows);
    out.child(if many {
        // 1 pt separators sit between rows; half a row peeks out to show there is more.
        let h = VISIBLE_ROWS as f32 * (ROW_H + 1.0) + ROW_H / 2.0;
        col().key("snippets-scroll").w_full().h(h).min_h(0.0).radius(12.0).clip_rounded(12.0)
            .scroll(ScrollSpec::default()).scroll_edge_fade(24.0).child(list)
    } else {
        list
    })
}

fn editor(s: &State) -> El {
    let k = kit();
    let name = TextInput::new(&s.name).label("Snippet name").placeholder("Name").width(None)
        .on_edit(|s: &mut State| &mut s.name)
        .on_change(|s: &mut State, _: &mut Tx| s.edited())
        .build(k);
    let hidden = s.active().hidden;
    let mut body = TextArea::new(&s.body).label("Text to type").placeholder("What the hotkey types")
        .width(None).auto_grow(4, 10)
        .on_edit(|s: &mut State| &mut s.body)
        .on_change(|s: &mut State, _: &mut Tx| s.edited());
    if hidden {
        body = body.secure().revealed(s.revealed);
    }
    let body = body.build(k);
    let delete = Button::new("Delete").variant(ButtonVariant::GhostMuted).disabled(s.saved.snippets.len() < 2)
        .on_press(|s: &mut State| s.delete_active()).build(k);
    let hide = Switch::new(hidden).label("Hide text").on_toggle(|s: &mut State| {
        let a = s.saved.active;
        s.saved.snippets[a].hidden = !s.saved.snippets[a].hidden;
        s.revealed = false;
        s.publish();
    }).build(k);
    let mut tools = row().w_full().gap(10.0).center_y().child(hide);
    if hidden {
        tools = tools.child(Button::new(if s.revealed { "Conceal" } else { "Show" }).variant(ButtonVariant::GhostMuted)
            .on_press(|s: &mut State| s.revealed = !s.revealed).build(k));
    }
    let count = if hidden && !s.revealed { String::new() } else { format!("{} characters", s.body.text.chars().count()) };
    tools = tools.child(spacer()).child(text(count).font(type_::LABEL).color(ink(0.4))).child(delete);
    col().key("editor").w_full().radius(12.0).fill(hex(CARD)).border(1.0, hex(LINE)).padding(16.0).gap(12.0)
        .child(name)
        .child(body)
        .child(tools)
}

fn settings(s: &State) -> El {
    let k = kit();
    let hotkey_end = if s.recording {
        let live = row().key("recording").h(24.0).px(10.0).radius(7.0).center_y().fill(hex(AMBER).alpha(0.1))
            .child(text("Press keys… (Esc)").font(type_::LABEL).color(hex(AMBER)))
            .child(cover(fx(gfx::ELECTRIC, [gfx::AMBER, 0.0, 0.0, 0.0])).radius(7.0).effect_bleed(14.0));
        row().gap(10.0).center_y()
            .child(live)
            .child(Button::new("Cancel").variant(ButtonVariant::GhostMuted).on_press(|s: &mut State| s.toggle_recording()).build(k))
    } else {
        let mut r = row().gap(8.0).center_y().child(keycap(&mac::hotkey_label(s.saved.key_code, s.saved.modifiers)));
        if s.saved.key_code != 9 || s.saved.modifiers != crate::DEFAULT_MODS {
            r = r.child(Button::new("Reset").variant(ButtonVariant::GhostMuted).on_press(|s: &mut State| {
                s.saved.key_code = 9;
                s.saved.modifiers = crate::DEFAULT_MODS;
                s.publish();
            }).build(k));
        }
        r.child(Button::new("Change").variant(ButtonVariant::Neutral).on_press(|s: &mut State| s.toggle_recording()).build(k))
    };
    let speed = SegmentedControl::new(&SPEEDS.map(|(l, _)| l), SPEEDS.iter().position(|(_, ms)| *ms == s.saved.delay_ms)).fit()
        .on_pick(|s: &mut State, i, _| {
            s.saved.delay_ms = SPEEDS[i].1;
            s.publish();
        })
        .build(k);
    card("settings", vec![
        setting_row("hotkey", "Hotkey", "Types the selected snippet.", hotkey_end),
        setting_row("enabled", "Hotkey on", "Turn it off without quitting.",
            Switch::new(s.saved.enabled).hide_label().label("Hotkey on").on_toggle(|s: &mut State| {
                s.saved.enabled = !s.saved.enabled;
                s.publish();
            }).build(k)),
        setting_row("speed", "Typing speed", "Slower if letters go missing.", speed),
        setting_row("menu-bar", "Menu bar only", "No Dock icon. Open this window from the menu bar.",
            Switch::new(s.saved.menu_bar_only).hide_label().label("Menu bar only")
                .on_toggle(|s: &mut State| s.set_menu_bar_only(!s.saved.menu_bar_only)).build(k)),
    ])
}

fn footer(s: &State) -> El {
    let mods = mac::hotkey_label(0xFFFF, s.saved.modifiers);
    let mods = mods.trim_end_matches(&mac::key_name(0xFFFF)).to_string();
    let mut r = row().key("footer").w_full().h(28.0).gap(16.0).center_y();
    if s.copied.is_some() && s.clears_in > 0 {
        let clear = Button::new("Clear now").variant(ButtonVariant::GhostMuted).on_press(|s: &mut State| s.clear_clipboard()).build(kit());
        return r
            .child(row().key("clip").gap(8.0).center_y().transition(Transition::opacity())
                .child(el().size(6.0, 6.0).radius(3.0).fill(hex(GREEN)))
                .child(text(format!("On the clipboard · clears in {}s", s.clears_in)).font(type_::LABEL).color(ink(0.6))))
            .child(spacer())
            .child(clear);
    }
    if digits_usable(s.saved.modifiers) && s.saved.snippets.len() > 1 {
        r = r.child(hint(&format!("{mods}1–9"), "pick a snippet"));
    }
    r.child(spacer()).child(hint("⌘W", "hide to menu bar"))
}

pub fn view(s: &State, _: &mut Cx<State>) -> El {
    let k = kit();
    let add = Button::new("New").variant(ButtonVariant::GhostMuted).on_press(|s: &mut State| s.add()).build(k);
    let mut body = col().key("body").w_full().gap(14.0)
        .child(top(s));
    if !s.permitted {
        body = body.child(permission_banner());
    }
    body = body
        .child(row().w_full().center_y().child(section("Snippets")).child(spacer()).child(add))
        .child(snippets(s))
        .child(section("Selected snippet"))
        .child(editor(s))
        .child(section("Settings"))
        .child(settings(s));
    let page = col().w_full().h_full().fill(hex(BG)).padding(28.0).pt(40.0).gap(14.0)
        .child(cover(fx(gfx::GRAIN, [0.0; 4])))
        .child(col().key("page-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(body))
        .child(footer(s));
    rune_kit::root(page, Vec::new())
}
