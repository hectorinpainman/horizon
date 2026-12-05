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
        gui = gui_check(browser, f"http://127.0.0.1:{server.server_port}/index.html")
        glr = gl_check(browser, f"http://127.0.0.1:{server.server_port}/index.html")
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
    print("windows GUI in the page:", gui or "ok")
    print("windows OpenGL in the page:", glr or "ok")
    return 0 if ok and not gui and not glr else 1


def gui_check(browser, url):
    """Run window.exe in the real page: click its button on the canvas,
    answer the message box dialog, and expect exit code 7."""
    page = browser.new_page(viewport={"width": 1200, "height": 1000})
    errors = []
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.on("console", lambda m: errors.append(m.text) if m.type == "error" else None)
    page.goto(url)
    page.wait_for_function("!document.getElementById('run').disabled", timeout=60_000)
    page.select_option("#prog", "win:window")
    page.wait_for_function("document.getElementById('status').textContent.includes('Windows program loaded')")
    page.click("#run")
    try:
        page.wait_for_function("document.getElementById('status').textContent.includes('Use the mouse')", timeout=30_000)
        page.wait_for_function("document.getElementById('out').textContent.includes('timer done')", timeout=30_000)
        box = page.locator("#fb").bounding_box()
        sx, sy = box["width"] / 800, box["height"] / 600
        x, y = box["x"] + (102 + 70) * sx, box["y"] + (74 + 135) * sy
        page.mouse.move(x, y)
        page.mouse.down()
        page.mouse.up()
        page.wait_for_selector("#dlg:not([hidden])", timeout=10_000)
        text = page.text_content("#dlgText")
        if text != "You clicked the button":
            return f"FAIL: dialog text {text!r}"
        page.click("#dlgBtns button")
        page.wait_for_function("document.getElementById('winInfo').textContent.includes('Exit code 7')", timeout=10_000)
    except Exception as e:  # report what the page showed, if it still answers
        try:
            shown = f"status: {page.text_content('#status', timeout=2000)}\nconsole: {page.text_content('#out', timeout=2000)[-500:]}"
        except Exception:
            shown = "the page stopped responding"
        return f"FAIL: {str(e).splitlines()[0]}\n{shown}\npage errors: {errors[:5]}"
    out = page.text_content("#out")
    return None if "button clicked" in out and "WM_DESTROY" in out else f"FAIL: trace {out!r}"


def gl_check(browser, url):
    """Run gltri.exe (WGL + OpenGL 3.3 core) in the real page: opengl32.dll
    comes from vendor/deps, the calls run on WebGL2, and the program reads
    back a green triangle on blue."""
    page = browser.new_page(viewport={"width": 1200, "height": 1000})
    errors = []
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.goto(url)
    page.wait_for_function("!document.getElementById('run').disabled", timeout=60_000)
    page.select_option("#prog", "win:gltri")
    page.wait_for_function("document.getElementById('status').textContent.includes('Windows program loaded')")
    page.click("#run")
    try:
        page.wait_for_function("document.getElementById('out').textContent.includes('middle')", timeout=30_000)
    except Exception as e:
        return f"FAIL: {str(e).splitlines()[0]}\nconsole: {page.text_content('#out')[-500:]}\ninfo: {page.text_content('#winInfo')}\nGL log: {page.evaluate('window.hzGL && window.hzGL.log')}\npage errors: {errors[:5]}"
    out = page.text_content("#out")
    want = "middle 0,255,0 corner 0,0,255 error 0"
    if want not in out or "linked: 1" not in out:
        return f"FAIL: output {out!r}, GL log {page.evaluate('window.hzGL.log')}"
    if page.evaluate("document.getElementById('gl').hidden"):
        return "FAIL: the OpenGL canvas is not shown"
    return None


if __name__ == "__main__":
    sys.exit(main(sys.argv[1] if len(sys.argv) > 1 else "dist"))
