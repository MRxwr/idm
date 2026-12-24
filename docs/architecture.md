# Engine decisions
- **HTTP/1.1 only**, so each segment gets its own TCP connection.
- **Dynamic segments:** an idle connection splits the segment with the most data left.
- **Crash safety:** progress is snapshotted, data is flushed, then state is atomically replaced.
- **Resume** requires the same size and ETag or Last-Modified. A refreshed URL additionally
  requires a strong ETag, unless the URL is unchanged. Otherwise the download restarts.
- **No URL on disk:** the state file holds a hash of the URL only.
- **Temporary JSON state** until SQLite arrives in phase 3.
- **rustls with OS root certificates.**

# Dependencies
reqwest (HTTP), tokio and tokio-util (async, cancellation), serde/serde_json (state),
sha2 (integrity), fs4 (free space), url and percent-encoding (parsing), thiserror, clap (CLI).

# Known limits
- A server that sends neither ETag nor Last-Modified cannot be checked for changes mid-download;
  use `--sha256` when a checksum is published.
- Downloads from servers without Range support cannot be resumed.
- A crash during such a download can leave a `.part` file to delete by hand.
