<div align="center">
  <img src="assets/layers.png" width="86" alt="">
  <h1>Copy Anything</h1>
  <p><strong>Copy Everything · Glass edition</strong><br>Keep text, screenshots and files within reach at the edge of your Windows desktop.<br>رفّ للحافظة على حافة الشاشة، مع دعم العربية.</p>
  <p><a href="https://github.com/0ICV0/Copy-Anything/releases/latest/download/CopyEverything-Glass-Windows-x64.zip"><strong>Download for Windows x64 ↓</strong></a> · <a href="README.ar.md">العربية</a> · <a href="#try-it-without-your-clipboard">Try the demo</a></p>
  <a href="https://github.com/0ICV0/Copy-Anything/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/0ICV0/Copy-Anything?style=flat-square&color=147f82"></a>
  <img alt="Native Rust" src="https://img.shields.io/badge/native-Rust-343543?style=flat-square">
  <a href="LICENSE"><img alt="Apache 2.0" src="https://img.shields.io/badge/license-Apache--2.0-475683?style=flat-square"></a>
</div>

![Top shelf showing Arabic text, image cards and search](screenshots/shelf.png)

## Downloads

| Windows x64 | How it works |
|:--|:--|
| [**Portable ZIP**](https://github.com/0ICV0/Copy-Anything/releases/latest/download/CopyEverything-Portable-Windows-x64.zip) | Extract and run `CopyEverything-Portable.exe`. Settings and history stay in `Data` next to the app. Launch at sign-in is off by default. |
| [**Direct EXE**](https://github.com/0ICV0/Copy-Anything/releases/latest/download/CopyEverything.exe) | Run immediately, without installation. Uses `%LOCALAPPDATA%\RustDrop`. |
| [**Standard ZIP**](https://github.com/0ICV0/Copy-Anything/releases/latest/download/CopyEverything-Glass-Windows-x64.zip) | Same EXE with licences and notices. Extract before running. |

Exit other copies first. Portable history uses Windows DPAPI and may not open on another PC or account. Never share the `Data` folder.

## From copy to paste

1. **Run the chosen executable** from a writable folder. The release is unsigned. Check the SHA-256 on the release page before running it.
2. **Copy** a passage, screenshot or file as usual. Press **Alt + C** to open the shelf. You can change the shortcut in Settings.
3. **Choose a card** to paste it into your previous window. Use the copy icon to leave it on the clipboard instead. Pin frequent items or select several files to drag together.

## Inside the shelf

| | |
|:--|:--|
| **Read before pasting** | Expand a screenshot at its original aspect ratio, zoom selectable text, or copy a colour as HEX, RGB or HSL. |
| **Choose your edge** | Dock on the left, right or top. Pick Dark, Light or Glass. Glass offers Regular, Clear and Thick with an adjustable tint. |
| **Switch languages** | Search emoji in Arabic or English. The interface includes 31 locales, right-to-left layouts and adjustable text size. |

![Image preview attached to the top shelf](screenshots/preview.png)

<details open>
<summary><strong>Emoji picker</strong></summary>

![Colour emoji, category tabs, search and skin tones](screenshots/emoji.png)
</details>

<details>
<summary><strong>Appearance settings and side dock</strong></summary>

![Glass and type settings](screenshots/appearance.png)

<img src="screenshots/side.png" width="270" alt="Left edge shelf">
</details>

## Try it without your clipboard

From the extracted folder, run:

```powershell
.\CopyEverything.exe --demo --top --glass
```

Demo mode uses synthetic cards and skips clipboard monitoring and publishing. Omit `--top` for the left edge or replace it with `--right`. The screenshots above use demo data.

## Privacy and storage

Outside demo mode the app monitors the Windows clipboard. In the standard edition, launch at sign-in is enabled by default and can be turned off in Settings. Pause capture before copying secrets. Exclusion flags are respected, but applications do not always set them. History and image blobs are encrypted with Windows DPAPI in `%LOCALAPPDATA%\RustDrop` (portable: `Data` next to the executable). Preferences, diagnostics and files staged for drag and drop are separate. Do not share this folder with bug reports.

Glass samples a low-resolution image of the area behind the shelf or text reader when it opens. The sample stays in memory. Dark and Light skip sampling. GPU rendering uses [rust-glass](https://github.com/MasterKPG/rust-glass) alongside native Windows controls. Uncached emoji may briefly show loading dots.

## Build on Windows

Use stable Rust for `x86_64-pc-windows-msvc`, Visual Studio 2022 C++ build tools and the Windows SDK (including `rc.exe`).

```powershell
cargo test --locked -- --test-threads=1
cargo build --locked --release -j 1
```

The executable is `target\release\CopyEverything.exe`. For the portable edition, add `--features portable` to the build command and rename the output to `CopyEverything-Portable.exe`. This public build uses locally installed fonts, with Segoe UI always available. No thmanyah font files are distributed. See [contributing](CONTRIBUTING.md) for verification and translation updates.

## Credits and licensing

Independent Windows port based on [Deepender25/Edge-Drop at 0ce5c73](https://github.com/Deepender25/Edge-Drop/tree/0ce5c73). The Windows implementation uses Rust, Win32, Direct2D and rust-glass. This project is independent of the upstream authors.

[Apache 2.0](LICENSE) · [Notices](NOTICE.txt) · [Phosphor icons](Phosphor-LICENSE.txt)
