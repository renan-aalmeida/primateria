"""Draws the pictures of this folder and web/share.jpg from draw.html, with a headless Chrome or Edge and `prima` for the JPEGs."""
import functools, http.server, os, shutil, subprocess, sys, tempfile, threading
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
# file: (query, width, height, scale)
PICTURES = {
    "web/share": ("view=share", 1280, 640, 1),
    "docs/images/banner": ("view=banner", 1280, 420, 1.5),
    **{f"docs/images/{view}-{theme}": (f"view={view}&theme={theme}", width, height, 2)
       for view, width, height in [("pipeline", 900, 420), ("architecture", 980, 620)] for theme in ("light", "dark")},
}


class Quiet(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, ".js": "text/javascript"}

    def log_message(self, *args):
        pass


def browser():
    windows = [Path(os.environ.get(root, ""), app) for root in ("ProgramFiles", "ProgramFiles(x86)")
               for app in ("Google/Chrome/Application/chrome.exe", "Microsoft/Edge/Application/msedge.exe")]
    names = ("google-chrome", "chromium", "chrome", "msedge")
    found = next(filter(None, map(shutil.which, names)), None) or next((str(app) for app in windows if app.is_file()), None)
    return found or sys.exit("draw.py needs Chrome, Chromium or Edge")


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=ROOT))
threading.Thread(target=server.serve_forever, daemon=True).start()
subprocess.run(["cargo", "build", "-q", "--release", "-p", "primateria-cli"], check=True, cwd=ROOT)
prima, app = shutil.which("prima", path=ROOT / "target/release"), browser()


def picture(name, query, width, height, scale):
    # A profile each: two browsers cannot share one.
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as scratch:
        png, jpg = Path(scratch, "page.png"), ROOT / f"{name}.jpg"
        subprocess.run([app, "--headless=new", f"--user-data-dir={scratch}/profile", "--force-prefers-reduced-motion", "--hide-scrollbars",
                        f"--force-device-scale-factor={scale}", f"--window-size={width},{height}", "--virtual-time-budget=8000",
                        f"--screenshot={png}", f"http://127.0.0.1:{server.server_port}/docs/images/draw.html?{query}&w={width}&h={height}"],
                       check=True, stderr=subprocess.DEVNULL, timeout=120)
        subprocess.run([prima, "convert", png, jpg, "--quality", "86"], check=True)
        return f"{name}: {jpg.stat().st_size // 1024} KB"


with ThreadPoolExecutor(3) as pool:
    for done in [pool.submit(picture, name, *how) for name, how in PICTURES.items()]:
        print(done.result())
