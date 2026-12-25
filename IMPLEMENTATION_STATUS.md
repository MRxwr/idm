# Status
| Phase | State |
|---|---|
| 1 Workspace and CI | Done |
| 2 Download engine | Mostly done |
| 3 Storage, queue, schedule | Done; no priorities or file-level duplicate detection |
| 4 Background and IPC | Partial: tray in the same process, per-user pipe. No separate engine process |
| 5 Desktop interface | Mostly done, see below |
| 6 Browser extensions | First version |
| 7 Installer | Basic unsigned NSIS installer |
| 8, 9 Hardening, benchmarks, release | Not started |

## Implemented and tested (Linux and Windows CI)
Segmented downloads, dynamic splitting, fallback without Range, empty files, pause/resume,
refreshed-URL resume, changed-file detection, retry with backoff, dropped connections, 429,
bad Content-Range, SHA-256, no-overwrite, filename sanitising, speed limit, concurrent downloads.

## Implemented, not tested
Proxy, redirects and https-to-http refusal, HTTPS itself (tests use local HTTP),
disk-space check, adaptive connection reduction, files over 100 GB (only the segment maths),
crash/reboot recovery (only clean pause is tested).

## Phase 2 gaps
Queues, priorities, scheduling and duplicate detection (phase 3). Changing limits mid-download
has no user control yet.

## Windows
CI runs format, lint, tests, release build, installer and dependency audit.
ARM64 is not built. Nothing is code-signed.

## Desktop app
Saved history (links encrypted with DPAPI), queue, scheduling, categories, sorting, search,
speed graph, settings, tray, notifications, start with Windows, English and Arabic.
Tested: list, queue, schedule and restart logic. Screens only screenshotted with sample data.
Not tried by hand: tray, notifications, start with Windows, folder picker.
Missing: segment view, per-download speed limit, proxy setting, completion actions, sleep
prevention, auto-update.

## Browser integration
Automated on Linux with Chromium (manual run): extension to app, cookies, identical file,
browser copy removed, app-closed status. Not tried: Windows registry registration, Edge,
Firefox, starting the app from the extension, link picker, context menu.
Cookies are not saved, so a signed-in download interrupted by an app restart needs adding again.
