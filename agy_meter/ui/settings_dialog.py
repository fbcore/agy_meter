"""Settings & History dialog with i18n, 20x scale override, and always-on-top fix."""

from __future__ import annotations

import sys
import time
from datetime import datetime
from pathlib import Path

from PySide6.QtCore import Qt, Signal
from PySide6.QtGui import QColor
from PySide6.QtWidgets import (
    QAbstractItemView,
    QButtonGroup,
    QCheckBox,
    QComboBox,
    QDialog,
    QDoubleSpinBox,
    QFormLayout,
    QFrame,
    QGroupBox,
    QHBoxLayout,
    QHeaderView,
    QLabel,
    QLineEdit,
    QMessageBox,
    QPushButton,
    QRadioButton,
    QScrollArea,
    QSpinBox,
    QTableWidget,
    QTableWidgetItem,
    QTabWidget,
    QVBoxLayout,
    QWidget,
)

from agy_meter.cli.warmup_manager import describe_warmup_preview
from agy_meter.config import AppConfig
from agy_meter.i18n import format_duration_loc, tr
from agy_meter.storage.db import UsageDatabase
from agy_meter.storage.models import UsageSnapshot
from agy_meter.ui.theme import (
    build_dialog_qss,
    format_scaled_pct,
    get_palette,
    series_color_for_theme,
)

RUN_REG_KEY = r"Software\Microsoft\Windows\CurrentVersion\Run"
RUN_REG_NAME = "agy_meter"


def _set_windows_autostart(enabled: bool) -> None:
    if sys.platform != "win32":
        return
    try:
        import winreg

        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN_REG_KEY, 0, winreg.KEY_SET_VALUE) as key:
            if enabled:
                if getattr(sys, "frozen", False):
                    cmd = f'"{sys.executable}"'
                else:
                    root = Path(__file__).resolve().parents[2]
                    launcher = root / "run_widget.pyw"
                    exe = Path(sys.executable)
                    pythonw = exe.with_name("pythonw.exe")
                    runner = str(pythonw if pythonw.exists() else exe)
                    cmd = f'"{runner}" "{launcher}"'
                winreg.SetValueEx(key, RUN_REG_NAME, 0, winreg.REG_SZ, cmd)
            else:
                try:
                    winreg.DeleteValue(key, RUN_REG_NAME)
                except FileNotFoundError:
                    pass
    except Exception:
        pass


class SettingsDialog(QDialog):
    config_saved = Signal()
    switch_account_requested = Signal()
    warmup_test_requested = Signal(str)  # model_group
    scales_changed = Signal()

    def __init__(
        self,
        config: AppConfig,
        db: UsageDatabase,
        initial_tab: int = 0,
        early_only_default: bool = False,
        latest_snapshot: UsageSnapshot | None = None,
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self.config = config
        self.db = db
        self.latest_snapshot = latest_snapshot
        self.palette_theme = get_palette(config.theme)

        # Ensure Settings dialog always stays ABOVE the widget when always-on-top is enabled
        parent_on_top = bool(parent is not None and (parent.windowFlags() & Qt.WindowStaysOnTopHint))
        if config.always_on_top or parent_on_top:
            self.setWindowFlag(Qt.WindowStaysOnTopHint, True)

        self.setWindowTitle(tr("settings_title"))
        self.resize(780, 620)
        self.setStyleSheet(build_dialog_qss(self.palette_theme, config.font_scale))

        root = QVBoxLayout(self)
        root.setContentsMargins(14, 14, 14, 14)
        root.setSpacing(10)

        self.tabs = QTabWidget()
        root.addWidget(self.tabs, 1)

        self.tabs.addTab(self._build_general_tab(), tr("tab_general"))
        self.tabs.addTab(self._build_accounts_tab(), tr("tab_accounts"))
        self.tabs.addTab(self._build_warmup_tab(), tr("tab_warmup"))
        self.tabs.addTab(self._build_resets_tab(early_only_default), tr("tab_resets"))

        btn_row = QHBoxLayout()
        btn_row.addStretch()
        btn_cancel = QPushButton(tr("btn_cancel"))
        btn_cancel.clicked.connect(self.reject)
        btn_save = QPushButton(tr("btn_save"))
        btn_save.setObjectName("primaryBtn")
        btn_save.clicked.connect(self._save_and_close)
        btn_row.addWidget(btn_cancel)
        btn_row.addWidget(btn_save)
        root.addLayout(btn_row)

        if 0 <= initial_tab < self.tabs.count():
            self.tabs.setCurrentIndex(initial_tab)

    def _build_general_tab(self) -> QWidget:
        pal = self.palette_theme
        w = QWidget()
        layout = QVBoxLayout(w)
        form = QFormLayout()
        form.setSpacing(10)

        self.combo_lang = QComboBox()
        self.combo_lang.addItem(tr("lang_system"), "system")
        self.combo_lang.addItem(tr("lang_en"), "en")
        self.combo_lang.addItem(tr("lang_ko"), "ko")
        self.combo_lang.setCurrentIndex(max(0, self.combo_lang.findData(self.config.language)))
        form.addRow(tr("lbl_language"), self.combo_lang)

        self.combo_theme = QComboBox()
        self.combo_theme.addItem(tr("theme_dark"), "dark")
        self.combo_theme.addItem(tr("theme_light"), "light")
        self.combo_theme.setCurrentIndex(max(0, self.combo_theme.findData(self.config.theme)))
        form.addRow(tr("lbl_theme"), self.combo_theme)

        self.combo_font_scale = QComboBox()
        self.combo_font_scale.addItem(tr("font_small"), 0.90)
        self.combo_font_scale.addItem(tr("font_default"), 1.00)
        self.combo_font_scale.addItem(tr("font_large"), 1.15)
        self.combo_font_scale.addItem(tr("font_xlarge"), 1.30)
        best_idx = min(
            range(self.combo_font_scale.count()),
            key=lambda i: abs(float(self.combo_font_scale.itemData(i)) - self.config.font_scale),
        )
        self.combo_font_scale.setCurrentIndex(best_idx)
        form.addRow(tr("lbl_font_scale"), self.combo_font_scale)

        self.combo_reset_fmt = QComboBox()
        self.combo_reset_fmt.addItem(tr("fmt_abs"), "absolute")
        self.combo_reset_fmt.addItem(tr("fmt_rel"), "relative")
        self.combo_reset_fmt.addItem(tr("fmt_both"), "both")
        self.combo_reset_fmt.setCurrentIndex(
            max(0, self.combo_reset_fmt.findData(self.config.reset_time_format))
        )
        form.addRow(tr("lbl_reset_fmt"), self.combo_reset_fmt)

        self.spin_poll = QSpinBox()
        self.spin_poll.setRange(30, 600)
        self.spin_poll.setSingleStep(15)
        self.spin_poll.setSuffix(tr("unit_sec"))
        self.spin_poll.setValue(self.config.poll_interval_sec)
        form.addRow(tr("lbl_poll"), self.spin_poll)

        self.spin_opacity = QDoubleSpinBox()
        self.spin_opacity.setRange(0.55, 1.0)
        self.spin_opacity.setSingleStep(0.05)
        self.spin_opacity.setValue(self.config.opacity)
        form.addRow(tr("lbl_opacity"), self.spin_opacity)

        self.chk_top = QCheckBox(tr("chk_top"))
        self.chk_top.setChecked(self.config.always_on_top)
        form.addRow("", self.chk_top)

        self.chk_usable_notify = QCheckBox(tr("chk_usable_notify"))
        self.chk_usable_notify.setChecked(self.config.notify_on_usable_recovery)
        form.addRow("", self.chk_usable_notify)

        self.chk_precision_manual = QCheckBox(tr("chk_precision"))
        self.chk_precision_manual.setChecked(self.config.high_precision_on_manual_refresh)
        form.addRow("", self.chk_precision_manual)

        self.chk_autostart = QCheckBox(tr("chk_autostart"))
        self.chk_autostart.setChecked(self.config.start_with_windows)
        form.addRow("", self.chk_autostart)

        layout.addLayout(form)

        note = QLabel(tr("general_note"))
        note.setStyleSheet(f"color: {pal.text_muted}; padding-top: 8px;")
        layout.addWidget(note)
        layout.addStretch()
        return w

    def _build_accounts_tab(self) -> QWidget:
        pal = self.palette_theme
        w = QWidget()
        layout = QVBoxLayout(w)
        layout.setSpacing(8)

        desc = QLabel(tr("accounts_note"))
        desc.setStyleSheet(f"color: {pal.text_secondary};")
        desc.setWordWrap(True)
        layout.addWidget(desc)

        self.acct_table = QTableWidget(0, 5)
        self.acct_table.setHorizontalHeaderLabels(
            [tr("col_color"), tr("col_email"), tr("col_tier"), tr("col_detected"), tr("col_override")]
        )
        self.acct_table.setAlternatingRowColors(True)
        self.acct_table.setEditTriggers(QAbstractItemView.NoEditTriggers)
        self.acct_table.setSelectionMode(QAbstractItemView.NoSelection)
        self.acct_table.verticalHeader().setVisible(False)
        hdr = self.acct_table.horizontalHeader()
        hdr.setSectionResizeMode(0, QHeaderView.ResizeToContents)
        hdr.setSectionResizeMode(1, QHeaderView.Stretch)
        hdr.setSectionResizeMode(2, QHeaderView.ResizeToContents)
        hdr.setSectionResizeMode(3, QHeaderView.ResizeToContents)
        hdr.setSectionResizeMode(4, QHeaderView.ResizeToContents)
        layout.addWidget(self.acct_table, 1)

        self._scale_combos: dict[str, QComboBox] = {}
        self._populate_accounts_table()

        row = QHBoxLayout()
        btn_switch = QPushButton(tr("btn_switch_account"))
        btn_switch.clicked.connect(self.switch_account_requested.emit)
        row.addWidget(btn_switch)
        row.addStretch()
        layout.addLayout(row)
        return w

    def _populate_accounts_table(self) -> None:
        pal = self.palette_theme
        accounts = self.db.list_accounts()
        self.acct_table.setRowCount(len(accounts))
        self._scale_combos.clear()
        for r, acct in enumerate(accounts):
            dot_item = QTableWidgetItem("●")
            dot_item.setForeground(series_color_for_theme(acct.color_hex, pal.is_light))
            dot_item.setTextAlignment(Qt.AlignCenter)
            self.acct_table.setItem(r, 0, dot_item)

            self.acct_table.setItem(r, 1, QTableWidgetItem(acct.email))
            self.acct_table.setItem(r, 2, QTableWidgetItem(acct.tier_name or "—"))
            det_str = f"{acct.detected_scale:g}x ({int(round(acct.detected_scale * 100))}%)"
            det_item = QTableWidgetItem(det_str)
            det_item.setTextAlignment(Qt.AlignCenter)
            self.acct_table.setItem(r, 3, det_item)

            combo = QComboBox()
            combo.addItem(tr("scale_auto"), None)
            combo.addItem(tr("scale_1x"), 1.0)
            combo.addItem(tr("scale_5x"), 5.0)
            combo.addItem(tr("scale_20x"), 20.0)
            if acct.scale_override is None:
                combo.setCurrentIndex(0)
            elif acct.scale_override >= 19.5:
                combo.setCurrentIndex(3)
            elif acct.scale_override >= 4.5:
                combo.setCurrentIndex(2)
            else:
                combo.setCurrentIndex(1)
            self._scale_combos[acct.email] = combo
            self.acct_table.setCellWidget(r, 4, combo)
            self.acct_table.setRowHeight(r, 36)

    def _build_warmup_tab(self) -> QWidget:
        pal = self.palette_theme
        scroll = QScrollArea()
        scroll.setWidgetResizable(True)
        scroll.setFrameShape(QFrame.NoFrame)
        scroll.setStyleSheet("QScrollArea { background: transparent; }")

        inner = QWidget()
        inner.setStyleSheet("background: transparent;")
        layout = QVBoxLayout(inner)
        layout.setContentsMargins(2, 2, 6, 2)
        layout.setSpacing(8)

        # Summary
        summary_card = QFrame()
        summary_card.setStyleSheet(
            f"QFrame {{ background-color: {pal.bg_card_alt}; border: 1px solid {pal.border_subtle}; border-radius: 6px; }}"
        )
        sc_lay = QVBoxLayout(summary_card)
        sc_lay.setContentsMargins(10, 8, 10, 8)
        sc_lay.setSpacing(3)
        lbl_sc_title = QLabel(tr("warmup_summary_title"))
        lbl_sc_title.setStyleSheet(f"color: {pal.text_primary}; font-weight: 600; border: none;")
        lbl_sc_body = QLabel(tr("warmup_summary_body"))
        lbl_sc_body.setStyleSheet(f"color: {pal.text_secondary}; border: none;")
        lbl_sc_body.setWordWrap(True)
        sc_lay.addWidget(lbl_sc_title)
        sc_lay.addWidget(lbl_sc_body)
        layout.addWidget(summary_card)

        # Trigger radios
        trigger_box = QGroupBox(tr("warmup_trigger_title"))
        tb_lay = QVBoxLayout(trigger_box)
        tb_lay.setSpacing(4)
        self._trigger_btn_group = QButtonGroup(trigger_box)

        self.rb_after_reset = QRadioButton(tr("warmup_rb_after"))
        self.rb_after_reset.setStyleSheet(f"color: {pal.text_primary}; font-weight: 600;")
        lbl_after_desc = QLabel(tr("warmup_rb_after_desc"))
        lbl_after_desc.setStyleSheet(f"color: {pal.text_secondary}; padding-left: 22px;")
        lbl_after_desc.setWordWrap(True)

        self.rb_idle_100 = QRadioButton(tr("warmup_rb_idle"))
        self.rb_idle_100.setStyleSheet(f"color: {pal.text_primary}; font-weight: 600;")
        lbl_idle_desc = QLabel(tr("warmup_rb_idle_desc"))
        lbl_idle_desc.setStyleSheet(f"color: {pal.text_secondary}; padding-left: 22px;")
        lbl_idle_desc.setWordWrap(True)

        self._trigger_btn_group.addButton(self.rb_after_reset)
        self._trigger_btn_group.addButton(self.rb_idle_100)
        if self.config.warmup_on_idle_100:
            self.rb_idle_100.setChecked(True)
        else:
            self.rb_after_reset.setChecked(True)

        tb_lay.addWidget(self.rb_after_reset)
        tb_lay.addWidget(lbl_after_desc)
        tb_lay.addSpacing(3)
        tb_lay.addWidget(self.rb_idle_100)
        tb_lay.addWidget(lbl_idle_desc)
        layout.addWidget(trigger_box)

        # Live preview
        preview_card = QFrame()
        preview_card.setStyleSheet(
            f"QFrame {{ background-color: {pal.active_pill_bg}; border: 1px solid {pal.active_pill_border}; border-radius: 6px; }}"
        )
        pv_lay = QVBoxLayout(preview_card)
        pv_lay.setContentsMargins(10, 7, 10, 7)
        pv_lay.setSpacing(2)
        lbl_pv_title = QLabel(tr("warmup_preview_title"))
        lbl_pv_title.setStyleSheet(f"color: {pal.color_accent}; font-weight: 600; border: none; background: transparent;")
        self.lbl_warmup_preview = QLabel("")
        self.lbl_warmup_preview.setStyleSheet(f"color: {pal.text_primary}; border: none; background: transparent;")
        self.lbl_warmup_preview.setWordWrap(True)
        pv_lay.addWidget(lbl_pv_title)
        pv_lay.addWidget(self.lbl_warmup_preview)
        layout.addWidget(preview_card)

        # Groups & schedule
        grp_box = QGroupBox(tr("warmup_groups_title"))
        grp_layout = QVBoxLayout(grp_box)
        grp_layout.setSpacing(6)
        self._warmup_checks: dict[str, QCheckBox] = {}
        self._warmup_model_edits: dict[str, tuple[QLineEdit, QComboBox]] = {}
        for group_name in ("Gemini Models", "Claude and GPT models"):
            row = QHBoxLayout()
            chk = QCheckBox(group_name)
            chk.setChecked(self.config.is_group_warmup_enabled(group_name))
            chk.setMinimumWidth(180)
            self._warmup_checks[group_name] = chk

            m_id, effort = self.config.get_warmup_model(group_name)
            edit_model = QLineEdit(m_id)
            combo_effort = QComboBox()
            for ef in ("low", "medium", "high"):
                combo_effort.addItem(ef, ef)
            combo_effort.setCurrentIndex(max(0, combo_effort.findData(effort)))

            btn_test = QPushButton(tr("btn_test"))
            btn_test.clicked.connect(lambda _=False, g=group_name: self._confirm_and_test_warmup(g))

            self._warmup_model_edits[group_name] = (edit_model, combo_effort)
            row.addWidget(chk)
            row.addWidget(QLabel(tr("lbl_model")))
            row.addWidget(edit_model, 1)
            row.addWidget(combo_effort)
            row.addWidget(btn_test)
            grp_layout.addLayout(row)

            chk.toggled.connect(self._update_warmup_preview)
            edit_model.textChanged.connect(self._update_warmup_preview)
            combo_effort.currentIndexChanged.connect(self._update_warmup_preview)

        sched_row = QHBoxLayout()
        self.chk_active_hours = QCheckBox(tr("chk_active_hours"))
        self.chk_active_hours.setChecked(self.config.warmup_active_hours_enabled)
        self.spin_start_h = QSpinBox()
        self.spin_start_h.setRange(0, 23)
        self.spin_start_h.setSuffix(tr("unit_hr"))
        self.spin_start_h.setValue(self.config.warmup_start_hour)
        self.spin_end_h = QSpinBox()
        self.spin_end_h.setRange(1, 24)
        self.spin_end_h.setSuffix(tr("unit_hr"))
        self.spin_end_h.setValue(self.config.warmup_end_hour)
        self.spin_cooldown = QSpinBox()
        self.spin_cooldown.setRange(5, 240)
        self.spin_cooldown.setSuffix(tr("unit_min"))
        self.spin_cooldown.setValue(self.config.warmup_cooldown_min)

        sched_row.addWidget(self.chk_active_hours)
        sched_row.addWidget(self.spin_start_h)
        sched_row.addWidget(QLabel("~"))
        sched_row.addWidget(self.spin_end_h)
        sched_row.addSpacing(12)
        sched_row.addWidget(QLabel(tr("lbl_cooldown")))
        sched_row.addWidget(self.spin_cooldown)
        sched_row.addStretch()
        grp_layout.addLayout(sched_row)
        layout.addWidget(grp_box)

        self.rb_after_reset.toggled.connect(self._update_warmup_preview)
        self.rb_idle_100.toggled.connect(self._update_warmup_preview)
        self.chk_active_hours.toggled.connect(self._update_warmup_preview)
        self.spin_start_h.valueChanged.connect(self._update_warmup_preview)
        self.spin_end_h.valueChanged.connect(self._update_warmup_preview)
        self._update_warmup_preview()

        hist_label = QLabel(tr("warmup_history_title"))
        hist_label.setStyleSheet(f"color: {pal.text_secondary}; font-weight: 600;")
        layout.addWidget(hist_label)

        self.warmup_table = QTableWidget(0, 5)
        self.warmup_table.setMinimumHeight(110)
        self.warmup_table.setHorizontalHeaderLabels(
            [tr("col_time"), tr("col_email"), tr("col_group"), tr("lbl_model").rstrip(":"), tr("col_status")]
        )
        self.warmup_table.setAlternatingRowColors(True)
        self.warmup_table.setEditTriggers(QAbstractItemView.NoEditTriggers)
        self.warmup_table.verticalHeader().setVisible(False)
        wh = self.warmup_table.horizontalHeader()
        wh.setSectionResizeMode(0, QHeaderView.ResizeToContents)
        wh.setSectionResizeMode(1, QHeaderView.ResizeToContents)
        wh.setSectionResizeMode(2, QHeaderView.ResizeToContents)
        wh.setSectionResizeMode(3, QHeaderView.ResizeToContents)
        wh.setSectionResizeMode(4, QHeaderView.Stretch)
        self._populate_warmup_table()
        layout.addWidget(self.warmup_table, 1)

        scroll.setWidget(inner)
        return scroll

    def _confirm_and_test_warmup(self, group_name: str) -> None:
        edit_m, combo_e = self._warmup_model_edits[group_name]
        model_id = edit_m.text().strip() or self.config.get_warmup_model(group_name)[0]
        effort = str(combo_e.currentData() or "low")
        ans = QMessageBox.question(
            self,
            tr("warmup_confirm_title"),
            tr("warmup_confirm_body", group=group_name, model=model_id, effort=effort),
            QMessageBox.Yes | QMessageBox.No,
            QMessageBox.No,
        )
        if ans == QMessageBox.Yes:
            self.warmup_test_requested.emit(group_name)

    def _update_warmup_preview(self) -> None:
        enabled_map = {g: chk.isChecked() for g, chk in self._warmup_checks.items()}
        model_map = {
            g: (edit_m.text().strip() or "gemini-4-hydrogen", str(combo_e.currentData() or "low"))
            for g, (edit_m, combo_e) in self._warmup_model_edits.items()
        }
        text = describe_warmup_preview(
            enabled_groups=enabled_map,
            warmup_models=model_map,
            warmup_on_idle_100=self.rb_idle_100.isChecked(),
            active_hours_enabled=self.chk_active_hours.isChecked(),
            start_hour=int(self.spin_start_h.value()),
            end_hour=int(self.spin_end_h.value()),
            latest_snapshot=self.latest_snapshot,
            now_ts=time.time(),
        )
        self.lbl_warmup_preview.setText(text)

    def _populate_warmup_table(self) -> None:
        pal = self.palette_theme
        records = self.db.list_recent_warmups(limit=30)
        self.warmup_table.setRowCount(len(records))
        for r, rec in enumerate(records):
            dt_s = datetime.fromtimestamp(rec.ts).strftime("%m/%d %H:%M:%S")
            self.warmup_table.setItem(r, 0, QTableWidgetItem(dt_s))
            self.warmup_table.setItem(r, 1, QTableWidgetItem(rec.account_email.split("@", 1)[0]))
            self.warmup_table.setItem(r, 2, QTableWidgetItem(rec.model_group))
            self.warmup_table.setItem(r, 3, QTableWidgetItem(rec.model_used))
            status_txt = f"{rec.status} — {rec.detail}" if rec.detail else rec.status
            st_item = QTableWidgetItem(status_txt)
            if rec.status == "success":
                st_item.setForeground(QColor(pal.color_ok))
            elif rec.status == "error":
                st_item.setForeground(QColor(pal.color_danger))
            self.warmup_table.setItem(r, 4, st_item)

    def _build_resets_tab(self, early_only_default: bool) -> QWidget:
        pal = self.palette_theme
        w = QWidget()
        layout = QVBoxLayout(w)
        layout.setSpacing(8)

        top = QHBoxLayout()
        self.chk_early_only = QCheckBox(tr("chk_early_only"))
        self.chk_early_only.setChecked(early_only_default)
        self.chk_early_only.toggled.connect(self._populate_resets_table)
        top.addWidget(self.chk_early_only)
        top.addStretch()
        self.lbl_reset_count = QLabel("")
        self.lbl_reset_count.setStyleSheet(f"color: {pal.color_gold}; font-weight: 600;")
        top.addWidget(self.lbl_reset_count)
        layout.addLayout(top)

        self.reset_table = QTableWidget(0, 7)
        self.reset_table.setHorizontalHeaderLabels(
            [
                tr("col_time"),
                tr("col_email"),
                tr("col_kind"),
                tr("col_bucket"),
                tr("col_change"),
                tr("col_expected"),
                tr("col_delta"),
            ]
        )
        self.reset_table.setAlternatingRowColors(True)
        self.reset_table.setEditTriggers(QAbstractItemView.NoEditTriggers)
        self.reset_table.verticalHeader().setVisible(False)
        rh = self.reset_table.horizontalHeader()
        rh.setSectionResizeMode(0, QHeaderView.ResizeToContents)
        rh.setSectionResizeMode(1, QHeaderView.ResizeToContents)
        rh.setSectionResizeMode(2, QHeaderView.ResizeToContents)
        rh.setSectionResizeMode(3, QHeaderView.ResizeToContents)
        rh.setSectionResizeMode(4, QHeaderView.Stretch)
        rh.setSectionResizeMode(5, QHeaderView.ResizeToContents)
        rh.setSectionResizeMode(6, QHeaderView.ResizeToContents)
        layout.addWidget(self.reset_table, 1)

        note = QLabel(tr("resets_note"))
        note.setStyleSheet(f"color: {pal.text_muted};")
        layout.addWidget(note)

        self._populate_resets_table()
        return w

    def _populate_resets_table(self) -> None:
        pal = self.palette_theme
        early_only = self.chk_early_only.isChecked()
        events = self.db.list_reset_events(early_only=early_only, limit=200)
        early_total = self.db.count_early_resets()
        self.lbl_reset_count.setText(tr("lbl_early_total", count=early_total))
        self.reset_table.setRowCount(len(events))

        for r, ev in enumerate(events):
            dt_s = datetime.fromtimestamp(ev.ts).strftime("%Y-%m-%d %H:%M")
            self.reset_table.setItem(r, 0, QTableWidgetItem(dt_s))
            self.reset_table.setItem(r, 1, QTableWidgetItem(ev.account_email.split("@", 1)[0]))

            is_early = ev.kind == "early_reset"
            kind_item = QTableWidgetItem(tr("kind_early") if is_early else tr("kind_scheduled"))
            kind_item.setForeground(QColor(pal.color_gold if is_early else pal.text_secondary))
            self.reset_table.setItem(r, 2, kind_item)

            win_lbl = tr("window_weekly") if ev.bucket_window == "weekly" else tr("window_5h")
            self.reset_table.setItem(r, 3, QTableWidgetItem(f"{ev.model_group} · {win_lbl}"))

            prev_s = format_scaled_pct(ev.prev_raw_pct, ev.scale_factor)
            curr_s = format_scaled_pct(ev.curr_raw_pct, ev.scale_factor)
            change_txt = f"{prev_s} → {curr_s}"
            if ev.scale_factor > 1.01:
                change_txt += f" ({ev.prev_raw_pct:.0f}→{ev.curr_raw_pct:.0f}%)"
            self.reset_table.setItem(r, 4, QTableWidgetItem(change_txt))

            exp_txt = (
                datetime.fromtimestamp(ev.expected_reset_ts).strftime("%m/%d %H:%M")
                if ev.expected_reset_ts is not None
                else "—"
            )
            self.reset_table.setItem(r, 5, QTableWidgetItem(exp_txt))

            early_txt = format_duration_loc(ev.early_by_sec) if is_early else "—"
            early_item = QTableWidgetItem(early_txt)
            if is_early:
                early_item.setForeground(QColor(pal.color_gold))
            self.reset_table.setItem(r, 6, early_item)
            self.reset_table.setRowHeight(r, 30)

    def _save_and_close(self) -> None:
        self.config.language = str(self.combo_lang.currentData())
        self.config.theme = str(self.combo_theme.currentData())
        self.config.font_scale = float(self.combo_font_scale.currentData())
        self.config.reset_time_format = str(self.combo_reset_fmt.currentData())
        self.config.poll_interval_sec = int(self.spin_poll.value())
        self.config.opacity = float(self.spin_opacity.value())
        self.config.always_on_top = self.chk_top.isChecked()
        self.config.notify_on_usable_recovery = self.chk_usable_notify.isChecked()
        self.config.high_precision_on_manual_refresh = self.chk_precision_manual.isChecked()

        autostart = self.chk_autostart.isChecked()
        if autostart != self.config.start_with_windows:
            self.config.start_with_windows = autostart
            _set_windows_autostart(autostart)

        for g, chk in self._warmup_checks.items():
            self.config.warmup_enabled_groups[g] = chk.isChecked()
        for g, (edit_m, combo_e) in self._warmup_model_edits.items():
            model_id = edit_m.text().strip()
            if model_id:
                self.config.warmup_models[g] = [model_id, str(combo_e.currentData())]
        self.config.warmup_on_idle_100 = self.rb_idle_100.isChecked()
        self.config.warmup_active_hours_enabled = self.chk_active_hours.isChecked()
        self.config.warmup_start_hour = int(self.spin_start_h.value())
        self.config.warmup_end_hour = int(self.spin_end_h.value())
        self.config.warmup_cooldown_min = int(self.spin_cooldown.value())

        scale_changed = False
        for email, combo in self._scale_combos.items():
            new_override = combo.currentData()
            acct = self.db.get_account(email)
            if acct and acct.scale_override != new_override:
                self.db.set_account_scale_override(email, new_override)
                scale_changed = True

        self.config.save()
        if scale_changed:
            self.scales_changed.emit()
        self.config_saved.emit()
        self.accept()
