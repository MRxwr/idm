# Download manager (engine preview)
Command-line preview of the download engine. There is no window or browser extension yet.

Open a terminal (PowerShell) in the folder containing `dm.exe`; double-clicking it just flashes.

    .\dm.exe https://example.com/file.zip -d $HOME\Downloads
    .\dm.exe --help

Ctrl+C pauses. Run the same command again to resume.

## Build
    cargo test
    cargo build --release
