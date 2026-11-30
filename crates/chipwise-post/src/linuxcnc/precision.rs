use crate::{Machine, PostOptions, numbers::NumberFormat};

const SPINDLE: NumberFormat = NumberFormat {
    decimals: 0,
    unit: 1.,
};

/// LinuxCNC word precision and the effective rates the controller will read.
/// Inputs and results use millimetres, mm/min and RPM regardless of file units.
pub struct LinuxCncPrecision<'a> {
    machine: &'a Machine,
    pub(super) coordinate: NumberFormat,
    feed: NumberFormat,
}

impl<'a> LinuxCncPrecision<'a> {
    pub fn new(machine: &'a Machine, options: &PostOptions) -> Result<Self, String> {
        let (unit, feed_decimals) = match options.units.as_str() {
            "mm" => (1., 0),
            "inch" => (25.4, 1),
            _ => return Err("post units must be mm or inch".into()),
        };
        Ok(Self {
            machine,
            coordinate: NumberFormat {
                decimals: machine.decimals.min(4),
                unit,
            },
            feed: NumberFormat {
                decimals: feed_decimals,
                unit,
            },
        })
    }

    pub(super) fn unit_code(&self) -> &'static str {
        if self.coordinate.unit == 1. {
            "G21"
        } else {
            "G20"
        }
    }

    /// Decimal places in the emitted feed word and millimetres per word unit.
    pub fn feed_word_grid(&self) -> (usize, f64) {
        (self.feed.decimals, self.feed.unit)
    }

    pub fn spindle_rpm(&self, rpm: f64) -> Result<f64, String> {
        if rpm == 0. {
            return Ok(0.);
        }
        let min = self.machine.min_spindle_rpm;
        let max = self.machine.max_spindle_rpm;
        if !(min..=max).contains(&rpm) {
            return Err(format!("spindle speed {rpm} RPM is outside machine limits"));
        }
        SPINDLE.positive_within(rpm, min, max)
    }

    pub(super) fn spindle_word(&self, rpm: f64) -> Result<String, String> {
        SPINDLE.word('S', self.spindle_rpm(rpm)?)
    }

    /// Pass the planned spindle speed for a tapping stroke.
    pub fn feed_mm_min(&self, feed: f64, tapping_rpm: Option<f64>) -> Result<f64, String> {
        self.check_feed(feed)?;
        if let Some(rpm) = tapping_rpm {
            return self.tap_rate(feed, rpm).map(|(_, actual)| actual);
        }
        self.feed
            .positive_within(feed, 0., self.machine.max_feed_mm_min)
    }

    pub(super) fn feed_word(&self, feed: f64) -> Result<String, String> {
        self.feed.word('F', self.feed_mm_min(feed, None)?)
    }

    fn check_feed(&self, feed: f64) -> Result<(), String> {
        if !(feed > 0. && feed <= self.machine.max_feed_mm_min) {
            return Err(format!("feed {feed} mm/min is outside machine limits"));
        }
        Ok(())
    }

    pub(super) fn tap_rate(&self, feed: f64, rpm: f64) -> Result<(String, f64), String> {
        self.check_feed(feed)?;
        let rounded_rpm = self.spindle_rpm(rpm)?;
        if rounded_rpm == 0. {
            return Err("tapping requires a running spindle".into());
        }
        let pitch = feed / rpm;
        if self.machine.rigid_tapping {
            let actual = self.coordinate.rounded(pitch)? * rounded_rpm;
            self.check_feed(actual)?;
            return Ok((self.coordinate.word('K', pitch)?, actual));
        }
        let desired = pitch * rounded_rpm;
        let feed_format = NumberFormat {
            decimals: 6,
            unit: self.feed.unit,
        };
        let rounded = feed_format.positive_within(desired, 0., self.machine.max_feed_mm_min)?;
        if (desired - rounded).abs() > feed_format.quantum() {
            return Err(
                "tapping feed cannot preserve pitch within the machine's output precision".into(),
            );
        }
        Ok((feed_format.word('F', rounded)?, rounded))
    }
}
