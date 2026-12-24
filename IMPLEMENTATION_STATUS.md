# Status
| Phase | State |
|---|---|
| 1 Workspace and CI | Done, except: CI workflow has never run (no GitHub repository yet) |
| 2 Download engine | Mostly done, see below |
| 3 to 9 | Not started |

## Implemented and tested (Linux)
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
`dm.exe` (x64) cross-compiles. It has NOT been run: Wine crashes in the build environment.
ARM64 is not built. No installer, desktop UI or browser extension yet.
