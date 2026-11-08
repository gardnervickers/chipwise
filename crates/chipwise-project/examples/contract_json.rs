//! JSON-lines host for bounded JS/Rust project-contract integration checks.
use chipwise_project::{ProjectDocument,InputStamp,field_origins,resolved_values};
use serde_json::{Value,json};
use std::{collections::BTreeMap,io::{self,BufRead,Write}};

fn project(input:&Value)->Result<Value,String>{
    let document=ProjectDocument::from_json(&input["document"].to_string())?;
    let saved=document.to_json()?;
    let reopened=ProjectDocument::from_json(&saved)?;
    let options=&input["options"];
    let plan=(||->Result<Value,String>{
        let bindings:BTreeMap<String,Vec<String>>=serde_json::from_value(options.get("featureBindings").cloned().unwrap_or(json!({}))).map_err(|e|e.to_string())?;
        let operations:BTreeMap<String,Value>=serde_json::from_value(options.get("operationInputs").cloned().unwrap_or(json!({}))).map_err(|e|e.to_string())?;
        let stamp:Option<InputStamp>=options.get("inputStamp").filter(|v|!v.is_null()).map(|v|serde_json::from_value(v.clone()).map_err(|e|e.to_string())).transpose()?;
        document.resolved_plan_with_inputs(&bindings,&operations,&options.get("planMetadata").cloned().unwrap_or(json!({})),stamp.as_ref())
    })();
    Ok(json!({"accepted":true,"normalizedDocument":document,"roundTripDocument":reopened,"fingerprint":document.fingerprint()?,"issues":document.generation_issues()?,"plan":match plan{Ok(value)=>json!({"accepted":true,"value":value}),Err(error)=>json!({"accepted":false,"error":error})},"operations":document.operations.iter().map(|op|json!({"id":op.entity.id,"values":resolved_values(&op.entity.values),"origins":field_origins(&op.entity.values)})).collect::<Vec<_>>()}))
}
fn main()->Result<(),Box<dyn std::error::Error>>{
    let mut output=io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines(){
        let input:Value=serde_json::from_str(&line?)?;
        let result=project(&input).unwrap_or_else(|error|json!({"accepted":false,"error":error}));
        serde_json::to_writer(&mut output,&result)?;writeln!(output)?;
    }
    Ok(())
}
