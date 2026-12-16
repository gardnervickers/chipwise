// Appended to the research replay's geometric primitives by screen.py.
fn main() {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input).unwrap();
    let mut tokens = input.split_whitespace();
    let radius: f64 = next(&mut tokens);
    let step: f64 = next(&mut tokens);
    let angles: usize = next(&mut tokens);
    let mut sweeps = Sweeps::new(radius);
    let rim: Vec<_> = (0..angles)
        .map(|i| {
            let alpha = std::f64::consts::PI * ((i as f64 + 0.5) / angles as f64 - 0.5);
            (radius * alpha.cos(), radius * alpha.sin())
        })
        .collect();
    for idx in 0..next::<usize>(&mut tokens) {
        let kind: usize = next(&mut tokens);
        let ps = points(&mut tokens);
        for (i, pair) in ps.windows(2).enumerate() {
            let chord = Chord::new(pair[0], pair[1]);
            if chord.length == 0. {
                continue;
            }
            if kind != 1 {
                sweeps.insert(chord);
                continue;
            }
            let [u, v] = chord.unit;
            let count = (chord.length / step).ceil() as usize;
            'station: for j in 0..count {
                let [x, y] = chord.at((j as f64 + 0.5) * chord.length / count as f64);
                for &(f, s) in &rim {
                    if !sweeps.removed([x + u * f - v * s, y + v * f + u * s]) {
                        println!("{idx} {i}");
                        break 'station;
                    }
                }
            }
        }
    }
}
