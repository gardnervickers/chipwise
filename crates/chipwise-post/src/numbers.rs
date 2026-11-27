/// Converts canonical values to a post's decimal grid and formats NC words.
#[derive(Clone, Copy)]
pub(crate) struct NumberFormat {
    pub(crate) decimals: usize,
    pub(crate) unit: f64,
}

impl NumberFormat {
    pub(crate) fn word(self, address: char, value: f64) -> Result<String, String> {
        Ok(format!("{address}{}", self.text(value)?))
    }

    fn text(self, value: f64) -> Result<String, String> {
        if !value.is_finite() || value.abs() > 1e6 {
            return Err("invalid post number".into());
        }
        let text = format!("{:.*}", self.decimals, value / self.unit);
        let text = if self.decimals == 0 {
            &text
        } else {
            text.trim_end_matches('0').trim_end_matches('.')
        };
        Ok(if text == "-0" { "0" } else { text }.into())
    }

    pub(crate) fn rounded(self, value: f64) -> Result<f64, String> {
        let output: f64 = self
            .text(value)?
            .parse()
            .map_err(|_| "invalid post number")?;
        Ok(output * self.unit)
    }

    pub(crate) fn quantum(self) -> f64 {
        self.unit / 10_f64.powi(self.decimals as i32)
    }

    /// Prefer nearest rounding, then choose the first representable value
    /// inside the relevant limit. The multiplication order matches decoding.
    pub(crate) fn positive_within(self, value: f64, min: f64, max: f64) -> Result<f64, String> {
        let nearest = self.rounded(value)?;
        let radix = 10_f64.powi(self.decimals as i32);
        let from_ticks = |ticks: f64| (ticks / radix) * self.unit;
        let result = if nearest > max {
            let ticks = (max / self.unit * radix).floor();
            if from_ticks(ticks) > max {
                from_ticks(ticks - 1.)
            } else {
                from_ticks(ticks)
            }
        } else if nearest < min {
            let ticks = (min / self.unit * radix).ceil();
            if from_ticks(ticks) < min {
                from_ticks(ticks + 1.)
            } else {
                from_ticks(ticks)
            }
        } else {
            nearest
        };
        if result > 0. && (min..=max).contains(&result) {
            Ok(result)
        } else {
            Err("rounded rate is zero or outside machine limits".into())
        }
    }
}
