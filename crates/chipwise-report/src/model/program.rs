use std::sync::LazyLock;

use regex::Regex;

#[derive(Default)]
pub(super) struct SectionZ {
    pub bottom: Option<f64>,
    pub bottom_decimals: usize,
    pub clearance: Option<f64>,
}

pub(super) struct ProgramZ(Vec<Option<(f64, bool, usize)>>);

impl ProgramZ {
    pub(super) fn scan(text: &str) -> Self {
        // Match literal words, including compact blocks such as N20G00Z5.
        // Consume comments before looking for words inside them.
        static WORD: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r";.*|\([^)]*\)|([A-Za-z])[ \t]*([+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+))")
                .unwrap()
        });
        let mut absolute = false;
        let mut rapid = false;
        let mut motion = false;
        let mut mm_per_unit = 1.0;
        Self(
            text.lines()
                .map(|line| {
                    let mut z = None;
                    let mut skip = false;
                    for word in WORD.captures_iter(line) {
                        let Some((letter, value)) = word.get(1).zip(word.get(2)) else {
                            continue;
                        };
                        let text = value.as_str();
                        let Ok(value) = text.parse::<f64>() else {
                            continue;
                        };
                        match letter.as_str().as_bytes()[0].to_ascii_uppercase() {
                            b'Z' => {
                                let decimals =
                                    text.split_once('.').map_or(0, |(_, digits)| digits.len());
                                z = Some((value, decimals));
                            }
                            b'G' => match value {
                                90.0 => absolute = true,
                                91.0 => absolute = false,
                                20.0 => mm_per_unit = 25.4,
                                21.0 => mm_per_unit = 1.0,
                                0.0 => {
                                    rapid = true;
                                    motion = true;
                                }
                                1.0 | 2.0 | 3.0 | 33.0 | 33.1 | 38.2 | 38.3 | 38.4 | 38.5
                                | 73.0 | 76.0 | 81.0 | 82.0 | 83.0 | 84.0 | 85.0 | 86.0 | 87.0
                                | 88.0 | 89.0 => {
                                    rapid = false;
                                    motion = true;
                                }
                                80.0 => motion = false,
                                // Home moves, offsets, and machine-coordinate positions
                                // do not supply Z values in the setup work coordinates.
                                10.0 | 28.0 | 28.1 | 30.0 | 30.1 | 43.0 | 43.1 | 43.2 | 52.0
                                | 53.0 | 92.0 => skip = true,
                                _ => {}
                            },
                            _ => {}
                        }
                    }
                    z.filter(|(v, _)| v.is_finite() && absolute && motion && !skip)
                        // Multiplying inch words by 25.4 can add one decimal place.
                        .map(|(z, decimals)| {
                            (
                                z * mm_per_unit,
                                rapid,
                                decimals + usize::from(mm_per_unit != 1.0),
                            )
                        })
                        .filter(|(z, _, _)| z.is_finite())
                })
                .collect(),
        )
    }

    pub(super) fn section(&self, start: u64, end: u64) -> SectionZ {
        let range = start
            .checked_sub(1)
            .and_then(|zero_based| usize::try_from(zero_based).ok())
            .zip(usize::try_from(end).ok());
        let Some(lines) = range.and_then(|(start, end)| self.0.get(start..end)) else {
            return SectionZ::default();
        };
        let mut limits = SectionZ::default();
        for &(z, rapid, decimals) in lines.iter().flatten() {
            if limits.bottom.is_none_or(|bottom| z < bottom) {
                limits.bottom = Some(z);
                limits.bottom_decimals = decimals;
            }
            if rapid {
                super::max(&mut limits.clearance, Some(z));
            }
        }
        limits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_requires_absolute_motion_and_converts_inch_words() {
        let program = ProgramZ::scan(concat!(
            "G0 Z100\n",
            "G90 G20 G0 Z.5\n",
            "G91 Z100\n",
            "G90 G83 Z-.25 R.1\n",
            "G80\n",
            "Z-200\n"
        ));
        assert!(program.section(1, 1).bottom.is_none());
        let section = program.section(2, 6);
        assert_eq!(section.bottom, Some(-6.35));
        assert_eq!(section.bottom_decimals, 3);
        assert_eq!(section.clearance, Some(12.7));
        assert!(program.section(0, 6).bottom.is_none());
        assert!(program.section(3, 7).bottom.is_none());
    }
}
