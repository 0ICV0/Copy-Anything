<p align="center">
  <img src="docs/images/banner.svg" alt="Copy Anything — a clipboard shelf on the edge of your screen" width="100%" />
</p>

<h1 align="center">Copy Anything</h1>

<p align="center">
  <b>A clipboard shelf that lives on the edge of your screen.</b><br/>
  Move your pointer to the edge and it opens. Everything you copy is there, ready to paste or drag into any app.<br/>
  Or press <b>Alt + C</b>
</p>

<p align="center">
  رفّ حافظة يعيش على حافة شاشتك. قرّب المؤشر من الحافة فيفتح، وكل ما نسخته جاهز للصق أو السحب لأي تطبيق.
</p>

> [!NOTE]
> Copy Anything is an independent, native-Rust rebuild inspired by the open-source [Edge-Drop](https://github.com/Deepender25/Edge-Drop). It is not affiliated with Edge-Drop, Microsoft, or the Microsoft Edge browser. See [LICENSE](LICENSE) and [NOTICE.txt](NOTICE.txt).

## Why Copy Anything

Getting something you copied earlier usually means stopping what you're doing: open `Win+V`, arrow through a list, or dig into a tray menu. Copy Anything keeps your clipboard history on the edge of the screen instead, out of the way until you reach for it — as a single ~5.5 MB native Rust executable. No Electron, no WebView, and it stays light on CPU and GPU while idle.

| 1. Copy anything | 2. Point at the edge | 3. Click or drag |
|---|---|---|
| Text, links, images, screenshots and files land on the shelf as you copy them. A liquid-glass tab grows out of the edge bar to confirm each copy. | The shelf opens with a spring when your pointer reaches the edge, and closes when you leave. | Click a card to paste it into the app you're in, or drag it — even four screenshots at once — into any window. |

## Screenshots

> Previews drawn from the app's own design tokens; the live UI is identical in layout, colors and Arabic-first labels.

<p align="center">
  <img src="docs/images/shelf-open.svg" alt="The shelf open in portrait, Arabic UI" width="330" />
  <img src="docs/images/edge-closed.svg" alt="Closed edge bar with the liquid-glass copy indicator" width="560" />
</p>

<p align="center"><b>Open, in portrait</b> — filter tabs, search, and cards for text, links, images, colors and files. &nbsp;·&nbsp; <b>Closed</b> — only a slim edge bar; the copy indicator grows out of it.</p>

<p align="center">
  <img src="docs/images/settings.svg" alt="Settings in landscape on the top edge" width="92%" />
</p>

<p align="center"><b>Settings</b> — landscape cards on the top edge: behavior, position and appearance, with launch-at-login, fullscreen pause, the copy indicator and a rebindable global shortcut.</p>

<p align="center">
  <img src="docs/images/emoji.svg" alt="Emoji picker" width="300" />
  <img src="docs/images/themes.svg" alt="Five themes" width="640" />
</p>

<p align="center"><b>Emoji</b> — 1,906 symbols with Arabic/English search, skin tones and flags. &nbsp;·&nbsp; <b>Themes</b> — original dark, light, night blue, forest and pink, each a full designed palette.</p>

## Features

**The shelf**
- Opens from the left, right or top edge of any display, and remembers that display across restarts. `Alt+C` toggles it (rebindable in Settings; falls back to `Ctrl+Alt+C` if taken).
- Tune the trigger zone, open delay, shelf height, alignment and card width. Hover opening can be turned off.
- Never takes keyboard focus from the app you're in, so clicking a card pastes straight into it.
- Stays out of fullscreen games, videos and presentations; capture pauses while the PC sleeps or is locked.
- Launch at login, tray icon that adapts to light/dark taskbars, and a welcome tour in your language.

**Everything you copy**
- Text and rich text (with *Paste as plain text*), links with readable offline titles, images and screenshots, files and folders, color codes as swatches, spreadsheet cells as real tables, and code with syntax highlighting.
- Copying something again moves it to the top with a ×N count. A copy indicator confirms every capture.
- Right-click any card for the actions that fit it: paste, copy, note, name, tags, pin, preview, delete — plus per-kind actions like copying a color as HEX/RGB/HSL or a link without tracking parameters.
- Undo a delete with `Ctrl+Z`. Noted, named, tagged and pinned cards are never auto-deleted.

**Drag and drop**
- Drag in files, folders, links, text and web images; the shelf opens into a drop zone as your drag reaches the edge.
- Drag out any card into any app. Stacks hold up to 10 items: drop a card onto another to combine, drag an item to the light on the screen edge to split it back out.
- Multi-select text, links, colors, images and files, then paste or drag them together.

**Find and organize**
- Search across text, file names, link titles, notes and tags — with Arabic-aware folding — and filter by type, including a Colors tab.
- Full-size preview beside the shelf, an emoji picker, and complete keyboard navigation.
- Every string translated into 31 languages, Arabic first, with mixed RTL/LTR handled throughout. Thmanyah typeface support with a font picker in Appearance.

**Light by design**
- One native Rust binary (~5.5 MB), no Electron or Node runtime.
- Idle-aware polling that backs off with distance, stillness and battery state; painting is clipped to what changed, so an idle shelf costs effectively nothing.

## Download & build

Copy Anything runs on Windows 10 and 11 (64-bit). Build it from source with stable `x86_64-pc-windows-msvc` Rust and the Visual Studio 2022 MSVC x64 tools with the Windows SDK:

```powershell
cargo test --offline
cargo build --offline --release
```

The binary is `target/release/CopyAnything.exe`. Run it with `--demo` for sample data without listening to the clipboard. Keep `build.rs`, `assets`, `src`, `tests`, `Cargo.toml` and `Cargo.lock` together; the build embeds the app icon and version resource.

The source repository excludes proprietary font binaries. Install your licensed fonts locally, or extract the official [Thmanyah family](https://font.thmanyah.com/) into `Downloads/Compressed/Thmanyah-Font-Family`. The app falls back to available Windows typefaces.

## Shortcuts

| Shortcut | Action |
|---|---|
| `Alt+C` | Open / close the shelf (rebindable) |
| `Ctrl+F` | Search |
| `↑` `↓` `←` `→` / `Tab` | Move between cards |
| `Enter` | Paste the focused card |
| `1`–`9` | Paste by position |
| `Ctrl+C` / `Delete` | Copy / delete the focused card |
| `Ctrl+A` / `Ctrl+Space` | Select all / toggle selection |
| `Ctrl+Z` | Undo the last delete |
| `Esc` | Close menus, preview, then the shelf |

## Privacy

Your history stays on your PC. Saved history is encrypted locally with Windows DPAPI; nothing is sent anywhere, and link cards are built offline without fetching. Password-manager clipboard tags (KeePass, Bitwarden, 1Password) and cloud-clipboard opt-outs are respected, and incognito/pause stops capture instantly. Temporary exported images may be stored unencrypted — check the privacy and startup preferences before copying confidential material.

## License

Apache-2.0. Copy Anything is an independent port/rebuild of [Deepender25/Edge-Drop](https://github.com/Deepender25/Edge-Drop); the original [LICENSE](LICENSE) and [NOTICE.txt](NOTICE.txt) are kept, along with [Phosphor-LICENSE.txt](Phosphor-LICENSE.txt) for the icon set.
