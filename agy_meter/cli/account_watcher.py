"""Zero-spawn Windows Credential Manager watcher for agy account switches."""

from __future__ import annotations

import ctypes
import subprocess
import sys
from ctypes import wintypes

from agy_meter.cli.parser import parse_login_status

DEFAULT_CRED_TARGET = "gemini:antigravity-unified"
CRED_TYPE_GENERIC = 1
_CREATE_NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0)


class _FILETIME(ctypes.Structure):
    _fields_ = [
        ("dwLowDateTime", wintypes.DWORD),
        ("dwHighDateTime", wintypes.DWORD),
    ]


class _CREDENTIALW(ctypes.Structure):
    _fields_ = [
        ("Flags", wintypes.DWORD),
        ("Type", wintypes.DWORD),
        ("TargetName", wintypes.LPWSTR),
        ("Comment", wintypes.LPWSTR),
        ("LastWritten", _FILETIME),
        ("CredentialBlobSize", wintypes.DWORD),
        ("CredentialBlob", ctypes.c_void_p),
        ("Persist", wintypes.DWORD),
        ("AttributeCount", wintypes.DWORD),
        ("Attributes", ctypes.c_void_p),
        ("TargetAlias", wintypes.LPWSTR),
        ("UserName", wintypes.LPWSTR),
    ]


def read_credential_last_written(target: str = DEFAULT_CRED_TARGET) -> int | None:
    """Read ONLY the LastWritten FILETIME metadata for the agy credential.

    Never inspects or copies CredentialBlob. Returns None if not found or non-Windows.
    """
    if sys.platform != "win32":
        return None
    advapi32 = ctypes.windll.advapi32
    cred_ptr = ctypes.POINTER(_CREDENTIALW)()
    ok = advapi32.CredReadW(target, CRED_TYPE_GENERIC, 0, ctypes.byref(cred_ptr))
    if not ok or not cred_ptr:
        return None
    try:
        ft = cred_ptr.contents.LastWritten
        return (int(ft.dwHighDateTime) << 32) | int(ft.dwLowDateTime)
    finally:
        advapi32.CredFree(cred_ptr)


def query_cli_login_email(timeout: float = 12.0) -> str | None:
    """Run `agy login --status` once and return the active email or None."""
    try:
        proc = subprocess.run(
            ["agy", "login", "--status"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            creationflags=_CREATE_NO_WINDOW,
        )
    except Exception:
        return None
    output = f"{proc.stdout or ''}\n{proc.stderr or ''}"
    if proc.returncode != 0:
        return None
    return parse_login_status(output)


class AccountWatcher:
    """Detects account switches without spawning `agy` on routine polls."""

    def __init__(self, target: str = DEFAULT_CRED_TARGET) -> None:
        self.target = target
        self._last_written_seen: int | None = None
        self._initialized: bool = False
        self.current_email: str | None = None

    @property
    def last_written(self) -> int | None:
        return self._last_written_seen

    def seed(self, email: str | None) -> None:
        """Record the currently authenticated account email and credential timestamp."""
        self.current_email = email
        self._last_written_seen = read_credential_last_written(self.target)
        self._initialized = True

    def check_for_change(self, force: bool = False) -> tuple[bool, str | None, bool]:
        """Check whether the active account changed.

        Returns (account_changed, active_email, spawned_status_check).
        """
        current_lw = read_credential_last_written(self.target)
        metadata_changed = (not self._initialized) or (current_lw != self._last_written_seen)

        if not force and not metadata_changed:
            return False, self.current_email, False

        self._last_written_seen = current_lw
        self._initialized = True

        # If credential disappeared completely, treat as logged out without even spawning agy.
        if sys.platform == "win32" and current_lw is None and not force:
            changed = self.current_email is not None
            self.current_email = None
            return changed, None, False

        email = query_cli_login_email()
        changed = email != self.current_email
        self.current_email = email
        return changed, email, True
