# Status
| Phase | State |
|---|---|
| 1 Workspace and CI | Done |
| 2 Download engine | Mostly done, see below |
| 3, 4, 6, 8, 9 | Not started |
| 5 Desktop interface | Started early: see below |
| 7 Installer | Basic unsigned NSIS installer from CI, not yet tried by hand |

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
CI on `windows-latest` passes format, lint, all tests, release build and dependency audit.
`dm.exe` has not been tried by hand against a real internet server. ARM64 is not built.
No browser extension yet.

## Desktop app (first version)
Add links (paste or drag), choose folder, progress, speed, ETA, pause, resume, retry, remove,
show in folder, search and filters, light/dark, Ctrl+N. The list logic has tests; the window
was only screenshotted with sample data.

Missing: saved history (the list is empty after closing; adding the same link again resumes it),
background engine and tray, settings, categories, sorting, graphs, notifications, Arabic.
Removing an unfinished item leaves its partial files on disk.
