import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {openStore} from './store.js';
import {initial,createNode,recompute,nodeProfiles,settings,rules,publicState} from './model.js';

function fixture(fn){const dir=mkdtempSync(join(tmpdir(),'shape-migration-'));const path=join(dir,'controller.sqlite3');const store=openStore(path);try{fn(store,path)}finally{store.close();rmSync(dir,{recursive:true,force:true})}}
function backups(path){const db=new DatabaseSync(path,{readOnly:true});try{return db.prepare('SELECT payload FROM shape_state_migrations ORDER BY id').all().map(row=>JSON.parse(row.payload))}finally{db.close()}}
function configured(){const s=initial();s.settings[0].values.mode='congestion';s.settings[0].values.dry_run=false;s.settings[0].values.congestion_threshold=65;s.settings[0].exclusions=['vip'];s.rules.push({id:'r',name:'Fast',values:{speed_client:30}});createNode(s,{name:'Node',setting_id:s.settings[0].id});s.nodes[0].profiles=nodeProfiles(s,[{tag:'RAW',rule_id:'r'}]);s.nodes[0].fingerprint='cert';s.nodes[0].webhook_token='a'.repeat(32);recompute(s);return s}

test('rollback migration filters stored settings and sparse profiles, retains full original and persists revision',()=>fixture((store,path)=>{
  const s=configured(),n=s.nodes[0];s.settings[0].values.congestion_source='interface';s.rules[0].values.congestion_source='traffic';s.rules.push({id:'unused',name:'Unused',values:{legacy_field:1}});n.desired.settings.congestion_source='interface';n.desired.profiles.RAW.congestion_source='traffic';
  store.save(s,'fixture');store.status(n.id,{applied:1,last:123});const original=store.state();
  const {state,removed}=store.loadState();assert.deepEqual(removed,['rules.congestion_source','rules.legacy_field','settings.congestion_source']);
  assert.deepEqual(backups(path),[original]);assert.equal(state.settings[0].values.congestion_threshold,65);assert.equal(state.settings[0].values.dry_run,false);assert.deepEqual(state.rules[0].values,{speed_client:30});assert.deepEqual(state.rules[1].values,{});assert.equal(state.nodes[0].id,n.id);assert.equal(state.nodes[0].fingerprint,'cert');assert.equal(state.nodes[0].desired.revision,2);assert.equal(state.nodes[0].desired.settings.webhook_token,n.webhook_token);assert.deepEqual(state.nodes[0].desired.exclusions,['vip']);assert.equal(store.statuses()[0].applied,1);assert.ok(!JSON.stringify(publicState(state,new Map())).includes('congestion_source'));assert.deepEqual(store.state(),JSON.parse(JSON.stringify(state)));
  const again=store.loadState();assert.deepEqual(again.removed,[]);assert.equal(again.state.nodes[0].desired.revision,2);assert.equal(backups(path).length,1);
}));

test('strict validation remains enabled for new API values',()=>{assert.throws(()=>settings({congestion_source:'interface'}),/Неизвестный параметр/);assert.throws(()=>rules({congestion_source:'interface'}),/Неизвестный параметр/);});

test('invalid known setting aborts migration without modifying original SQLite record',()=>fixture((store,path)=>{const s=configured();s.settings[0].values.congestion_source='interface';s.settings[0].values.speed_client=-1;store.save(s,'fixture');const original=store.state();assert.throws(()=>store.loadState(),/Некорректное значение: speed_client/);assert.deepEqual(store.state(),original);assert.deepEqual(backups(path),[]);}));

test('recovery from missing settings accepts last desired policy with legacy fields',()=>fixture((store,path)=>{const s=configured();s.settings[0].values.max_limit=500;s.rules[0].values.speed_client=300;recompute(s);s.settings=[];s.nodes[0].desired.settings.congestion_source='interface';store.save(s,'fixture');const original=store.state();const {state,removed}=store.loadState();assert.deepEqual(removed,['recovered.congestion_source']);assert.equal(state.nodes[0].desired.settings.max_limit,500);assert.equal(state.nodes[0].desired.profiles.RAW.speed_client,300);assert.equal(state.nodes[0].desired.revision,3);assert.deepEqual(backups(path),[original]);}));

test('stale desired payload alone is repaired and revision persists across restart',()=>fixture((store,path)=>{const s=configured();s.nodes[0].desired.settings.congestion_source='interface';store.save(s,'fixture');assert.equal(store.loadState().state.nodes[0].desired.revision,2);assert.equal(store.loadState().state.nodes[0].desired.revision,2);assert.equal(backups(path).length,1);}));

test('clean installation does not write unnecessary migration backups',()=>fixture((store,path)=>{assert.deepEqual(store.loadState().removed,[]);assert.deepEqual(backups(path),[]);}));
