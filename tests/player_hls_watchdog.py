#!/usr/bin/env python3
"""Subtitle prep must not look like a stall, and HLS startup waits past 6–7s."""

import sys
from playwright.sync_api import sync_playwright

from ensure_profile import ensure_profile

BASE = sys.argv[1]
TOKEN = sys.argv[2]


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
    page.wait_for_function("() => typeof playerWatchdogTick === 'function'")
    return context, page


def arm_player(page):
    page.evaluate(
        """() => {
          document.getElementById('player').classList.remove('hidden');
          state.playerStarted = true;
          state.userPaused = false;
          state.playerFinished = false;
          state.playerStreamLoading = false;
          state.playerRecovering = false;
          state.playerRetryCount = 0;
          state.playerRetryTimer = null;
          state.preparingSubtitles = false;
          state.playerHlsPlaybackStarted = false;
          state.hlsSession = '';
          state.playerPath = 'disco1/clip.mkv';
          state.playerLastTime = 0;
          state.playerLastBufferedEnd = 0;
          state.playerLoadStartedAt = Date.now();
          state.playerLastProgressAt = Date.now();
          const subs = document.getElementById('player-stage-subs');
          subs.innerHTML = '<option value="0">Español</option>';
          subs.value = '0';
          state.playerTracks = {
            subtitle_tracks: [{ source: 'embedded', index: 0, language: 'spa', label: 'Español', playable: true }],
          };
        }"""
    )


def main():
    with sync_playwright() as p:
        browser = p.chromium.launch(
            executable_path="/usr/local/bin/google-chrome",
            headless=True,
            args=["--autoplay-policy=no-user-gesture-required"],
        )
        context, page = open_app(browser)
        arm_player(page)
        page.evaluate(
            """() => {
              state.playerSubPrefetch = null;
              window.__subtitleRelease = null;
              window.__subtitleStarted = false;
              const original = fetchSubtitleVtt;
              fetchSubtitleVtt = () => {
                window.__subtitleStarted = true;
                return new Promise((resolve) => { window.__subtitleRelease = resolve; });
              };
              window.__restoreSubtitleFetch = () => { fetchSubtitleVtt = original; };
              applySubtitle();
            }"""
        )
        page.wait_for_function("() => window.__subtitleStarted && state.preparingSubtitles === true")
        page.evaluate(
            """() => {
              state.playerLastProgressAt = Date.now() - 8000;
              state.playerLastTime = 0;
              playerWatchdogTick();
              playerWatchdogTick();
            }"""
        )
        subtitle = page.evaluate(
            """() => ({
              preparing: state.preparingSubtitles,
              recovering: state.playerRecovering,
              timer: !!state.playerRetryTimer,
              label: document.getElementById('player-buffer-label').textContent,
              hidden: document.getElementById('player-buffer').classList.contains('hidden'),
              hls: state.hlsSession,
            })"""
        )
        assert subtitle["preparing"] and not subtitle["recovering"] and not subtitle["timer"], subtitle
        assert not subtitle["hidden"] and "Preparando subtítulos" in subtitle["label"], subtitle
        assert "Reconectando" not in subtitle["label"], subtitle
        page.evaluate(
            """() => {
              window.__subtitleRelease('WEBVTT\\n\\n00:00:00.000 --> 00:00:02.000\\nHola\\n');
            }"""
        )
        page.wait_for_function("() => state.preparingSubtitles === false")

        page.evaluate(
            """() => {
              window.__restoreSubtitleFetch();
              state.hlsSession = 'hls-startup';
              state.playerHlsPlaybackStarted = false;
              state.playerStreamLoading = false;
              state.playerRecovering = false;
              state.playerRetryTimer = null;
              state.playerLoadStartedAt = Date.now() - 7000;
              state.playerLastProgressAt = Date.now() - 7000;
              state.playerLastTime = 0;
              const video = document.getElementById('player-video');
              video.pause();
              Object.defineProperty(video, 'currentTime', { configurable: true, get: () => 0 });
              Object.defineProperty(video, 'readyState', { configurable: true, get: () => 1 });
              Object.defineProperty(video, 'networkState', { configurable: true, get: () => HTMLMediaElement.NETWORK_LOADING });
              video.play = () => Promise.resolve();
              playerWatchdogTick();
              playerWatchdogTick();
            }"""
        )
        startup = page.evaluate(
            """() => ({
              recovering: state.playerRecovering,
              timer: !!state.playerRetryTimer,
              session: state.hlsSession,
              label: document.getElementById('player-buffer-label').textContent,
              hidden: document.getElementById('player-buffer').classList.contains('hidden'),
            })"""
        )
        assert startup["session"] == "hls-startup", startup
        assert not startup["recovering"] and not startup["timer"], startup
        assert not startup["hidden"] and startup["label"] == "Cargando…", startup
        assert "Reconectando" not in startup["label"], startup

        page.evaluate(
            """() => {
              state.playerLoadStartedAt = Date.now() - 40000;
              state.playerLastProgressAt = Date.now() - 40000;
              playerWatchdogTick();
            }"""
        )
        still_loading = page.evaluate(
            """() => ({
              recovering: state.playerRecovering,
              timer: !!state.playerRetryTimer,
              session: state.hlsSession,
              label: document.getElementById('player-buffer-label').textContent,
            })"""
        )
        assert still_loading["session"] == "hls-startup", still_loading
        assert not still_loading["recovering"] and not still_loading["timer"], still_loading
        assert still_loading["label"] == "Cargando…", still_loading

        desktop = page.evaluate(
            """() => {
              const video = document.getElementById('player-video');
              delete video.currentTime;
              delete video.readyState;
              delete video.networkState;
              state.hlsSession = '';
              state.playerHlsPlaybackStarted = false;
              state.playerStreamLoading = false;
              state.preparingSubtitles = false;
              state.playerRecovering = false;
              state.playerRetryTimer = null;
              state.playerLastTime = 1;
              state.playerLastBufferedEnd = 1;
              state.playerLastProgressAt = Date.now() - 7000;
              Object.defineProperty(video, 'currentTime', { configurable: true, get: () => 1 });
              Object.defineProperty(video, 'paused', { configurable: true, get: () => true });
              Object.defineProperty(video, 'readyState', { configurable: true, get: () => 4 });
              Object.defineProperty(video, 'networkState', { configurable: true, get: () => HTMLMediaElement.NETWORK_IDLE });
              video.play = () => Promise.resolve();
              playerWatchdogTick();
              return {
                recovering: state.playerRecovering,
                label: document.getElementById('player-buffer-label').textContent,
              };
            }"""
        )
        assert not desktop["recovering"] and "Reconectando" not in desktop["label"], desktop
        context.close()

        ios = browser.new_context(
            viewport={"width": 390, "height": 844},
            user_agent="Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1",
        )
        ios.add_init_script(
            f"localStorage.setItem('openlist-descargas-token', {TOKEN!r});"
        )
        ios_page = ios.new_page()
        ios_page.goto(BASE + "/", wait_until="domcontentloaded", timeout=15000)
        ios_page.wait_for_selector("#app:not(.hidden)", timeout=15000)
        ensure_profile(ios_page)
        ios_page.wait_for_function("() => typeof playerWatchdogTick === 'function' && isIos()")
        arm_player(ios_page)
        recovered = ios_page.evaluate(
            """() => {
              const video = document.getElementById('player-video');
              state.hlsSession = '';
              state.playerHlsPlaybackStarted = true;
              state.playerStreamLoading = false;
              state.preparingSubtitles = false;
              state.playerRecovering = false;
              state.playerRetryTimer = null;
              state.playerLastTime = 1;
              state.playerLastBufferedEnd = 1;
              state.playerLastProgressAt = Date.now() - 7000;
              Object.defineProperty(video, 'currentTime', { configurable: true, get: () => 1 });
              Object.defineProperty(video, 'paused', { configurable: true, get: () => true });
              Object.defineProperty(video, 'readyState', { configurable: true, get: () => 4 });
              Object.defineProperty(video, 'networkState', { configurable: true, get: () => HTMLMediaElement.NETWORK_IDLE });
              video.play = () => Promise.resolve();
              playerWatchdogTick();
              return {
                ios: isIos(),
                recovering: state.playerRecovering,
                label: document.getElementById('player-buffer-label').textContent,
              };
            }"""
        )
        assert recovered["ios"] and recovered["recovering"] and "Reconectando" in recovered["label"], recovered
        ios.close()
        browser.close()
    print("player hls watchdog ok")


if __name__ == "__main__":
    main()
