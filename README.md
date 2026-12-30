<p align="center">
  <img src="assets/rustysweep-256.png" width="128" alt="RustySweep">
</p>

<p align="center">
  <b>A disk cleaner for Windows that only frees what comes back by itself.</b><br>
  Browser, Electron and WebView2 caches, shader caches, temp files and package caches, found by the way
  programs lay their folders out, never history, cookies, passwords or your own files.<br>
  A standalone Windows app written in Rust, also listed in the rustyfiles add-on store.<br>
  Beside the cleaner it has a Usage page with the size of every folder on each fixed drive, a
  Memory page that shows what is using RAM and which program keeps asking for more, and a Startup
  page that switches sign-in programs the way Task Manager does.
</p>

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>Under 1 s</h3>to scan again<br><sub>3–4 s the first time, after that only what changed</sub></td>
    <td align="center" width="25%"><h3>One number</h3>then one button<br><sub>Free up space, confirm, done</sub></td>
    <td align="center" width="25%"><h3>0</h3>profile files touched<br><sub>history, cookies, passwords stay</sub></td>
    <td align="center" width="25%"><h3>No admin</h3>rights ever asked<br><sub>runs as you, from its own folder</sub></td>
  </tr>
</table>

<p align="center">
  <a href="https://github.com/pham-noah/rustysweep/releases/latest"><img src="https://img.shields.io/github/v/release/pham-noah/rustysweep?style=for-the-badge&logo=github&color=2DD4BF" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/Windows-11%20x64-0078D4?style=for-the-badge&logo=windows11&logoColor=white" alt="Windows 11 x64">
  <img src="https://img.shields.io/badge/Rust-native-171717?style=for-the-badge&logo=rust&logoColor=white" alt="Rust">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-2EA44F?style=for-the-badge" alt="MIT License"></a>
  <a href="https://github.com/gelenmedya/rustyfiles"><img src="https://img.shields.io/badge/rustyfiles-add--on-232326?style=for-the-badge" alt="rustyfiles add-on"></a>
  <a href="https://rustyard.store/apps/rustysweep/"><img src="https://rustyard.store/badge.svg" alt="Listed on Rustyard" height="28"></a>
</p>

<p align="center">
  <a href="https://github.com/pham-noah/rustysweep/releases/latest"><img src="https://img.shields.io/badge/Get_it_in_rustyfiles-Settings_%E2%80%BA_Add--ons-2DD4BF?style=for-the-badge" alt="Install from rustyfiles Settings, Add-ons"></a>
</p>

<p align="center">
  <a href="https://github.com/pham-noah"><img src="https://img.shields.io/badge/GitHub-pham--noah-181717?style=for-the-badge&logo=github" alt="Noah on GitHub"></a>
  <a href="https://github.com/pham-noah/rustysweep"><img src="https://img.shields.io/badge/Source_code-181717?style=for-the-badge&logo=git&logoColor=white" alt="RustySweep source code"></a>
  <a href="https://discord.gg/tz42eZyNtD"><img src="https://img.shields.io/badge/Discord-join-5865F2?style=for-the-badge&logo=discord&logoColor=white" alt="Join the Discord"></a>
</p>

<p align="center">
  <img src="assets/screenshot-dark.png" alt="RustySweep over HyperGlass in the dark look" width="100%">
</p>

<p align="center">
  <a href="#what-it-frees"><b>What it frees</b></a> ·
  <a href="#screenshots"><b>Screenshots</b></a> ·
  <a href="#safe-by-design"><b>Safe by design</b></a> ·
  <a href="#as-a-rustyfiles-add-on"><b>Add-on</b></a> ·
  <a href="#build-and-run"><b>Build</b></a>
</p>

## What it frees

- browser caches: Chromium browsers (Chrome, Edge, Brave, Helium, …), Firefox and its forks
- Electron apps and WebView2 folders
- shader caches (NVIDIA, AMD, Intel, DirectX)
- Temporary files nobody has touched for 7 days (`rustyfiles-arsiv` is never touched), crash dumps and the Windows Error Reporting queue
- package and tool caches (uv, npm, pip, cargo, Gradle, Go, NuGet, Yarn, pnpm, Electron, Dart pub,
  Playwright browsers, the VS Code C++ cache, JetBrains IDE caches), unchecked by default
- the Recycle Bin stays off unless you tick it

Programs are found by the layout of their folders, not by a list of names, so a fork or a renamed
build is still picked up. Sizes come from the directory listing itself (no second lookup per file),
walked by eight threads a step below normal priority, so the window stays smooth while they run.

A repeat scan does not list untouched caches or the two `AppData` trees again. The last scan
leaves, in `%LOCALAPPDATA%\rustysweep\sizecache.bin`, each item's numbers and the file reference
numbers of the folders it counted, the folders the search walked and where the volume's NTFS change
journal stood. The next scan asks the journal what happened since, without administrator rights and
without file names: an item none of the records point into answers from the cache with no folder
opened, and an item the journal names is walked again, so a file rewritten in place is still
noticed. The search for browsers, Firefox profiles and WebView2 folders is skipped the same way
while no folder it listed gained or lost a subfolder; what it found is then read again cheaply,
one folder per browser. A folder that would not open is tried again each time, and if it opens the
search runs. A volume whose journal cannot answer (not NTFS, a journal never created or wrapped
past the saved position) is walked as before. What is deleted and what the result reports always
come from the cleaner itself. `RUSTYSWEEP_NO_CACHE=1` turns the cache off, and `--uninstall`
removes it with the rest of the program's data.

## Memory and startup

Two more pages sit beside the disk cleaner, in the same window.

**Memory** answers where the RAM went, read-only and without administrator rights. It shows the
machine's totals as one bar, in use, cached and free, where in use plus cached plus free is the
whole of physical memory, then committed memory against its limit and the two kernel pools. Under
that, the fourteen programs asking for the most private memory, largest first, each with its own
icon from its exe (or its first letter where Windows gives none). Private memory is
what a program has committed, including what Windows has paged out; a working set only says what
happens to be in RAM this second. The page samples every two seconds while it is open, so a
program that keeps asking for more while you watch gets a chip with how much it has taken since
you opened the page. It has to be up at least 64 MB and a quarter of where it started, and still
be near its high, so a build that grew and let go again is not named. Nothing here trims a working
set or empties the standby list: those move pages to the standby list or the page file, where the
next click faults them straight back in. Leaving them out is the point.

**Startup** lists what Windows starts when you sign in: the `Run` keys for your account, for all
users and the 32-bit one, and the two Startup folders. Each entry has a switch that writes the
same 12-byte `StartupApproved` stamp Task Manager writes (state byte 2 for on, 3 for off, then the
time it was switched off). Windows reads that stamp, so a switched-off entry stays in its place,
Task Manager and Settings show the same state, and nothing is ever deleted: flip the switch or
use Task Manager and the entry is exactly as it was. Entries that start for every account live
under `HKEY_LOCAL_MACHINE` and need an administrator, so they are listed with a lock and no
switch; the rest are switched as you, with no elevation.

## Folder usage

**Usage** shows where the space on a fixed drive went. Pick a drive and RustySweep reads every
folder once, read-only, showing how many folders and files it has seen so far; **Stop** ends the
walk early and says so. It then lists the folders largest first with their size, their share of
the folder above (`Users 250 GB 64%`), and a bar; click a folder to open it and click a name in
the breadcrumb to go back. Everything comes from the one walk, so opening a folder is instant.
Links are never followed, nothing on the page can be deleted, and a walk stops itself after ten
minutes. While a drive is read the biggest folders show up live. The tree is saved per drive in
`%LOCALAPPDATA%\rustysweep`; the next scan asks the NTFS change journal what changed since and only
re-reads those folders, so a repeat scan takes seconds. Beside the list, **Biggest files on the
drive** names the 200 largest files (click one to show it in Explorer) and **File types** ranks
the extensions that take the most room; type in **Filter folders** to narrow the open folder to
the names that match. A second scan also says how the drive changed since the saved one
(`Last scan: +1.2 GB since 2026-12-29`) and marks the top folders that grew. **Treemap** draws
the open folder as tiles sized by bytes and coloured by rank, the largest subfolders nested
inside their parent; hover a tile for its full path and its share of the folder above, click
a tile to zoom into that folder and the breadcrumb to go back.
`rustysweep --usage C:\` prints the same
tree from a command line (`--depth N`, `--json`).

## Settings

**Settings** has an accent colour (seven choices; Default uses the accent of the look it starts
with), a **Look** row (Dark, Light or HyperGlass; the starting one is picked for you the first
time, then the setting owns it), a **Visual effects** switch (glows, shadows and motion
on or off, for machines short on memory), and an administrator fast scan for Usage. With the fast scan on, Usage asks Windows for administrator
permission and reads the drive's file table directly, listing a whole drive in seconds instead
of minutes; the fast scan only reads names and sizes, changes nothing and deletes nothing, and
if the permission prompt is declined the normal scan runs. A second switch, **Faster Disk scans
(administrator)**, does the same for the Disk page: the caches on the system drive are sized
from its file table in one read instead of walking every folder, while caches with an age rule
and caches on other drives are still walked. Both are off by default, and the normal scan never
asks for administrator rights. Choices live in `%APPDATA%\rustysweep\settings.json`.

## Large files and the weekly clean

**Large files** lists the files over 50 MB in your own folder, largest
first, with the folder each one is in. Nothing on that page can be deleted; it answers where the
space went when no cache explains it. The walk stops after 20 seconds and says so if it did not
reach the end.

The Disk page has a **Clean every Sunday** switch at the foot of the card. Turning it on
registers one task in Windows Task Scheduler that runs `rustysweep --clean` every Sunday at noon
as you, with no administrator rights; turning it off removes the task, and `--uninstall` removes
it too. `rustysweep --schedule on` or `off` does the same from a command line, and `status` says
which way it is set.

## Screenshots

The window in the dark look and the light look (accent `#5CA9E3`), on the Disk, Usage,
Memory, Startup and Settings pages:

| Dark | Light |
|---|---|
| <img src="assets/screenshot-dark.png" alt="RustySweep, Disk, dark"> | <img src="assets/screenshot-light.png" alt="RustySweep, Disk, light"> |
| <img src="assets/screenshot-usage-dark.png" alt="RustySweep, Usage, dark"> | <img src="assets/screenshot-usage-light.png" alt="RustySweep, Usage, light"> |
| <img src="assets/screenshot-memory-dark.png" alt="RustySweep, Memory, dark"> | <img src="assets/screenshot-memory-light.png" alt="RustySweep, Memory, light"> |
| <img src="assets/screenshot-startup-dark.png" alt="RustySweep, Startup, dark"> | <img src="assets/screenshot-startup-light.png" alt="RustySweep, Startup, light"> |
| <img src="assets/screenshot-settings-dark.png" alt="RustySweep, Settings, dark"> | <img src="assets/screenshot-settings-light.png" alt="RustySweep, Settings, light"> |

Disk, Usage, Memory, Startup and Settings, row by row. The shots use Mica for the dark look and
a solid ground for the light one, because a translucent material has no backdrop behind it in a
window-only capture.

One number, one button. The big figure is what can be freed right now; **Free up space** asks to
confirm the amount and then frees it. Under it the line counts what was looked at and how long the
scan took. While a clean runs, the figure counts what has been freed so far, a bar fills as the
scan's estimate is worked off, and the line above the bar names the cache being cleaned and how
many files have gone. **Recommended** shows what the button will clean, grouped by kind with the
small things folded into one line; **All items** shows every cache the scan found, each with its
own box.

Programs are named the way a person names them (Steam, NVIDIA App, Epic Games, Discord), an open
app is described as open with the amount closing it would free, and the result says how much was
freed and how much room the drive has now, with the clean log path for receipts.

Under the number the window adds up what earlier cleans freed from that log and the date of the
last one. Every row, in **Recommended** and in **All items**, has a **Never clean this** control:
a cache set that way is left out of the number, out of Recommended and never cleaned, and the
choice is remembered in `%APPDATA%\rustysweep\settings.json` until **Clean it again** puts it back.

## Safe by design

- Only cache folders that rules name in full are ever deleted; a protected-path check refuses
  anything else.
- Profile data is never touched: tests check that history, cookies, passwords and sessions are
  byte-identical after a full clean.
- A program that is running is skipped whole, with the amount closing it would free. The check is
  made again right before anything is deleted, so a program opened after the scan keeps its cache.
- Temporary files go only when nothing has changed them for 7 days, judged by the later of when
  the file was created and when it was last written (a file unpacked from a zip keeps the date it
  had in the package); a folder is removed only when it is left empty, so a folder still holding
  a newer file stays as it is, and `rustyfiles-arsiv` (rustyfiles' archive editor folder in Temp)
  is never counted or cleaned.
- Links (junctions, symlinks) are never followed, so a cache that points elsewhere cannot lead the
  cleaner out of its folder.
- Every clean is written to `%LOCALAPPDATA%\rustysweep\clean.log`; past 8 MB the next clean
  rolls it to `clean.1.log` and starts a fresh one. The running total under the number lives in
  `clean.receipt` beside it, so the total survives the roll.
- A cache you marked **Never clean this** is never counted and never handed to the cleaner, whatever
  else is ticked.

## Feedback and bug reports

Settings has a **Help and feedback** section with two buttons. **Report a bug** and **Send
feedback** both put a diagnostics block on the clipboard (RustySweep version, Windows build, the
settings that change behaviour, and the last lines of `clean.log` and `ui.log` with your folder
name replaced by `%USERPROFILE%`) and open the GitHub new-issue page with the block filled in.
Nothing is posted by RustySweep itself: the page opens in your browser and you can read and edit
it before submitting. The repository keeps bug report and feedback issue templates under
`.github/ISSUE_TEMPLATE`.

## As a rustyfiles add-on

RustySweep is listed in rustyfiles' add-on store (Settings › Add-ons): one click installs it, one
click removes it. Installed that way it is `rustysweep.exe` with its settings in
`%APPDATA%\rustysweep` and its clean log and `ui.log` in `%LOCALAPPDATA%\rustysweep`;
`--uninstall` removes both folders and anything it turned on itself (the weekly clean task and
the Start with Windows entry). Start with Windows is off unless you turn it on in Settings, and
the window points its entry at the current copy after an update. It asks for administrator rights
only for the two fast scans you switch on, and sends nothing over the network; besides its own
folders, the caches you asked it to clean, the on/off stamps you set on a startup entry yourself
and, when switched on, the Start with Windows entry and one Task Scheduler task, it leaves
nothing behind.

The window follows rustyfiles' look: `look.json` (two folders above the program, or `RUSTYFILES_LOOK`)
is read at start and watched while the window is open, so a theme, accent, colour, font, text size,
language or material change shows up without a restart. HyperGlass is asked for with
`"material": "glass"` and falls back to Mica, Acrylic or a solid fill where it cannot run.
`--theme <system|light|dark|black>` and `--lang <code>` are the fallback when there is no look file
(English, Turkish, German, Spanish and Korean in the window; other languages fall back to English).

## Community

Questions, ideas, or a cache RustySweep missed: [join the Discord](https://discord.gg/tz42eZyNtD),
open an [issue](https://github.com/pham-noah/rustysweep/issues), or find more from
[Noah on GitHub](https://github.com/pham-noah). The source code lives at
[github.com/pham-noah/rustysweep](https://github.com/pham-noah/rustysweep).

## Build and run

```
cargo test
cargo run
```

The window opens and scans straight away; nothing is deleted until you press **Free up space** and
confirm. `rustysweep.exe --scan` is the read-only command line view: it prints what it would clean,
grouped, with sizes. `rustysweep.exe --clean` does the same clean without the window: it frees
what `--scan` marks as checked, leaves running programs and caches set to never clean alone,
writes the same clean log and prints what it did as `--json` or a short table. A release zip is
built by the repository's own workflow from a `vX.Y.Z` tag.

## Licence

MIT.
