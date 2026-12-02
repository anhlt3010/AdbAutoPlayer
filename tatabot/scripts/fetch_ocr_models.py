"""Copy the OCR models and ONNX Runtime of the Python bot into ``tb-ocr/models/``.

These files (~49 MB) are not committed to git. ``tb-ocr`` uses exactly what the
Python bot's ``RapidOCR()`` default config loads, taken from the repo venv:

- ``PP-OCRv6_det_small.onnx`` (text detection),
- ``ch_ppocr_mobile_v2.0_cls_mobile.onnx`` (text angle classifier),
- ``PP-OCRv6_rec_small.onnx`` (text recognition; its character dictionary is
  embedded in the ONNX metadata key ``character``, no separate file),
- the ONNX Runtime library of the venv's ``onnxruntime`` package
  (``onnxruntime.dll`` on Windows), which ``tb-ocr`` loads at run time.

Run from the repo root (any Python 3, only the standard library is used)::

    python tatabot/scripts/fetch_ocr_models.py

If the venv copy is missing (``uv sync`` in ``src-tauri/`` installs ``rapidocr`` and
``onnxruntime``; rapidocr downloads its models on first use), the script prints the
download locations instead.
"""

import hashlib
import shutil
import sys
from pathlib import Path

TATABOT = Path(__file__).resolve().parents[1]
REPO = TATABOT.parent
DEST = TATABOT / "tb-ocr" / "models"
VENV = REPO / ".venv"

_BASE = "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.9.2/onnx"
# name -> (download URL, SHA-256), from rapidocr's default_models.yaml
MODELS = {
    "PP-OCRv6_det_small.onnx": (
        f"{_BASE}/PP-OCRv6/det/PP-OCRv6_det_small.onnx",
        "090f04abcd9d9a7498bc4ebf677e4cb9bdce1fe4197ddb7e529f1ef44e1ff94f",
    ),
    "PP-OCRv6_rec_small.onnx": (
        f"{_BASE}/PP-OCRv6/rec/PP-OCRv6_rec_small.onnx",
        "6f327246b50388f3c176ae304bd95767ea6dc0c9ae92153ef8cbe210b3c14884",
    ),
    "ch_ppocr_mobile_v2.0_cls_mobile.onnx": (
        f"{_BASE}/PP-OCRv4/cls/ch_ppocr_mobile_v2.0_cls_mobile.onnx",
        "e47acedf663230f8863ff1ab0e64dd2d82b838fceb5957146dab185a89d6215c",
    ),
}
RUNTIME_HINT = (
    "the onnxruntime 1.28 CPU package (pip wheel `onnxruntime==1.28.0`, file "
    "onnxruntime/capi/onnxruntime.dll, or the onnxruntime-win-x64-1.28.0.zip "
    "release of github.com/microsoft/onnxruntime, file lib/onnxruntime.dll)"
)


def _site_packages() -> list[Path]:
    dirs = [VENV / "Lib" / "site-packages"]  # Windows venv
    dirs += sorted((VENV / "lib").glob("python3*/site-packages"))  # POSIX venv
    return [d for d in dirs if d.is_dir()]


def _runtime_source() -> tuple[Path, str] | None:
    """The venv's ONNX Runtime library and the name tb-ocr expects for it."""
    for site in _site_packages():
        capi = site / "onnxruntime" / "capi"
        if (capi / "onnxruntime.dll").is_file():
            return capi / "onnxruntime.dll", "onnxruntime.dll"
        for pattern, name in (
            ("libonnxruntime.so*", "libonnxruntime.so"),
            ("libonnxruntime*.dylib", "libonnxruntime.dylib"),
        ):
            found = sorted(capi.glob(pattern))
            if found:
                return found[0], name
    return None


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _copy(source: Path, name: str) -> None:
    target = DEST / name
    shutil.copyfile(source, target)
    print(f"copied {source} -> {target} ({target.stat().st_size} bytes)")


def main() -> int:
    """Copy every file; print download hints for the missing ones.

    Returns:
        0 when every file is in place, 1 otherwise.
    """
    DEST.mkdir(parents=True, exist_ok=True)
    missing: list[str] = []
    for name, (url, sha256) in MODELS.items():
        source = next(
            (
                site / "rapidocr" / "models" / name
                for site in _site_packages()
                if (site / "rapidocr" / "models" / name).is_file()
            ),
            None,
        )
        if source is None:
            missing.append(f"  {name}\n    {url}\n    sha256 {sha256}")
            continue
        _copy(source, name)
        if _sha256(DEST / name) != sha256:
            print(f"WARNING: SHA-256 of {name} differs from {sha256}")
    runtime = _runtime_source()
    if runtime is None:
        missing.append(f"  ONNX Runtime library: {RUNTIME_HINT}")
    else:
        _copy(*runtime)
    if missing:
        print("\nNot found in the repo venv (run `uv sync` in src-tauri/ and one OCR")
        print(f"call of the Python bot, or download them by hand into {DEST}):")
        print("\n".join(missing))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
