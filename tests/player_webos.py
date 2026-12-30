#!/usr/bin/env python3
"""Detección webOS y reanudación de un ended prematuro sin reiniciar el timeline."""

import sys
from playwright.sync_api import sync_playwright

from ensure_profile import ensure_profile

BASE = sys.argv[1]
TOKEN = sys.argv[2]
VIDEO = sys.argv[3]

WEBOS_UA = (
    "Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/94.0.4606.128 Safari/537.36 WebAppManager"
)
CASES = [
    (WEBOS_UA, True),
    ("Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 webOS TV", True),
    ("Mozilla/5.0 (Linux; NetCast; U) AppleWebKit/537.36", True),
    ("Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 Chrome/120.0.0.0 Mobile Safari/537.36", False),
    ("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/120.0.0.0 Safari/537.36", False),
    ("Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 Version/17.0 Mobile/15E148 Safari/604.1", False),
    ("Mozilla/5.0 (iPad; CPU OS 17_0 like Mac OS X) AppleWebKit/605.1.15 Version/17.0 Mobile/15E148 Safari/604.1", False),
]


def open_page(browser, ua):
    context = browser.new_context(viewport={"width": 1280, "height": 720}, user_agent=ua)
    context.add_init_script(f"localStorage.setItem('openlist-descargas-token', {TOKEN!r});")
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
    page.wait_for_function("() => typeof isWebOsTv === 'function'")
    return context, page


def main():
    with sync_playwright() as p:
        browser = p.chromium.launch(
            executable_path="/usr/local/bin/google-chrome",
            headless=True,
            args=["--autoplay-policy=no-user-gesture-required"],
        )
        for ua, expected in CASES:
            context, page = open_page(browser, ua)
            detected = page.evaluate("() => ({ webos: isWebOsTv(), ios: isIos() })")
            assert detected["webos"] is expected, (ua, detected)
            if "iPhone" in ua or "iPad" in ua:
                assert detected["ios"] is True, detected
            context.close()

        context, page = open_page(browser, WEBOS_UA)
        streams = []
        page.on("request", lambda req: streams.append(req.url) if "/api/v1/nas/media/stream" in req.url else None)
        page.evaluate("(path) => playMedia(path, path.split('/').pop())", VIDEO)
        page.wait_for_selector("#player-play")
        page.locator("#player-play").click()
        page.wait_for_function(
            "() => { const v = document.getElementById('player-video'); return v && v.currentTime > 1.2; }",
            timeout=20000,
        )
        first = [url for url in streams if "client=webos" in url]
        assert first, streams
        assert all("remux_resume=1" not in url for url in first), first

        page.evaluate(
            """() => {
              const video = document.getElementById('player-video');
              state.webosLastValidTime = Math.max(state.webosLastValidTime || 0, playerRealTime(), 8);
              state.playerCues = [
                { start: 7, end: 11, text: 'Antes del corte' },
                { start: 11, end: 20, text: 'Despues del corte' },
              ];
              window.renderPlayerSubs = () => {
                const box = document.getElementById('player-subs-overlay');
                const now = playerRealTime();
                const cue = (state.playerCues || []).find((item) => now >= item.start && now < item.end);
                box.innerHTML = cue ? `<span>${cue.text}</span>` : '';
              };
              video.pause();
              video.dispatchEvent(new Event('ended'));
            }"""
        )
        page.wait_for_function(
            """() => performance.getEntriesByType('resource').some((entry) =>
              entry.name.includes('/api/v1/nas/media/stream') && entry.name.includes('remux_resume=1')
            ) || document.getElementById('player-video').src.includes('remux_resume=1')""",
            timeout=15000,
        )
        page.wait_for_function(
            "() => state.playerStart > 0.4 && playerRealTime() > 2",
            timeout=15000,
        )
        resumed = page.evaluate(
            """() => ({
              start: state.playerStart,
              real: playerRealTime(),
              clock: document.getElementById('player-time').textContent,
              src: document.getElementById('player-video').currentSrc || document.getElementById('player-video').src,
              tick: !!(state.playerSubTick || state.playerSubFrame != null),
            })"""
        )
        assert resumed["start"] > 0.4, resumed
        assert resumed["real"] > 2, resumed
        assert resumed["clock"] != "00:00", resumed
        assert "client=webos" in resumed["src"] and "remux_resume=1" in resumed["src"], resumed
        assert resumed["tick"], resumed

        page.wait_for_function(
            "() => { const v = document.getElementById('player-video'); return v && !v.paused && playerRealTime() > 8; }",
            timeout=15000,
        )
        page.evaluate("() => { state.playerCues = [{ start: 0, end: 999, text: 'Subtitulo vivo' }]; renderPlayerSubs(); }")
        before = page.evaluate("() => document.getElementById('player-subs-overlay').textContent")
        page.evaluate(
            """() => {
              state.playerCues = [{ start: 0, end: 999, text: 'Subtitulo actualizado' }];
              renderPlayerSubs();
            }"""
        )
        after = page.evaluate("() => document.getElementById('player-subs-overlay').textContent")
        assert "Subtitulo vivo" in before, before
        assert "Subtitulo actualizado" in after, after

        page.evaluate(
            """() => {
              const video = document.getElementById('player-video');
              state.webosLastValidTime = Math.max(playerRealTime(), 8);
              Object.defineProperty(video, 'ended', { configurable: true, get: () => true });
              video.pause();
              togglePlayerPlayback();
            }"""
        )
        page.wait_for_function("() => state.playerStart > 0.4 && playerRealTime() > 2", timeout=15000)
        manual = page.evaluate(
            """() => ({
              real: playerRealTime(),
              clock: document.getElementById('player-time').textContent,
              src: document.getElementById('player-video').src,
            })"""
        )
        assert manual["real"] > 2 and manual["clock"] != "00:00", manual
        assert "remux_resume=1" in manual["src"], manual
        context.close()

        desktop, page = open_page(browser, CASES[4][0])
        page.evaluate("(path) => playMedia(path, path.split('/').pop())", VIDEO)
        page.wait_for_selector("#player-play")
        page.locator("#player-play").click()
        page.wait_for_function(
            "() => { const v = document.getElementById('player-video'); return v && v.currentTime > 1; }",
            timeout=20000,
        )
        src = page.evaluate("() => document.getElementById('player-video').src")
        assert "client=webos" not in src, src
        page.evaluate(
            """() => {
              state.webosLastValidTime = 8;
              document.getElementById('player-video').dispatchEvent(new Event('ended'));
            }"""
        )
        page.wait_for_timeout(800)
        after = page.evaluate(
            """() => ({
              src: document.getElementById('player-video').src,
              recovering: state.webosRecovering,
              start: state.playerStart,
            })"""
        )
        assert "remux_resume=1" not in after["src"], after
        assert not after["recovering"], after
        desktop.close()
        browser.close()
    print("player webos ok")


if __name__ == "__main__":
    main()
