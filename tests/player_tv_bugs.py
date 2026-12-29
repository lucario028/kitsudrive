#!/usr/bin/env python3
"""Continuous playback, TV D-pad, and Back closing a player panel."""

import sys
from playwright.sync_api import sync_playwright

from ensure_profile import ensure_profile

BASE = sys.argv[1]
TOKEN = sys.argv[2]
VIDEO = sys.argv[3]


def focus_id(page):
    return page.evaluate(
        """() => {
          const el = document.activeElement;
          if (!el) return "";
          return el.id || el.dataset.preAudio || el.dataset.preSub || "";
        }"""
    )


def fullscreen(page):
    return page.evaluate(
        """() => !!(document.fullscreenElement || document.webkitFullscreenElement
          || document.getElementById('player').classList.contains('player-fs')
          || document.getElementById('player-stage').classList.contains('player-stage-fs'))"""
    )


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
        page.evaluate("() => { document.documentElement.classList.add('tv'); document.documentElement.classList.add('tv-nav'); }")
        page.evaluate("(path) => playMedia(path, path.split('/').pop())", VIDEO)
        page.wait_for_function(
            "() => document.querySelectorAll('#player-preplay-audio .choice').length >= 1",
            timeout=15000,
        )
        page.locator("#player-play").focus()
        page.keyboard.press("ArrowUp")
        page.wait_for_timeout(80)
        sub_focus = focus_id(page)
        assert page.evaluate(
            "() => document.activeElement && document.activeElement.closest('#player-preplay-subs')"
        ), f"Arriba desde Reproducir debe ir a subtítulos, foco={sub_focus}"
        page.keyboard.press("ArrowUp")
        page.wait_for_timeout(80)
        assert page.evaluate(
            "() => document.activeElement && document.activeElement.closest('#player-preplay-audio')"
        ), "Arriba desde subtítulos debe ir a audio"
        audio_before = focus_id(page)
        page.keyboard.press("ArrowRight")
        page.wait_for_timeout(80)
        assert page.evaluate(
            "() => document.activeElement && document.activeElement.closest('#player-preplay-audio')"
        ), "Derecha en audio debe quedarse en la fila de audio"
        page.keyboard.press("ArrowLeft")
        page.wait_for_timeout(80)
        assert focus_id(page) == audio_before or page.evaluate(
            "() => document.activeElement && document.activeElement.closest('#player-preplay-audio')"
        )
        page.keyboard.press("ArrowDown")
        page.wait_for_timeout(80)
        assert page.evaluate(
            "() => document.activeElement && document.activeElement.closest('#player-preplay-subs')"
        ), "Abajo desde audio debe ir a subtítulos"
        page.locator("#player-problems").focus()
        page.keyboard.press("ArrowDown")
        page.wait_for_timeout(80)
        assert focus_id(page) == "player-problems", "Abajo en Problemas no debe perder el foco"
        page.keyboard.press("ArrowLeft")
        page.wait_for_timeout(80)
        assert focus_id(page) == "player-play", "Izquierda desde Problemas debe ir a Reproducir"
        page.wait_for_function(
            "() => !document.getElementById('player-ficha').classList.contains('hidden')"
        )
        assert page.evaluate(
            "() => document.getElementById('player-ficha-toggle').getBoundingClientRect().width === 0"
        ), "en pantalla ancha la ficha queda visible y el botón de abrir no entra en el foco"
        page.locator("#player-close").focus()
        page.keyboard.press("ArrowRight")
        page.wait_for_timeout(80)
        assert focus_id(page) == "player-cast", "Derecha desde Atrás debe ir a Cast"
        page.keyboard.press("ArrowDown")
        page.wait_for_timeout(80)
        assert page.evaluate(
            "() => document.activeElement && document.activeElement.closest('#player-preplay-audio')"
        ), "Abajo desde Cast debe ir a las pistas de audio"
        ring = page.evaluate(
            """() => {
              const el = document.activeElement;
              const style = getComputedStyle(el);
              return {
                inSpecs: !!el.closest('.preplay-specs'),
                outline: style.outlineStyle,
                width: style.outlineWidth,
                tv: el.classList.contains('tv-focus'),
              };
            }"""
        )
        assert not ring["inSpecs"], ring
        assert ring["tv"] or (ring["outline"] != "none" and ring["width"] != "0px"), ring
        page.keyboard.press("Enter")
        page.wait_for_timeout(80)
        assert page.evaluate(
            "() => document.activeElement && document.activeElement.closest('#player-preplay-audio')"
        ), "Enter en una pista de audio no debe perder el foco"
        page.keyboard.press("ArrowDown")
        page.wait_for_timeout(80)
        assert page.evaluate(
            "() => document.activeElement && document.activeElement.closest('#player-preplay-subs')"
        ), "Abajo desde audio debe ir a subtítulos"
        page.keyboard.press("ArrowDown")
        page.wait_for_timeout(80)
        assert focus_id(page) in ("player-play", "player-problems"), "Abajo desde subtítulos debe ir a Reproducir"
        page.keyboard.press("ArrowRight")
        page.wait_for_timeout(80)
        assert focus_id(page) == "player-problems", "Derecha desde Reproducir debe ir a Problemas"
        page.keyboard.press("Enter")
        page.wait_for_function(
            "() => !document.getElementById('player-problem-box').classList.contains('hidden')"
        )
        page.keyboard.press("ArrowDown")
        page.wait_for_timeout(80)
        assert page.evaluate(
            "() => document.activeElement && document.getElementById('player-problem-box').contains(document.activeElement)"
        ), "Abajo desde Problemas debe entrar en las opciones"
        page.keyboard.press("ArrowUp")
        page.wait_for_timeout(80)
        assert focus_id(page) in ("player-play", "player-problems"), "Arriba desde las opciones debe volver a Reproducir"
        for _ in range(8):
            page.keyboard.press("ArrowLeft")
            page.keyboard.press("ArrowUp")
            page.wait_for_timeout(30)
            assert page.evaluate(
                "() => !document.activeElement.closest('.preplay-specs')"
            ), "el mando no debe entrar en la ficha técnica"

        page.locator("#player-play").click()
        page.wait_for_function(
            "() => { const v = document.getElementById('player-video'); return v && !v.paused && v.readyState >= 2; }",
            timeout=20000,
        )
        page.wait_for_function(
            "() => document.getElementById('player-video').currentTime > 16",
            timeout=25000,
        )
        playing = page.evaluate(
            """() => {
              const v = document.getElementById('player-video');
              return { t: v.currentTime, paused: v.paused, ended: v.ended };
            }"""
        )
        assert playing["t"] > 16 and not playing["paused"] and not playing["ended"], playing

        page.evaluate("() => { showPlayerHud(true); document.getElementById('player-toggle').focus(); }")
        seen = [focus_id(page)]
        for _ in range(12):
            page.keyboard.press("ArrowRight")
            page.wait_for_timeout(40)
            current = focus_id(page)
            if current == seen[-1]:
                break
            seen.append(current)
        for needed in (
            "player-toggle",
            "player-center-back",
            "player-center-fwd",
            "player-mute",
            "player-tracks-btn",
            "player-subs-btn",
            "player-hide-hud",
            "player-fullscreen",
        ):
            assert needed in seen, f"la fila inferior debe incluir {needed}: {seen}"
        if page.evaluate("() => { const el = document.getElementById('player-volume'); const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0; }"):
            assert "player-volume" in seen, f"el volumen visible debe entrar en la fila: {seen}"
        page.keyboard.press("ArrowUp")
        page.wait_for_function("() => document.activeElement && document.activeElement.id === 'player-seek-bar'")
        before = page.evaluate("() => playerRealTime()")
        page.keyboard.press("ArrowLeft")
        page.wait_for_function(
            "() => { const v = document.getElementById('player-video'); return v && !v.paused && v.readyState >= 2 && playerRealTime() < 12; }",
            timeout=15000,
        )
        after = page.evaluate("() => playerRealTime()")
        assert after < before - 1, f"Izquierda en la barra debe retroceder: {before} -> {after}"
        assert page.evaluate("() => document.activeElement && document.activeElement.id === 'player-seek-bar'"), "el foco debe seguir en la barra al buscar"
        page.keyboard.press("ArrowDown")
        page.wait_for_function("() => document.activeElement && document.activeElement.id !== 'player-seek-bar'")
        assert page.evaluate(
            "() => document.activeElement && document.activeElement.closest('.player-osc')"
        ), "Abajo desde la barra debe volver a los botones"

        page.evaluate("() => hidePlayerHudForced()")
        page.wait_for_function("() => document.getElementById('player-stage').classList.contains('hud-hidden')")
        page.keyboard.press("Enter")
        page.wait_for_function("() => !document.getElementById('player-stage').classList.contains('hud-hidden')")
        assert focus_id(page) == "player-toggle", "OK con HUD oculto debe enfocar Reproducir"

        page.evaluate("() => enterPlayerFullscreen()")
        page.wait_for_timeout(400)
        assert fullscreen(page), "debía entrar en pantalla completa"
        page.evaluate("() => { showPlayerHud(true); openPlayerStylePanel(); }")
        page.wait_for_function(
            "() => !document.getElementById('player-style-panel').classList.contains('hidden')"
        )
        page.keyboard.press("Escape")
        page.wait_for_timeout(250)
        style_open = page.evaluate(
            "() => !document.getElementById('player-style-panel').classList.contains('hidden')"
        )
        assert not style_open, "Escape debe cerrar la configuración de subtítulos"
        assert fullscreen(page), "cerrar el panel no debe salir de pantalla completa"
        assert page.evaluate(
            "() => !document.getElementById('player').classList.contains('hidden') && !document.getElementById('player-stage').classList.contains('hidden')"
        ), "cerrar el panel debe dejar el reproductor abierto"

        page.wait_for_timeout(500)
        page.evaluate("() => { showPlayerHud(true); openPlayerStylePanel(); }")
        page.wait_for_function(
            "() => !document.getElementById('player-style-panel').classList.contains('hidden')"
        )
        page.evaluate(
            """() => {
              document.dispatchEvent(new KeyboardEvent('keydown', {
                key: 'GoBack', keyCode: 461, which: 461, bubbles: true, cancelable: true
              }));
            }"""
        )
        page.wait_for_timeout(250)
        assert page.evaluate(
            "() => document.getElementById('player-style-panel').classList.contains('hidden')"
        ), "Atrás (461) debe cerrar la configuración de subtítulos"
        assert fullscreen(page), "Atrás con el panel abierto debe permanecer en pantalla completa"
        browser.close()
    print("player tv bugs ok")


if __name__ == "__main__":
    main()
