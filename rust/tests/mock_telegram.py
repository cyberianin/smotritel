"""Local TLS Bot API fixture. No requests to the real Telegram service."""
import http.server
import json
import ssl
import sys
import time
from pathlib import Path

cert, key, events, inject = sys.argv[1:]
events = Path(events)
inject = Path(inject)

class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_POST(self):
        if not self.path.startswith("/bot123:fixture/"):
            self.send_error(404)
            return
        method = self.path.rsplit("/", 1)[-1]
        n = int(self.headers.get("Content-Length", "0"))
        if not 0 <= n <= 262144:
            self.send_error(413)
            return
        body = json.loads(self.rfile.read(n))
        result = True
        if method == "getUpdates":
            result = []
            if inject.exists():
                result = json.loads(inject.read_text())
                result = [x for x in result if x["update_id"] >= body.get("offset", 0)]
            if not result:
                time.sleep(min(body.get("timeout", 0), 1))
        elif method == "sendRichMessage":
            rich = body["rich_message"]
            assert rich["skip_entity_detection"] is True
            assert "<table>" in rich["html"] and "</table>" in rich["html"]
            assert body["chat_id"] == 123
            # Give the sampler time to observe the real TLS delivery path.
            time.sleep(0.35)
            result = {"message_id": 1}
        elif method == "sendMessage":
            result = {"message_id": 1}
        elif method != "deleteWebhook":
            self.send_error(404)
            return
        if method != "getUpdates":
            with events.open("a") as f:
                f.write(json.dumps({"method": method, "body": body, "time_ns": time.time_ns()}) + "\n")
        data = json.dumps({"ok": True, "result": result}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *_):
        pass

server = http.server.ThreadingHTTPServer(("127.0.0.1", 18800), Handler)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(cert, key)
server.socket = context.wrap_socket(server.socket, server_side=True)
server.serve_forever()
