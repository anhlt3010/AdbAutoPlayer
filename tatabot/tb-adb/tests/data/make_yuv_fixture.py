"""Record how the Python bot turns a decoded H264 frame into pixels.

``device_stream.py`` decodes with PyAV and calls ``frame.to_ndarray(format="rgb24")``
on the yuv420p frame (``_screenshot_mixin.py`` then swaps it to BGR). This script
builds a seeded yuv420p frame, converts it through the same PyAV call and writes:

- ``yuv420p_96x64.yuv``: the Y, U and V planes, tightly packed,
- ``yuv420p_96x64.rgb``: the rgb24 output of PyAV.

Run from ``src-tauri/``::

    uv run python ../tatabot/tb-adb/tests/data/make_yuv_fixture.py
"""

from pathlib import Path

import av
import numpy as np

WIDTH = 96
HEIGHT = 64
OUT = Path(__file__).resolve().parent


def main() -> None:
    """Write the fixture files next to this script."""
    rng = np.random.default_rng(20261202)
    y = rng.integers(0, 256, (HEIGHT, WIDTH), dtype=np.uint8)
    y[0, :] = np.linspace(0, 255, WIDTH).astype(np.uint8)
    u = rng.integers(0, 256, (HEIGHT // 2, WIDTH // 2), dtype=np.uint8)
    v = rng.integers(0, 256, (HEIGHT // 2, WIDTH // 2), dtype=np.uint8)
    u[0, :] = 0
    v[0, :] = 255
    planes = np.concatenate([y.ravel(), u.ravel(), v.ravel()])
    frame = av.VideoFrame.from_ndarray(planes.reshape(-1, WIDTH), format="yuv420p")
    rgb = frame.to_ndarray(format="rgb24")
    (OUT / f"yuv420p_{WIDTH}x{HEIGHT}.yuv").write_bytes(planes.tobytes())
    (OUT / f"yuv420p_{WIDTH}x{HEIGHT}.rgb").write_bytes(rgb.tobytes())
    print(f"PyAV {av.__version__}, frame range {frame.color_range}")


if __name__ == "__main__":
    main()
