# Contributing to Copy Anything

The current Windows application is called **Copy Everything**. This repository keeps the original Copy-Anything URL and earlier releases.

## Testing changes

Use Windows x64, stable Rust (MSVC), the Visual Studio C++ build tools and the Windows SDK. The build script uses `rc.exe` for the executable icon and version.

```powershell
cargo test --locked --release -j 1 -- --test-threads=1
cargo build --locked --release -j 1
.\target\release\CopyEverything.exe --demo --top --glass
```

For graphics changes, include the Windows display scale, GPU, dock edge, theme, language and steps to reproduce. Test both reading directions. Use demo data for screenshots; check the desktop behind transparent areas too.

Optional desktop tests display synthetic patterns and exercise the renderer. The clipboard integration test runs in a child process with its own Windows station and desktop.

```powershell
cargo test --locked --release -j 1 --bin CopyEverything -- --ignored --test-threads=1
```

## Translations

Generated tables are checked in. Edit `tools/glass_labels.json` for glass-mode strings. To regenerate, use a separate local checkout of [Edge-Drop at 0ce5c73](https://github.com/Deepender25/Edge-Drop/tree/0ce5c73) and run `python tools/import_labels.py PATH_TO_CHECKOUT` from this repository. Inspect the resulting diff before committing.

## Private data

Keep clipboard history, diagnostics, transfer files, user paths, private fonts and credentials out of issues and patches. Report sensitive issues through GitHub's private vulnerability reporting option when available.
