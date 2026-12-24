# Status
| Phase | State |
|---|---|
| 1 Workspace and CI | Done |
| 2 Download engine | Mostly done, see below |
| 3 to 9 | Not started |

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
No installer, desktop UI or browser extension yet.
