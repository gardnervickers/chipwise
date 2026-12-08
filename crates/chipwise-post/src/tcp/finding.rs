//! Post failures as findings: a stable code, a class, the operation, the
//! place in the part frame and the program line when one exists.

use chipwise_finding::{At, Class, Code, Finding, Frame, Severity, Span, code};

use super::{Error, ErrorKind};

impl Error {
    /// This failure as an error finding. The setup is the caller's to fill in.
    pub fn finding(&self) -> Finding {
        let (name, class) = match self.kind {
            ErrorKind::Input => ("input", Class::Unsupported),
            ErrorKind::UnsupportedMachine => ("unsupported_machine", Class::Unsupported),
            ErrorKind::UnsupportedCoolant => ("unsupported_coolant", Class::Unsupported),
            ErrorKind::WrappedRotary => ("wrapped_rotary", Class::Unsupported),
            ErrorKind::WearCompensation => ("wear_compensation", Class::Unsupported),
            ErrorKind::Readback => ("readback", Class::Unsupported),
            ErrorKind::TravelExceeded => ("travel_exceeded", Class::Unreachable),
            ErrorKind::FeedLimit => ("feed_limit", Class::Unsupported),
        };
        Finding {
            op: self.operation.clone(),
            at: self.location.map(|point| At {
                frame: Frame::Part,
                xyz: [point.x, point.y, point.z],
            }),
            line: self.line,
            source: self.source.map(|source| Span {
                span: source.span,
                index: source.index,
            }),
            detail: Some(self.message.to_string()),
            ..Finding::new(Code::scoped(code::POST, name), class, Severity::Error)
        }
    }
}

#[cfg(test)]
mod tests {
    use chipwise_geom::Point3;
    use chipwise_kinematics::Source;

    use super::*;

    #[test]
    fn a_post_failure_keeps_its_operation_line_and_place_and_drops_the_dump() {
        let error = Error {
            kind: ErrorKind::TravelExceeded,
            operation: Some("op-3".into()),
            item: Some(41),
            source: Some(Source { span: 2, index: 5 }),
            location: Some(Point3::new(1.0, 2.0, 3.0)),
            line: Some(120),
            message: "Y leaves its travel".into(),
        };
        let finding = error.finding();
        assert_eq!(finding.code.as_str(), "post.travel_exceeded");
        assert_eq!(finding.class, Class::Unreachable);
        assert!(finding.blocks_post());
        assert_eq!(finding.op.as_deref(), Some("op-3"));
        assert_eq!(finding.line, Some(120));
        assert_eq!(finding.source, Some(Span { span: 2, index: 5 }));
        let place = finding.at.unwrap();
        assert_eq!((place.frame, place.xyz), (Frame::Part, [1.0, 2.0, 3.0]));
        // The line is the post's message alone, not its `operation ..., lowered
        // item ..., span ...` provenance.
        assert_eq!(finding.text(), "Y leaves its travel");
    }
}
