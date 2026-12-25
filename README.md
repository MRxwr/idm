# Download manager (preview)
A desktop app and a command-line tool on the same engine. There is no browser extension yet.

Install the app with the `DownloadManager-installer` artifact from the latest CI run.
To work on it: `cd apps/desktop && npm ci && npx tauri dev`.

## Command line

Open a terminal (PowerShell) in the folder containing `dm.exe`; double-clicking it just flashes.

    .\dm.exe https://example.com/file.zip -d $HOME\Downloads
    .\dm.exe --help

Ctrl+C pauses. Run the same command again to resume.

## Build
    (cd apps/desktop && npm ci && npm run build)
    cargo test
    cargo build --release
