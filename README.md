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

Early. The scan, the cleaner, the window, the icon and the screenshots are here, with tests. The
add-on listing comes next.

## Build and try

```
cargo test
cargo run
```

The window opens and scans straight away; nothing is deleted until you press **Free up space** and
confirm. `rustysweep.exe --scan` is the read-only command line view: it prints what it would
clean, grouped, with sizes.

## The window

One number, one button. The big figure is what you can free right now and **Free up space** opens
a confirmation that names the amount, then frees it. The line under it counts the files looked at
and how long the scan took (three to four seconds here, on 430,000 files). The list under **Recommended** shows what
that button will clean, grouped by kind, with the small things folded into one line; **All items**
shows every cache the scan found, each with its own box, including the developer caches and the
Recycle Bin that stay off by default.

**Fast scan** sizes the caches from each drive's file table (NTFS's own index of names and
sizes) instead of opening every folder: one sequential read, where the ordinary scan is tens of
thousands of folder opens. On a spinning disk, and on volumes with millions of files, that is
many times faster; on a fast SSD with only a few hundred thousand files the ordinary scan is
already quick, and the line under the number always shows the time it really took. Windows asks
for administrator rights once for it (the file table needs them); if they are not given, or the
drive is not NTFS, the ordinary scan runs instead. Where rustyfiles' own administrator helper is
switched on (rustyfiles Settings, Advanced), RustySweep asks that helper instead and nothing
prompts at all.

It speaks plainly: programs are named the way a person names them, a browser that is open is
described as open with the amount closing it would free (and coming back to the window after
closing it scans again), and the result says how much was freed and how much room the drive has
now, with the clean log path for when you want receipts. The look, colours, font, text size,
language and material follow rustyfiles (see below).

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

The window in rustyfiles' dark look and its light look, both over HyperGlass (accent `#5CA9E3`),
on a Windows 11 PC:

| Dark | Light |
|---|---|
| <img src="assets/screenshot-dark.png" alt="RustySweep, dark"> | <img src="assets/screenshot-light.png" alt="RustySweep, light"> |

## Licence

MIT.
