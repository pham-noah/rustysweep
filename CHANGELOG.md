# Changelog

## Unreleased

### Look and feel
- One full-height card per page, denser rows, Settings behind the gear.
- Premium pass: layered card shadows and accent wash, gradient primary buttons, accent tint on the active tab and selected drive, row cascade, bar growth, quiet buttons lift on hover.
- Scan rim light runs for every busy job (clean, Usage walk, large-file walk), not only the Disk scan.
- Disk rows show a pause badge or accent tick instead of sentences; the never-clean lock glows when set; the weekly clean is an animated switch with a sparkle.
- Disk: each app row shows the program's own icon where it can be found from the cache folders or the running processes, and the state is one badge beside the name (the duplicate leading mark is gone).
- Tab bar has a glyph for every tab; switching tabs slides and fades the page.
- Memory: cached is warm amber, free is faint neutral, in use is the accent.
- Usage: one ring instrument per drive with letter, percent and `used / total`; sweep animates when Visual effects is on.
- Startup: each program shows its own icon; switches slide.
- Memory: each program shows its own icon, the same tiles the Startup list uses, read off the UI thread.
- Settings: Look is Dark, Light or HyperGlass only (the look file picks the starting one on first run, the setting owns it after that). Language override (Automatic, English, Türkçe, Deutsch, Español, 한국어). Animations and effects cycle Full → Balanced → Off. Visual-effects legacy `reduced` still turns everything off.

### Usage analysis
- Treemap of the current folder: squarified tiles sized by bytes and coloured by rank, the biggest subfolders nested inside their parent as deep as they stay readable, labels cut to the room a tile has; click a tile to open that folder and the breadcrumb to go back.
- Sort the folder rows by size or by name.
- Open the current folder in Explorer.
- Export the current folder's children (`name,bytes`) to `Documents\rustysweep-usage-<drive>.csv`.
- Admin fast scan (MFT) stays opt-in behind a UAC prompt with automatic fallback; ordinary walk is already the parallel bulk-listing walk.
- File types: bytes per extension over the whole drive (lowercase, `no extension` for files without one), ranked largest first beside the biggest files.
- Biggest files on the drive: the 200 largest files, each opening Explorer on the file.
- Filter folders: type in the Usage header to narrow the open folder's rows to matching names.
- Compare: each scan is checked against the saved one (`Last scan: +X since <date>`) and top folders that grew get an `Up` chip.
- Saved Usage trees move to `RSUSE2`: file types, the largest files (with their folders) and the scan time are kept with the tree, so warm scans keep them and compare against the last one.

### Cleaner and settings
- Progress bar while cleaning (freed bytes, files cleaned, cache name).
- Large files page, weekly schedule, `--clean` and `--json`, clean log rotation and separate receipt, buffered log writes.
- Settings: Start with Windows (HKCU Run), Weekly clean day and hour picker, weekly clean summary message box (`notify`), Clear never-clean list, Clear history (logs, receipt, saved Usage trees), Reset to defaults, Update check switch (off by default; asks GitHub for the latest tag off-thread when on).
- Standalone wording: help, README and Settings no longer call RustySweep a rustyfiles add-on; it is listed in the rustyfiles add-on store.

## 0.1.4

- RustySweep is listed in the rustyfiles add-on store; Dart pub cache narrowed; safety rules for running installers and archive folders; scan/clean share one running-app check.
