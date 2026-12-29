#!/usr/bin/env python3
"""Fresh Android Chrome login at 390x844, plus desktop and TV sidebar checks."""

import os
import sys
from playwright.sync_api import sync_playwright

from ensure_profile import ensure_profile

BASE = sys.argv[1]
TOKEN = sys.argv[2]
ARTIFACTS = sys.argv[3] if len(sys.argv) > 3 else ""
ANDROID_UA = (
    "Mozilla/5.0 (Linux; Android 14; Pixel 7) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/131.0.6778.135 Mobile Safari/537.36"
)
TABS = [
    ("nas", ".drive-card, .file-row, .file-card, #nas-list"),
    ("historial", ".history-panel, .continue-card, .card"),
    ("colas", ".compact-job, .card"),
    ("actividad", ".card, .tab.active"),
    ("drives", ".provider-card, .account-card, .card"),
    ("ajustes", ".card"),
]


def launch(p):
    return p.chromium.launch(
        executable_path="/usr/local/bin/google-chrome",
        headless=True,
    )


def attach(page, bag):
    page.on("pageerror", lambda err: bag["pageerror"].append(str(err)))
    page.on(
        "console",
        lambda msg: bag["console"].append(msg.text) if msg.type == "error" else None,
    )


def assert_clean(bag, label):
    if bag["pageerror"] or bag["console"]:
        raise AssertionError(f"{label}: {bag}")


def box_of(page, selector):
    return page.evaluate(
        """(selector) => {
          const el = document.querySelector(selector);
          if (!el) return null;
          const box = el.getBoundingClientRect();
          const style = getComputedStyle(el);
          return {
            left: box.left,
            right: box.right,
            width: box.width,
            height: box.height,
            display: style.display,
            visibility: style.visibility,
            opacity: style.opacity,
          };
        }""",
        selector,
    )


def assert_visible_box(page, selector, label, min_width=40):
    box = box_of(page, selector)
    if not box:
        raise AssertionError(f"{label}: missing {selector}")
    if box["display"] == "none" or box["visibility"] == "hidden" or float(box["opacity"]) == 0:
        raise AssertionError(f"{label}: {selector} is not visible: {box}")
    if box["width"] < min_width or box["height"] < 16:
        raise AssertionError(f"{label}: {selector} has an empty box: {box}")
    if box["left"] < -0.5 or box["right"] > 390.5:
        raise AssertionError(f"{label}: {selector} is outside 0..390: {box}")
    return box


def assert_mobile_shell(page, label):
    main = assert_visible_box(page, "main", label, min_width=280)
    app_main = assert_visible_box(page, ".app-main", label, min_width=280)
    if main["width"] < 280 or app_main["width"] < 280:
        raise AssertionError(f"{label}: main content is collapsed")
    nav = assert_visible_box(page, ".nav-mobile", label, min_width=280)
    if nav["width"] < 280:
        raise AssertionError(f"{label}: bottom nav is collapsed")


def check_tabs(page, label):
    for tab, cards in TABS:
        page.evaluate("(tab) => setTab(tab)", tab)
        page.wait_for_function(
            "() => { const tab = document.querySelector('main .tab.active'); return tab && getComputedStyle(tab).opacity === '1'; }"
        )
        assert_mobile_shell(page, f"{label} {tab}")
        page.wait_for_selector(f"main .tab.active {cards.split(',')[0].strip()}, main .tab.active .card, main .tab.active", timeout=8000)
        found = page.evaluate(
            """(cards) => {
              const nodes = [...document.querySelectorAll('main .tab.active ' + cards.split(',')[0].trim())];
              const fallback = [...document.querySelectorAll('main .tab.active .card, main .tab.active .file-row, main .tab.active')];
              const list = nodes.length ? nodes : fallback;
              return list.slice(0, 6).map((el) => {
                const box = el.getBoundingClientRect();
                return { width: box.width, height: box.height, left: box.left, right: box.right, text: (el.innerText || '').slice(0, 40) };
              });
            }""",
            cards,
        )
        visible = [
            item
            for item in found
            if item["width"] >= 40 and item["height"] >= 16 and item["left"] >= -0.5 and item["right"] <= 390.5
        ]
        if not visible:
            raise AssertionError(f"{label} {tab}: no visible card inside 0..390: {found}")


def fresh_mobile(browser):
    context = browser.new_context(
        viewport={"width": 390, "height": 844},
        user_agent=ANDROID_UA,
        is_mobile=True,
        has_touch=True,
    )
    page = context.new_page()
    bag = {"pageerror": [], "console": []}
    attach(page, bag)
    page.goto(BASE + "/", wait_until="domcontentloaded")
    page.wait_for_selector("#gate:not(.hidden)", timeout=15000)
    stored = page.evaluate("() => localStorage.getItem('openlist-descargas-token')")
    if stored:
        raise AssertionError("fresh context already had a token")
    return context, page, bag


def login_token(browser):
    context, page, bag = fresh_mobile(browser)
    page.fill("#token-input", TOKEN)
    page.click("#gate-form button[type=submit]")
    page.wait_for_selector("#app:not(.hidden)", timeout=15000)
    ensure_profile(page)
    page.wait_for_function("() => document.querySelector('main .tab.active') && document.querySelector('main').getBoundingClientRect().width > 280")
    check_tabs(page, "token")
    page.evaluate("() => setTab('nas')")
    page.wait_for_selector(".drive-card, .file-row", timeout=8000)
    page.wait_for_function(
        "() => { const tab = document.querySelector('main .tab.active'); return tab && getComputedStyle(tab).opacity === '1' && (tab.innerText || '').includes('disco1'); }"
    )
    if ARTIFACTS:
        page.screenshot(path=os.path.join(ARTIFACTS, "mobile_login_archivos_390x844.png"), full_page=False)
    page.evaluate("() => setTab('colas')")
    page.wait_for_selector(".compact-job, main .tab.active .card", timeout=8000)
    page.wait_for_function(
        "() => { const tab = document.querySelector('main .tab.active'); return tab && getComputedStyle(tab).opacity === '1' && (tab.innerText || '').includes('Cola móvil'); }"
    )
    if ARTIFACTS:
        page.screenshot(path=os.path.join(ARTIFACTS, "mobile_login_descargas_390x844.png"), full_page=False)
    assert_clean(bag, "token login")
    context.close()


def login_pair(browser):
    context, page, bag = fresh_mobile(browser)
    page.click("#pair-start")
    page.wait_for_function(
        "() => /^[A-Z0-9]{3}-[A-Z0-9]{3}$/.test(document.getElementById('pair-code').textContent.trim())",
        timeout=10000,
    )
    code = page.locator("#pair-code").inner_text().strip()
    host = browser.new_context(viewport={"width": 1440, "height": 900})
    host.add_init_script(f"localStorage.setItem('openlist-descargas-token', {TOKEN!r});")
    host_page = host.new_page()
    host_page.goto(BASE + "/", wait_until="domcontentloaded")
    host_page.wait_for_selector("#app:not(.hidden)", timeout=15000)
    ensure_profile(host_page)
    host_page.evaluate(
        """async (code) => {
          const res = await fetch('/api/v1/auth/pair/approve', {
            method: 'POST',
            headers: {
              Authorization: 'Bearer ' + localStorage.getItem('openlist-descargas-token'),
              'Content-Type': 'application/json',
            },
            body: JSON.stringify({ code }),
          });
          if (!res.ok) throw new Error(await res.text());
        }""",
        code,
    )
    page.wait_for_selector("#app:not(.hidden)", timeout=12000)
    ensure_profile(page)
    page.wait_for_function("() => document.querySelector('main').getBoundingClientRect().width > 280")
    check_tabs(page, "pair")
    assert_clean(bag, "pair login")
    host.close()
    context.close()


def assert_sidebar(browser, width, height, tv):
    kwargs = {"viewport": {"width": width, "height": height}}
    if tv:
        kwargs["user_agent"] = (
            "Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 "
            "(KHTML, like Gecko) Chrome/94.0.4606.128 Safari/537.36 WebAppManager"
        )
    context = browser.new_context(**kwargs)
    context.add_init_script(f"localStorage.setItem('openlist-descargas-token', {TOKEN!r});")
    page = context.new_page()
    page.goto(BASE + "/", wait_until="domcontentloaded")
    page.wait_for_selector("#app:not(.hidden)", timeout=15000)
    ensure_profile(page)
    result = page.evaluate(
        """() => {
          const rail = document.querySelector('#nav-rail').getBoundingClientRect();
          const main = document.querySelector('main').getBoundingClientRect();
          return { railRight: rail.right, mainLeft: main.left, mainWidth: main.width };
        }"""
    )
    if result["railRight"] > result["mainLeft"] + 0.5:
        raise AssertionError(f"{width}x{height} tv={tv}: sidebar overlaps main: {result}")
    if result["mainWidth"] < 280:
        raise AssertionError(f"{width}x{height} tv={tv}: main is too narrow: {result}")
    context.close()


def seed_queue():
    import json
    import urllib.request
    req = urllib.request.Request(
        BASE + "/api/v1/queues",
        data=json.dumps({"name": "Cola móvil"}).encode(),
        headers={"Authorization": "Bearer " + TOKEN, "Content-Type": "application/json"},
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=10) as res:
        if res.status >= 300:
            raise AssertionError("could not create the mobile queue")


def main():
    seed_queue()
    with sync_playwright() as p:
        browser = launch(p)
        login_token(browser)
        login_pair(browser)
        assert_sidebar(browser, 1280, 720, True)
        assert_sidebar(browser, 1440, 900, False)
        browser.close()
    print("mobile login ok")


if __name__ == "__main__":
    main()
