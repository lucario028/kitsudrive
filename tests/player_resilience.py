#!/usr/bin/env python3
"""Stall overlay stays passive on desktop, and explicit pause does not reload."""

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
        stream_urls = []
        cut_first = {"done": False}

        def handle_stream(route):
            stream_urls.append(route.request.url)
            if not cut_first["done"]:
                cut_first["done"] = True
                response = route.fetch()
                body = response.body()
                # Corta el primer stream para simular una caída a mitad de reproducción.
                cut = max(24_000, len(body) // 5)
                route.fulfill(
                    status=response.status,
                    headers=response.headers,
                    body=body[:cut],
                )
                return
            route.continue_()

        page.route("**/api/v1/nas/media/stream**", handle_stream)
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
        page.evaluate("(path) => playMedia(path, path.split('/').pop())", VIDEO)
        page.wait_for_selector("#player-play")
        page.locator("#player-play").click()
        page.wait_for_function(
            "() => { const v = document.getElementById('player-video'); return v && v.currentTime > 1; }",
            timeout=20000,
        )
        page.wait_for_function(
            """() => {
              const overlay = document.getElementById('player-buffer');
              return overlay && !overlay.classList.contains('hidden')
                && overlay.textContent.includes('Cargando');
            }""",
            timeout=15000,
        )
        drop_at = page.evaluate("() => playerRealTime()")
        streams_after_drop = len(stream_urls)
        page.wait_for_timeout(8000)
        stalled = page.evaluate(
            """() => ({
              t: playerRealTime(),
              recovering: state.playerRecovering,
              timer: !!state.playerRetryTimer,
              label: document.getElementById('player-buffer-label').textContent,
              overlay: !document.getElementById('player-buffer').classList.contains('hidden'),
              ios: typeof isIos === 'function' ? isIos() : false,
            })"""
        )
        resumed_starts = []
        for url in stream_urls[1:]:
            if "start=" not in url:
                continue
            resumed_starts.append(float(url.split("start=")[-1].split("&")[0]))
        assert not stalled["ios"], stalled
        assert not stalled["recovering"] and not stalled["timer"], stalled
        assert "Reconectando" not in (stalled["label"] or ""), stalled
        assert not any(start > 0.4 for start in resumed_starts), stream_urls
        assert len(stream_urls) == streams_after_drop, stream_urls
        assert stalled["t"] >= drop_at, stalled

        page.evaluate(
            """() => {
              const video = document.getElementById('player-video');
              if (video && !video.paused && !state.userPaused) togglePlayerPlayback();
              else {
                state.userPaused = true;
                if (video) video.pause();
                setPlayerBuffering(false);
              }
            }"""
        )
        page.wait_for_function("() => state.userPaused === true && document.getElementById('player-video').paused")
        paused_at = page.evaluate("() => playerRealTime()")
        streams_before = len(stream_urls)
        page.wait_for_timeout(8000)
        paused = page.evaluate(
            """() => ({
              t: playerRealTime(),
              paused: document.getElementById('player-video').paused,
              userPaused: state.userPaused,
              overlay: !document.getElementById('player-buffer').classList.contains('hidden')
            })"""
        )
        assert paused["userPaused"] and paused["paused"], paused
        assert abs(paused["t"] - paused_at) < 0.6, paused
        assert len(stream_urls) == streams_before, stream_urls
        assert not paused["overlay"], paused
        browser.close()
    print("player resilience ok")


if __name__ == "__main__":
    main()
