"""Verify orchestration using synthetic command results. No simulator is started."""

from pathlib import Path
import plistlib
import subprocess
import tempfile
import unittest
from unittest.mock import call, patch

import simulator_smoke as smoke


class SimulatorPreparationTests(unittest.TestCase):
    def test_exact_runtime_and_device_types_are_required(self):
        inventory = {
            "runtimes": [
                {"name": "iOS 18.5", "identifier": "wanted", "isAvailable": True},
                {"name": "iOS 17.2", "identifier": "missing", "isAvailable": False},
            ],
            "devicetypes": [
                {"name": "iPhone 16", "identifier": "phone-type"},
                {"name": "iPad Pro 11-inch (M4)", "identifier": "pad-type"},
            ],
        }
        runtime, pair = smoke.targets(inventory, "18.5")
        self.assertEqual(runtime, "wanted")
        self.assertEqual(pair, {"phone": "phone-type", "pad": "pad-type"})
        with self.assertRaisesRegex(SystemExit, "iOS 17.2"):
            smoke.targets(inventory, "17.2")
        inventory["devicetypes"].pop()
        with self.assertRaisesRegex(SystemExit, "iPad"):
            smoke.targets(inventory, "18.5")

    @patch.object(smoke.subprocess, "run")
    def test_build_is_unsigned_and_rejects_a_device_product(self, run):
        with tempfile.TemporaryDirectory() as folder:
            directory = Path(folder)
            app = directory / "Workspace.app"
            app.mkdir()
            for platform in ("iphonesimulator", "iphoneos"):
                info = {"CFBundleIdentifier": smoke.APP_ID, "DTPlatformName": platform}
                (app / "Info.plist").write_bytes(plistlib.dumps(info))
                if platform == "iphonesimulator":
                    self.assertEqual(smoke.build(directory), app)
                else:
                    with self.assertRaises(SystemExit):
                        smoke.build(directory)
        command = run.call_args.args[0]
        self.assertEqual(command[command.index("-sdk") + 1], "iphonesimulator")
        self.assertIn("CODE_SIGNING_ALLOWED=NO", command)
        self.assertIn("CODE_SIGNING_REQUIRED=NO", command)
        self.assertNotIn("-allowProvisioningUpdates", command)

    @patch.object(smoke, "simctl")
    def test_install_failure_only_cleans_up_the_new_device(self, simctl):
        device = "00000000-0000-0000-0000-000000000123"
        failure = subprocess.CalledProcessError(1, "install")
        simctl.side_effect = [device, "", failure, "", ""]
        with self.assertRaises(subprocess.CalledProcessError):
            smoke.capture(Path("Workspace.app"), "runtime", "phone", "type")
        self.assertEqual(simctl.call_args_list, [
            call("create", "Workspace sample phone", "type", "runtime"),
            call("bootstatus", device, "-b", timeout=150),
            call("install", device, "Workspace.app"),
            call("shutdown", device),
            call("delete", device),
        ])

    @patch.object(smoke, "simctl", return_value="booted")
    def test_never_use_a_broad_or_invalid_device_selector(self, simctl):
        with self.assertRaises(ValueError):
            smoke.capture(Path("Workspace.app"), "runtime", "pad", "type")
        simctl.assert_called_once_with("create", "Workspace sample pad", "type", "runtime")


if __name__ == "__main__":
    unittest.main()
