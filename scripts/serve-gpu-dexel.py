#!/usr/bin/env python3
"""Serve an existing isolated WebGPU proof artifact, without publishing a product UI."""
import argparse
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

class Handler(SimpleHTTPRequestHandler):
    def end_headers(self):
        self.send_header("Cross-Origin-Opener-Policy", "same-origin")
        self.send_header("Cross-Origin-Embedder-Policy", "require-corp")
        self.send_header("Cross-Origin-Resource-Policy", "same-origin")
        self.send_header("Cache-Control", "no-store")
        super().end_headers()

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--directory", type=Path, required=True)
    parser.add_argument("--port", type=int, default=8812)
    parser.add_argument("--bind", default="127.0.0.1")
    args = parser.parse_args()
    for relative in ["web/index.html", "wasm/gpu_dexel_web.js", "wasm/gpu_dexel_web_bg.wasm", "oracle/fixtures.json", "build-info.json"]:
        if not (args.directory / relative).is_file():
            parser.error(f"Incomplete GPU proof artifact: {relative}")
    server = ThreadingHTTPServer((args.bind, args.port), partial(Handler, directory=str(args.directory.resolve())))
    print(f"GPU dexel proof: http://{args.bind}:{args.port}/web/index.html", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()

if __name__ == "__main__":
    main()
