# RustySweep

<img src="assets/rustysweep-256.png" width="112" alt="RustySweep icon">

A disk cleaner for Windows and an add-on for [rustyfiles](https://github.com/gelenmedya/rustyfiles):
it finds the space that comes back by itself and frees only that.

- browser caches (Chromium browsers, Firefox and their forks), Electron apps, WebView2 folders
- shader caches (NVIDIA, AMD, Intel, DirectX)
- Temporary files, crash dumps, the Windows Error Reporting queue
- package caches (uv, npm, pip, cargo, Gradle, Go, NuGet, Yarn, pnpm, Electron), unchecked by default

It finds programs by the way they lay their folders out, not by a list of names, and it never
touches history, cookies, passwords, sessions or your own files. A program that is running is
skipped whole. Links are never followed.

## Status

Early. The scan, the cleaner and the window are here, with tests. The add-on listing comes next.

## Build and try

```
cargo test
cargo run -- --scan
cargo run
```

`--scan` is read-only: it prints what it would clean, grouped, with sizes. Without arguments the
window opens and scans straight away; nothing is deleted until you press Clean and confirm.

## As a rustyfiles add-on

Installed from rustyfiles' add-on list, the program is `rustysweep.exe` with its settings in
`%APPDATA%\rustysweep`, its clean log in `%LOCALAPPDATA%\rustysweep\clean.log` and a short
`ui.log` beside it. `--uninstall` removes the settings and the log.

The window follows rustyfiles' look: `look.json` two folders above the program (`RUSTYFILES_LOOK`
when rustyfiles passes it) is read at start and watched while the window is open, so a theme,
accent, font, text size, language or material change shows up without a restart. HyperGlass is
asked for with `"material": "glass"`; while it starts, or where it cannot run, the window keeps
Mica, Acrylic or a solid fill. `--theme <system|light|dark|black>` and `--lang <code>` are the
fallback when there is no look file (English and Turkish in the window).

## Screenshots

The window in rustyfiles' dark look (accent `#5CA9E3`) and its light look, on a Windows 11 PC:

| Dark | Light |
|---|---|
| ![RustySweep, dark](assets/screenshot-dark.png) | ![RustySweep, light](assets/screenshot-light.png) |

## Licence

MIT.
