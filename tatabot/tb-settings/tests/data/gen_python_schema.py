# Run from src-tauri/: uv run python ../tatabot/tb-settings/tests/data/gen_python_schema.py
import json, pathlib
from adb_auto_player.games.clash_of_critters.settings import Settings
out = pathlib.Path(__file__).with_name("coc_schema_python.json")
out.write_text(json.dumps(Settings.model_json_schema(), indent=1, ensure_ascii=False, sort_keys=True), encoding="utf-8")
