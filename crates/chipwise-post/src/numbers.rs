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

/// Compare the planner's grid predicate with the words the post actually writes,
/// including float products that appear to be ties only after scaling.
#[test]
fn linear_word_equivalence_matches_the_post() {
    use chipwise_kinematics::precision::PostPrecision;
    for minimum in 0..=9 {
        let precision = PostPrecision::new(4.0 * 10_f64.powi(-(minimum as i32)));
        assert!(precision.allows_linear(minimum));
        if minimum > 0 {
            assert!(!precision.allows_linear(minimum - 1));
        }
        for digits in minimum..=9 {
            let scale = 10_f64.powi(digits as i32);
            for base in [0., 1., 13., 12345., 999_998.] {
                for sign in [-1., 1.] {
                    let tie = sign * (base + 0.5 / scale);
                    for pair in [
                        [tie.next_down(), tie],
                        [tie, tie.next_up()],
                        [tie, tie + scale.recip()],
                    ] {
                        let same = (minimum..=9).all(|decimals| {
                            let grid = NumberFormat { decimals };
                            grid.rounded(pair[0]).unwrap() == grid.rounded(pair[1]).unwrap()
                        });
                        assert_eq!(
                            precision.same_linear_word(&pair),
                            same,
                            "{pair:?} at {minimum}"
                        );
                    }
                }
            }
        }
    }
}
