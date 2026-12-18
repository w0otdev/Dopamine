<p align="center">
  <img src="assets/logo.png" width="96" alt="Dopamine" />
</p>

<h1 align="center">Dopamine</h1>

<p align="center">
  Fast native Rust disk analyzer and cleaner for Windows.
</p>

<p align="center">
  <img src="assets/preview.png" alt="Dopamine Preview" />
</p>

## Features

- **Fast parallel scan & clean**: Multi-threaded Win32 scanning and parallel deletion across fixed drives (`C:`, `D:`, ...).
- **One-click cleanup**: Defaults to **Clear all** safe caches, updaters, build artifacts, duplicates, Trash, and orphaned `HKCU` registry entries — or pick any category individually.
- **Zero-logout & extension safe**: Protects cookies, logins, tokens, extensions, and Service Workers, and skips active browser profiles until closed.
- **Pure native UI**: Built with Rust + `egui`/`glow` (zero WebView, HTML, or CSS).

## Run

Building requires Windows 10/11 and Rust (MSVC toolchain). The executable embeds SF Pro Rounded Heavy from `assets/SF-Pro-Rounded-Heavy.otf`.

```powershell
.\r.ps1           # build & run (debug)
.\r.ps1 -Release  # build & run (release)
cargo test        # run unit tests
```
