#!/usr/bin/env python3
"""Unit and GTK4 UI tests for Eon OS 15-language graphical installer."""

from __future__ import annotations

import importlib.machinery
import importlib.util
import unittest
from pathlib import Path

INSTALLER_DIR = Path(__file__).resolve().parent
SCRIPT_PATH = INSTALLER_DIR / "eon-installer"
STYLE_PATH = INSTALLER_DIR / "style.css"


def _load_installer():
    loader = importlib.machinery.SourceFileLoader("eon_installer", str(SCRIPT_PATH))
    spec = importlib.util.spec_from_loader("eon_installer", loader)
    assert spec is not None
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


installer = _load_installer()


class TestInstallerLocalization(unittest.TestCase):
    def test_all_15_languages_have_complete_translations(self) -> None:
        self.assertEqual(len(installer.LANGUAGES), 15)
        en_keys = set(installer.STRINGS["en"].keys())
        lang_codes = [entry[0] for entry in installer.LANGUAGES]
        self.assertEqual(set(installer.STRINGS.keys()), set(lang_codes))

        kb_codes = {code for code, _ in installer.KEYBOARD_LAYOUTS}
        for code, locale_code, label, default_kb, default_tz in installer.LANGUAGES:
            self.assertTrue(locale_code.endswith(".UTF-8"), code)
            self.assertTrue(label.strip(), code)
            self.assertIn(default_kb, kb_codes, code)
            self.assertTrue(default_tz, code)

            table = installer.STRINGS[code]
            self.assertEqual(set(table.keys()), en_keys, f"Key mismatch for {code}")
            for k, val in table.items():
                if k == "steps":
                    self.assertIsInstance(val, list)
                    self.assertEqual(len(val), 6, f"Expected 6 steps for {code}")
                    self.assertTrue(all(isinstance(s, str) and s.strip() for s in val))
                else:
                    self.assertIsInstance(val, str)
                    self.assertTrue(val.strip(), f"Empty string {code}.{k}")

    def test_css_parses_cleanly_with_gtk4(self) -> None:
        installer.Gtk.init()
        errors: list[str] = []
        provider = installer.Gtk.CssProvider()
        provider.connect("parsing-error", lambda _p, _sec, err: errors.append(err.message))
        provider.load_from_path(str(STYLE_PATH))
        self.assertEqual(errors, [])

    def test_unified_language_dropdown_switches_all_15_languages(self) -> None:
        app = installer.Adw.Application(
            application_id="org.eonos.Installer.Test",
            flags=installer.Gio.ApplicationFlags.NON_UNIQUE,
        )
        seen: list[tuple[str, str, str]] = []

        def on_activate(gtk_app) -> None:
            win = installer.EonInstallerWindow(gtk_app)
            # Single unified language selector on Welcome screen; no duplicate locale_row on Region screen.
            self.assertTrue(hasattr(win, "lang_dropdown"))
            self.assertFalse(hasattr(win, "locale_row"))

            for idx, (code, _loc, _label, default_kb, default_tz) in enumerate(installer.LANGUAGES):
                win.lang_dropdown.set_selected(idx)
                self.assertEqual(win.lang, code)
                self.assertEqual(win.lang_idx, idx)
                self.assertEqual(win.welcome_title_lbl.get_text(), installer.STRINGS[code]["welcome_title"])
                self.assertEqual(win.start_install_btn.get_label(), installer.STRINGS[code]["install_start"])
                kb_code = installer.KEYBOARD_LAYOUTS[win.kb_row.get_selected()][0]
                self.assertEqual(kb_code, default_kb)
                if default_tz in win.timezones:
                    tz_item = win.tz_row.get_selected_item()
                    self.assertEqual(tz_item.get_string(), default_tz)
                seen.append((code, win.welcome_title_lbl.get_text(), kb_code))

            win.destroy()
            gtk_app.quit()

        app.connect("activate", on_activate)
        app.run([])
        self.assertEqual(len(seen), 15)


if __name__ == "__main__":
    unittest.main()
