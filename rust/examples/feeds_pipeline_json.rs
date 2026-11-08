//! JSON-lines native oracle for the actual incremental planner/feeds/post path.
//! Each line contains analysis, mesh, library and the immutable plan/stamp context.
use serde_json::{Value,json};
use std::io::{self,BufRead,Write};

fn pipeline(input:&Value)->Result<Value,String> {
    let job=step2cam::runtime::create_job(&input["analysis"],&input["mesh"],&input["library"],&input["context"])?;
    let tasks=job["tasks"].as_array().ok_or("job tasks missing")?;
    let results=tasks.iter().map(step2cam::runtime::run_task).collect::<Result<Vec<_>,_>>()?;
    let result=step2cam::runtime::finish_job(&job,&results)?;
    Ok(json!({"job":job,"results":results,"result":result}))
}
fn main()->Result<(),Box<dyn std::error::Error>> {
    let mut output=io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let input:Value=serde_json::from_str(&line?)?;
        let result=pipeline(&input).map(|result|json!({"ok":true,"result":result})).unwrap_or_else(|message|json!({"ok":false,"error":{"type":"PipelineError","message":message}}));
        serde_json::to_writer(&mut output,&result)?;writeln!(output)?;
    }
    Ok(())
}
