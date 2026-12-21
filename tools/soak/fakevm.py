# A stand-in for VictoriaMetrics in the soak test (tools/soak/run.sh):
# accepts every import with 204 and counts them; GET shows the counts.
import sys, json, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
stats = {"posts": 0, "bytes": 0}
class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_POST(self):
        n = int(self.headers.get("Content-Length") or 0)
        self.rfile.read(n)
        stats["posts"] += 1; stats["bytes"] += n
        self.send_response(204); self.end_headers()
    def do_GET(self):
        b = json.dumps(stats).encode()
        self.send_response(200); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
