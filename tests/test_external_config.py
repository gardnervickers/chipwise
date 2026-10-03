import json
from pathlib import Path
import subprocess
import sys

import pytest

from mymill_feeds.profiles import load_machine_profile, list_builtin_profiles, default_tool_database_path


def test_portable_checkout_does_not_require_mill(monkeypatch):
    monkeypatch.delenv('FUSION_CAM_CONFIG_ROOT')
    assert load_machine_profile('pm728vt').max_rpm == 4000
    assert 'mymill' not in list_builtin_profiles('machines')
    with pytest.raises(FileNotFoundError):
        load_machine_profile('mymill')
    assert default_tool_database_path().read_text() == 'tools: {}\n'


def test_external_machine_overrides_builtin(monkeypatch, tmp_path):
    folder = tmp_path/'mymill_feeds/profiles/machines'
    folder.mkdir(parents=True)
    source = Path(__file__).parents[1]/'mymill_feeds/profiles/machines/pm728vt.yaml'
    (folder/'pm728vt.yaml').write_text(source.read_text().replace('max_rpm: 4000', 'max_rpm: 1234'))
    monkeypatch.setenv('FUSION_CAM_CONFIG_ROOT',str(tmp_path))
    assert load_machine_profile('pm728vt').max_rpm == 1234
    assert default_tool_database_path() == tmp_path/'mymill_feeds/data/tools.yaml'
