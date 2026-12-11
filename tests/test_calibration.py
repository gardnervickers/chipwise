"""Measured energy factors and holder compliance, and the commands that produce them."""
from dataclasses import replace
from pathlib import Path

import pytest

from mymill_feeds.cli import main
from mymill_feeds.profiles import (
    clear_profile_cache,
    default_machine_ini_path,
    load_machine_profile,
    load_machine_profile_from_ini,
)
from mymill_feeds.repository import YamlRepository

FIXTURE_CONFIG = Path(__file__).parent / "fixtures" / "mill-config"


@pytest.fixture
def config_root(monkeypatch, tmp_path):
    clear_profile_cache()
    machines = tmp_path / "mymill_feeds" / "profiles" / "machines"
    machines.mkdir(parents=True)
    monkeypatch.setenv("FUSION_CAM_CONFIG_ROOT", str(tmp_path))
    yield tmp_path
    clear_profile_cache()


def test_machine_profile_reads_the_measured_values(config_root):
    text = (FIXTURE_CONFIG / "mymill_feeds" / "profiles" / "machines" / "mymill.yaml").read_text()
    path = config_root / "mymill_feeds" / "profiles" / "machines" / "mymill.yaml"
    path.write_text(text + "energy_factors:\n  aluminum: 1.16\n  steel_1018: 0.9\nholder_compliance_um_per_n: 0.21\n")
    machine = load_machine_profile("mymill")
    assert machine.energy_factors == (("aluminum", 1.16), ("steel_1018", 0.9))
    assert machine.energy_factor("aluminum") == 1.16 and machine.energy_factor("brass") == 1.0
    assert machine.holder_compliance_um_per_n == 0.21
    # The profile editor keeps them when it saves the machine.
    repository = YamlRepository(config_root)
    repository.save_machine("mymill", replace(repository.get_machine("mymill"), power_scale=0.8))
    clear_profile_cache()
    saved = load_machine_profile("mymill")
    assert saved.power_scale == 0.8 and saved.energy_factors == machine.energy_factors
    assert saved.holder_compliance_um_per_n == 0.21


@pytest.mark.parametrize("extra,message", [
    ("energy_factors:\n  aluminium: 1.1\n", "aluminium, which is not a material profile"),
    ("energy_factors:\n  aluminum: -1\n", "must be a positive number"),
    ("holder_compliance_um_per_n: -0.1\n", "zero or more"),
])
def test_bad_measured_values_are_named(config_root, extra, message):
    text = (FIXTURE_CONFIG / "mymill_feeds" / "profiles" / "machines" / "mymill.yaml").read_text()
    (config_root / "mymill_feeds" / "profiles" / "machines" / "mymill.yaml").write_text(text + extra)
    with pytest.raises(ValueError, match=message):
        load_machine_profile("mymill")


def test_ini_calibration_file_reads_the_same_values(tmp_path):
    calibration = tmp_path / "calibration.yaml"
    calibration.write_text((FIXTURE_CONFIG / "mymill_feeds" / "data" / "mymill_calibration.yaml").read_text()
                           + "energy_factors:\n  aluminum: 1.16\nholder_compliance_um_per_n: 0.21\n")
    machine = load_machine_profile_from_ini(default_machine_ini_path(), calibration)
    assert machine.power_scale == 0.9
    assert machine.energy_factors == (("aluminum", 1.16),) and machine.holder_compliance_um_per_n == 0.21


def test_calibrate_power_command_prints_the_factor_to_write(capsys):
    exit_code = main(["calibrate-power", "--material", "aluminum", "--diameter-mm", "6.35", "--flutes", "3",
                      "--helix-deg", "45", "--rpm", "4000", "--doc-mm", "6", "--woc-mm", "1", "--idle-w", "180",
                      "--cut", "1000:300", "--cut", "1600:355", "--cut", "2400:420"])
    out = capsys.readouterr().out
    assert exit_code == 0
    assert "energy_factors:\n  aluminum: " in out and "mymill.yaml" in out
    assert "Fitted chip-thickness exponent" in out


def test_calibrate_commands_name_bad_input(capsys):
    assert main(["calibrate-power", "--material", "aluminum", "--diameter-mm", "6.35", "--flutes", "3", "--rpm", "4000",
                 "--doc-mm", "6", "--woc-mm", "1", "--idle-w", "180", "--cut", "1000"]) == 1
    assert "expected 2 numbers" in capsys.readouterr().err
    assert main(["calibrate-deflection", "--diameter-mm", "6.35", "--stickout-mm", "25", "--flute-length-mm", "19",
                 "--reading", "49:0.02:0.006"]) == 0
    assert "holder_compliance_um_per_n:" in capsys.readouterr().out
