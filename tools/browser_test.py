#!/usr/bin/env python3
"""Run web/gpu-check.html in headless Chromium and check that the WebGL2 and
WebGPU renderers match the software reference renderer.

    python3 tools/browser_test.py dist

WebGL2 must match. WebGPU must match where the browser offers it; if the
machine has no WebGPU adapter that is reported, not treated as a failure.
"""
import functools
import http.server
import json
import sys
import threading

from playwright.sync_api import sync_playwright

MAX_MISMATCH = 0.01  # share of pixels allowed to differ (edges, rounding)


def main(root):
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=root)
    handler.log_message = lambda *a: None
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_port}/gpu-check.html"
    with sync_playwright() as p:
        browser = p.chromium.launch(args=[
            "--enable-unsafe-webgpu", "--enable-features=Vulkan,WebGPU",
            "--use-angle=swiftshader", "--enable-webgpu-developer-features",
        ])
        page = browser.new_page()
        page.on("console", lambda m: print("console:", m.text))
        page.goto(url)
        page.wait_for_function("window.__result !== undefined", timeout=180_000)
        r = page.evaluate("window.__result")
        browser.close()
    server.shutdown()
    print(json.dumps(r, indent=2))
    ok = True
    if r.get("error") or r.get("status") != 1 or r.get("frames") != 180 or r.get("coverage", 0) < 5000:
        print("FAIL: the test OS did not render the cube")
        ok = False
    gl = r.get("webgl2", {})
    if "error" in gl or gl.get("mismatched", 1) > MAX_MISMATCH:
        print("FAIL: WebGL2 does not match the software renderer")
        ok = False
    gpu = r.get("webgpu", {})
    if "error" in gpu:
        print("note: WebGPU not available here:", gpu["error"])
    elif gpu.get("mismatched", 1) > MAX_MISMATCH:
        print("FAIL: WebGPU does not match the software renderer")
        ok = False
    print("browser renderers:", "ok" if ok else "FAILED")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1] if len(sys.argv) > 1 else "dist"))
