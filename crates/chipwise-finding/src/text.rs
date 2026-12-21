//! The default plain line for each code.

use crate::{Finding, ToolPart, code};

pub(crate) fn line(finding: &Finding) -> String {
    let detail = finding.detail.as_deref();
    let fixed = match &finding.code {
        known if *known == code::GOUGE => "Cutter removes material inside the part",
        known if *known == code::GOUGE_WITHIN_MESH => {
            "Apparent gouge is within the STEP mesh deflection"
        }
        known if *known == code::RAPID_INTO_STOCK => "Cutter contacts stock during a rapid",
        known if *known == code::ROTARY_RAPID_INTO_STOCK => {
            "Cutter contacts stock during a rotary rapid"
        }
        known if *known == code::NONCUTTING_FEED_INTO_STOCK => {
            "Cutter contacts stock during a non-cutting feed move"
        }
        known if *known == code::TOOL_CONTACT => match finding.tool_part {
            Some(ToolPart::Holder) => "Holder contacts remaining stock",
            Some(ToolPart::Shank) => "Shank contacts remaining stock",
            Some(ToolPart::Cutter) | None => "Tool contacts remaining stock",
        },
        known if *known == code::EXCESS => "Excess stock remains",
        known if *known == code::DETACHED_KEEP_OUT => {
            "Touches neither the stock nor the workholding. Check the location in setup work coordinates."
        }
        known if *known == code::THREAD_NOT_CUT => {
            return match detail {
                Some(thread) => format!("{thread} hole is not threaded"),
                None => "A threaded hole is not threaded".into(),
            };
        }
        known if *known == code::AXIS_MISMATCH => {
            return match finding.observed {
                Some(degrees) => {
                    format!("The program holds the tool {degrees:.1}° from the planned axis")
                }
                None => "The program holds the tool off the planned axis".into(),
            };
        }
        known if *known == code::AUTHORIZED_REMOVAL => {
            "Gouge checks allow the removal volume specified by this operation."
        }
        known if *known == code::STOCK_FROM_BLANK => {
            "This setup starts from its stock box because previous setup stock transfer is unavailable."
        }
        known if *known == code::NOT_POSTED => {
            return match detail {
                Some(reason) => format!("The setup program could not be posted: {reason}"),
                None => "The setup program could not be posted".into(),
            };
        }
        known if *known == code::STOCK_TOO_LARGE && detail.is_none() => {
            "The stock is too large to model at this tolerance"
        }
        known if *known == code::UNAVAILABLE => {
            return match detail {
                Some(reason) => format!("Simulation unavailable: {reason}"),
                None => "Simulation unavailable".into(),
            };
        }
        known if *known == code::SWEEP_BUDGET => {
            "The program is too long or too finely divided to simulate past this move"
        }
        known if *known == code::VERIFICATION_PENDING => {
            "Run verification for the current job revision"
        }
        known if *known == code::PROGRAM_DIFFERS => {
            "This program differs from the one verification replayed. Verify again."
        }
        // A condition its own layer names: that layer's words, or failing
        // those the code, so nothing is ever shown blank.
        other => return detail.map_or_else(|| other.to_string(), str::to_owned),
    };
    fixed.into()
}

#[cfg(test)]
mod tests {
    use crate::{Class, Code, Finding, Severity, ToolPart, code};

    #[test]
    fn known_codes_have_a_fixed_line_and_others_use_their_detail() {
        let holder = Finding {
            tool_part: Some(ToolPart::Holder),
            detail: Some("ignored".into()),
            ..Finding::new(code::TOOL_CONTACT, Class::Collision, Severity::Error)
        };
        assert_eq!(holder.text(), "Holder contacts remaining stock");

        let refused = Finding {
            detail: Some("no TCP".into()),
            ..Finding::new(code::NOT_POSTED, Class::Unsupported, Severity::Error)
        };
        assert_eq!(
            refused.text(),
            "The setup program could not be posted: no TCP"
        );

        let axis = Finding {
            observed: Some(30.0),
            ..Finding::new(code::AXIS_MISMATCH, Class::Collision, Severity::Error)
        };
        assert_eq!(
            axis.text(),
            "The program holds the tool 30.0° from the planned axis"
        );

        let thread = Finding {
            detail: Some("M5×0.8".into()),
            ..Finding::new(code::THREAD_NOT_CUT, Class::Skipped, Severity::Note)
        };
        assert_eq!(thread.text(), "M5×0.8 hole is not threaded");

        let limit = Finding::new(
            Code::scoped(code::CONTROLLER, "joint_limit"),
            Class::Unreachable,
            Severity::Error,
        );
        assert_eq!(limit.text(), "controller.joint_limit");
        let limit = Finding {
            detail: Some("X spans 0 to 900, outside the configured joint travel.".into()),
            ..limit
        };
        assert_eq!(
            limit.text(),
            "X spans 0 to 900, outside the configured joint travel."
        );
    }
}
