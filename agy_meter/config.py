"""Application configuration and data directory helpers."""

from __future__ import annotations

import json
import os
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any


def get_data_dir() -> Path:
    override = os.environ.get("AGY_METER_DATA_DIR")
    if override:
        path = Path(override)
    else:
        local_appdata = os.environ.get("LOCALAPPDATA") or str(Path.home() / "AppData" / "Local")
        path = Path(local_appdata) / "agy_meter"
    path.mkdir(parents=True, exist_ok=True)
    return path


def get_db_path() -> Path:
    return get_data_dir() / "usage.db"


def get_config_path() -> Path:
    return get_data_dir() / "config.json"


def get_log_dir() -> Path:
    path = get_data_dir() / "logs"
    path.mkdir(parents=True, exist_ok=True)
    return path


def get_empty_cwd() -> Path:
    """Return an isolated empty directory for agy acp cwd so no workspace context is injected."""
    path = get_data_dir() / "empty_cwd"
    path.mkdir(parents=True, exist_ok=True)
    return path


DEFAULT_WARMUP_GROUPS: dict[str, bool] = {
    "Gemini Models": True,
    "Claude and GPT models": False,
}

DEFAULT_WARMUP_MODELS: dict[str, list[str]] = {
    "Gemini Models": ["gemini-4-hydrogen", "low"],
    "Claude and GPT models": ["claude-sonnet-5-5", "low"],
}


@dataclass
class AppConfig:
    poll_interval_sec: int = 60
    always_on_top: bool = True
    compact_mode: bool = False
    window_geometry: dict[str, int] | None = None
    opacity: float = 0.96
    selected_group: str = "Gemini Models"
    selected_window: str = "weekly"
    chart_mode: str = "remaining"  # "remaining" (unified weekly + 5h band) or "burn_rate"
    chart_range: str = "5h"  # "1h", "5h", "24h", "7d", "all"
    warmup_enabled_groups: dict[str, bool] = field(
        default_factory=lambda: dict(DEFAULT_WARMUP_GROUPS)
    )
    warmup_models: dict[str, list[str]] = field(
        default_factory=lambda: {k: list(v) for k, v in DEFAULT_WARMUP_MODELS.items()}
    )
    warmup_on_idle_100: bool = False
    warmup_active_hours_enabled: bool = True
    warmup_start_hour: int = 7
    warmup_end_hour: int = 23
    warmup_cooldown_min: int = 15
    high_precision_on_manual_refresh: bool = False
    start_with_windows: bool = False
    theme: str = "dark"  # "dark" or "light"
    font_scale: float = 1.0
    reset_time_format: str = "absolute"  # "absolute" | "relative" | "both"
    notify_on_usable_recovery: bool = True
    language: str = "system"  # "system" | "en" | "ko"

    def get_warmup_model(self, model_group: str) -> tuple[str, str]:
        pair = self.warmup_models.get(model_group)
        if pair and len(pair) >= 2:
            return str(pair[0]), str(pair[1])
        if model_group in DEFAULT_WARMUP_MODELS:
            m, e = DEFAULT_WARMUP_MODELS[model_group]
            return m, e
        return "gemini-4-hydrogen", "low"

    def is_group_warmup_enabled(self, model_group: str) -> bool:
        return bool(self.warmup_enabled_groups.get(model_group, False))

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)

    @classmethod
    def from_dict(cls, data: dict[str, Any]) -> AppConfig:
        cfg = cls()
        for key in (
            "poll_interval_sec",
            "always_on_top",
            "compact_mode",
            "window_geometry",
            "opacity",
            "selected_group",
            "selected_window",
            "chart_mode",
            "chart_range",
            "warmup_on_idle_100",
            "warmup_active_hours_enabled",
            "warmup_start_hour",
            "warmup_end_hour",
            "warmup_cooldown_min",
            "high_precision_on_manual_refresh",
            "start_with_windows",
            "theme",
            "font_scale",
            "reset_time_format",
            "notify_on_usable_recovery",
            "language",
        ):
            if key in data:
                setattr(cfg, key, data[key])
        if isinstance(data.get("warmup_enabled_groups"), dict):
            merged = dict(DEFAULT_WARMUP_GROUPS)
            merged.update({str(k): bool(v) for k, v in data["warmup_enabled_groups"].items()})
            cfg.warmup_enabled_groups = merged
        if isinstance(data.get("warmup_models"), dict):
            merged_models = {k: list(v) for k, v in DEFAULT_WARMUP_MODELS.items()}
            for k, v in data["warmup_models"].items():
                if isinstance(v, (list, tuple)) and len(v) >= 2:
                    merged_models[str(k)] = [str(v[0]), str(v[1])]
            cfg.warmup_models = merged_models

        cfg.poll_interval_sec = max(30, min(600, int(cfg.poll_interval_sec)))
        cfg.opacity = max(0.55, min(1.0, float(cfg.opacity)))
        cfg.warmup_start_hour = max(0, min(23, int(cfg.warmup_start_hour)))
        cfg.warmup_end_hour = max(0, min(24, int(cfg.warmup_end_hour)))
        cfg.warmup_cooldown_min = max(5, min(240, int(cfg.warmup_cooldown_min)))
        if cfg.selected_window not in ("5h", "weekly"):
            cfg.selected_window = "5h"
        if cfg.chart_mode not in ("burn_rate", "remaining"):
            cfg.chart_mode = "burn_rate"
        if cfg.chart_range not in ("1h", "5h", "24h", "7d", "all"):
            cfg.chart_range = "5h"
        if cfg.theme not in ("dark", "light"):
            cfg.theme = "dark"
        cfg.font_scale = max(0.85, min(1.40, float(cfg.font_scale)))
        if cfg.reset_time_format not in ("absolute", "relative", "both"):
            cfg.reset_time_format = "absolute"
        cfg.notify_on_usable_recovery = bool(cfg.notify_on_usable_recovery)
        if cfg.language not in ("system", "en", "ko"):
            cfg.language = "system"
        return cfg

    def save(self, path: Path | None = None) -> None:
        target = path or get_config_path()
        target.parent.mkdir(parents=True, exist_ok=True)
        tmp = target.with_suffix(".json.tmp")
        tmp.write_text(json.dumps(self.to_dict(), indent=2, ensure_ascii=False), encoding="utf-8")
        tmp.replace(target)

    @classmethod
    def load(cls, path: Path | None = None) -> AppConfig:
        target = path or get_config_path()
        if not target.exists():
            return cls()
        try:
            raw = json.loads(target.read_text(encoding="utf-8"))
            if isinstance(raw, dict):
                return cls.from_dict(raw)
        except Exception:
            pass
        return cls()
