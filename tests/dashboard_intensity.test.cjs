const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const W=require('../fusion_addins/MymillCuttingData/workspace_state.js');
const source=fs.readFileSync(require.resolve('../fusion_addins/MymillCuttingData/dashboard.js'),'utf8');

test('intensity sync: a document value wins on first sight and when it changes elsewhere',()=>{
 assert.deepEqual(W.intensitySync({level:50,override:false,doc:70,seen:undefined}),{adopt:70,seen:70,write:false});
 // A choice kept only in this palette is written when the document has none.
 assert.deepEqual(W.intensitySync({level:30,override:true,doc:null,seen:undefined}),{adopt:undefined,seen:null,write:true});
 assert.deepEqual(W.intensitySync({level:50,override:false,doc:null,seen:undefined}),{adopt:undefined,seen:null,write:false});
 // Changed on another computer or by undo: taken, not overwritten.
 assert.deepEqual(W.intensitySync({level:30,override:true,doc:80,seen:30}),{adopt:80,seen:80,write:false});
 assert.deepEqual(W.intensitySync({level:30,override:true,doc:null,seen:30}),{adopt:null,seen:null,write:false});
 // Moved here since: written.
 assert.deepEqual(W.intensitySync({level:65,override:true,doc:30,seen:30}),{adopt:undefined,seen:30,write:true});
 assert.deepEqual(W.intensitySync({level:50,override:false,doc:30,seen:30}),{adopt:undefined,seen:30,write:true});
 assert.equal(W.intensitySync({level:30,override:true,doc:30,seen:30}).write,false);
});

function runtime(){
 const operations=['a','b'].map(id=>({operation:{id,name:id,strategy:'adaptive2d'},supported:true,tool:{geometry:{DC:6,LCF:18,LB:25}},capabilities:{mode:'model'},parameters:{}}));
 const workspace={setups:[{id:'s',operations}]};
 const s={W,workspace,setups:{},preferences:{defaultLevel:50},states:Object.fromEntries(operations.map(c=>[c.operation.id,W.initial(c,null)])),
  allOps:()=>operations,group:()=>workspace.setups[0]};
 vm.createContext(s);vm.runInContext(source.slice(source.indexOf('function setupLevel('),source.indexOf('function saveIntensity(')),s);
 return {s,operations,run:code=>vm.runInContext(code,s)};
}

test('the setup slider moves only operations that follow it',()=>{
 const t=runtime();W.setInput(t.s.states.b,'aggressiveness',20);
 t.s.setups.s={intensity:80};
 assert.deepEqual(Array.from(t.run('followSetup("s",80)')),['a']);
 assert.equal(t.s.states.a.aggressiveness,80);assert.equal(t.s.states.b.aggressiveness,20);
});

test('intensity saved in the document is taken into the palette, and removing it follows the setup again',()=>{
 const t=runtime();t.operations[0].intensity=70;t.operations[1].intensity=null;
 assert.deepEqual(Array.from(t.run('syncIntensity()')),['a']);
 assert.equal(t.s.states.a.aggressiveness,70);assert.equal(t.s.states.a.overrides.aggressiveness,true);assert.equal(t.s.states.b.aggressiveness,50);
 assert.deepEqual(Array.from(t.run('syncIntensity()')),[]);
 t.operations[0].intensity=null;
 assert.deepEqual(Array.from(t.run('syncIntensity()')),['a']);
 assert.equal(t.s.states.a.aggressiveness,50);assert.equal(t.s.states.a.overrides.aggressiveness,false);
});

test('a setup intensity saved in the document moves its following operations',()=>{
 const t=runtime();t.s.workspace.setups[0].intensity=30;W.setInput(t.s.states.b,'aggressiveness',90);t.operations[1].intensity=90;
 t.run('syncIntensity()');
 assert.equal(t.s.setups.s.intensity,30);assert.equal(t.s.states.a.aggressiveness,30);assert.equal(t.s.states.b.aggressiveness,90);
});

test('resetting an operation keeps what the document holds, so the reset is written rather than undone',()=>{
 const t=runtime();t.operations[0].intensity=70;t.run('syncIntensity()');
 const next=W.reset(t.operations[0],t.s.states.a,50);
 assert.equal(next.doc_intensity,70);assert.equal(next.aggressiveness,50);
 assert.equal(W.intensitySync({level:next.aggressiveness,override:!!next.overrides.aggressiveness,doc:70,seen:next.doc_intensity}).write,true);
});
