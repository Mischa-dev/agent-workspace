"""Verify orchestration using synthetic command results. No simulator is started."""

import json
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
            app = directory / "Build/Products/Debug-iphonesimulator/Workspace.app"
            app.mkdir(parents=True)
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
        self.assertIn("build-for-testing", command)
        self.assertNotIn("-allowProvisioningUpdates", command)

    @patch.object(smoke, "output")
    @patch.object(smoke.subprocess, "run")
    def test_every_ui_test_must_run_and_pass(self, run, output):
        with tempfile.TemporaryDirectory() as folder:
            directory = Path(folder)
            products = directory / "Build/Products"
            products.mkdir(parents=True)
            (products / "Workspace.xctestrun").touch()
            for passed, failed, skipped in [(8, 0, 0), (0, 0, 0), (7, 1, 0), (7, 0, 1)]:
                with self.subTest(passed=passed, failed=failed, skipped=skipped):
                    output.return_value = json.dumps(
                        {"passedTests": passed, "failedTests": failed, "skippedTests": skipped})
                    if passed == 8:
                        self.assertEqual(smoke.interact(directory, "device", "pad"), 8)
                    else:
                        with self.assertRaises(SystemExit):
                            smoke.interact(directory, "device", "pad")
        self.assertIn("id=device", run.call_args.args[0])
        self.assertTrue(run.call_args.kwargs["check"])

    @patch.object(smoke, "simctl")
    def test_install_failure_only_cleans_up_the_new_device(self, simctl):
        device = "00000000-0000-0000-0000-000000000123"
        failure = subprocess.CalledProcessError(1, "install")
        simctl.side_effect = [device, "", failure, "", ""]
        with self.assertRaises(subprocess.CalledProcessError):
            smoke.capture(Path("Workspace.app"), Path("out"), "runtime", "phone", "type")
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
            smoke.capture(Path("Workspace.app"), Path("out"), "runtime", "pad", "type")
        simctl.assert_called_once_with("create", "Workspace sample pad", "type", "runtime")

    @patch.object(smoke, "interact", return_value=8)
    @patch.object(smoke.time, "sleep")
    @patch.object(smoke, "output")
    @patch.object(smoke, "simctl")
    def test_check_the_launched_process_and_image_before_success(self, simctl, output, _sleep, _interact):
        device = "00000000-0000-0000-0000-000000000456"
        with tempfile.TemporaryDirectory() as folder:
            app = Path(folder) / "Workspace.app"
            image = app.parent / "pad.png"
            for executable, data in [("Workspace", b""), ("Other", b"sample"), ("Workspace", b"sample")]:
                with self.subTest(executable=executable, data=data):
                    image.write_bytes(data)
                    output.return_value = f"{app}/{executable}"
                    simctl.reset_mock()
                    simctl.side_effect = [device, "", "", f"{smoke.APP_ID}: 34", "", "", ""]
                    if executable == "Workspace" and data:
                        report = smoke.capture(app, app.parent, "runtime", "pad", "type")
                        self.assertEqual(report, {"model": smoke.MODELS["pad"], "pid": 34,
                                                  "image": image.name, "ui_tests": 8})
                    else:
                        with self.assertRaises(SystemExit):
                            smoke.capture(app, app.parent, "runtime", "pad", "type")
                    output.assert_called_with("ps", "-p", "34", "-o", "comm=")
                    self.assertEqual(simctl.call_args_list[-4:], [
                        call("launch", device, smoke.APP_ID),
                        call("io", device, "screenshot", str(image)),
                        call("shutdown", device),
                        call("delete", device),
                    ])


if __name__ == "__main__":
    unittest.main()
