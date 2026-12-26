"""Starts the built app on Windows and checks that the window really shows its page.

Usage: python tests/windows_smoke.py <path to DownloadManager.exe>
"""
import os, subprocess, sys, time
from playwright.sync_api import sync_playwright

exe = os.path.abspath(sys.argv[1])
env = {**os.environ, "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS": "--remote-debugging-port=9222"}


def page_text(p):
    browser = p.chromium.connect_over_cdp("http://127.0.0.1:9222")
    pages = [pg for c in browser.contexts for pg in c.pages]
    for pg in pages:
        print("page:", pg.url)
        try:
            return pg.inner_text("body", timeout=3000)
        except Exception as e:
            print("could not read the page:", e)
    return ""


def check(label):
    app = subprocess.Popen([exe], env=env)
    text = ""
    try:
        with sync_playwright() as p:
            for _ in range(30):
                time.sleep(1)
                try:
                    text = page_text(p)
                except Exception as e:
                    print("not ready:", str(e).splitlines()[0])
                if "All downloads" in text:
                    break
        print(label, "-> exit code", app.poll(), "| page text:", repr(text[:200]))
        subprocess.run(["tasklist", "/fi", "imagename eq DownloadManager.exe"])
        subprocess.run(["tasklist", "/fi", "imagename eq msedgewebview2.exe"])
    finally:
        app.kill()
        time.sleep(2)
    return "All downloads" in text


# First with no engine running, then again while the engine from the first run is alive.
results = [check("cold start"), check("engine already running")]
subprocess.run(["taskkill", "/f", "/im", "DownloadManager.exe"])
sys.exit(0 if all(results) else 1)
