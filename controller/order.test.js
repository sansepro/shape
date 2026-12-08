import {test} from 'node:test';
import assert from 'node:assert/strict';
import {initial,createNode,recompute,reorderCatalog,Problem} from './model.js';
import {openStore} from './store.js';
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
function fixture(){const s=initial();s.settings.push({...structuredClone(s.settings[0]),id:'other',name:'Other'});s.rules.push({id:'r1',name:'One',values:{}},{id:'r2',name:'Two',values:{}});for(const name of ['One','Two','Three'])createNode(s,{name,setting_id:s.settings[0].id});recompute(s);return s}
const ids=items=>items.map(v=>v.id);
test('catalog ordering preserves node configuration, tokens and desired revisions',()=>{
 const s=fixture(),before=new Map(s.nodes.map(n=>[n.id,JSON.stringify(n)]));
 for(const kind of ['nodes','settings','rules']){const base=ids(s[kind]),next=[...base].reverse();assert.deepEqual(reorderCatalog(s,kind,base,next),next);assert.deepEqual(ids(s[kind]),next)}
 recompute(s);for(const n of s.nodes)assert.equal(JSON.stringify(n),before.get(n.id));
});
test('catalog ordering rejects stale, missing, duplicate and foreign ids without modification',()=>{
 const s=fixture(),base=ids(s.nodes),before=JSON.stringify(s);
 for(const [old,next,status] of [[base.slice(1),base,409],[base,[...base].reverse().slice(1),400],[base,[base[0],base[0],base[2]],400],[base,[base[0],base[1],'foreign'],400],[base.slice().reverse(),base,409]]){
   assert.throws(()=>reorderCatalog(s,'nodes',old,next),e=>e instanceof Problem&&e.status===status);assert.equal(JSON.stringify(s),before);
 }
 assert.throws(()=>reorderCatalog(s,'__proto__',[],[]));
});
test('catalog ordering persists through SQLite reopen',()=>{
 const path=mkdtempSync(join(tmpdir(),'shape-order-')),file=join(path,'db');let store;
 try{store=openStore(file);const s=fixture();const expected=ids(s.nodes).reverse();reorderCatalog(s,'nodes',ids(s.nodes),expected);store.save(s,'Сортировка агентов');store.close();store=openStore(file);assert.deepEqual(ids(store.state().nodes),expected);assert.equal(store.audit()[0].action,'Сортировка агентов');}finally{store?.close();rmSync(path,{recursive:true,force:true})}
});
