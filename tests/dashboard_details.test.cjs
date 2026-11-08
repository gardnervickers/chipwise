const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');

function runtime(){
 let scroll=900;
 const states={a:{open:true,revision:'a',max_doc_mm:5},b:{open:false,revision:'b'},c:{open:true,revision:'c'}};
 const article={isConnected:true,getBoundingClientRect:()=>({top:300+(states.a.open?800:0)-scroll})};
 const sandbox={states,openDetailsId:'a',document:{querySelector:()=>article},window:{scrollBy:({top})=>{scroll+=top}},
  persist:()=>{},render:()=>{},drafts:new Map([['a:min_doc_mm',{text:'2.'}]])};
 vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('function normalizeDetails('),source.indexOf('function render(')),sandbox);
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

test('an accordion toggle measures its own card instead of re-anchoring a focused input',()=>{
 const t=runtime(),calls=[];t.s.render=anchor=>calls.push(anchor);
 t.run('toggleDetails("b",true)');assert.deepEqual(calls,[false]);
});

test('a focused input or dragged slider keeps its screen position when content above it changes',()=>{
 let scroll=0,offset=0;const input={isConnected:true,matches:s=>s==='input,select',getBoundingClientRect:()=>({top:400+offset-scroll})};
 const operations={contains:el=>el===input},sandbox={document:{activeElement:input},window:{scrollBy:({top})=>{scroll+=top}},$:()=>operations};
 vm.createContext(sandbox);vm.runInContext(source.slice(source.indexOf('function focusedControl('),source.indexOf('// A control redrawn with the layout')),sandbox);
 const focus=vm.runInContext('focusedControl()',sandbox);assert.equal(focus,input);
 const top=input.getBoundingClientRect().top;offset=36;  // a note appeared above the control
 sandbox.focus=focus;sandbox.top=top;vm.runInContext('keepInPlace(focus,top)',sandbox);
 assert.equal(input.getBoundingClientRect().top,top);assert.equal(scroll,36);
 // Buttons and elements outside the list are not anchored; a replaced element is left alone.
 sandbox.document.activeElement={matches:()=>false};assert.equal(vm.runInContext('focusedControl()',sandbox),null);
 input.isConnected=false;offset=80;vm.runInContext('keepInPlace(focus,top)',sandbox);assert.equal(scroll,36);
});

test('a control redrawn with the layout (another profile shows other fields) is found again and refocused',()=>{
 const el=(id,field,card=false)=>({dataset:{id,field},closest:s=>s==='[data-profile-inputs]'&&card?{}:null,focused:false,focus(){this.focused=true}});
 const list=[el('1','cutting_profile'),el('1','hole_depth_mm',true),el('1','hole_depth_mm'),el('2','cutting_profile')];
 const sandbox={$:()=>({querySelectorAll:()=>list})};vm.createContext(sandbox);
 vm.runInContext(source.slice(source.indexOf('function controlKey('),source.indexOf('// The option list and the selected profile')),sandbox);
 const old=el('1','cutting_profile');sandbox.key=vm.runInContext('controlKey',sandbox)(old);
 assert.equal(vm.runInContext('sameControl(key)',sandbox),list[0]);
 // The card's required-input copy and the Adjust field of the same setting are different controls.
 sandbox.key=vm.runInContext('controlKey',sandbox)(el('1','hole_depth_mm'));assert.equal(vm.runInContext('sameControl(key)',sandbox),list[2]);
 sandbox.key=null;assert.equal(vm.runInContext('sameControl(key)',sandbox),null);
 // render() re-focuses the replacement without scrolling, then keeps it in place.
 assert.match(source,/if\(focus&&!focus\.isConnected\)\{focus=sameControl\(key\);focus\?\.focus\(\{preventScroll:true\}\)\}/);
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
