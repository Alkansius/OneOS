#!/usr/bin/env python3
"""Unit tests for Eon OS org.freedesktop.timedate1 daemon (eon-timedated)."""

from __future__ import annotations

import importlib.machinery
import importlib.util
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

SCRIPT_PATH = Path(__file__).resolve().parent / "eon-timedated"


def _load_module():
    loader = importlib.machinery.SourceFileLoader("eon_timedated", str(SCRIPT_PATH))
    spec = importlib.util.spec_from_loader("eon_timedated", loader)
    assert spec is not None
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


timedated = _load_module()


class TestTimeDateBackend(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.zoneinfo = self.root / "usr/share/zoneinfo"
        (self.zoneinfo / "Europe").mkdir(parents=True)
        (self.zoneinfo / "America").mkdir(parents=True)
        (self.zoneinfo / "posix/Europe").mkdir(parents=True)
        (self.zoneinfo / "Europe/Kyiv").write_bytes(b"TZif2-kyiv")
        (self.zoneinfo / "Europe/Warsaw").write_bytes(b"TZif2-warsaw")
        (self.zoneinfo / "America/New_York").write_bytes(b"TZif2-ny")
        (self.zoneinfo / "UTC").write_bytes(b"TZif2-utc")
        (self.zoneinfo / "posix/Europe/Kyiv").write_bytes(b"TZif2-posix")
        (self.zoneinfo / "zone1970.tab").write_text(
            "# comment\n"
            "UA\t+5026+03031\tEurope/Kyiv\n"
            "PL\t+5215+02100\tEurope/Warsaw\n"
            "US\t+404251-0740023\tAmerica/New_York\n",
            encoding="utf-8",
        )
        self.etc = self.root / "etc"
        self.etc.mkdir(parents=True)
        self.initd = self.etc / "init.d"
        self.initd.mkdir(parents=True)
        self.runlevel_default = self.etc / "runlevels/default"
        self.runlevel_default.mkdir(parents=True)
        self.commands: list[list[str]] = []

        def fake_runner(cmd: list[str]) -> subprocess.CompletedProcess[str]:
            self.commands.append(cmd)
            return subprocess.CompletedProcess(cmd, 0, "", "")

        self.backend = timedated.TimeDateBackend(
            zoneinfo_dir=self.zoneinfo,
            localtime_path=self.etc / "localtime",
            timezone_file=self.etc / "timezone",
            hwclock_conf=self.etc / "conf.d/hwclock",
            initd_dir=self.initd,
            runlevel_default_dir=self.runlevel_default,
            rtc_epoch_path=self.root / "sys/class/rtc/rtc0/since_epoch",
            runner=fake_runner,
        )

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_list_timezones_reads_tab_and_includes_utc(self) -> None:
        zones = self.backend.list_timezones()
        self.assertEqual(zones, ["America/New_York", "Europe/Kyiv", "Europe/Warsaw", "UTC"])

    def test_list_timezones_fallback_scan_skips_posix(self) -> None:
        (self.zoneinfo / "zone1970.tab").unlink()
        zones = self.backend.list_timezones()
        self.assertEqual(zones, ["America/New_York", "Europe/Kyiv", "Europe/Warsaw", "UTC"])
        self.assertNotIn("posix/Europe/Kyiv", zones)

    def test_set_and_get_timezone_updates_symlink_and_file(self) -> None:
        self.assertEqual(self.backend.get_timezone(), "UTC")
        applied = self.backend.set_timezone("Europe/Kyiv")
        self.assertEqual(applied, "Europe/Kyiv")
        self.assertTrue((self.etc / "localtime").is_symlink())
        self.assertEqual(os.readlink(self.etc / "localtime"), str(self.zoneinfo / "Europe/Kyiv"))
        self.assertEqual((self.etc / "timezone").read_text(encoding="utf-8"), "Europe/Kyiv\n")
        self.assertEqual(self.backend.get_timezone(), "Europe/Kyiv")

    def test_get_timezone_falls_back_to_timezone_file(self) -> None:
        (self.etc / "timezone").write_text("Europe/Warsaw\n", encoding="utf-8")
        self.assertEqual(self.backend.get_timezone(), "Europe/Warsaw")

    def test_set_timezone_rejects_traversal_and_invalid_names(self) -> None:
        for bad in ("../etc/passwd", "/etc/passwd", "Europe/../UTC", "Mars/Olympus", "Europe/Kyiv;id"):
            with self.assertRaises(ValueError):
                self.backend.set_timezone(bad)

    def test_local_rtc_read_and_write(self) -> None:
        self.assertFalse(self.backend.get_local_rtc())
        with mock.patch("shutil.which", return_value="/sbin/hwclock"):
            self.backend.set_local_rtc(True, fix_system=False)
        self.assertTrue(self.backend.get_local_rtc())
        self.assertIn('clock="local"', (self.etc / "conf.d/hwclock").read_text(encoding="utf-8"))
        self.assertIn(["hwclock", "--systohc", "--localtime"], self.commands)

        with mock.patch("shutil.which", return_value="/sbin/hwclock"):
            self.backend.set_local_rtc(False, fix_system=True)
        self.assertFalse(self.backend.get_local_rtc())
        self.assertIn('clock="UTC"', (self.etc / "conf.d/hwclock").read_text(encoding="utf-8"))
        self.assertIn(["hwclock", "--hctosys", "--utc"], self.commands)

    def test_ntp_detection_and_toggle(self) -> None:
        self.assertFalse(self.backend.can_ntp())
        self.assertFalse(self.backend.get_ntp_enabled())

        chronyd = self.initd / "chronyd"
        chronyd.write_text("#!/sbin/openrc-run\n", encoding="utf-8")
        chronyd.chmod(0o755)
        self.assertTrue(self.backend.can_ntp())

        with mock.patch("shutil.which", side_effect=lambda x: f"/sbin/{x}"):
            self.backend.set_ntp(True)
        self.assertIn(["rc-update", "add", "chronyd", "default"], self.commands)
        self.assertIn(["rc-service", "chronyd", "start"], self.commands)

        os.symlink(chronyd, self.runlevel_default / "chronyd")
        self.assertTrue(self.backend.get_ntp_enabled())

        self.commands.clear()
        with mock.patch("shutil.which", side_effect=lambda x: f"/sbin/{x}"):
            self.backend.set_ntp(False)
        self.assertIn(["rc-service", "chronyd", "stop"], self.commands)
        self.assertIn(["rc-update", "del", "chronyd", "default"], self.commands)

    def test_introspection_xml_parses_with_gio(self) -> None:
        import gi

        gi.require_version("Gio", "2.0")
        from gi.repository import Gio

        node = Gio.DBusNodeInfo.new_for_xml(timedated.INTROSPECTION_XML)
        self.assertEqual(len(node.interfaces), 1)
        iface = node.interfaces[0]
        self.assertEqual(iface.name, "org.freedesktop.timedate1")
        methods = {m.name for m in iface.methods}
        props = {p.name for p in iface.properties}
        self.assertEqual(methods, {"ListTimezones", "SetTime", "SetTimezone", "SetLocalRTC", "SetNTP"})
        self.assertEqual(
            props,
            {"Timezone", "LocalRTC", "CanNTP", "NTP", "NTPSynchronized", "TimeUSec", "RTCTimeUSec"},
        )


if __name__ == "__main__":
    unittest.main()
