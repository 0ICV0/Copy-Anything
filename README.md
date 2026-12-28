# Copy Anything

Independent Windows x64 port of [Deepender25/Edge-Drop](https://github.com/Deepender25/Edge-Drop), based on GitHub main 0ce5c73. The upstream repository is only needed to regenerate the localized labels or vector icon data. See LICENSE and NOTICE.txt.

## Windows 0.4.7

Press **Alt+C** or use the tray icon to open the shelf. If the shortcut is taken, the app tries **Ctrl+Alt+C**. Run with `--demo` for sample data without listening to the clipboard. Normal mode saves clipboard history locally with Windows DPAPI and can start at login. Check privacy and startup preferences before copying confidential material. Temporary exported images may be stored unencrypted.

The independent copy indicator previews when enabled or restyled in Appearance. Green confirms capture. Amber indicates an advertised format could not be saved after retries. Fullscreen protection, pause and the indicator setting are respected.

Side docks show square image cards in standard view. Expand a single image or plain text card to open a separate rounded preview beside the shelf. Click the expansion button again to collapse it.

### الاستخدام

على الحافة اليمنى أو اليسرى، اختر العرض العادي للبطاقات المربعة. اضغط على سهمَي التكبير لفتح المعاينة بجانب السجل أو إغلاقها.

افتح اللوحة من أيقونة التطبيق بجانب الساعة أو بالضغط على Alt+C. فعّل مؤشر النسخ من إعدادات المظهر. غيّر شكل المؤشر لمعاينته. عند النسخ تظهر علامة خضراء عند نجاح الحفظ أو تنبيه برتقالي إذا تعذّر حفظ محتوى مدعوم بعد عدة محاولات. يعطّل وضع التخفي حفظ المنسوخات الجديدة.

### Fonts

The source repository excludes proprietary font binaries. Install your licensed fonts locally or extract the official [Thmanyah family](https://font.thmanyah.com/) into Downloads/Compressed/Thmanyah-Font-Family. The app falls back to available Windows typefaces.

## Build

Install stable x86_64-pc-windows-msvc Rust and the Visual Studio 2022 MSVC x64 tools with Windows SDK. The Cargo build uses rc.exe to embed the application icon. No Electron or Node runtime is required. Keep build.rs, assets, src, tests, Cargo.toml and Cargo.lock together.

    cargo test --offline
    cargo build --offline --release

The binary is target/release/CopyAnything.exe. Run the tests using synthetic fixtures before interacting with any clipboard. The integration tests import the same modules as the executable, so test names repeated across targets represent the same checks.

## Acceptance checks

1. Open the sample shelf in Arabic with Windows display scaling at 100% and 150%. Check punctuation, long filenames, text mixed with numbers and web addresses.
2. Select four separate screenshot cards out of chronological order, add one more unrelated copy and drag the selection. Verify the four PNGs and selection order at the destination.
3. Save an Arabic note and pin another card, clear history and reopen. Confirm the protected cards survive.
4. Check ignored clipboard tags, pause, encrypted restart, and a damaged history database using disposable data.
5. Verify that application exit releases its shortcut and tray icon. Check idle memory after closing a preview. Compare only matching workloads.
