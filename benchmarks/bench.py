#!/usr/bin/env python3
"""Times `dm` against `curl` on a local server: `python benchmarks/bench.py <path to dm>`.

Two cases: an unrestricted server (measures overhead) and a server that caps each
connection (where using several connections should help). Results depend on the machine,
and say nothing about any particular website, browser or IDM.
"""
import hashlib, os, shutil, statistics, subprocess, sys, tempfile, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

SIZE = 256 * 1024 * 1024
PER_CONNECTION = 8 * 1024 * 1024  # bytes per second in the capped case
BODY = os.urandom(SIZE)
CHUNK = 256 * 1024


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def do_GET(self):
        start, end = 0, SIZE - 1
        requested = self.headers.get("Range")
        if requested:
            a, b = requested.removeprefix("bytes=").split("-")
            start, end = int(a), int(b) if b else end
            self.send_response(206)
            self.send_header("Content-Range", f"bytes {start}-{end}/{SIZE}")
        else:
            self.send_response(200)
        self.send_header("Content-Length", str(end - start + 1))
        self.send_header("ETag", '"bench"')
        self.end_headers()
        began, sent = time.perf_counter(), 0
        view = memoryview(BODY)
        try:
            for at in range(start, end + 1, CHUNK):
                piece = view[at : min(at + CHUNK, end + 1)]
                self.wfile.write(piece)
                sent += len(piece)
                if self.path.startswith("/capped"):
                    time.sleep(max(0, sent / PER_CONNECTION - (time.perf_counter() - began)))
        except OSError:
            self.close_connection = True


def main():
    dm = os.path.abspath(sys.argv[1])
    curl = shutil.which("curl")
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.handle_error = lambda *a: None
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{server.server_address[1]}"
    expected = hashlib.sha256(BODY).hexdigest()

    tools = {
        "curl (1 connection)": lambda url, out: [curl, "-s", "-o", os.path.join(out, "f"), url],
        "dm -c 1": lambda url, out: [dm, url, "-d", out, "-n", "f", "-c", "1"],
        "dm -c 8": lambda url, out: [dm, url, "-d", out, "-n", "f", "-c", "8"],
    }
    print(f"{SIZE >> 20} MiB file, median of 3 runs, {sys.platform}\n")
    print("| Server | Tool | Seconds | MiB/s |\n|---|---|---|---|")
    for case, label in (("free", "unrestricted"), ("capped", f"{PER_CONNECTION >> 20} MiB/s per connection")):
        for name, command in tools.items():
            times = []
            for _ in range(3):
                with tempfile.TemporaryDirectory() as out:
                    began = time.perf_counter()
                    subprocess.run(command(f"{base}/{case}", out), check=True, stdout=subprocess.DEVNULL)
                    times.append(time.perf_counter() - began)
                    with open(os.path.join(out, "f"), "rb") as f:
                        assert hashlib.sha256(f.read()).hexdigest() == expected, "corrupt download"
            t = statistics.median(times)
            print(f"| {label} | {name} | {t:.2f} | {SIZE / t / 1048576:.0f} |")
    server.shutdown()


if __name__ == "__main__":
    main()
