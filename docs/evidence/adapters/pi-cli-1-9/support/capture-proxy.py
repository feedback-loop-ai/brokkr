#!/usr/bin/env python3
# Logs the tool names (and the model, message count) of each chat request, then
# forwards it to api.deepseek.com and returns the whole response. Never logs headers.
import http.client, http.server, json, sys, time

LOG = "/var/tmp/probe-pi/rec/capture-proxy.log"
UP = "api.deepseek.com"


class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        n = int(self.headers.get("Content-Length", "0"))
        body = self.rfile.read(n)
        try:
            j = json.loads(body)
            tools = [t.get("function", {}).get("name") for t in j.get("tools", []) or []]
            rec = {"t": time.time(), "path": self.path, "model": j.get("model"), "tools": tools,
                   "n_messages": len(j.get("messages", [])), "tag": open("/var/tmp/probe-pi/ctl/proxy-tag").read().strip()}
        except Exception as e:
            rec = {"t": time.time(), "path": self.path, "error": str(e)}
        with open(LOG, "a") as f:
            f.write(json.dumps(rec) + "\n")
        hdrs = {k: v for k, v in self.headers.items() if k.lower() not in ("host", "content-length", "accept-encoding", "connection")}
        c = http.client.HTTPSConnection(UP, timeout=120)
        c.request("POST", self.path, body=body, headers=hdrs)
        r = c.getresponse()
        data = r.read()
        self.send_response(r.status)
        for k, v in r.getheaders():
            if k.lower() in ("content-type",):
                self.send_header(k, v)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *a):
        pass


http.server.ThreadingHTTPServer(("127.0.0.1", 18080), H).serve_forever()
