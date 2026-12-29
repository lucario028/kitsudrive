#!/usr/bin/env python3
"""Drive menu visibility, offline catalog browsing, and Mini PC status."""

import os
import sys
import time
from playwright.sync_api import sync_playwright

from ensure_profile import ensure_profile

BASE = sys.argv[1]
TOKEN = sys.argv[2]
NAS = sys.argv[3]
ARTIFACTS = sys.argv[4] if len(sys.argv) > 4 else ""


def launch(p):
    return p.chromium.launch(
        executable_path="/usr/local/bin/google-chrome",
        headless=True,
        args=["--autoplay-policy=no-user-gesture-required"],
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


def menu_box(page):
    return page.evaluate(
        """() => {
          const btn = document.querySelector('.drive-menu-btn');
          if (!btn) return null;
          const box = btn.getBoundingClientRect();
          const style = getComputedStyle(btn);
          return {
            width: box.width,
            height: box.height,
            right: box.right,
            view: window.innerWidth,
            display: style.display,
            visibility: style.visibility,
            opacity: style.opacity,
            icon: (btn.textContent || '').includes('more_vert') || !!btn.querySelector('.material-symbols-rounded'),
          };
        }"""
    )


def assert_menu_visible(page, label):
    page.wait_for_selector(".drive-menu-btn", timeout=15000)
    box = menu_box(page)
    assert box, f"{label}: no hay botón de menú"
    assert box["width"] >= 44 and box["height"] >= 44, box
    assert box["right"] <= box["view"] + 1, box
    assert box["display"] != "none" and box["visibility"] != "hidden", box
    assert float(box["opacity"]) > 0.9, box
    assert box["icon"], box


def wait_indexed(page):
    for _ in range(40):
        ready = page.evaluate(
            """async () => {
              const res = await fetch('/api/v1/nas/catalog', { headers: { Authorization: 'Bearer ' + localStorage.getItem('openlist-descargas-token') } });
              const data = await res.json();
              return (data.drives || []).some((drive) => drive.indexed_at > 0);
            }"""
        )
        if ready:
            return
        page.wait_for_timeout(200)
    raise AssertionError("el catálogo no se indexó")


def main():
    with sync_playwright() as p:
        browser = launch(p)
        context, page = open_app(browser, 390, 844)
        page.evaluate("() => { setTab('nas'); return openNas(''); }")
        page.wait_for_selector(".drive-card")
        nas_text = page.locator("#tab-nas").inner_text()
        assert "Continuar donde te quedaste" not in nas_text, nas_text
        assert "Historial" not in nas_text, nas_text
        page.evaluate("() => setTab('historial')")
        page.wait_for_selector("#historial-panel")
        hist = page.locator("#tab-historial").inner_text()
        assert "Continuar viendo" in hist, hist
        assert "Todavía no hay un punto" in hist or "Continuar" in hist, hist
        assert "Recientes" in hist, hist
        page.evaluate("() => { setTab('nas'); return openNas(''); }")
        page.wait_for_selector(".drive-card")
        assert_menu_visible(page, "móvil")
        if ARTIFACTS:
            page.screenshot(path=os.path.join(ARTIFACTS, "drive_menu_mobile_390.png"), full_page=False)
        context.close()

        context, page = open_app(browser, 1280, 720)
        page.evaluate("() => { document.documentElement.classList.add('tv'); setTab('nas'); openNas(''); }")
        page.wait_for_selector(".drive-card")
        assert_menu_visible(page, "tv")
        page.locator(".drive-menu-btn").first.click()
        page.wait_for_selector("[data-drive-act='unmount']")
        menu = page.locator("#action-body").inner_text()
        assert "Reporte SMART" in menu and "Desmontar de forma segura" in menu, menu
        assert "Actualizar catálogo offline" in menu, menu
        page.locator("#action-primary").click()
        page.wait_for_function("() => document.getElementById('action-modal').classList.contains('hidden')")
        if ARTIFACTS:
            page.screenshot(path=os.path.join(ARTIFACTS, "drive_menu_tv_1280.png"), full_page=False)

        page.evaluate("() => openNas('')")
        page.wait_for_selector("#nas-offline:not(.hidden)", timeout=15000)
        offline_text = page.locator("#nas-offline").inner_text()
        assert "Desconectado" in offline_text and "Discos desconectados" in offline_text, offline_text
        assert "inode-" not in offline_text, offline_text
        assert "HGST_1TB" not in page.locator("#nas-drives").inner_text()
        page.locator("[data-offline-drive]").first.click()
        page.wait_for_selector("#offline-banner")
        banner = page.locator("#offline-banner").inner_text()
        assert "Disco desconectado" in banner and "solo lectura" in banner, banner
        page.locator("[data-open]").filter(has_text="Peliculas").click()
        page.wait_for_function("() => document.body.innerText.includes('Anime')")
        page.locator("[data-open]").filter(has_text="Anime").click()
        page.wait_for_function("() => document.body.innerText.includes('capitulo.txt')")
        assert page.locator("#nas-upload").count() == 0
        assert page.locator("#nas-mkdir").count() == 0
        if ARTIFACTS:
            page.screenshot(path=os.path.join(ARTIFACTS, "offline_catalog_browse.png"), full_page=False)

        page.evaluate("() => setTab('ajustes')")
        page.wait_for_selector("#open-system-status")
        page.wait_for_function(
            "() => /CPU \\d/.test((document.getElementById('system-status-glance') || {}).textContent || '')"
        )
        glance = page.locator("#system-status-glance").inner_text()
        assert "RAM" in glance and "Encendido" in glance, glance
        page.set_viewport_size({"width": 1280, "height": 980})
        page.locator("#open-system-status").click()
        page.wait_for_selector("#system-status-screen:not(.hidden)")
        page.wait_for_function(
            "() => document.getElementById('system-status-screen').innerText.includes('CPU')"
        )
        page.wait_for_timeout(2200)
        status_text = page.locator("#system-status-screen").inner_text()
        assert "Memoria" in status_text and "Temperatura" in status_text, status_text
        assert "Almacenamiento del sistema" in status_text, status_text
        assert "Tiempo encendido" in status_text, status_text
        if ARTIFACTS:
            page.screenshot(path=os.path.join(ARTIFACTS, "estado_mini_pc.png"), full_page=False)
            page.screenshot(path=os.path.join(ARTIFACTS, "estado_mini_pc_live.png"), full_page=False)
        page.locator("#system-status-back").click()
        page.wait_for_function(
            "() => document.getElementById('system-status-screen').classList.contains('hidden')"
        )
        browser.close()
    print("drive catalog ui ok")


if __name__ == "__main__":
    main()
