from pathlib import Path

root=Path('/private/tmp/s5-run33c/scratch/src/plan')
p=root/'motion.rs'
s=p.read_text()
start=s.index('    pub(super) fn sweep(', s.index('impl CutReplay'))
end=s.index('    pub(super) fn stamp_entry', start)
block=s[start:end]
sig,body=block.split('        let length',1)
sweep=sig+'''        self.sweep_peak(a, b, check, finishing).map(|_| ())
    }

'''
peak=sig.replace('fn sweep(', 'fn sweep_peak(').replace('Result<(), CutRejection>','Result<f64, CutRejection>')+'        let length'+body
peak=peak.replace('return Ok(());','return Ok(0.0);')
peak=peak.replace('        self.material.try_sweep', '        let mut peak = 0.0_f64;\n        self.material.try_sweep')
peak=peak.replace('            CutRejection::check(p, sides, limit)\n        })',
                  '            peak = peak.max(engagement_degrees(sides));\n            CutRejection::check(p, sides, limit)\n        })?;\n        Ok(peak)')
s=s[:start]+sweep+peak+s[end:]
i=s.index('    pub(super) fn bite_load(')
s=s[:i]+'''    pub(super) fn removal_cells(&self, a: Point, b: Point) -> usize {
        let delta = sub(b,a);
        let length = distance(a,b);
        let n = (length / self.material.pitch).ceil().max(1.0);
        let r = self.material.radius;
        self.material.residue_near(a,r+length)
            .filter(|&cell| {
                let t = (dot(sub(cell,a),delta)/(length*length)).clamp(0.0,1.0);
                distance(cell,lerp(a,b,(t*n).round()/n)) <= r
            })
            .count()
    }

'''+s[i:]
p.write_text(s)
p=root/'bites/mod.rs'
s=p.read_text()
s=s.replace('const MIN_REMOVAL_CELLS: usize = 4;', '''const MIN_REMOVAL_CELLS: usize = 4;
const HEADING_SPACING: usize = 5;

fn maximum_turn(chord: f64, radius: f64) -> f64 {
    2.0 * (2.0 * chord / radius).min(1.0).asin()
}''')
s=s.replace('    Load,\n', '    Load,\n    AboveAim,\n')
s=s.replace('    heading: Point,\n}\n\n#[derive(Serialize)]\nstruct StationReport', '}\n\n#[derive(Serialize)]\nstruct StationReport')
s=s.replace('    index: usize,\n    point: Point,\n    pass_end: usize,\n    refusal:', '    index: Option<usize>,\n    point: Point,\n    pass_end: usize,\n    sweep: usize,\n    chain_station: bool,\n    refusal:')
s=s.replace('    station_index: usize,','    station_index: Option<usize>,\n    swept_access_mm: f64,\n    first_heading_deg: f64,\n    first_peak_deg: f64,')
s=s.replace('    stop: Refusal,\n    slide_edges:', '    stop: Refusal,\n    slide_edges:')
s=s.replace('    slide: bool,\n}', '    slide: bool,\n}',1)
i=s.index('        let test = |finishing|')
j=s.index('        match test(false)',i)
s=s[:i]+'''        let test = |finishing| {
            let section = stock.section.clone().sweep_peak(a,b,true,finishing)
                .map_err(angular_refusal)?;
            let scheduled = stock.section.bite_load(&stock.committed,a,b,self.level.depth,finishing)
                .map_err(angular_refusal)?;
            Ok(section.max(scheduled))
        };
'''+s[j:]
s=s.replace('heading: Point, step: f64) -> Vec<(Point, Point)>', 'heading: Point, step: f64, first: bool) -> Vec<(Point, Point)>')
s=s.replace('let max_turn = 2.0 * (length / self.level.tool_radius).min(1.0).asin();','let max_turn = maximum_turn(length,self.level.tool_radius);')
s=s.replace('if dot(heading, actual) < max_turn.cos() - EPS {', 'if !first && dot(heading, actual) < max_turn.cos() - EPS {')
start=s.index('    fn step(')
end=s.index('    fn bite(',start)
s=s[:start]+'''    fn step(
        &self, stock:&Stock, a:Point, heading:Option<Point>, allow_finish:bool,
        counts:&mut Counts,
    ) -> Result<Step,Refusal> {
        let radius=self.level.tool_radius;
        let aim=self.level.max_engagement_rad.to_degrees();
        if stock.remaining.is_empty() {return Err(Refusal::NoRemoval);}
        let first=heading.is_none();
        let mut failure=(f64::INFINITY,Refusal::NoRemoval);
        let mut best:Option<(Step,usize,f64)>=None;
        let mut sampled=Vec::<Point>::new();
        for length in [radius/16.0,radius/32.0] {
            let directions:Vec<_>=if let Some(base)=heading {
                let bound=maximum_turn(length,radius);
                [0.0_f64,-5.0,5.0,-10.0,10.0,-15.0,15.0].into_iter()
                    .map(|degrees| degrees.to_radians().clamp(-bound,bound))
                    .map(|theta| add(scale(base,theta.cos()),scale(left(base),theta.sin())))
                    .collect()
            } else {
                (0..360).step_by(HEADING_SPACING).map(|degrees| {
                    let t=(degrees as f64).to_radians();
                    [t.cos(),t.sin()]
                }).collect()
            };
            for direction in directions {
                let p=add(a,scale(direction,length));
                let offers=if self.domain.centre_legal(a,p) {
                    let tangent=self.edges.iter().any(|&[c,d]| {
                        segment_distance(a,c,d)<=self.band && segment_distance(p,c,d)<=self.band
                    });
                    vec![(p,direction,tangent)]
                } else {
                    counts.boundary_hits+=1;
                    let slides=self.slide(a,p,heading.unwrap_or(direction),length,first);
                    counts.slide_candidates+=slides.len();
                    if slides.is_empty() {
                        counts.boundary_no_tangent+=1;
                        *counts.offers.entry(Refusal::NoRemoval).or_default()+=1;
                    }
                    slides.into_iter().map(|(p,h)|(p,h,true)).collect()
                };
                for (b,next_heading,slide) in offers {
                    if sampled.iter().any(|&p|distance(p,b)<=EPS) {continue;}
                    sampled.push(b);
                    let hits=hits(&stock.remaining,a,b,radius);
                    let attempt=if hits>0 || stock.section.removes_at_sampled_radius(a,b) {
                        self.check(stock,a,b,allow_finish&&!first)
                            .and_then(|(engagement,finishing)| {
                                if first && engagement>aim {return Err(Refusal::AboveAim);}
                                Ok(Step{point:b,heading:next_heading,hits,engagement,finishing,slide})
                            })
                    } else { Err(Refusal::NoRemoval) };
                    let next_dist=|| stock.remaining.iter().map(|&p| {
                        let d=sub(p,b); dot(d,d)
                    }).fold(f64::INFINITY,f64::min);
                    match attempt {
                        Ok(candidate)=>{
                            let total=if first {stock.section.removal_cells(a,b)} else {0};
                            let d=next_dist();
                            let earlier=|new:&Step,total:usize,d:f64,old:&Step,old_total:usize,old_d:f64| {
                                if first {
                                    (std::cmp::Reverse(new.hits),std::cmp::Reverse(total),(aim-new.engagement).abs(),d)
                                      < (std::cmp::Reverse(old.hits),std::cmp::Reverse(old_total),(aim-old.engagement).abs(),old_d)
                                } else {
                                    (new.finishing,(new.engagement-aim).abs(),std::cmp::Reverse(new.hits),d)
                                      < (old.finishing,(old.engagement-aim).abs(),std::cmp::Reverse(old.hits),old_d)
                                }
                            };
                            if best.as_ref().is_none_or(|(old,n,old_d)|earlier(&candidate,total,d,old,*n,*old_d)) {
                                best=Some((candidate,total,d));
                            }
                        }
                        Err(reason)=>{
                            *counts.offers.entry(reason).or_default()+=1;
                            let d=next_dist();
                            if d<failure.0 {failure=(d,reason);}
                        }
                    }
                }
            }
        }
        best.map(|(step,_,_)| step).ok_or(failure.1)
    }

'''+s[end:]
s=s.replace('        station: Station,\n        allow_finish:', '        point: Point,\n        first: Step,\n        allow_finish:')
s=s.replace('let mut path = vec![at(station.point, self.level.depth, MoveKind::Cut)];\n        let mut heading = station.heading;',
            'let mut path = vec![at(point, self.level.depth, MoveKind::Cut)];\n        let mut initial = Some(first);\n        let mut heading = None;')
s=s.replace('''            let step = match self.step(&stock, a.xy(), heading, allow_finish, counts) {
                Ok(step) => step,
                Err(reason) => break reason,
            };''','''            let step = match initial.take() {
                Some(step) => step,
                None => match self.step(&stock, a.xy(), heading, allow_finish, counts) {
                    Ok(step) => step,
                    Err(reason) => break reason,
                },
            };''')
s=s.replace('heading = step.heading;', 'heading = Some(step.heading);')
s=s.replace('                heading: unit(sub(b.xy(), a.xy())),\n','')
p.write_text(s)
