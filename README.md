# Download manager (preview)
A desktop app and a command-line tool on the same engine. Browser extensions are included.

Install the app with the `DownloadManager-installer` artifact from the latest CI run.
To work on it: `cd apps/desktop && npm ci && npx tauri dev`.

## Browser extension
Install and start the app once, then unzip the `browser-extensions` artifact from CI.
- **Chrome / Edge:** open `chrome://extensions` or `edge://extensions`, turn on Developer mode,
  choose *Load unpacked* and pick the `chrome` or `edge` folder.
- **Firefox:** open `about:debugging`, *This Firefox*, *Load Temporary Add-on*, pick
  `firefox/manifest.json`. Firefox removes it on restart until the add-on is signed by Mozilla.

Store releases need developer accounts, and their new extension IDs must be added to
`apps/desktop/src-tauri/src/browser.rs`.

## Command line

Open a terminal (PowerShell) in the folder containing `dm.exe`; double-clicking it just flashes.

    .\dm.exe https://example.com/file.zip -d $HOME\Downloads
    .\dm.exe --help

Ctrl+C pauses. Run the same command again to resume.

## Build
    (cd apps/desktop && npm ci && npm run build)
    cargo test
    cargo build --release
