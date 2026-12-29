#!/usr/bin/env python3
"""Pre-play metadata, subtitle loading screen, and buffering spinner."""

import os
import sys
import time
from playwright.sync_api import sync_playwright

from ensure_profile import ensure_profile

BASE = sys.argv[1]
TOKEN = sys.argv[2]
VIDEO = sys.argv[3]
ARTIFACTS = sys.argv[4] if len(sys.argv) > 4 else ""


def launch(p):
    return p.chromium.launch(
        executable_path="/usr/local/bin/google-chrome",
        headless=True,
        args=["--autoplay-policy=no-user-gesture-required"],
    )


def open_app(browser):
    context = browser.new_context(viewport={"width": 1280, "height": 720})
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


def delay_subs(route):
    time.sleep(1.4)
    route.continue_()


def main():
    with sync_playwright() as p:
        browser = launch(p)
        context, page = open_app(browser)
        page.evaluate("(path) => playMedia(path, path.split('/').pop())", VIDEO)
        page.wait_for_selector("#player-controls:not(.hidden)")
        page.wait_for_function(
            "() => document.querySelectorAll('#player-meta-pills .meta-pill').length >= 3",
            timeout=15000,
        )
        pills = page.evaluate(
            "() => [...document.querySelectorAll('#player-meta-pills .meta-pill')].map((el) => el.textContent)"
        )
        assert any("p" in text or "UHD" in text for text in pills), pills
        audio_meta = page.locator("#player-preplay-audio .choice-meta").first.inner_text()
        assert "kHz" in audio_meta or "AAC" in audio_meta or "AC3" in audio_meta, audio_meta
        sub_meta = page.locator("#player-preplay-subs .choice-meta").first.inner_text()
        assert sub_meta in ("SRT", "ASS", "SSA", "PGS", "VTT", "DVD", "TX3G") or sub_meta, sub_meta

        page.wait_for_function(
            "() => !document.getElementById('player-ficha').classList.contains('hidden')"
        )
        layout = page.evaluate(
            """() => {
              const specs = document.querySelector('.preplay-specs').getBoundingClientRect();
              const main = document.querySelector('.preplay-main').getBoundingClientRect();
              return { specsX: specs.x, mainX: main.x, specsW: specs.width, mainW: main.width, width: window.innerWidth };
            }"""
        )
        assert layout["specsX"] < layout["mainX"], layout
        assert layout["specsW"] < layout["width"] * 0.36, layout
        assert layout["mainW"] > layout["width"] * 0.55, layout
        ficha = page.locator("#player-ficha").text_content()
        assert "Contenedor" in ficha and "Video" in ficha and "Remux" in ficha, ficha
        assert "Resolución" in ficha and "Canales" in ficha and "Formato" in ficha, ficha
        page.evaluate(
            """() => {
              const none = document.querySelector('#player-preplay-subs [data-pre-sub=""]');
              if (none) none.click();
            }"""
        )
        page.wait_for_function(
            "() => document.getElementById('player-ficha').textContent.includes('Ninguno')"
        )
        page.evaluate(
            """() => {
              const playable = [...document.querySelectorAll('#player-preplay-subs [data-pre-sub]')]
                .find((btn) => btn.dataset.preSub !== '' && !btn.disabled);
              if (playable) playable.click();
            }"""
        )
        page.wait_for_function(
            "() => !document.getElementById('player-ficha').textContent.includes('Ninguno')"
        )
        page.locator("#player-preplay-audio .choice").nth(0).click()
        page.wait_for_timeout(100)
        if ARTIFACTS:
            page.screenshot(
                path=os.path.join(ARTIFACTS, "preplay_layout_1280.png"),
                full_page=False,
            )
            page.set_viewport_size({"width": 1920, "height": 1080})
            page.wait_for_timeout(150)
            page.screenshot(
                path=os.path.join(ARTIFACTS, "preplay_layout_1920.png"),
                full_page=False,
            )
            page.set_viewport_size({"width": 1280, "height": 720})
        page.set_viewport_size({"width": 390, "height": 844})
        page.wait_for_timeout(150)
        mobile = page.evaluate(
            """() => {
              const specs = document.querySelector('.preplay-specs').getBoundingClientRect();
              const main = document.querySelector('.preplay-main').getBoundingClientRect();
              const toggle = document.getElementById('player-ficha-toggle').getBoundingClientRect();
              const ficha = document.getElementById('player-ficha');
              return {
                stacked: specs.top >= main.bottom - 2,
                toggleVisible: toggle.width > 0 && toggle.height > 0,
                fichaHidden: ficha.classList.contains('hidden'),
              };
            }"""
        )
        assert mobile["stacked"] and mobile["toggleVisible"] and mobile["fichaHidden"], mobile
        page.locator("#player-ficha-toggle").click()
        page.wait_for_function(
            "() => !document.getElementById('player-ficha').classList.contains('hidden')"
        )
        page.set_viewport_size({"width": 1280, "height": 720})
        page.wait_for_function(
            "() => !document.getElementById('player-ficha').classList.contains('hidden')"
        )
        page.evaluate("() => { state.playerSubPrefetch = null; }")
        page.route("**/api/v1/nas/media/subtitle**", delay_subs)
        page.locator("#player-play").click()
        page.wait_for_function(
            """() => {
              const load = document.getElementById('player-subs-load');
              const setup = document.getElementById('player-setup');
              return load && !load.classList.contains('hidden')
                && load.textContent.includes('Preparando subtítulos')
                && setup.classList.contains('hidden');
            }""",
            timeout=5000,
        )
        if ARTIFACTS:
            page.screenshot(
                path=os.path.join(ARTIFACTS, "subtitulos_preparando_oled.png"),
                full_page=False,
            )
        page.wait_for_selector("#player-stage:not(.hidden)", timeout=15000)
        page.wait_for_function(
            "() => document.getElementById('player-subs-load').classList.contains('hidden')",
            timeout=5000,
        )

        page.wait_for_function(
            "() => { const v = document.getElementById('player-video'); return v && !v.paused && v.readyState >= 2; }",
            timeout=15000,
        )
        page.evaluate(
            """() => {
              const video = document.getElementById('player-video');
              video.dispatchEvent(new Event('waiting'));
            }"""
        )
        page.wait_for_function(
            """() => {
              const buffer = document.getElementById('player-buffer');
              return buffer && !buffer.classList.contains('hidden')
                && buffer.textContent.includes('Cargando');
            }"""
        )
        page.evaluate(
            """() => {
              const video = document.getElementById('player-video');
              video.dispatchEvent(new Event('playing'));
            }"""
        )
        page.wait_for_function(
            "() => document.getElementById('player-buffer').classList.contains('hidden')"
        )

        page.evaluate("() => { showPlayerHud(true); togglePlayerTracksPanel(); }")
        page.wait_for_function(
            "() => !document.getElementById('player-tracks-panel').classList.contains('hidden')"
        )
        page.locator("#player-panel-ficha-toggle").click()
        page.wait_for_function(
            "() => !document.getElementById('player-panel-ficha').classList.contains('hidden')"
        )
        panel = page.locator("#player-panel-ficha").inner_text()
        assert "Audio" in panel and "Reproducción" in panel, panel
        context.close()
        browser.close()
    print("player ui ok")


if __name__ == "__main__":
    main()
