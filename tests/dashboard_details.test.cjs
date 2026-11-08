const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');

function runtime(){
 let scroll=900;
 const states={a:{open:true,revision:'a',max_doc_mm:5},b:{open:false,revision:'b'},c:{open:true,revision:'c'}};
 const article={isConnected:true,getBoundingClientRect:()=>({top:300+(states.a.open?800:0)-scroll})};
 const sandbox={states,openDetailsId:'a',document:{querySelector:()=>article},window:{scrollBy:({top})=>{scroll+=top}},
  persist:()=>{},render:()=>{},drafts:new Map([['a:min_doc_mm',{text:'2.'}]])};
 vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('function normalizeDetails('),source.indexOf('function render(){')),sandbox);
 return {s:sandbox,article,run:code=>vm.runInContext(code,sandbox)};
}

test('opening another toolpath closes all other options and preserves its screen position',()=>{
 const t=runtime(),before=t.article.getBoundingClientRect().top;
 t.run('toggleDetails("b",true)');
 assert.equal(t.s.states.a.open,false);assert.equal(t.s.states.b.open,true);assert.equal(t.s.states.c.open,false);
 assert.equal(t.article.getBoundingClientRect().top,before);
 assert.equal(t.s.states.a.max_doc_mm,5);assert.equal(t.s.states.a.revision,'a');assert.equal(t.s.drafts.get('a:min_doc_mm').text,'2.');
 t.run('toggleDetails("b")');assert.ok(Object.values(t.s.states).every(s=>!s.open));
});

test('background validation and old saved options keep the chosen toolpath expanded',()=>{
 const t=runtime();t.s.openDetailsId='c';t.run('normalizeDetails()');
 assert.deepEqual(Object.values(t.s.states).map(s=>s.open),[false,false,true]);
 t.s.states.a.open=true;t.run('normalizeDetails()');assert.equal(t.s.states.c.open,true);assert.equal(t.s.states.a.open,false);
 t.s.openDetailsId=undefined;t.s.states.a.open=true;t.run('normalizeDetails()');
 assert.equal(Object.values(t.s.states).filter(s=>s.open).length,1);
});

test('both Adjust and compact-row clicks use the same accordion behavior',()=>{
 const t=runtime(),listeners={};
 Object.assign(t.s,{$:()=>({addEventListener:(name,fn)=>listeners[name]=fn}),preferences:{compact:false},get:()=>({}),workspace:{}});
 vm.runInContext(source.slice(source.indexOf("$('operations').addEventListener('click'"),source.indexOf('\nconst machineFields=')),t.s);
 const button={dataset:{action:'details',id:'b'}};
 listeners.click({target:{closest:()=>button}});assert.equal(t.s.states.b.open,true);assert.equal(t.s.states.a.open,false);
 t.s.preferences.compact=true;
 listeners.click({target:{closest:selector=>selector==='.card:not(.open)'?{dataset:{card:'a'}}:null}});
 assert.equal(t.s.states.a.open,true);assert.equal(t.s.states.b.open,false);
});
