"""Test helper: formation sources of the Clash of Critters tests."""

import json
from pathlib import Path


class DirSource:
    """A formation source that reads ``<root>/<chapter>/<stage>.json`` files."""

    def __init__(self, root: Path) -> None:
        self.root = root

    def _read(self, path: Path) -> dict | None:
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return None
        return data if isinstance(data, dict) else None

    def stage(self, stage: object) -> dict | None:
        chapter = str(stage).split("-", maxsplit=1)[0]
        return self._read(self.root / chapter / f"{stage}.json")

    def dojo_stage(self, element: str, stage: object) -> dict | None:
        return self._read(self.root / element / f"{stage}.json")
