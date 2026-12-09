<p align="center"><img src="docs/icon.png" width="128" alt="rbb-keystroke icon"></p>

# rbb-keystroke

A small macOS menu bar app that types a saved snippet as real keystrokes when you press a hotkey. Because it sends key presses instead of pasting, it works where the clipboard doesn't: remote desktops, VMs, KVM consoles, BIOS screens and login prompts.

<p align="center"><img src="docs/screenshot.png" width="420" alt="rbb-keystroke window"></p>

## Features

- Several snippets, each typed with the hotkey (default ⌃⌥⇧V, rebindable) or picked with the hotkey modifiers + 1–9 or from the menu bar.
- Click a snippet to copy it to the clipboard; the clipboard clears itself after 30 seconds.
- Snippet text is kept in the macOS Keychain, not in a plain file. Snippets can be hidden so they're masked on screen.
- Filter and scroll for long lists.
- Optional menu-bar-only mode (no Dock icon).

## Install

1. Download `rbb-keystroke-<version>.zip` from [Releases](../../releases) and unzip it.
2. Move `rbb-keystroke.app` to Applications.
3. The app isn't notarized, so the first time, right-click it and choose **Open** (or run `xattr -dr com.apple.quarantine /Applications/rbb-keystroke.app`).
4. Grant Accessibility when asked (System Settings → Privacy & Security → Accessibility). macOS needs this for any app that sends key presses.

Requires macOS 11 or later on Apple Silicon.

## Build from source

```sh
./bundle.sh            # builds rbb-keystroke.app
open rbb-keystroke.app
```

Needs Rust (the toolchain is pinned in `rust-toolchain.toml`). Built with [Rune](https://github.com/anomalyco/rune).

---

Part of a set of little tools by [robboborben](https://robboborben.xyz/).
