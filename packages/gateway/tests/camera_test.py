"""Offline fixtures. No hardware, weights or model runtimes required."""
import hashlib
import io
import json
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch, Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "bin"))
import camera as cam

DEVICE = dict(id="video0-fixture", accessible=True)
CPU = dict(device="cpu", ramGiB=8)
DATA = b"fixture only"
SHA = hashlib.sha256(DATA).hexdigest()


def release(family, stable=True):
    return dict(tag_name=f"v{family}.0", published_at="2026-01-01", draft=False,
                prerelease=not stable, assets=[
                    dict(name=f"yolo{family}{variant}.pt", size=len(DATA), digest="sha256:" + SHA)
                    for variant in ["n", "s", "n-seg"]])


def fixture(live=False, disconnect=False):
    stream = Mock()
    stream.read.side_effect = [(True, Mock(shape=(480, 640, 3))),
                               (not disconnect, Mock(shape=(480, 640, 3)))]
    frames = iter([[dict(label="cup", box=[10, 10, 40, 50], confidence=.9)],
                   [dict(label="cup", box=[11, 12, 41, 52], confidence=.8),
                    dict(label="pen", box=[60, 10, 90, 50], confidence=.6)]])
    with patch.object(cam, "devices", return_value=[DEVICE]), patch.object(cam.time, "sleep"):
        try:
            return cam.capture(dict(device=DEVICE["id"], seconds=1), live, lambda _: stream,
                               lambda _: (next(frames), {}), [])
        finally:
            stream.release.assert_called_once()


def snapshot():
    # Pixel fixture goes through the actual worker dispatcher and YOLO result adapter.
    pixels = bytearray(640 * 480 * 3)
    pixels[:3] = bytes([0, 0, 255])
    frame = memoryview(pixels).cast("B", shape=(480, 640, 3))
    stream = Mock()
    stream.read.return_value = (True, frame)
    box = Mock()
    box.cls.item.return_value = 0
    box.conf.item.return_value = .91256
    box.xyxy = [Mock()]
    box.xyxy[0].tolist.return_value = [1., 2., 30., 40.]
    polygon = Mock()
    polygon.__len__ = Mock(return_value=3)
    polygon.__getitem__ = Mock(return_value=polygon)
    polygon.astype.return_value.tolist.return_value = [[1, 2], [30, 2], [30, 40]]
    result = Mock(names={0: "cup"}, boxes=[box])
    result.masks.xy = [polygon]
    runtime = Mock()
    runtime.YOLO.return_value.predict.return_value = [result]
    cv = Mock()
    cv.VideoCapture.return_value = stream
    with patch.dict(sys.modules, {"cv2": cv, "ultralytics": runtime}), patch.object(cam, "offline"), \
            patch.object(cam, "verified", return_value=Path("fixture.pt")), \
            patch.object(cam, "devices", return_value=[DEVICE]):
        data = cam.run("snapshot", dict(device=DEVICE["id"], model="fixture"))
        stream.release.assert_called_once()
        runtime.YOLO.return_value.predict.assert_called_once_with(
            frame, device="cpu", verbose=False, save=False, max_det=50, conf=.25)
        return data


class Camera(unittest.TestCase):
    def test_adapter(self):
        record = snapshot()["last"]["objects"][0]
        self.assertEqual(record["confidence"], .913)
        self.assertEqual(record["box"], [1, 2, 30, 40])
        self.assertEqual(len(record["polygon"]), 3)

    def test_optional_missing(self):
        warnings = []
        with patch.dict(sys.modules, {"transformers": None}):
            self.assertEqual(dict(cam.extras(dict(labels=["chair"], caption=True), warnings)), {})
        self.assertEqual(len(warnings), 2)

    def test_installed_config(self):
        with patch.object(cam.metadata, "distribution") as dist:
            dist.return_value.locate_file.return_value.__truediv__.return_value.is_file.return_value = False
            self.assertFalse(list(cam.candidates([release(26)], dict(CPU, ultralytics="fixture"), "detect", False)))

    def test_network_guard(self):
        script = "import camera,socket; camera.offline(); socket.getaddrinfo('localhost', 80)"
        result = subprocess.run([sys.executable, "-B", "-c", script], cwd=Path(cam.__file__).parent,
                                capture_output=True, timeout=5)
        self.assertIn(b"Camera inference is offline", result.stderr)


    def test_absence_and_hotplug(self):
        with patch.object(cam, "devices", side_effect=[[], [], [DEVICE], []]), patch.object(cam.time, "sleep"):
            self.assertEqual(cam.watch(0)["devices"], [])
            self.assertTrue(cam.watch(1)["changed"])
            with self.assertRaisesRegex(ValueError, "disconnected"):
                cam.selected(DEVICE["id"])

    def test_device_denial(self):
        with patch.object(cam, "devices", return_value=[dict(DEVICE, accessible=False)]):
            with self.assertRaisesRegex(ValueError, "inaccessible"):
                cam.selected(DEVICE["id"])

    def test_tracking(self):
        result = fixture(True)
        self.assertEqual(result["last"]["objects"][0]["track"], 1)
        self.assertEqual(result["last"]["counts"], {"cup": 1, "pen": 1})
        self.assertEqual(result["changes"][1]["appeared"], {"pen": 1})
        self.assertEqual(result["last"]["pixels"], [640, 480])
        self.assertEqual(fixture()["frames"], 1)
        self.assertNotIn("image", json.dumps(result))

    def test_disconnect(self):
        with self.assertRaisesRegex(ValueError, "disconnected"):
            fixture(True, True)

    def test_duration(self):
        for value in (0, 31, 1.5, True):
            with self.assertRaises(ValueError):
                cam.capture(dict(seconds=value), True, None, None, [])

    def test_compatibility(self):
        gpu = dict(CPU, device="cuda:0", gpuGiB=8)
        for info, task, force, expected in [(CPU, "detect", False, "26n.pt"),
                                             (gpu, "detect", False, "26s.pt"),
                                             (gpu, "segment", True, "26n-seg.pt")]:
            with patch.object(cam, "hardware", return_value=info), patch.object(cam, "cached", return_value=[]), \
                    patch.object(cam, "releases", return_value=[release(27, False), release(11), release(26)]):
                plan = cam.setup(dict(cpu=force, task=task), False)
                self.assertTrue(plan["model"].endswith(expected))
        bad = release(26)
        for asset in bad["assets"]:
            asset["digest"] = None
        self.assertFalse(list(cam.candidates([bad], CPU, "detect", False)))

    def test_update_integrity_reuse_and_offline(self):
        with tempfile.TemporaryDirectory() as root, patch.object(cam, "ROOT", Path(root)), \
                patch.object(cam, "hardware", return_value=CPU), \
                patch.object(cam, "releases", return_value=[release(26)]) as rows, \
                patch.object(cam, "fetch") as fetch:
            plan = cam.setup({}, False)
            with self.assertRaisesRegex(ValueError, "Release changed"):
                cam.setup(dict(plan, release="v1.0"), True)
            fetch.assert_not_called()
            fetch.return_value = io.BytesIO(b"x" * len(DATA))
            with self.assertRaisesRegex(ValueError, "mismatch"):
                cam.setup(plan, True)
            self.assertEqual(cam.cached(), [])
            fetch.return_value = io.BytesIO(DATA)
            self.assertFalse(cam.setup(plan, True)["reused"])
            self.assertTrue(cam.setup(plan, True)["reused"])
            self.assertEqual(fetch.call_count, 2)
            rows.side_effect = OSError("offline")
            self.assertEqual(cam.setup({}, False)["models"], [plan["model"]])
            with self.assertRaisesRegex(ValueError, "unavailable"):
                cam.setup(plan, True)
            cam.verified(plan["model"]).write_bytes(b"bad")
            self.assertEqual(cam.cached(), [])
            with self.assertRaises(ValueError):
                cam.verified("../wrong.pt")


if __name__ == "__main__":
    if "--fixture" in sys.argv:
        print(json.dumps(snapshot()))
    elif "--benchmark" in sys.argv:
        times = []
        for _ in range(20):
            start = time.perf_counter()
            result = subprocess.check_output([sys.executable, "-B", __file__, "--fixture"])
            assert json.loads(result)["last"]["counts"] == {"cup": 1}
            times.append(1000 * (time.perf_counter() - start))
        print(f"20 synthetic snapshots, cold worker ms median {statistics.median(times):.1f}, p95 {sorted(times)[18]:.1f}")
    else:
        unittest.main()
