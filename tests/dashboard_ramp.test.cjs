const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');
function render(enabled, ramp=280){
 const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
 const sandbox={units:'mm',dim:x=>String(x),feed:x=>String(x),esc:x=>String(x),modeLabels:{},catalog:{},W:{...W,warningSummary:()=>({details:[]}),constraintUsage:()=>[]}};
 vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('function diagnostics('),source.indexOf('function setHtml(')),sandbox);
 sandbox.c={operation:{strategy:'adaptive'},operation_context:{ramp:{enabled}},result_revision:'new',result:{ok:true,result:{chipload_mm:.04},preset:{ramp_feedrate_mm_min:ramp,plunge_feedrate_mm_min:175}}};
 sandbox.s={revision:'new'};
 return vm.runInContext('diagnostics(c,s)',sandbox);
}
test('an active ramp shows independent ramp and plunge feeds',()=>{
 const html=render(true);
 assert.match(html,/<strong>280<\/strong><span>Ramp · mm\/min/);
 assert.match(html,/<strong>175<\/strong><span>Plunge · mm\/min/);
});
test('inactive entry does not show an unrelated tool-preset ramp metric',()=>{
 assert.doesNotMatch(render(false),/Ramp ·/);
 assert.doesNotMatch(render(undefined),/Ramp ·/);
});
test('an unavailable ramp does not display plunge as if it were calculated ramp',()=>{
 assert.match(render(true,NaN),/<strong>—<\/strong><span>Ramp ·/);
});
