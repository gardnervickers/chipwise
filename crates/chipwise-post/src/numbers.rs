/// Converts canonical values to a post's decimal grid and formats NC words.
#[derive(Clone, Copy)]
pub(crate) struct NumberFormat {
    pub(crate) decimals: usize,
}

impl NumberFormat {
    pub(crate) fn word(self, address: char, value: f64) -> Result<String, String> {
        Ok(format!("{address}{}", self.text(value)?))
    }

    fn text(self, value: f64) -> Result<String, String> {
        if !value.is_finite() || value.abs() > 1e6 {
            return Err("invalid post number".into());
        }
        let text = format!("{:.*}", self.decimals, value);
        let text = if self.decimals == 0 {
            &text
        } else {
            text.trim_end_matches('0').trim_end_matches('.')
        };
        Ok(if text == "-0" { "0" } else { text }.into())
    }

    pub(crate) fn rounded(self, value: f64) -> Result<f64, String> {
        self.text(value)?
            .parse()
            .map_err(|_| "invalid post number".into())
    }

    pub(crate) fn quantum(self) -> f64 {
        1.0 / 10_f64.powi(self.decimals as i32)
    }
}
