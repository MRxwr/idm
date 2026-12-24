# Permanent project instructions
- Original IDM-class download manager for Windows 10/11 (x64, ARM64). Never copy IDM assets or design.
- The engine stays platform-independent and UI-independent. No Electron, no bundled Chromium.
- Stream to disk with bounded buffers. Validate Content-Range and validators before writing.
- Never persist or log URLs' secrets, cookies or auth headers. Never overwrite or execute downloads.
- Never report a feature as done unless implemented and tested. Never invent benchmark numbers.
- Before merging: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo audit`.
- One feature branch per major stage; update IMPLEMENTATION_STATUS.md after each.
