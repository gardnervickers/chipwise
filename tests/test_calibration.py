"""Measured energy factors and holder compliance, and the commands that produce them."""
from dataclasses import replace
from pathlib import Path

import pytest

from mymill_feeds.calibration import calibrate_deflection, calibrate_power
from mymill_feeds.cli import main
from mymill_feeds.engine import _normalized_tool, _tip_deflection_mm, evaluate_cut
from mymill_feeds.holemaking import calculate_tapping
from mymill_feeds.models import CutConstraints, Range, RecommendationRequest, ToolProfile
from mymill_feeds.profiles import (
    clear_profile_cache,
    default_machine_ini_path,
    load_machine_profile,
    load_machine_profile_from_ini,
    load_material_profile,
)
from mymill_feeds.repository import YamlRepository

FIXTURE_CONFIG = Path(__file__).parent / "fixtures" / "mill-config"
ENDMILL = ToolProfile(name="1/4 carbide", tool_material="carbide", diameter_mm=6.35, flutes=3, stickout_mm=25.0,
                      flute_length_mm=19.0, helix_angle_deg=45.0)


def cut(machine, material="aluminum", tool=ENDMILL):
    request = RecommendationRequest(
        machine=machine, tool=tool, material=load_material_profile(material),
        constraints=CutConstraints(doc_mm=Range.fixed(6), woc_mm=Range.fixed(1), surface_speed_m_min=Range.fixed(80),
                                   chipload_mm=Range.fixed(.04), deflection_policy="report"),
    )
    return evaluate_cut(request, surface_speed_m_min=80, chipload_mm=.04, woc_mm=1, doc_mm=6)


@pytest.fixture
def config_root(monkeypatch, tmp_path):
    clear_profile_cache()
    machines = tmp_path / "mymill_feeds" / "profiles" / "machines"
    machines.mkdir(parents=True)
    monkeypatch.setenv("FUSION_CAM_CONFIG_ROOT", str(tmp_path))
    yield tmp_path
    clear_profile_cache()


def test_energy_factor_scales_the_material_it_names():
    machine = load_machine_profile("mymill")
    base, calibrated = cut(machine), cut(replace(machine, energy_factors=(("aluminum", 1.3),)))
    for name in ("power_kw", "torque_nm", "cutting_force_n", "deflection_mm"):
        assert getattr(calibrated, name) == pytest.approx(1.3 * getattr(base, name)), name
    other = replace(machine, energy_factors=(("steel_1018", 1.3),))
    assert cut(other).power_kw == pytest.approx(base.power_kw)
    tap = calculate_tapping(machine, load_material_profile("aluminum"), nominal_diameter_mm=6, pitch_mm=1)
    tapped = calculate_tapping(replace(machine, energy_factors=(("aluminum", 1.3),)), load_material_profile("aluminum"),
                               nominal_diameter_mm=6, pitch_mm=1)
    assert tapped.torque_nm == pytest.approx(1.3 * tap.torque_nm)


def test_holder_compliance_adds_to_the_tool_bending():
    machine = load_machine_profile("mymill")
    base = cut(machine)
    held = cut(replace(machine, holder_compliance_um_per_n=0.5))
    assert held.deflection_mm == pytest.approx(base.deflection_mm + base.peak_cutting_force_n * 0.0005)
    assert held.bending_stress_mpa == pytest.approx(base.bending_stress_mpa)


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


def power_readings(model_kw, factor, idle_w=180.0, efficiency=0.8):
    return [idle_w + 1000.0 * kw * factor / efficiency for kw in model_kw]


def test_power_calibration_recovers_a_known_factor_and_exponent():
    machine, material = load_machine_profile("mymill"), load_material_profile("aluminum")
    feeds = [1000.0, 1600.0, 2400.0]
    probe = calibrate_power(machine, material, ENDMILL, rpm=4000, doc_mm=6, woc_mm=1, idle_w=180,
                            cuts=[(feed, 1000.0) for feed in feeds])
    watts = power_readings([r.model_kw for r in probe.readings], 1.16)
    # A factor already on the machine does not change the absolute result.
    result = calibrate_power(replace(machine, energy_factors=(("aluminum", 2.0),)), material, ENDMILL, rpm=4000,
                             doc_mm=6, woc_mm=1, idle_w=180, cuts=list(zip(feeds, watts)))
    assert result.energy_factor == pytest.approx(1.16)
    assert all(r.ratio == pytest.approx(1.16) for r in result.readings)
    assert min(r.chip_mm for r in result.readings) >= 0.02
    assert result.measured_exponent == pytest.approx(material.chip_thickness_exponent, abs=1e-6)
    # The model side excludes the tool-wear allowance.
    assert result.readings[0].model_kw == pytest.approx(cut_power(machine, material, 1000.0) / 1.25)


def cut_power(machine, material, feed):
    chipload = feed / (4000 * 3)
    speed = 3.141592653589793 * 6.35 * 4000 / 1000
    request = RecommendationRequest(
        machine=machine, tool=ENDMILL, material=material,
        constraints=CutConstraints(doc_mm=Range.fixed(6), woc_mm=Range.fixed(1), surface_speed_m_min=Range.fixed(speed),
                                   chipload_mm=Range.fixed(chipload), radial_chip_thinning=False,
                                   deflection_policy="report"))
    return evaluate_cut(request, surface_speed_m_min=speed, chipload_mm=chipload, woc_mm=1, doc_mm=6).power_kw


def test_power_calibration_rejects_readings_at_or_below_idle():
    with pytest.raises(ValueError, match="not above idle"):
        calibrate_power(load_machine_profile("mymill"), load_material_profile("aluminum"), ENDMILL,
                        rpm=4000, doc_mm=6, woc_mm=1, idle_w=180, cuts=[(1000, 170)])


def test_deflection_calibration_recovers_holder_compliance():
    per_newton = _tip_deflection_mm(_normalized_tool(ENDMILL), 1.0)
    holder = 0.21e-3
    readings = [(force, force * (per_newton + holder), force * holder) for force in (49.0, 98.0)]
    result = calibrate_deflection(ENDMILL, readings)
    assert result.holder_compliance_um_per_n == pytest.approx(0.21)
    assert result.tool_ratio == pytest.approx(1.0)
    stiff = calibrate_deflection(ENDMILL, [(50.0, 0.5 * 50.0 * per_newton, None)])
    assert stiff.holder_compliance_um_per_n == 0.0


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
