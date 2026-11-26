#!/usr/bin/env python3
"""Mini web UI: upload a Samsung Notes .sdocx -> download a vector PDF.
Wraps the sdocx2pdf CLI (https://github.com/squ1dd13/sdocx2pdf, MIT). No dependencies."""
import os, subprocess, tempfile, re
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs
from pathlib import Path

HERE = Path(__file__).parent
BIN = os.environ.get("SDOCX2PDF_BIN", str(HERE.parent / "squ1dd13/sdocx2pdf/target/release/sdocx2pdf"))
MAX_BYTES = int(os.environ.get("MAX_MB", "200")) * 1024 * 1024
TIMEOUT = int(os.environ.get("TIMEOUT_S", "300"))
PORT = int(os.environ.get("PORT", "8000"))

class H(BaseHTTPRequestHandler):
    def _send(self, code, body, ctype="text/plain; charset=utf-8", extra=None):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if urlparse(self.path).path == "/":
            self._send(200, (HERE / "index.html").read_bytes(), "text/html; charset=utf-8")
        else:
            self._send(404, b"Not found")

    def do_POST(self):
        u = urlparse(self.path)
        if u.path != "/convert":
            return self._send(404, b"Not found")
        n = int(self.headers.get("Content-Length", 0))
        if n <= 0 or n > MAX_BYTES:
            return self._send(413, f"Fichier invalide ou trop gros (max {MAX_BYTES // 2**20} Mo)".encode())
        q = parse_qs(u.query)
        args = []
        if q.get("split", [""])[0] == "auto":
            args += ["--auto-split"]
        elif q.get("split", [""])[0] in ("iso-portrait", "iso-landscape"):
            args += ["--basic-split", q["split"][0]]
        for key, flag in (("pen", "--pen-width-multiplier"), ("marker", "--marker-width-multiplier")):
            try:
                v = float(q.get(key, ["1"])[0])
                if 0.01 <= v <= 10:
                    args += [flag, str(v)]
            except ValueError:
                pass
        name = re.sub(r"[^\w.-]+", "_", q.get("name", ["note"])[0].rsplit(".", 1)[0])[:80] or "note"
        with tempfile.TemporaryDirectory() as d:
            src, out = Path(d, "in.sdocx"), Path(d, "out.pdf")
            remaining = n
            with open(src, "wb") as f:
                while remaining:
                    chunk = self.rfile.read(min(1 << 20, remaining))
                    if not chunk:
                        break
                    f.write(chunk); remaining -= len(chunk)
            try:
                r = subprocess.run([BIN, *args, str(src), str(out)], capture_output=True, timeout=TIMEOUT, text=True)
            except subprocess.TimeoutExpired:
                return self._send(504, b"Conversion trop longue")
            if r.returncode != 0 or not out.exists():
                msg = (r.stderr or r.stdout or "Erreur inconnue").strip()[-800:]
                return self._send(422, f"Conversion impossible : {msg}".encode())
            self._send(200, out.read_bytes(), "application/pdf",
                       {"Content-Disposition": f'attachment; filename="{name}.pdf"'})

if __name__ == "__main__":
    print(f"http://localhost:{PORT}")
    ThreadingHTTPServer(("0.0.0.0", PORT), H).serve_forever()
