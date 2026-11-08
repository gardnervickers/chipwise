const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');
const esc=vm.runInNewContext(source.match(/esc=(s=>String\(s\?\?''\)\.replace\(.*?\[c\]\)\))/)[1]);
function jobCheck(r){
 const sandbox={esc,units:'mm',dim:x=>String(+(+x).toFixed(3)),unappliedOperations:()=>[]};vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('function jobCheckHtml('),source.indexOf('async function checkJob(')),sandbox);
 sandbox.r=r;return vm.runInContext('jobCheckHtml(r)',sandbox);
}
const tool=(number,extra)=>({number,description:'End mill',diameter_mm:6,stickout_mm:20,operations:['Op'],...extra});
const zCell=(html,number)=>html.match(new RegExp('<tr><td>T'+number+'</td>(?:<td[^>]*>[^<]*</td>){3}(<td[^>]*>[^<]*</td>)'))[1];

test('a tool without a tool.tbl entry shows no Z offset, neutrally',()=>{
 const html=jobCheck({issues:[],tools:[tool(7,{in_tool_table:false,z_offset_mm:null})]});
 assert.equal(zCell(html,7),'<td>—</td>');
 assert.doesNotMatch(html,/not in tool\.tbl|class="missing"/);
 // Nothing about the table entry is a problem on its own: with no issues the job reads ready.
 assert.match(html,/<p class="check-summary ok">Ready to post<\/p>/);
});

test('a known entry still shows its measured offset or flags an unmeasured one',()=>{
 const html=jobCheck({issues:[],tools:[tool(1,{in_tool_table:true,z_offset_mm:66.038826}),tool(2,{in_tool_table:true,z_offset_mm:0})]});
 assert.equal(zCell(html,1),'<td>66.039</td>');
 assert.equal(zCell(html,2),'<td class="missing">not measured</td>');
});

test('backend issues are listed as sent, whatever the tool table says',()=>{
 const issues=[{level:'block',code:'zero_z_offset',message:'T2 has no measured Z offset in tool.tbl.'},{level:'warn',code:'tool_table_unreadable',message:'tool.tbl could not be read.'}];
 const html=jobCheck({issues,tools:[tool(7,{in_tool_table:false,z_offset_mm:null})]});
 assert.match(html,/<p class="check-summary bad">1 to fix before posting · 1 to check<\/p>/);
 for(const i of issues)assert.ok(html.includes(esc(i.message)));
});
