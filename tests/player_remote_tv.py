#!/usr/bin/env python3
"""TV remote navigation inside the player HUD."""

import sys
from playwright.sync_api import sync_playwright

from ensure_profile import ensure_profile

BASE = sys.argv[1]
TOKEN = sys.argv[2]
VIDEO = sys.argv[3]


def main():
    with sync_playwright() as p:
        browser = p.chromium.launch(
            executable_path="/usr/local/bin/google-chrome",
            headless=True,
            args=["--autoplay-policy=no-user-gesture-required"],
        )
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
        page.evaluate(
            """(path) => playMedia(path, path.split('/').pop())""",
            VIDEO,
        )
        page.wait_for_selector("#player-play")
        page.locator("#player-play").click()
        page.wait_for_function(
            "() => { const v = document.getElementById('player-video'); return v && !v.paused && v.readyState >= 2; }",
            timeout=15000,
        )

        page.evaluate("() => hidePlayerHudForced()")
        page.wait_for_function(
            "() => document.getElementById('player-stage').classList.contains('hud-hidden')"
        )
        page.evaluate("() => document.getElementById('player-video').focus()")
        paused_before = page.evaluate("() => document.getElementById('player-video').paused")
        page.keyboard.press("Enter")
        page.wait_for_function(
            "() => !document.getElementById('player-stage').classList.contains('hud-hidden')"
        )
        paused_after = page.evaluate("() => document.getElementById('player-video').paused")
        focused = page.evaluate("() => document.activeElement && document.activeElement.id")
        assert paused_after == paused_before, "HUD oculto: Enter debe mostrar el HUD sin alternar pausa"
        assert focused == "player-toggle", "HUD oculto: Enter debe enfocar un botón visible"

        page.evaluate("() => showPlayerHud(true)")
        page.locator("#player-subs-btn").focus()
        page.wait_for_function("() => document.activeElement && document.activeElement.id === 'player-subs-btn'")
        paused_before = page.evaluate("() => document.getElementById('player-video').paused")
        page.keyboard.press("Enter")
        page.wait_for_function(
            "() => !document.getElementById('player-style-panel').classList.contains('hidden')"
        )
        paused_after = page.evaluate("() => document.getElementById('player-video').paused")
        assert paused_after == paused_before, "Subtítulos: Enter no debe alternar pausa/play"
        assert page.evaluate(
            "() => !document.getElementById('player-style-panel').classList.contains('hidden')"
        ), "Enter sobre Subtítulos debe abrir el panel"

        page.evaluate("() => { closePlayerStylePanel(); showPlayerHud(true); }")
        page.evaluate("() => exitPlayerFullscreen()")
        page.wait_for_timeout(200)
        page.evaluate("() => showPlayerHud(true)")
        page.locator("#player-fullscreen").focus()
        page.wait_for_function(
            "() => document.activeElement && document.activeElement.id === 'player-fullscreen'"
        )
        paused_before = page.evaluate("() => document.getElementById('player-video').paused")
        page.keyboard.press("Enter")
        page.wait_for_timeout(400)
        paused_after = page.evaluate("() => document.getElementById('player-video').paused")
        fullscreen = page.evaluate(
            """() => !!(document.fullscreenElement || document.webkitFullscreenElement
              || document.getElementById('player').classList.contains('player-fs')
              || document.getElementById('player-stage').classList.contains('player-stage-fs'))"""
        )
        assert paused_after == paused_before, "Pantalla completa: Enter no debe alternar pausa/play"
        assert fullscreen, "Enter sobre Pantalla completa debe activar pantalla completa"

        page.evaluate("() => { exitPlayerFullscreen(); showPlayerHud(); }")
        page.wait_for_function(
            "() => !document.getElementById('player-stage').classList.contains('hud-hidden')"
        )
        page.locator("#player-hide-hud").focus()
        page.wait_for_function(
            "() => document.activeElement && document.activeElement.id === 'player-hide-hud'"
        )
        paused_before = page.evaluate("() => document.getElementById('player-video').paused")
        page.keyboard.press("Enter")
        page.wait_for_function(
            "() => document.getElementById('player-stage').classList.contains('hud-hidden')"
        )
        paused_after = page.evaluate("() => document.getElementById('player-video').paused")
        assert paused_after == paused_before, "Ocultar controles: Enter no debe alternar pausa/play"
        focused = page.evaluate("() => document.activeElement && document.activeElement.id")
        assert focused != "player-hide-hud", "Ocultar controles debe quitar el foco del HUD"

        page.evaluate("() => { exitPlayerFullscreen(); showPlayerHud(true); }")
        page.locator("#player-fullscreen").focus()
        page.wait_for_function(
            "() => document.activeElement && document.activeElement.id === 'player-fullscreen'"
        )
        time_before = page.evaluate("() => document.getElementById('player-video').currentTime")
        page.keyboard.press("ArrowLeft")
        page.wait_for_function(
            "() => document.activeElement && document.activeElement.id === 'player-hide-hud'"
        )
        time_after = page.evaluate("() => document.getElementById('player-video').currentTime")
        focused = page.evaluate("() => document.activeElement && document.activeElement.id")
        assert focused == "player-hide-hud", "ArrowLeft desde pantalla completa debe quedarse en la fila inferior"
        assert focused != "player-seek-bar", "ArrowLeft no debe saltar a la barra de tiempo"
        assert abs(time_after - time_before) < 1.5, "ArrowLeft en la fila inferior no debe rebobinar"
        page.keyboard.press("ArrowUp")
        page.wait_for_function(
            "() => document.activeElement && document.activeElement.id === 'player-seek-bar'"
        )
        page.keyboard.press("ArrowDown")
        page.wait_for_function(
            "() => document.activeElement && document.activeElement.id !== 'player-seek-bar'"
        )
        down_focus = page.evaluate("() => document.activeElement && document.activeElement.id")
        assert down_focus != "player-seek-bar", "Abajo desde la barra debe volver a la fila inferior"

        page.evaluate("() => showPlayerHud()")
        page.locator("#player-toggle").focus()
        page.wait_for_timeout(4500)
        hidden = page.evaluate(
            "() => document.getElementById('player-stage').classList.contains('hud-hidden')"
        )
        assert hidden, "el HUD debe ocultarse solo tras unos 4 segundos de inactividad"
        page.keyboard.press("ArrowUp")
        page.wait_for_function(
            "() => !document.getElementById('player-stage').classList.contains('hud-hidden')"
        )
        browser.close()
    print("player remote tv ok")


if __name__ == "__main__":
    main()
