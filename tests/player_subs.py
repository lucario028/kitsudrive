#!/usr/bin/env python3
"""Retraso manual en segundos y overlay que no se reescribe si el texto no cambia."""

import sys
from playwright.sync_api import sync_playwright

from ensure_profile import ensure_profile

BASE = sys.argv[1]
TOKEN = sys.argv[2]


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
        page.wait_for_function("() => typeof subtitleEffectiveTime === 'function'")
        result = page.evaluate(
            """() => {
              document.getElementById('player').classList.remove('hidden');
              document.getElementById('player-stage').classList.remove('hidden');
              state.playerStarted = true;
              state.playerStart = 10;
              state.playerCues = [
                { start: 7.5, end: 9.0, text: 'Antes' },
                { start: 9.5, end: 12.0, text: 'Ahora' },
              ];
              state.subStyle.delay = 0;
              const video = document.getElementById('player-video');
              Object.defineProperty(video, 'currentTime', { configurable: true, get: () => 0 });
              renderPlayerSubs();
              const zero = document.getElementById('player-subs-overlay').textContent;
              state.subStyle.delay = 2;
              const effective = subtitleEffectiveTime();
              renderPlayerSubs();
              const delayed = document.getElementById('player-subs-overlay').textContent;
              const node = document.getElementById('player-subs-overlay').firstChild;
              if (node) node.dataset.keep = '1';
              renderPlayerSubs();
              const kept = document.getElementById('player-subs-overlay').firstChild;
              return {
                zero,
                delayed,
                effective,
                sameNode: !!(kept && kept.dataset.keep === '1'),
                delayFn: subtitleDelaySeconds(),
              };
            }"""
        )
        assert result["zero"] == "Ahora", result
        assert abs(result["effective"] - 8.0) < 0.001, result
        assert result["delayed"] == "Antes", result
        assert result["sameNode"], result
        assert result["delayFn"] == 2, result
        context.close()
        browser.close()
    print("player subs ok")


if __name__ == "__main__":
    main()
