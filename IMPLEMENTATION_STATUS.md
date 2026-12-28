# Status
| Phase | State |
|---|---|
| 1 Workspace and CI | Done |
| 2 Download engine | Mostly done |
| 3 Storage, queue, schedule | Done; no named queues or file-level duplicate detection |
| 4 Background and IPC | Done: separate engine process, per-user pipes |
| 5 Desktop interface | Mostly done, see below |
| 6 Browser extensions | First version |
| 7 Installer | Unsigned NSIS installers for x64 and ARM64 (ARM64 never run) |
| 8, 9 Hardening, benchmarks, release | Started: local benchmark only |

## Implemented and tested (Linux and Windows CI)
Segmented downloads, dynamic splitting, fallback without Range, empty files, pause/resume,
refreshed-URL resume, changed-file detection, retry with backoff, dropped connections, 429,
bad Content-Range, SHA-256, no-overwrite, filename sanitising, speed limit, concurrent downloads.

## Implemented, not tested
Proxy, redirects and https-to-http refusal, HTTPS itself (tests use local HTTP),
disk-space check, adaptive connection reduction, files over 100 GB (only the segment maths),
crash/reboot recovery (only clean pause is tested).

## Phase 2 gaps
Queues, priorities, scheduling and duplicate detection (phase 3). Each download's speed limit can
be changed while it runs.

## Windows
CI runs format, lint, tests, release build, installer and dependency audit.
ARM64 is built but has never been run. Nothing is code-signed.

## Desktop app
Saved history (links encrypted with DPAPI), queue, scheduling, categories, sorting, search,
speed graph, settings, tray, notifications, start with Windows, English and Arabic.
Tested: list, queue, schedule and restart logic. Screens only screenshotted with sample data.
Not tried by hand: tray, notifications, start with Windows, folder picker.
Proxy setting (no passwords or SOCKS; validation tested, traffic through a proxy not tested)
and live segment view.
Missing: auto-update.

## Processes
`DownloadManager.exe --background` is the engine (tray, downloads, browser connection, no
WebView2). Without arguments it is the window, which starts the engine if needed and exits
when closed. Run on Linux: window starts engine, download continues after the window is
killed, browser hand-off still works. Not run on Windows.

## Browser integration
Automated on Linux with Chromium (manual run): extension to app, cookies, identical file,
browser copy removed, app-closed status. Not tried: Windows registry registration, Edge,
Firefox, starting the app from the extension, link picker, context menu.
Cookies are not saved, so a signed-in download interrupted by an app restart needs adding again.

## Convenience features
Confirm box (name, folder, checksum), clipboard watching (off by default), delete from disk,
new link for an expired download, speed schedule, queue order, link patterns, when-finished
sleep/shutdown with a 60 s countdown, keep awake, videos on a page (plain files only).

Tested: queue order, confirm/rename/checksum/delete, patterns, schedule times, clipboard link
filter, countdown arming; browser to confirm box run on Linux.
Never run: clipboard reading, sleep, shutdown, keep awake (Windows only), new-link button,
video picker. There are no separate per-download progress windows.

## Extras
Per-download speed limit, saved site logins, ZIP unpacking, Windows Defender scan,
floating drop box. Downloaded files are marked as coming from the internet (Zone.Identifier).

Tested: unit tests; run on Linux: protected link fails without a login and downloads with one,
ZIP unpacks into a new folder, limit holds, box opens and closes with the setting, a dropped
link is added (simulated drop event).
Never run on Windows: Defender scan, internet mark, box size, position and dragging.

Notes: logins are HTTP Basic only (not web login forms), sent only over HTTPS to the exact
host, encrypted with DPAPI rather than stored in Credential Manager. The floating box is an
extra WebView2 process and costs memory; it is off by default.

## Speed
Fast downloads were slow on Windows for two reasons, both fixed: the engine waited for the disk
before reporting a file done, and NTFS zero-filled the file ahead of far segments (the partial
file is now sparse, and the finished file keeps that attribute because clearing it made
Windows write everything out first). A finished file is written out by
Windows in its own time, as with browsers, so a power cut just after completion can lose data.
The partial file is flushed and progress saved every 5 s. Measured only on a local server on a
GitHub Windows runner; real links are usually limited by the network instead.
