from pathlib import Path
p=Path('/private/tmp/s5-run33c/scratch/src/plan/bites/mod.rs')
s=p.read_text()
s=s.replace('    pass_count: usize,\n}', '''    pass_count: usize,
    original_stations:usize,
    chain_stations:usize,
    sweeps:usize,
    dry_sweeps:usize,
}''')
i=s.index('impl Replay {')
j=s.index('#[derive(Serialize)]\nstruct ResultData',i)
s=s[:i]+'''struct Node {
    point:Point,
    parent:Option<usize>,
    edge_mm:f64,
    original_index:Option<usize>,
}
#[derive(Default)]
struct SweptTree { nodes:Vec<Node> }
impl SweptTree {
    fn add(&mut self, point:Point, parent:Option<usize>, original_index:Option<usize>)->usize {
        let id=self.nodes.len();
        let edge_mm=parent.map_or(0.0,|p|distance(point,self.nodes[p].point));
        self.nodes.push(Node{point,parent,edge_mm,original_index});
        id
    }

    fn distances_from(&self, source:usize)->Vec<f64> {
        let mut dist=vec![f64::INFINITY;self.nodes.len()];
        let mut node=source;
        dist[node]=0.0;
        while let Some(parent)=self.nodes[node].parent {
            dist[parent]=dist[node]+self.nodes[node].edge_mm;
            node=parent;
        }
        for (index,node) in self.nodes.iter().enumerate() {
            if let Some(parent)=node.parent {
                dist[index]=dist[index].min(dist[parent]+node.edge_mm);
            }
        }
        dist
    }

    fn route(&self, mut from:usize, mut to:usize)->Vec<usize> {
        let mut backwards=Vec::new();
        let mut forwards=Vec::new();
        // Each parent predates its children, so walking the newer station
        // first gives the unique path to their shared ancestor.
        while from!=to {
            if from>to {
                from=self.nodes[from].parent.unwrap_or(from);
                backwards.push(from);
            } else {
                forwards.push(to);
                to=self.nodes[to].parent.unwrap_or(to);
            }
        }
        backwards.extend(forwards.into_iter().rev());
        backwards
    }
}

impl Replay {
    fn move_on_sweeps(&mut self, tree:&SweptTree, from:usize, to:usize, depth:f64)->f64 {
        let mut point=tree.nodes[from].point;
        let mut length=0.0;
        for index in tree.route(from,to) {
            let next=tree.nodes[index].point;
            length+=distance(point,next);
            if distance(point,next)>EPS { self.path.push(at(next,depth,MoveKind::Link)); }
            point=next;
        }
        length
    }

    fn pass(
        &mut self, stock:&mut Stock, search:&Search<'_>, original:&Archived,
        tag:&PassTag, stations:Vec<Station>, base_cut:f64,
    ) {
        if stations.is_empty() || stock.remaining.is_empty() {return;}
        self.pass_count+=1;
        self.original_stations+=stations.len();
        let path=&original.after_path;
        let depth=search.level.depth;
        let mut tree=SweptTree::default();
        let origin=tree.add(path[tag.last_chord].xy(),None,Some(tag.last_chord));
        // The tree belongs to this commit. Never cross a different pass or link.
        let mut parent=origin;
        for i in (tag.first_chord..=tag.last_chord).rev() {
            if !swept_retrace(&stock.committed,path[i-1],path[i],depth) {break;}
            parent=tree.add(path[i-1].xy(),Some(parent),Some(i-1));
        }
        let mut eligible=Vec::new();
        for st in stations {
            if let Some(node)=tree.nodes.iter().position(|n|n.original_index==Some(st.index)) {
                eligible.push(node);
            } else {
                self.rows.push(StationReport{index:Some(st.index),point:st.point,pass_end:tag.last_chord,sweep:0,
                    chain_station:false,refusal:Some(Refusal::ExactRetrace)});
            }
        }
        let mut current=origin;
        let mut sweep=0;
        while !stock.remaining.is_empty() {
            sweep+=1;
            self.sweeps+=1;
            let before=self.bites.len();
            let mut pending=eligible.clone();
            let reorder=|pending:&mut Vec<usize>,tree:&SweptTree,current:usize| {
                let dist=tree.distances_from(current);
                pending.sort_unstable_by(|&a,&b| dist[b].total_cmp(&dist[a]).then(b.cmp(&a)));
            };
            reorder(&mut pending,&tree,current);
            while let Some(station)=pending.pop() {
                if stock.remaining.is_empty() {break;}
                let point=tree.nodes[station].point;
                let index=tree.nodes[station].original_index;
                let old_current=current;
                let mut added=Vec::new();
                let mut run=||->Result<(),Refusal>{
                    let first=search.step(stock,point,None,false,&mut self.counts)?;
                    let mut draft=search.bite(stock,point,first,false,&mut self.counts);
                    let mut removed=stock.remaining.len()-draft.stock.remaining.len();
                    if removed<MIN_REMOVAL_CELLS && matches!(draft.stop,Refusal::Load) {
                        let alternative=search.bite(stock,point,first,true,&mut self.counts);
                        if alternative.stock.remaining.len()<draft.stock.remaining.len() {
                            draft=alternative;
                            removed=stock.remaining.len()-draft.stock.remaining.len();
                        }
                    }
                    if removed<MIN_REMOVAL_CELLS {
                        return Err(if removed==0 {draft.stop} else {Refusal::TerminationMinimum});
                    }
                    let length_mm=draft.path.windows(2).map(|w|distance(w[0].xy(),w[1].xy())).sum::<f64>();
                    let finishing_mm=draft.finishing.iter().map(|f|f.length_mm).sum::<f64>();
                    if finishing_mm>0.0 && original.finish_stretch_mm+self.finishing_mm+finishing_mm
                        >=0.01*(base_cut+self.cut_mm+length_mm) {return Err(Refusal::AllowanceBudget);}
                    if !draft.path.windows(2).all(|w|swept_retrace(&draft.stock.committed,w[0],w[1],depth)) {
                        return Err(Refusal::ExactRetrace);
                    }
                    let access=self.move_on_sweeps(&tree,current,station,depth);
                    self.station_retrace_mm+=access;
                    current=station;
                    let first_chord=self.path.len();
                    let mut parent=station;
                    for pair in draft.path.windows(2) {
                        let [a,b]=[pair[0].xy(),pair[1].xy()];
                        if self.past.crosses(a,b,search.level.stepover) {
                            self.counts.committed_crossing_chords+=1;
                            self.counts.committed_crossing_mm+=distance(a,b);
                        }
                        self.past.insert(a,b,search.level.stepover);
                        parent=tree.add(b,Some(parent),None);
                        added.push(parent);
                    }
                    self.path.extend(draft.path.iter().skip(1).copied());
                    let last_chord=self.path.len()-1;
                    self.tags.push(PassTag{first_chord,last_chord,family:tag.family});
                    self.bite_retrace_mm+=self.move_on_sweeps(&tree,parent,station,depth);
                    self.cut_mm+=length_mm;
                    self.finishing_mm+=finishing_mm;
                    self.finish.extend(draft.finishing);
                    self.counts.accepted_slide_chords+=draft.slides.len();
                    self.counts.accepted_slide_mm+=draft.slides.iter().map(|[a,b]|distance(*a,*b)).sum::<f64>();
                    self.counts.accepted_slide_bites+=usize::from(!draft.slides.is_empty());
                    *self.counts.accepted_stops.entry(draft.stop).or_default()+=1;
                    let delta=sub(first.point,point);
                    self.bites.push(Bite{station:point,station_index:index,swept_access_mm:access,
                        first_heading_deg:delta[1].atan2(delta[0]).to_degrees(),first_peak_deg:first.engagement,
                        pass_end:tag.last_chord,points:draft.path.iter().map(|p|p.xy()).collect(),
                        length_mm,removed_cells:removed,finishing_mm,first_chord,last_chord,stop:draft.stop,slide_edges:draft.slides});
                    *stock=draft.stock;
                    Ok(())
                };
                let refusal=run().err();
                self.rows.push(StationReport{index,point,pass_end:tag.last_chord,sweep,chain_station:index.is_none(),refusal});
                if !added.is_empty() || current!=old_current {
                    self.chain_stations+=added.len();
                    eligible.extend(&added);
                    pending.extend(added);
                    reorder(&mut pending,&tree,current);
                }
            }
            if self.bites.len()==before {
                self.dry_sweeps+=1;
                break;
            }
        }
        // The next original move still starts at the unchanged pass-end pose.
        self.station_return_mm+=self.move_on_sweeps(&tree,current,origin,depth);
    }
}

'''+s[j:]
s=s.replace('    bordering_passes: usize,\n', '''    bordering_passes: usize,
    original_stations:usize,
    chain_stations:usize,
    sweeps:usize,
    dry_sweeps:usize,
    cut_feed_mm_min:f64,
''')
s=s.replace('        pass_count: 0,\n','''        pass_count: 0,
        original_stations:0,
        chain_stations:0,
        sweeps:0,
        dry_sweeps:0,
''')
s=s.replace('        bordering_passes: replay.pass_count,\n', '''        bordering_passes: replay.pass_count,
        original_stations:replay.original_stations,
        chain_stations:replay.chain_stations,
        sweeps:replay.sweeps,
        dry_sweeps:replay.dry_sweeps,
        cut_feed_mm_min:planner_model.cut_feed_mm_min,
''')
p.write_text(s)
