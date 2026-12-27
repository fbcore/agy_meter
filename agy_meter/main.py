"""Application entry point with single-instance lock and clean shutdown."""

from __future__ import annotations

import atexit
import signal
import sys
from pathlib import Path

from PySide6.QtGui import QIcon
from PySide6.QtNetwork import QLocalServer, QLocalSocket
from PySide6.QtWidgets import QApplication

from agy_meter.config import AppConfig
from agy_meter.controller import MeterController
from agy_meter.storage.db import UsageDatabase

IPC_NAME = "agy_meter_single_instance_v1"


def resource_path(rel_path: str) -> Path:
    base = Path(getattr(sys, "_MEIPASS", Path(__file__).resolve().parents[1]))
    return base / rel_path


def main() -> int:
    app = QApplication(sys.argv)
    app.setQuitOnLastWindowClosed(False)
    app.setApplicationName("agy_meter")
    icon_file = resource_path("assets/agy_meter.ico")
    if icon_file.exists():
        app.setWindowIcon(QIcon(str(icon_file)))

    # Single-instance check: if another instance is already running, focus it and exit
    probe = QLocalSocket()
    probe.connectToServer(IPC_NAME)
    if probe.waitForConnected(250):
        probe.write(b"SHOW\n")
        probe.flush()
        probe.waitForBytesWritten(250)
        probe.disconnectFromServer()
        return 0

    QLocalServer.removeServer(IPC_NAME)
    server = QLocalServer()
    server.listen(IPC_NAME)

    config = AppConfig.load()
    db = UsageDatabase()
    controller = MeterController(config, db)

    def on_new_conn() -> None:
        sock = server.nextPendingConnection()
        if sock is not None:
            sock.waitForReadyRead(100)
            controller.window.show()
            controller.window.raise_()
            controller.window.activateWindow()
            sock.close()

    server.newConnection.connect(on_new_conn)

    def cleanup() -> None:
        controller.shutdown()
        server.close()

    atexit.register(cleanup)
    app.aboutToQuit.connect(cleanup)

    for sig in (signal.SIGINT, signal.SIGTERM):
        try:
            signal.signal(sig, lambda *_: controller.quit_app())
        except Exception:
            pass

    return app.exec()


if __name__ == "__main__":
    raise SystemExit(main())
