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

- **Parallel scanning** uses Win32 workers to analyze a selected fixed drive and compare potential duplicates.
- **Quick clean** appears when at least 10 MiB of recognized browser cache is available. It clears only those cache stores and skips detected locks, cookies, login data, and extensions.
- **Review all** lets you select categories before cleanup. Use **Files** to choose individual apps and installers in Downloads or duplicate copies to move to the Recycle Bin. You can see which original each copy matches. Emptying the bin, cleaning registry entries, and servicing Windows components each require a separate selection in a bulk review.
- **Quick Dopamine** hides Windows tips and app suggestions for the current account. **Restore suggestions** brings back the saved settings. **More options** lets you review further tweaks or select individual apps to remove from this account.
- **Native UI** uses Rust, `egui`, and `wgpu` with an animated storage matrix and SF Pro Rounded Heavy.
- **Updates** are checked once at launch. When a newer release is available, click the glowing green hammer above the storage matrix to open it on GitHub.

## Run

Building requires Windows 10/11 and Rust (MSVC toolchain). The executable embeds SF Pro Rounded Heavy from `assets/SF-Pro-Rounded-Heavy.otf`.

```powershell
.\r.ps1           # build & run (debug)
.\r.ps1 -Release  # build & run (release)
cargo test        # run unit tests
```
