//! Research-only continuity measures, accumulated beside the rim sampler.
#[derive(Default)]
pub struct Runs {
    run: f64,
    air: f64,
    spans: Vec<f64>,
    reversals: usize,
}

impl Runs {
    pub fn stop(&mut self) {
        if self.run > 0.0 {
            self.spans.push(self.run);
        }
        self.run = 0.0;
        self.air = 0.0;
    }

    pub fn sample(&mut self, loaded: bool, step: f64, radius: f64, alignment: f64) {
        if alignment < 0.5 {
            self.stop();
        }
        if alignment < -(3.0_f64).sqrt() / 2.0 {
            self.reversals += 1;
        }
        if loaded {
            self.run += step;
            self.air = 0.0;
        } else {
            self.air += step;
            if self.air > radius * 0.05 {
                self.stop();
            }
        }
    }

    pub fn report(mut self, radius: f64) {
        self.stop();
        let loaded: f64 = self.spans.iter().sum();
        let long: f64 = self.spans.iter().filter(|&&d| d >= 2.0 * radius).sum();
        println!(
            "long_fraction {:.6}",
            if loaded > 0.0 { long / loaded } else { 0.0 }
        );
        println!("runs {}", self.spans.len());
        println!("reversals {}", self.reversals);
    }
}
