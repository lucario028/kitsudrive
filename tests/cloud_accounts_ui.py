#!/usr/bin/env python3
"""Cloud provider cards: one account opens files, several accounts stay a clean list."""

import json
import os
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib import request as urlrequest

from playwright.sync_api import sync_playwright

from ensure_profile import ensure_profile

BASE = sys.argv[1]
TOKEN = sys.argv[2]
ARTIFACTS = sys.argv[3] if len(sys.argv) > 3 else ""


class OpenListMock(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        return

    def _json(self, payload, status=200):
        raw = json.dumps(payload).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def do_GET(self):
        if self.path == "/ping":
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b"pong")
            return
        if self.path == "/api/me":
            token = self.headers.get("Authorization", "")
            username = token.replace("tok-", "") or "casa"
            self._json({
                "code": 200,
                "message": "success",
                "data": {
                    "id": 1,
                    "username": username,
                    "base_path": "/",
                    "role": 0,
                    "disabled": False,
                    "otp": False,
                },
            })
            return
        self._json({"code": 404, "message": "missing", "data": None}, 404)

    def do_POST(self):
        length = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(length) if length else b"{}"
        try:
            body = json.loads(raw.decode() or "{}")
        except json.JSONDecodeError:
            body = {}
        if self.path == "/api/auth/login":
            username = (body.get("username") or "casa").strip() or "casa"
            self._json({"code": 200, "message": "success", "data": {"token": f"tok-{username}"}})
            return
        if self.path == "/api/fs/list":
            self._json({
                "code": 200,
                "message": "success",
                "data": {
                    "content": [{"name": "Peliculas", "size": 0, "is_dir": True, "type": 1}],
                    "total": 1,
                    "provider": "local",
                    "write": True,
                },
            })
            return
        self._json({"code": 404, "message": "missing", "data": None}, 404)


def start_mock():
    server = ThreadingHTTPServer(("127.0.0.1", 0), OpenListMock)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, f"http://127.0.0.1:{server.server_address[1]}"


def api(method, path, payload=None):
    data = None if payload is None else json.dumps(payload).encode()
    req = urlrequest.Request(
        BASE + path,
        data=data,
        method=method,
        headers={
            "Authorization": f"Bearer {TOKEN}",
            "Content-Type": "application/json",
        },
    )
    with urlrequest.urlopen(req) as resp:
        return json.loads(resp.read().decode())


def launch(p):
    return p.chromium.launch(
        executable_path="/usr/local/bin/google-chrome",
        headless=True,
    )


def open_app(browser, width, height):
    context = browser.new_context(viewport={"width": width, "height": height})
    context.add_init_script(
        f"localStorage.setItem('openlist-descargas-token', {TOKEN!r});"
    )
    page = context.new_page()
    last_error = None
    for _ in range(20):
        try:
            page.goto(BASE + "/", wait_until="domcontentloaded", timeout=5000)
            last_error = None
            break
        except Exception as err:
            last_error = err
            page.wait_for_timeout(250)
    if last_error:
        raise last_error
    page.wait_for_selector("#app:not(.hidden)", timeout=15000)
    ensure_profile(page)
    return context, page


def visible_action_labels(page):
    return page.evaluate(
        """() => [...document.querySelectorAll('#tab-drives button, #tab-drives .btn')]
          .filter((el) => {
            const style = getComputedStyle(el);
            const box = el.getBoundingClientRect();
            return style.display !== 'none' && style.visibility !== 'hidden' && box.width > 0 && box.height > 0;
          })
          .map((el) => (el.innerText || el.getAttribute('aria-label') || '').trim())"""
    )


def assert_no_inline_edit_delete(page, label):
    labels = visible_action_labels(page)
    bad = [text for text in labels if text in ("Editar", "Eliminar")]
    if bad:
        raise AssertionError(f"{label}: botones visibles {bad} en {labels}")


def wait_cloud_menu(page):
    page.wait_for_selector("[data-cloud-act='edit']")
    page.wait_for_function(
        """() => {
          const modal = document.getElementById('action-modal');
          const card = document.getElementById('action-card');
          const item = document.querySelector('[data-cloud-act="edit"]');
          if (!modal || modal.classList.contains('hidden') || !card || !item) return false;
          const cardStyle = getComputedStyle(card);
          const itemBox = item.getBoundingClientRect();
          return Number(cardStyle.opacity) > 0.95 && itemBox.width > 40 && itemBox.height > 20;
        }"""
    )
    page.wait_for_timeout(80)


def assert_menu_visible(page, selector, label, min_size=40):
    box = page.evaluate(
        """(selector) => {
          const el = document.querySelector(selector);
          if (!el) return null;
          const box = el.getBoundingClientRect();
          const style = getComputedStyle(el);
          return { width: box.width, height: box.height, display: style.display, visibility: style.visibility, opacity: style.opacity };
        }""",
        selector,
    )
    if not box:
        raise AssertionError(f"{label}: falta {selector}")
    if box["display"] == "none" or box["visibility"] == "hidden" or float(box["opacity"]) == 0:
        raise AssertionError(f"{label}: {selector} no se ve: {box}")
    if box["width"] < min_size or box["height"] < min_size:
        raise AssertionError(f"{label}: {selector} es demasiado pequeño: {box}")


def run_viewport(browser, width, height, suffix):
    context, page = open_app(browser, width, height)
    page.evaluate("() => setTab('drives')")
    page.wait_for_selector("[data-cloud-provider='google_drive']")
    page.locator("[data-cloud-provider='google_drive']").click()
    page.wait_for_selector("#gd-import")
    assert page.locator("#cloud-open-account").count() == 0
    page.locator("#cloud-edit-back").click()
    page.wait_for_selector("[data-cloud-provider='openlist']")

    page.locator("[data-cloud-provider='openlist']").click()
    page.wait_for_function("() => document.body.innerText.includes('Peliculas')")
    assert page.locator(".account-card").count() == 0
    assert_menu_visible(page, "#cloud-browse-menu", f"{suffix} browse")
    if ARTIFACTS:
        page.screenshot(path=os.path.join(ARTIFACTS, f"cloud_one_account_{suffix}.png"), full_page=False)
    page.locator("#cloud-browse-menu").click()
    wait_cloud_menu(page)
    menu = page.locator("#action-body").inner_text()
    for item in ("Editar cuenta", "Eliminar cuenta", "Reconectar", "Agregar otra cuenta"):
        assert item in menu, menu
    if ARTIFACTS:
        page.screenshot(path=os.path.join(ARTIFACTS, f"cloud_menu_{suffix}.png"), full_page=False)
    page.locator("#action-primary").click()
    page.wait_for_function("() => document.getElementById('action-modal').classList.contains('hidden')")
    page.locator("#cloud-browse-back").click()
    page.wait_for_selector("[data-cloud-provider-menu='openlist']")
    assert_menu_visible(page, "[data-cloud-provider-menu='openlist']", f"{suffix} provider")
    page.locator("[data-cloud-provider-menu='openlist']").click()
    page.wait_for_selector("[data-cloud-act='add']")
    page.locator("#action-primary").click()
    page.wait_for_function("() => document.getElementById('action-modal').classList.contains('hidden')")

    mock_url = os.environ["OPENLIST_MOCK_URL"]
    api("POST", "/api/v1/providers/openlist/connect", {
        "base_url": mock_url,
        "username": "oficina",
        "password": "secreto",
        "name": "Oficina",
        "create_new": True,
    })
    page.reload(wait_until="domcontentloaded")
    page.wait_for_selector("#app:not(.hidden)", timeout=15000)
    page.evaluate("() => setTab('drives')")
    page.wait_for_selector("[data-cloud-provider='openlist']")
    page.locator("[data-cloud-provider='openlist']").click()
    page.wait_for_selector("[data-cloud-account]")
    assert page.locator("[data-cloud-account]").count() >= 2
    assert page.locator("[data-cloud-account-menu]").count() >= 2
    assert_no_inline_edit_delete(page, f"{suffix} lista")
    assert_menu_visible(page, "[data-cloud-account-menu]", f"{suffix} cuenta")
    page.locator("[data-cloud-account-menu]").first.click()
    wait_cloud_menu(page)
    row_menu = page.locator("#action-body").inner_text()
    assert "Editar cuenta" in row_menu and "Eliminar cuenta" in row_menu, row_menu
    if ARTIFACTS:
        page.locator("#action-primary").click()
        page.wait_for_function("() => document.getElementById('action-modal').classList.contains('hidden')")
        page.screenshot(path=os.path.join(ARTIFACTS, f"cloud_accounts_{suffix}.png"), full_page=False)
    else:
        page.locator("#action-primary").click()
    page.locator("[data-cloud-account]").first.click()
    page.wait_for_function("() => document.body.innerText.includes('Peliculas')")
    context.close()


def main():
    server, mock_url = start_mock()
    os.environ["OPENLIST_MOCK_URL"] = mock_url
    try:
        api("POST", "/api/v1/providers/openlist/connect", {
            "base_url": mock_url,
            "username": "casa",
            "password": "secreto",
            "name": "Casa",
        })
        providers = api("GET", "/api/v1/providers")
        accounts = providers["openlist"]["accounts"]
        assert len(accounts) == 1, providers
        with sync_playwright() as p:
            browser = launch(p)
            run_viewport(browser, 390, 844, "390")
            # The first viewport already added the second account.
            run_viewport_list_only(browser, 1280, 720, "1280")
            browser.close()
    finally:
        server.shutdown()
    print("cloud accounts ui ok")


def run_viewport_list_only(browser, width, height, suffix):
    context, page = open_app(browser, width, height)
    page.evaluate("() => setTab('drives')")
    page.wait_for_selector("[data-cloud-provider='openlist']")
    page.locator("[data-cloud-provider='openlist']").click()
    page.wait_for_selector("[data-cloud-account]")
    assert page.locator("[data-cloud-account]").count() >= 2
    assert_no_inline_edit_delete(page, f"{suffix} lista")
    assert_menu_visible(page, "[data-cloud-account-menu]", f"{suffix} cuenta", min_size=40)
    if ARTIFACTS:
        page.screenshot(path=os.path.join(ARTIFACTS, f"cloud_accounts_{suffix}.png"), full_page=False)
    page.locator("#cloud-back").click()
    page.wait_for_selector("[data-cloud-provider='openlist']")
    # Leave one account so the desktop pass can also check direct browse.
    providers = api("GET", "/api/v1/providers")
    accounts = providers["openlist"]["accounts"]
    extra = [account for account in accounts if account.get("label") == "oficina" or account.get("name") == "Oficina"]
    if extra:
        api("DELETE", f"/api/v1/providers/openlist/accounts/{extra[0]['id']}")
    page.reload(wait_until="domcontentloaded")
    page.wait_for_selector("#app:not(.hidden)", timeout=15000)
    page.evaluate("() => setTab('drives')")
    page.wait_for_selector("[data-cloud-provider-menu='openlist']")
    page.locator("[data-cloud-provider='openlist']").click()
    page.wait_for_function("() => document.body.innerText.includes('Peliculas')")
    assert page.locator(".account-card").count() == 0
    if ARTIFACTS:
        page.screenshot(path=os.path.join(ARTIFACTS, f"cloud_one_account_{suffix}.png"), full_page=False)
    page.locator("#cloud-browse-menu").click()
    wait_cloud_menu(page)
    page.wait_for_selector("[data-cloud-act='reconnect']")
    if ARTIFACTS:
        page.screenshot(path=os.path.join(ARTIFACTS, f"cloud_menu_{suffix}.png"), full_page=False)
    context.close()


if __name__ == "__main__":
    main()
