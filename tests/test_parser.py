"""Unit tests for agy CLI usage and login parsers."""

from __future__ import annotations

import json
from datetime import datetime, timedelta, timezone

from agy_meter.cli.parser import (
    parse_acp_usage_markdown,
    parse_cli_usage_json,
    parse_email_from_acp_log,
    parse_login_status,
)


SAMPLE_ACP_MARKDOWN = """### Session
- Context: 0 / 1048576 tokens (0%)
- Total tokens: 0

### Quota
- **Gemini Models**
  - Weekly Limit Remaining: 97% (resets 2027-01-03 06:53 KST)
  - Five Hour Limit Remaining: 93% (resets 2026-12-27 17:44 KST)
- **Claude and GPT models**
  - Weekly Limit Remaining: 0% (resets 2026-12-31 11:09 KST)
  - Five Hour Limit Remaining: disabled
"""


def test_parse_acp_usage_markdown_standard():
    readings = parse_acp_usage_markdown(SAMPLE_ACP_MARKDOWN)
    assert len(readings) == 4

    by_key = {(r.model_group, r.bucket_window): r for r in readings}
    g_w = by_key[("Gemini Models", "weekly")]
    assert g_w.raw_remaining_pct == 97.0
    assert not g_w.disabled
    expected_gw = datetime(2027, 1, 3, 6, 53, tzinfo=timezone(timedelta(hours=9))).timestamp()
    assert g_w.reset_ts == expected_gw

    g_5 = by_key[("Gemini Models", "5h")]
    assert g_5.raw_remaining_pct == 93.0
    assert not g_5.disabled

    c_w = by_key[("Claude and GPT models", "weekly")]
    assert c_w.raw_remaining_pct == 0.0
    assert not c_w.disabled

    c_5 = by_key[("Claude and GPT models", "5h")]
    assert c_5.disabled is True
    assert c_5.reset_ts is None


def test_parse_acp_usage_markdown_missing_reset_and_decimal():
    md = """### Quota
- **Gemini Models**
  - Five Hour Limit Remaining: 100%
  - Weekly Limit Remaining: 84.5% (resets 2027-01-02 21:53:06 UTC)
"""
    readings = parse_acp_usage_markdown(md)
    by_key = {(r.model_group, r.bucket_window): r for r in readings}
    assert by_key[("Gemini Models", "5h")].raw_remaining_pct == 100.0
    assert by_key[("Gemini Models", "5h")].reset_ts is None
    assert by_key[("Gemini Models", "weekly")].raw_remaining_pct == 84.5
    expected_utc = datetime(2027, 1, 2, 21, 53, 6, tzinfo=timezone.utc).timestamp()
    assert by_key[("Gemini Models", "weekly")].reset_ts == expected_utc


def test_parse_cli_usage_json():
    payload = {
        "command": {
            "name": "usage",
            "data": {
                "groups": [
                    {
                        "name": "Gemini Models",
                        "buckets": [
                            {
                                "window": "weekly",
                                "remaining_fraction": 0.967,
                                "reset_time": "2027-01-02T21:53:06Z",
                            },
                            {
                                "window": "5h",
                                "remaining_fraction": 0.94,
                                "reset_time": "2026-12-27T08:44:31Z",
                            },
                        ],
                    },
                    {
                        "name": "Claude and GPT models",
                        "buckets": [
                            {
                                "window": "5h",
                                "disabled": True,
                                "remaining_fraction": 1.0,
                            }
                        ],
                    },
                ]
            },
        }
    }
    readings = parse_cli_usage_json(json.dumps(payload))
    by_key = {(r.model_group, r.bucket_window): r for r in readings}
    assert abs(by_key[("Gemini Models", "weekly")].raw_remaining_pct - 96.7) < 1e-6
    assert abs(by_key[("Gemini Models", "5h")].raw_remaining_pct - 94.0) < 1e-6
    assert by_key[("Claude and GPT models", "5h")].disabled is True


def test_parse_login_status_and_log_email():
    assert parse_login_status("Signed in as fbcore26@gmail.com (Google OAuth).") == "fbcore26@gmail.com"
    assert parse_login_status("Not signed in") is None

    log_txt = (
        "I1227 server_oauth.go:385] applyAuthResult: email=user1@example.com, authMethod=consumer\n"
        "I1227 server_oauth.go:403] OAuth: authenticated successfully as user2@example.com\n"
    )
    assert parse_email_from_acp_log(log_txt) == "user2@example.com"
