"""Completa el selector de perfiles cuando la UI de prueba entra sin uno activo."""


def ensure_profile(page, name="Prueba"):
    page.wait_for_selector("#app:not(.hidden)", timeout=15000)
    page.wait_for_function(
        """() => {
          const gate = document.getElementById('profile-gate');
          const pill = document.getElementById('profile-pill-name');
          if (!gate) return true;
          if (!gate.classList.contains('hidden')) return true;
          return pill && pill.textContent && pill.textContent !== 'Perfil';
        }""",
        timeout=15000,
    )
    hidden = page.evaluate("() => document.getElementById('profile-gate').classList.contains('hidden')")
    if hidden:
        return
    existing = page.locator("[data-profile-id]")
    if existing.count():
        existing.first.click()
    else:
        page.locator("#profile-add").click()
        page.wait_for_selector("#profile-editor:not(.hidden)", timeout=8000)
        page.fill("#profile-editor-name", name)
        page.click("#profile-editor-form button[type=submit]")
    page.wait_for_function(
        "() => document.getElementById('profile-gate').classList.contains('hidden')",
        timeout=8000,
    )
