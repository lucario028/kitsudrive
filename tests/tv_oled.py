#!/usr/bin/env python3
"""LG webOS layout, pre-play remote, and custom subtitle overlay checks."""

import os
import sys
from playwright.sync_api import sync_playwright

from ensure_profile import ensure_profile

BASE = sys.argv[1]
TOKEN = sys.argv[2]
VIDEO = sys.argv[3]
ARTIFACTS = sys.argv[4] if len(sys.argv) > 4 else ""
WEBOS_UA = (
    "Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/94.0.4606.128 Safari/537.36 WebAppManager"
)
HEADINGS = [
    ("colas", ("Descargas",)),
    ("nas", ("Archivos",)),
    ("historial", ("Historial",)),
    ("drives", ("Cloud", "Unidades remotas")),
    ("actividad", ("Actividad",)),
    ("ajustes", ("Ajustes",)),
]
LAYOUTS = [
    (960, 540, True),
    (1024, 768, True),
    (1280, 720, True),
    (1440, 900, False),
    (390, 844, False),
]


def launch(p):
    return p.chromium.launch(
        executable_path="/usr/local/bin/google-chrome",
        headless=True,
        args=["--autoplay-policy=no-user-gesture-required"],
    )


def open_app(browser, width, height, tv):
    kwargs = {"viewport": {"width": width, "height": height}}
    if tv:
        kwargs["user_agent"] = WEBOS_UA
    context = browser.new_context(**kwargs)
    context.add_init_script(
        f"localStorage.setItem('openlist-descargas-token', {TOKEN!r});"
    )
    page = context.new_page()
    page.goto(BASE + "/", wait_until="domcontentloaded")
    page.wait_for_selector("#app:not(.hidden)", timeout=15000)
    ensure_profile(page)
    if tv:
        page.wait_for_function("() => document.documentElement.classList.contains('tv')")
    return context, page


def assert_no_overlap(page, label):
    result = page.evaluate(
        """() => {
          const rail = document.querySelector('#nav-rail');
          const main = document.querySelector('.app-main');
          const heading = document.querySelector('#top-title');
          const railBox = rail.getBoundingClientRect();
          const mainBox = main.getBoundingClientRect();
          const headingBox = heading.getBoundingClientRect();
          const railVisible = getComputedStyle(rail).display !== 'none' && railBox.width > 1;
          const headingVisible = getComputedStyle(heading).display !== 'none' && headingBox.width > 1;
          return {
            railVisible,
            headingVisible,
            railRight: railBox.right,
            mainLeft: mainBox.left,
            mainWidth: mainBox.width,
            headingLeft: headingBox.left,
            headingRight: headingBox.right,
            headingText: heading.textContent.trim(),
            width: window.innerWidth,
          };
        }"""
    )
    if result["railVisible"] and result["railRight"] > result["mainLeft"] + 0.5:
        raise AssertionError(
            f"{label}: sidebar right {result['railRight']} overlaps main left {result['mainLeft']}"
        )
    if result["mainLeft"] >= 0 and (result.get("mainWidth") or 0) < 200:
        raise AssertionError(f"{label}: main content width {result.get('mainWidth')} is collapsed")
    if result["headingVisible"] and result["headingLeft"] + 0.5 < result["mainLeft"]:
        raise AssertionError(f"{label}: heading starts left of main content")
    if result["headingVisible"] and (result["headingLeft"] < -0.5 or result["headingRight"] > result["width"] + 0.5):
        raise AssertionError(f"{label}: heading {result['headingText']!r} is clipped")
    if result["railVisible"] and result["headingVisible"] and result["headingLeft"] + 0.5 < result["railRight"]:
        raise AssertionError(
            f"{label}: heading {result['headingText']!r} overlaps sidebar"
        )
    if "tv=True" in label and not result["headingVisible"]:
        raise AssertionError(f"{label}: main heading {result['headingText']!r} is hidden")


def check_layout(browser):
    for width, height, tv in LAYOUTS:
        context, page = open_app(browser, width, height, tv)
        page.wait_for_function("() => typeof setTab === 'function'")
        for tab, titles in HEADINGS:
            page.evaluate("(tab) => setTab(tab)", tab)
            page.wait_for_function(
                "(titles) => titles.includes(document.getElementById('top-title').textContent.trim())",
                arg=list(titles),
            )
            page.wait_for_timeout(80)
            assert_no_overlap(page, f"{width}x{height} tv={tv} {titles[0]}")
        if ARTIFACTS and width == 1280 and height == 720 and tv:
            page.evaluate("() => setTab('colas')")
            page.wait_for_function(
                "() => document.getElementById('top-title').textContent.trim() === 'Descargas'"
            )
            page.screenshot(
                path=os.path.join(ARTIFACTS, "descargas_tv_1280x720.png"),
                full_page=False,
            )
        context.close()

        if tv:
            context, page = open_app(browser, width, height, False)
            page.wait_for_function("() => typeof setTab === 'function'")
            for tab, titles in HEADINGS:
                page.evaluate("(tab) => setTab(tab)", tab)
                page.wait_for_function(
                    "(titles) => titles.includes(document.getElementById('top-title').textContent.trim())",
                    arg=list(titles),
                )
                assert_no_overlap(page, f"{width}x{height} desktop {titles[0]}")
            context.close()


def check_preplay(browser):
    context, page = open_app(browser, 1280, 720, True)
    page.evaluate("(path) => playMedia(path, path.split('/').pop())", VIDEO)
    page.wait_for_selector("#player-setup:not(.hidden)")
    page.wait_for_selector("#player-controls:not(.hidden)")
    page.wait_for_function(
        "() => document.activeElement && document.activeElement.id === 'player-play'",
        timeout=15000,
    )
    layout = page.evaluate(
        """() => {
          const shell = document.querySelector('.preplay-shell');
          const play = document.getElementById('player-play');
          const title = document.getElementById('player-title');
          const box = shell.getBoundingClientRect();
          const playBox = play.getBoundingClientRect();
          return {
            bg: getComputedStyle(document.getElementById('player-setup')).backgroundColor,
            shellWidth: box.width,
            shellCenterX: box.left + box.width / 2,
            shellCenterY: box.top + box.height / 2,
            viewW: window.innerWidth,
            viewH: window.innerHeight,
            playH: playBox.height,
            titleSize: parseFloat(getComputedStyle(title).fontSize),
            buttons: [...document.querySelectorAll('#player-setup button')].every((btn) => btn.tagName === 'BUTTON'),
          };
        }"""
    )
    assert layout["bg"] in ("rgb(0, 0, 0)", "rgba(0, 0, 0, 1)"), layout
    assert layout["shellWidth"] > layout["viewW"] * 0.9, layout
    assert abs(layout["shellCenterX"] - layout["viewW"] / 2) < 24, layout
    assert abs(layout["shellCenterY"] - layout["viewH"] / 2) < 80, layout
    assert layout["playH"] >= 56, layout
    assert layout["titleSize"] >= 22, layout
    assert layout["buttons"], "Pre-Play controls must be buttons"

    page.keyboard.press("ArrowUp")
    page.wait_for_timeout(80)
    focused = page.evaluate("() => document.activeElement && document.activeElement.id")
    assert focused != "player-play", "ArrowUp must leave Reproducir"

    page.keyboard.press("ArrowDown")
    page.wait_for_function(
        "() => document.activeElement && document.activeElement.closest('#player-setup')"
    )
    sub = page.locator("#player-preplay-subs .choice").first
    sub.focus()
    before = page.evaluate("() => document.getElementById('player-subs').value")
    page.keyboard.press("Enter")
    page.wait_for_timeout(120)
    after_stage = page.evaluate(
        "() => document.getElementById('player-stage').classList.contains('hidden')"
    )
    assert after_stage, "Enter on a subtitle option must not start playback"
    page.wait_for_function(
        "() => document.activeElement && document.activeElement.matches('#player-preplay-subs .choice')"
    )

    page.locator("#player-play").focus()
    if ARTIFACTS:
        page.screenshot(
            path=os.path.join(ARTIFACTS, "preplay_oled_1280x720.png"),
            full_page=False,
        )
    page.keyboard.press("Enter")
    page.wait_for_selector("#player-stage:not(.hidden)", timeout=15000)
    page.keyboard.press("Escape")
    page.wait_for_timeout(500)
    # Escape during playback hides HUD first; Back again closes.
    if page.evaluate("() => !document.getElementById('player').classList.contains('hidden')"):
        page.keyboard.press("Escape")
    page.wait_for_function(
        "() => document.getElementById('player').classList.contains('hidden')",
        timeout=5000,
    )

    page.evaluate("(path) => playMedia(path, path.split('/').pop())", VIDEO)
    page.wait_for_selector("#player-setup:not(.hidden)")
    page.keyboard.press("Escape")
    page.wait_for_function(
        "() => document.getElementById('player').classList.contains('hidden')"
    )
    context.close()
    return before


def check_subtitles(browser):
    context, page = open_app(browser, 1280, 720, True)
    page.evaluate("(path) => playMedia(path, path.split('/').pop())", VIDEO)
    page.wait_for_selector("#player-controls:not(.hidden)")
    page.wait_for_function(
        "() => document.querySelectorAll('#player-preplay-subs .choice').length > 1",
        timeout=15000,
    )
    page.evaluate(
        """() => {
          const playable = [...document.querySelectorAll('#player-preplay-subs [data-pre-sub]')]
            .find((btn) => btn.dataset.preSub !== '' && !btn.disabled);
          if (playable) playable.click();
        }"""
    )
    page.locator("#player-play").click()
    page.wait_for_selector("#player-stage:not(.hidden)", timeout=15000)
    page.wait_for_function(
        """() => {
          const overlay = document.querySelector('.player-subtitles-overlay');
          const stage = document.getElementById('player-stage');
          const player = document.getElementById('player');
          return overlay && stage.contains(overlay) && player.contains(overlay)
            && overlay.textContent.trim().length > 0;
        }""",
        timeout=8000,
    )
    info = page.evaluate(
        """() => {
          const overlay = document.querySelector('.player-subtitles-overlay');
          const stage = document.getElementById('player-stage');
          const video = document.getElementById('player-video');
          return {
            text: overlay.textContent.trim(),
            inStage: stage.contains(overlay),
            tracks: video.querySelectorAll('track').length,
            nativeShowing: [...video.textTracks].some((track) => track.mode === 'showing'),
            z: getComputedStyle(overlay).zIndex,
            pointer: getComputedStyle(overlay).pointerEvents,
            controls: video.controls,
            remote: video.disableRemotePlayback,
            pip: video.disablePictureInPicture,
            controlsList: video.getAttribute('controlslist') || '',
          };
        }"""
    )
    assert info["controls"] is False, "native video controls must stay off"
    assert info["remote"] is True, "remote playback must be disabled"
    assert info["pip"] is True, "picture-in-picture must be disabled"
    assert "noremoteplayback" in info["controlsList"]
    assert info["text"], "subtitle overlay must render cue text"
    assert info["inStage"], "overlay must live inside the fullscreen player container"
    assert info["tracks"] == 0, "native track elements must stay unused outside iOS fullscreen"
    assert not info["nativeShowing"], "native tracks must not render subtitles"
    assert info["pointer"] == "none"
    if ARTIFACTS:
        page.screenshot(
            path=os.path.join(ARTIFACTS, "subtitulos_tv_1280x720.png"),
            full_page=False,
        )
    context.close()
    return info["text"]


def press_back(page, kind):
    if kind == "Escape":
        page.keyboard.press("Escape")
        return
    page.evaluate(
        """() => {
          const ev = new KeyboardEvent('keydown', { key: 'GoBack', bubbles: true, cancelable: true });
          Object.defineProperty(ev, 'keyCode', { get: () => 461 });
          Object.defineProperty(ev, 'which', { get: () => 461 });
          document.dispatchEvent(ev);
        }"""
    )


def check_player_back(browser):
    context, page = open_app(browser, 1280, 720, True)
    page.evaluate("(path) => playMedia(path, path.split('/').pop())", VIDEO)
    page.wait_for_selector("#player-controls:not(.hidden)")
    page.locator("#player-play").click()
    page.wait_for_selector("#player-stage:not(.hidden)", timeout=15000)
    page.evaluate("() => showPlayerHud(true)")
    page.wait_for_function(
        "() => !document.getElementById('player-stage').classList.contains('hud-hidden')"
    )
    for kind in ("Escape", "461"):
        page.evaluate("() => showPlayerHud(true)")
        page.wait_for_function(
            "() => !document.getElementById('player-stage').classList.contains('hud-hidden')"
        )
        press_back(page, kind)
        page.wait_for_timeout(500)
        state = page.evaluate(
            """() => ({
              playerOpen: !document.getElementById('player').classList.contains('hidden'),
              stageOpen: !document.getElementById('player-stage').classList.contains('hidden'),
              hudHidden: document.getElementById('player-stage').classList.contains('hud-hidden'),
            })"""
        )
        assert state["playerOpen"] and state["stageOpen"], f"{kind}: first Back must keep the player open"
        assert state["hudHidden"], f"{kind}: first Back must hide the player HUD"
        press_back(page, kind)
        page.wait_for_function(
            "() => document.getElementById('player').classList.contains('hidden')",
            timeout=5000,
        )
        if kind == "Escape":
            page.evaluate("(path) => playMedia(path, path.split('/').pop())", VIDEO)
            page.wait_for_selector("#player-controls:not(.hidden)")
            page.locator("#player-play").click()
            page.wait_for_selector("#player-stage:not(.hidden)", timeout=15000)
    context.close()


def main():
    with sync_playwright() as p:
        browser = launch(p)
        check_layout(browser)
        check_preplay(browser)
        text = check_subtitles(browser)
        check_player_back(browser)
        browser.close()
    print("tv oled ok:", text)


if __name__ == "__main__":
    main()
