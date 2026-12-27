"""Persistent single-process JSON-RPC client for `agy acp`."""

from __future__ import annotations

import json
import subprocess
import threading
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from agy_meter.cli.parser import (
    parse_acp_usage_markdown,
    parse_cli_usage_json,
    parse_email_from_acp_log,
)
from agy_meter.config import get_empty_cwd, get_log_dir
from agy_meter.storage.models import BucketReading

_CREATE_NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0)
WARMUP_PROMPT_TEXT = "Reply with only ok. Do not call tools."


@dataclass
class AcpSessionMetadata:
    session_id: str
    email: str | None = None
    tier_id: str | None = None
    tier_name: str | None = None
    available_models: list[str] = field(default_factory=list)
    config_options: list[dict[str, Any]] = field(default_factory=list)


class AcpClientError(RuntimeError):
    """Raised when the persistent `agy acp` process fails or returns an error."""


class PersistentAcpClient:
    """Keeps a single `agy acp` subprocess alive across quota polls and warmups."""

    def __init__(self, cwd: str | Path | None = None) -> None:
        self.cwd = str(cwd or get_empty_cwd())
        self._proc: subprocess.Popen[str] | None = None
        self._reader_thread: threading.Thread | None = None
        self._write_lock = threading.Lock()
        self._req_lock = threading.Lock()
        self._state_lock = threading.Lock()
        self._next_id = 1
        self._pending: dict[int, tuple[threading.Event, dict[str, Any]]] = {}
        self._active_chunks: dict[str, list[str]] = {}
        self._latest_config_options: dict[str, list[dict[str, Any]]] = {}
        self._log_path: Path | None = None
        self._closed = False
        self.meter_session_id: str | None = None
        self.available_models: list[str] = []
        self.tier_id: str | None = None
        self.tier_name: str | None = None
        self.email: str | None = None
        self.restart_count: int = 0
        self.poll_count: int = 0

    @property
    def pid(self) -> int | None:
        proc = self._proc
        if proc is None or proc.poll() is not None:
            return None
        return proc.pid

    def is_running(self) -> bool:
        return self._proc is not None and self._proc.poll() is None

    def _spawn_process(self) -> None:
        log_dir = get_log_dir()
        ts_tag = time.strftime("%Y%m%d_%H%M%S")
        self._log_path = log_dir / f"acp-{ts_tag}-{time.monotonic_ns() % 100000}.log"
        # Prune older acp logs keeping latest 5
        try:
            old_logs = sorted(log_dir.glob("acp-*.log"), key=lambda p: p.stat().st_mtime, reverse=True)
            for p in old_logs[5:]:
                p.unlink(missing_ok=True)
        except Exception:
            pass

        self._closed = False
        self._pending.clear()
        self._active_chunks.clear()
        self._latest_config_options.clear()
        self.meter_session_id = None

        self._proc = subprocess.Popen(
            [
                "agy",
                "acp",
                "--include-default-customizations=false",
                "--log-file",
                str(self._log_path),
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            encoding="utf-8",
            errors="replace",
            bufsize=1,
            creationflags=_CREATE_NO_WINDOW,
        )
        self._reader_thread = threading.Thread(
            target=self._reader_loop, args=(self._proc,), daemon=True, name="acp-reader"
        )
        self._reader_thread.start()

    def _reader_loop(self, proc: subprocess.Popen[str]) -> None:
        assert proc.stdout is not None
        try:
            for raw_line in proc.stdout:
                line = raw_line.strip()
                if not line:
                    continue
                try:
                    msg = json.loads(line)
                except json.JSONDecodeError:
                    continue
                self._dispatch_message(msg)
        except Exception:
            pass
        finally:
            with self._state_lock:
                for req_id, (evt, holder) in list(self._pending.items()):
                    if "msg" not in holder:
                        holder["msg"] = {"error": {"code": -32099, "message": "ACP process exited"}}
                    evt.set()
                self._pending.clear()

    def _dispatch_message(self, msg: dict[str, Any]) -> None:
        # Incoming server -> client request (e.g., session/request_permission):
        # Always deny/cancel so automated warmup prompts can never invoke tools or block.
        if "method" in msg and "id" in msg:
            req_id = msg["id"]
            method = str(msg.get("method") or "")
            if "permission" in method:
                reply = {
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": {"outcome": {"outcome": "cancelled"}},
                }
            else:
                reply = {
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": {"code": -32601, "message": f"Method not supported by agy_meter: {method}"},
                }
            self._send_raw(reply)
            return

        # Notification
        if "method" in msg and "id" not in msg:
            if msg.get("method") == "session/update":
                params = msg.get("params") or {}
                sid = str(params.get("sessionId") or "")
                update = params.get("update") or {}
                kind = update.get("sessionUpdate")
                if kind == "agent_message_chunk":
                    content = update.get("content") or {}
                    if content.get("type") == "text":
                        text = str(content.get("text") or "")
                        with self._state_lock:
                            self._active_chunks.setdefault(sid, []).append(text)
                elif kind == "config_option_update":
                    opts = update.get("configOptions")
                    if isinstance(opts, list):
                        with self._state_lock:
                            self._latest_config_options[sid] = opts
            return

        # Response matching a pending request
        if "id" in msg:
            req_id = msg["id"]
            with self._state_lock:
                entry = self._pending.pop(req_id, None)
            if entry is not None:
                evt, holder = entry
                holder["msg"] = msg
                evt.set()

    def _send_raw(self, payload: dict[str, Any]) -> None:
        proc = self._proc
        if proc is None or proc.stdin is None or proc.poll() is not None:
            raise AcpClientError("ACP process is not running")
        encoded = json.dumps(payload, ensure_ascii=False) + "\n"
        with self._write_lock:
            try:
                proc.stdin.write(encoded)
                proc.stdin.flush()
            except OSError as exc:
                raise AcpClientError(f"Failed writing to ACP stdin: {exc}") from exc

    def _call(self, method: str, params: dict[str, Any], timeout: float = 45.0) -> dict[str, Any]:
        with self._state_lock:
            req_id = self._next_id
            self._next_id += 1
            evt = threading.Event()
            holder: dict[str, Any] = {}
            self._pending[req_id] = (evt, holder)

        try:
            self._send_raw({"jsonrpc": "2.0", "id": req_id, "method": method, "params": params})
        except Exception:
            with self._state_lock:
                self._pending.pop(req_id, None)
            raise

        if not evt.wait(timeout=timeout):
            with self._state_lock:
                self._pending.pop(req_id, None)
            raise AcpClientError(f"ACP request '{method}' timed out after {timeout:.0f}s")

        msg = holder.get("msg") or {}
        if "error" in msg:
            err = msg["error"]
            err_msg = err.get("message") if isinstance(err, dict) else str(err)
            raise AcpClientError(f"ACP error on '{method}': {err_msg}")
        return msg.get("result") or {}

    def _read_email_from_log(self) -> str | None:
        if self._log_path is None or not self._log_path.exists():
            return None
        try:
            text = self._log_path.read_text(encoding="utf-8", errors="replace")
        except Exception:
            return None
        return parse_email_from_acp_log(text)

    @staticmethod
    def _parse_session_meta(result: dict[str, Any]) -> tuple[str, str | None, str | None, list[str], list[dict[str, Any]]]:
        sid = str(result.get("sessionId") or "")
        meta = result.get("_meta") or {}
        ag_meta = meta.get("antigravity") or {}
        tier = ag_meta.get("tier") or {}
        tier_id = tier.get("id") if isinstance(tier, dict) else None
        tier_name = tier.get("name") if isinstance(tier, dict) else None
        models_block = result.get("models") or {}
        avail = [
            str(m.get("modelId"))
            for m in (models_block.get("availableModels") or [])
            if isinstance(m, dict) and m.get("modelId")
        ]
        cfg_opts = result.get("configOptions")
        return sid, tier_id, tier_name, avail, (cfg_opts if isinstance(cfg_opts, list) else [])

    def _open_or_resume_session(self, saved_session_id: str | None) -> dict[str, Any]:
        if saved_session_id:
            try:
                return self._call(
                    "session/resume",
                    {"sessionId": saved_session_id, "cwd": self.cwd, "mcpServers": []},
                    timeout=35.0,
                )
            except AcpClientError:
                pass
        return self._call(
            "session/new",
            {"cwd": self.cwd, "mcpServers": []},
            timeout=45.0,
        )

    def ensure_started(self, saved_meter_session_id: str | None = None) -> AcpSessionMetadata:
        with self._req_lock:
            if not self.is_running():
                self._spawn_process()
                self._call(
                    "initialize",
                    {
                        "protocolVersion": 1,
                        "clientCapabilities": {},
                        "clientInfo": {"name": "agy-meter", "version": "0.1.0"},
                    },
                    timeout=25.0,
                )
            if self.meter_session_id is not None:
                return AcpSessionMetadata(
                    session_id=self.meter_session_id,
                    email=self.email,
                    tier_id=self.tier_id,
                    tier_name=self.tier_name,
                    available_models=list(self.available_models),
                )

            result = self._open_or_resume_session(saved_meter_session_id)
            sid, tier_id, tier_name, avail, cfg_opts = self._parse_session_meta(result)
            if not sid:
                raise AcpClientError("ACP did not return a sessionId")
            self.meter_session_id = sid
            self.tier_id = tier_id
            self.tier_name = tier_name
            self.available_models = avail
            if cfg_opts:
                with self._state_lock:
                    self._latest_config_options[sid] = cfg_opts
            self.email = self._read_email_from_log()
            return AcpSessionMetadata(
                session_id=sid,
                email=self.email,
                tier_id=tier_id,
                tier_name=tier_name,
                available_models=avail,
                config_options=cfg_opts,
            )

    def _run_prompt(self, session_id: str, text: str, timeout: float = 45.0) -> str:
        with self._state_lock:
            self._active_chunks[session_id] = []
        try:
            self._call(
                "session/prompt",
                {"sessionId": session_id, "prompt": [{"type": "text", "text": text}]},
                timeout=timeout,
            )
            with self._state_lock:
                chunks = self._active_chunks.pop(session_id, [])
            return "".join(chunks)
        except Exception:
            with self._state_lock:
                self._active_chunks.pop(session_id, None)
            raise

    def fetch_usage(self, saved_meter_session_id: str | None = None) -> list[BucketReading]:
        """Query `/usage` on the persistent ACP process (restarts once on unexpected crash)."""
        for attempt in range(2):
            try:
                meta = self.ensure_started(saved_meter_session_id=saved_meter_session_id)
                with self._req_lock:
                    markdown = self._run_prompt(meta.session_id, "/usage", timeout=30.0)
                self.poll_count += 1
                readings = parse_acp_usage_markdown(markdown)
                if not readings:
                    raise AcpClientError(f"Unparseable /usage response: {markdown[:200]!r}")
                return readings
            except AcpClientError:
                if attempt == 0:
                    self.restart()
                    continue
                raise
        return []

    def _select_model_option(self, session_id: str, desired_model: str, desired_effort: str) -> str:
        with self._state_lock:
            cfg_opts = list(self._latest_config_options.get(session_id) or [])

        chosen_model = desired_model
        for opt in cfg_opts:
            if opt.get("id") == "model":
                options = opt.get("options") or []
                values = [str(o.get("value")) for o in options if isinstance(o, dict) and o.get("value")]
                if desired_model not in values and values:
                    # Pick a sane fallback inside same family if possible
                    family = "claude" if "claude" in desired_model.lower() else "gemini"
                    for candidate in values:
                        if family in candidate.lower():
                            chosen_model = candidate
                            break
                    else:
                        chosen_model = values[0]
                try:
                    self._call(
                        "session/set_config_option",
                        {"sessionId": session_id, "configId": "model", "value": chosen_model},
                        timeout=15.0,
                    )
                except AcpClientError:
                    pass
            elif opt.get("id") == "thought_level" and desired_effort:
                options = opt.get("options") or []
                values = [str(o.get("value")) for o in options if isinstance(o, dict) and o.get("value")]
                effort = desired_effort if desired_effort in values else (values[0] if values else desired_effort)
                try:
                    self._call(
                        "session/set_config_option",
                        {"sessionId": session_id, "configId": "thought_level", "value": effort},
                        timeout=15.0,
                    )
                except AcpClientError:
                    pass
        return chosen_model

    def send_warmup_prompt(
        self,
        warmup_session_id: str | None,
        model_id: str,
        thought_level: str = "low",
    ) -> tuple[str, str, bool, str]:
        """Send a minimal warmup prompt inside the SAME persistent ACP process.

        Returns (session_id, model_used, success, response_or_error).
        """
        with self._req_lock:
            if not self.is_running():
                raise AcpClientError("ACP process is not running")
            result = self._open_or_resume_session(warmup_session_id)
            sid, _tid, _tname, _avail, cfg_opts = self._parse_session_meta(result)
            if not sid:
                raise AcpClientError("Could not obtain warmup sessionId")
            if cfg_opts:
                with self._state_lock:
                    self._latest_config_options[sid] = cfg_opts
            model_used = self._select_model_option(sid, model_id, thought_level)
            try:
                reply = self._run_prompt(sid, WARMUP_PROMPT_TEXT, timeout=45.0)
                return sid, model_used, True, reply.strip()[:200]
            except AcpClientError as exc:
                return sid, model_used, False, str(exc)

    def restart(self) -> None:
        self.close()
        self.restart_count += 1

    def close(self) -> None:
        with self._req_lock:
            self._closed = True
            proc = self._proc
            self._proc = None
            self.meter_session_id = None
            if proc is None:
                return
            try:
                if proc.stdin:
                    proc.stdin.close()
            except Exception:
                pass
            try:
                proc.wait(timeout=2.0)
            except subprocess.TimeoutExpired:
                try:
                    proc.terminate()
                    proc.wait(timeout=2.0)
                except Exception:
                    try:
                        proc.kill()
                    except Exception:
                        pass
            except Exception:
                pass


def fetch_usage_json_once(timeout: float = 25.0) -> list[BucketReading]:
    """Optional high-precision snapshot via standalone `agy usage --json`."""
    proc = subprocess.run(
        ["agy", "usage", "--json"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
        creationflags=_CREATE_NO_WINDOW,
    )
    if proc.returncode != 0:
        raise AcpClientError(f"agy usage --json failed ({proc.returncode}): {proc.stderr.strip()}")
    return parse_cli_usage_json(proc.stdout)


def run_account_switch_flow(timeout: float = 180.0) -> tuple[bool, str]:
    """Run `agy logout` followed by `agy login` (opens browser for Google OAuth)."""
    try:
        subprocess.run(
            ["agy", "logout"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=20.0,
            creationflags=_CREATE_NO_WINDOW,
        )
    except Exception as exc:
        return False, f"로그아웃 실패: {exc}"

    try:
        proc = subprocess.run(
            ["agy", "login"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            creationflags=_CREATE_NO_WINDOW,
        )
        if proc.returncode == 0:
            return True, (proc.stdout or "로그인 완료").strip()
        return False, (proc.stderr or proc.stdout or f"exit {proc.returncode}").strip()
    except subprocess.TimeoutExpired:
        return False, "로그인 시간이 초과되었습니다."
    except Exception as exc:
        return False, f"로그인 실행 오류: {exc}"
