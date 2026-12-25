# Benchmarks
Run with `python benchmarks/bench.py <path to dm>`. CI prints the Windows figures in its log.

Linux development machine, 2026-12-26:

64 MiB file, median of 3 runs, linux

| Server | Tool | Seconds | MiB/s |
|---|---|---|---|
| unrestricted | curl (1 connection) | 0.05 | 1232 |
| unrestricted | dm -c 1 | 0.09 | 689 |
| unrestricted | dm -c 8 | 0.09 | 678 |
| 8 MiB/s per connection | curl (1 connection) | 7.98 | 8 |
| 8 MiB/s per connection | dm -c 1 | 7.98 | 8 |
| 8 MiB/s per connection | dm -c 8 | 1.21 | 53 |

On an unrestricted local server `curl` is faster than `dm`. When each connection is capped,
eight connections are much faster than one. No comparison with a browser or IDM has been made.
