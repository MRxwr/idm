# Development plan
Each phase ends with its tests passing and the status file updated.

1. Workspace, project docs, CI.
2. Engine: segmented downloads, resume, retry, limits, validation. Command-line front end for testing.
3. `storage` (SQLite) and `scheduler`: history, queues, priorities, schedules, duplicate detection.
4. `background-worker` and `ipc`: named pipe restricted to the current user.
5. Tauri 2 + Svelte desktop app and settings. Benchmark idle RAM early: WebView2 may make the
   100 MB target hard, in which case compare a native Rust UI.
6. WebExtensions and `native-messaging` host (Chrome, Edge, Firefox).
7. NSIS installer, native-host registry entries, uninstall.
8. Security hardening and performance work.
9. End-to-end tests, benchmarks against browsers, release.

Needed from the owner later: a GitHub repository, a code-signing certificate, and
Chrome/Edge/Firefox store developer accounts.
