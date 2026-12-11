# Calibrating the model on the mill

The load model uses handbook cutting energies and treats the holder and
spindle as rigid. Two measured values on the machine profile replace those
assumptions without editing the package's material profiles:

```yaml
# In machines/<name>.yaml in the config checkout (FUSION_CAM_CONFIG_ROOT).
energy_factors:
  aluminum: 1.195
holder_compliance_um_per_n: 0.21
```

- `energy_factors` multiply a material's modeled cutting energy, and so its
  power, torque, cutting force, deflection and drill thrust, in milling,
  drilling, tapping and reaming. Materials without a factor use 1. A name that
  is not a material profile is an error, since it would never apply.
- `holder_compliance_um_per_n` is the holder and spindle's give at the tool,
  in micrometres per newton. It is added to the tool's own bending:
  `deflection = tool bending + peak force x compliance`. Unlike a factor on the
  tool's bending, it carries over to other tools and stickouts in the same
  holder. It defaults to 0.

The INI path (`chipwise recommend --machine-ini`) reads the same two keys from
`mymill_calibration.yaml`. The profile editor keeps both when it saves a
machine.

## Power: `chipwise calibrate-power`

With one known end mill, take three to five straight cuts of about 20 seconds
at one RPM, stepdown and width, stepping the feed so the mean chip runs from
about 0.03 to 0.1 mm. Read spindle power at that RPM out of the cut (idle) and
during each cut, from the drive's readout or a plug-in meter on the drive's
supply.

```sh
chipwise calibrate-power --material aluminum --diameter-mm 6.35 --flutes 3 \
  --helix-deg 45 --rpm 4000 --doc-mm 6 --woc-mm 1 --idle-w 180 \
  --cut 1000:300 --cut 1600:355 --cut 2400:420
```

The extra power over idle, times `--efficiency` (0.8 by default for a meter on
the drive's supply, since motor and drive losses grow with load; about 0.9 for
a drive that reads out its output power), is the cutting power. The command
prints, for each cut, the mean chip, the measured cutting energy and the
model's energy for the same chip, then the factor to write: a least-squares
fit of measured against modeled power, so the larger cuts count most. The
model's energy is taken before its 1.25 tool-wear allowance, so use a sharp
tool and the allowance still applies on top of the factor.

The exponent fit uses cuts with mean chips of at least 0.02 mm. The power
model holds cutting energy constant above 0.1 mm, so the fit treats thicker
chips as 0.1 mm. It needs three or more readings spanning at least 1.5×
after that adjustment. A large difference from the profile's
`chip_thickness_exponent` warrants checking both the measurements and the
material model. Repeat cuts if the reported ratios spread by more than 30%.

Measure aluminum first, then mild steel and stainless.

## Deflection: `chipwise calibrate-deflection`

Put a dial indicator on the tool at the tip and pull sideways near the tip with
a known force (a force gauge, or a luggage scale on a loop of wire; kg x 9.81
is newtons). Use the holder and stickout you normally run, and enter the same
stickout as in the Fusion tool, since bending grows with its cube. A second
indicator reading at the collet nut separates the holder and spindle from the
tool.

```sh
chipwise calibrate-deflection --diameter-mm 6.35 --tool-material carbide \
  --stickout-mm 25 --flute-length-mm 19 \
  --reading 49:0.020:0.006 --reading 98:0.041:0.012
```

Each `--reading` is `FORCE_N:TIP_MM[:NUT_MM]`. The command fits the tip
reading per newton, subtracts the model's bending of the tool itself, and
prints the compliance to write. With nut readings it also reports how much the
tool itself bent against the model; more than 25% off points at the stickout,
shank diameter or modulus rather than the holder. A tip that moved less than
the tool alone should bend writes 0 and says to check the setup.

The [Rust calibration module](../../crates/chipwise-feeds/src/calibration.rs) owns the fit. [Numerical tests](../../crates/chipwise-feeds/tests/calibration.rs) cover the model. Python handles CLI input and reporting.
