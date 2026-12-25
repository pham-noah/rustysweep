# RustySweep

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

Early. The scan and the cleaner are in `crates/rs-core` with tests; the binary answers `--scan`
on the command line. The window and the add-on listing come next.

## Build and try

```
cargo test
cargo run -- --scan
```

`--scan` is read-only. It prints what it would clean, grouped, with sizes.

## As a rustyfiles add-on

Installed from rustyfiles' add-on list, the program is `rustysweep.exe` with its settings in
`%APPDATA%\rustysweep` and its clean log in `%LOCALAPPDATA%\rustysweep\clean.log`. `--uninstall`
removes both. `--theme` and `--lang` are accepted and, once the window is there, followed.

## Licence

MIT.
