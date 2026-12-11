import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {openStore} from './store.js';
import {newAggregate,archivedView,historyCutoffs,mergeAggregate,aggregateView} from './history.js';
import {recordHistory,dirtyHistory,restoreHistory,historyView,HISTORY_BUCKETS,HISTORY_LIMIT} from './telemetry.js';
import {DAY_MS,MINUTE_MS,HISTORY_PERIODS} from '../shared/history.js';
const M=MINUTE_MS,D=DAY_MS,T=Date.UTC(2026,11,11);
function sample(id,t,values){const l={};values.forEach((v,i)=>recordHistory(l,{t:t+i*2000,...v}));return dirtyHistory(id,l)[0]}
function withDb(fn){const dir=mkdtempSync(join(tmpdir(),'shape-archive-')),path=join(dir,'db');let store=openStore(path);try{fn(store,path,()=>{store.close();store=openStore(path);return store})}finally{store.close();rmSync(dir,{recursive:true,force:true})}}
function totals(rows,j=0){return rows.reduce((v,r)=>v+r.counts[j],0)}
test('weighted means, exact observed extrema, explicit zero and missing metrics survive merging',()=>{
 const a=sample('a',T,[{down:0,up:0},{down:100},{down:50}]),b=sample('a',T+M,[{down:10}]);
 const merged=mergeAggregate(mergeAggregate(newAggregate(T),a),b);
 assert.equal(merged.counts[0],4);assert.equal(merged.sums[0],160);assert.equal(merged.mins[0],0);assert.equal(merged.maxs[0],100);
 const view=aggregateView([merged],1440,T+2*M).rows[0];assert.equal(view.down,40);assert.equal(view.up,0);assert.ok(!('cpu' in view));assert.equal(view.min.down,0);assert.equal(view.max.down,100);
});
test('compaction moves complete buckets only, preserves samples and is idempotent across restart',()=>withDb((db,path,reopen)=>{
 const t=T-2*D,old=T-8*D,now=T+2*M;
 const rows=[sample('a',t,[{down:5},{down:15}]),sample('a',t+M,[{down:50}]),sample('a',old,[{down:70}]),sample('a',old+10*M,[{down:90}]),sample('a',T,[{down:0}]),sample('b',t,[{down:999}])];
 db.saveHistory(rows,now-D);let archived=db.archivedHistory('a',T-30*D,now);
 assert.deepEqual(archived.map(r=>r.interval).sort((a,b)=>a-b),[M,5*M,15*M]);assert.equal(totals(archived),6);
 const view=archivedView(db,'a',[],43200,now);assert.equal(view.rows.find(r=>r.t===t).down,70/3);assert.equal(view.rows.find(r=>r.t===old).max.down,90);assert.equal(view.rows.find(r=>r.t===T).down,0);assert.equal(archivedView(db,'b',[],43200,now).rows[0].down,999);
 db=reopen();db.saveHistory(rows,now-D);assert.equal(totals(db.archivedHistory('a',T-30*D,now)),6);
 db.saveHistory([],T+7*D-D);archived=db.archivedHistory('a',T-30*D,T+7*D);assert.ok(archived.some(r=>r.t===t&&r.interval===15*M));assert.equal(totals(archived),6);
}));
test('boundary buckets are not split across tiers, retention expires data after 30 days',()=>withDb(db=>{
 const now=T+2*M,cut=historyCutoffs(now),rows=[sample('a',cut.minute-M,[{down:1}]),sample('a',cut.minute,[{down:2}]),sample('a',cut.five-5*M,[{down:3}]),sample('a',cut.five,[{down:4}]),sample('a',cut.fifteen-M,[{down:5}]),sample('a',cut.fifteen,[{down:6}])];
 db.saveHistory(rows,now-D);const archived=db.archivedHistory('a',now-30*D,now);assert.equal(totals(archived),5);
 assert.ok(archived.some(r=>r.t===cut.minute&&r.interval===M));assert.ok(archived.some(r=>r.t===cut.five&&r.interval===5*M));assert.ok(archived.some(r=>r.t===cut.fifteen&&r.interval===15*M));
 db.saveHistory([],now+31*D-D);assert.equal(db.archivedHistory('a',0,now+31*D).length,0);
}));
test('unflushed live minute replaces persisted snapshot and never doubles counts',()=>withDb(db=>{
 const l={};recordHistory(l,{t:T,down:20});db.saveHistory(dirtyHistory('a',l),T-D);l.dirtyMinutes.clear();recordHistory(l,{t:T+2000,down:40});
 let view=archivedView(db,'a',dirtyHistory('a',l),43200,T+3000);assert.equal(view.rows[0].down,30);assert.equal(view.rows[0].max.down,40);
 db.saveHistory(dirtyHistory('a',l),T-D);l.dirtyMinutes.clear();view=archivedView(db,'a',[],43200,T+3000);assert.equal(view.rows[0].down,30);
 db.deleteStatus('a');assert.equal(db.archivedHistory('a',0,T+3000).length,0);
}));
test('legacy database minutes remain readable; historical extrema are not invented',()=>withDb((db,path,reopen)=>{
 const legacy=newAggregate(T-2*D);legacy.sums[0]=300;legacy.counts[0]=3;delete legacy.mins;delete legacy.maxs;
 const direct=new DatabaseSync(path);direct.prepare('INSERT INTO shape_history(node_id,t,payload) VALUES(?,?,?)').run('a',legacy.t,JSON.stringify(legacy));direct.close();
 db=reopen();db.saveHistory([sample('a',legacy.t+M,[{down:20}])],T-D);
 const row=archivedView(db,'a',[],43200,T).rows[0];assert.equal(row.down,80);assert.ok(!row.min?.down);assert.ok(!Object.hasOwn(row,'max'));
 const l={};restoreHistory(l,{...legacy,t:T});recordHistory(l,{t:T+2000,down:10});assert.equal(historyView(l,60,T+3000).rows[0].down,77.5);assert.ok(!historyView(l,60,T+3000).rows[0].max);
}));
test('all periods preserve gaps and cap point count, long history does not grow the live ring',()=>withDb(db=>{
 const rows=[];for(let i=0;i<30*24*4;i++)rows.push(sample('a',T-30*D+i*15*M,[{down:i}]));db.saveHistory(rows,T-D);
 for(const [minutes,,step] of HISTORY_PERIODS.filter(p=>p[0]>=1440)){const view=archivedView(db,'a',[],minutes,T);assert.equal(view.step,step);assert.ok(view.rows.length<=Math.ceil(minutes*M/step)+1);assert.ok(view.rows.every(r=>r.t>=T-minutes*M&&r.t<=T));}
 const l={};for(const row of db.history('a',T-D))restoreHistory(l,row);assert.equal(l.minuteHistory.times.length,HISTORY_BUCKETS);assert.ok((l.history||[]).length<=HISTORY_LIMIT);assert.ok(db.history('a',T-D).length<=1441);
 const sparse=aggregateView([sample('a',T-2*D,[{down:1}]),sample('a',T,[{down:0}])],43200,T);assert.equal(sparse.rows.length,2);assert.equal(sparse.rows[1].down,0);
 db.deleteStatus('a');assert.equal(db.archivedHistory('a',0,T).length,0);
}));
