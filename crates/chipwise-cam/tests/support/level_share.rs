/// Share of an operation's cut length that holds one height, as waterline
/// levels do.
pub fn level_share(planned: &Planned, id: &str) -> f64 {
    let path = planned
        .programs
        .iter()
        .flat_map(|setup| &setup.toolpaths)
        .find(|path| path.op.0 == id)
        .unwrap_or_else(|| panic!("{id} published"));
    let (mut level, mut total) = (0.0, 0.0);
    for span in &path.spans {
        if let chipwise_toolpath::Span::ConstantAxis { moves, .. } = span {
            for step in moves
                .iter()
                .filter(|step| step.kind == chipwise_toolpath::MoveKind::Cut)
            {
                let bounds = step.curve.bounds();
                let length = step.curve.length();
                total += length;
                if bounds.max.z - bounds.min.z < 1e-6 {
                    level += length;
                }
            }
        }
    }
    level / total
}
