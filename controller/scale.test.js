import test from 'node:test';
import assert from 'node:assert/strict';
import {lease,reset,acceptDelta,accountPage,accountResponse,accountMeta,expire,inheritAccounts,pruneAccountCaches,ACCOUNT_LIMIT,LEASE_MS} from './telemetry.js';
import {modeLabel,policyFields} from '../shared/schema.js';
const row=(i,prefix='u')=>({email:`${prefix}${String(i).padStart(5,'0')}@example.test`,inbound:'WS',class:`1:${(i+16).toString(16)}`,rate_kbit:100,up:{ceil:100000,mode:'Normal',measured:200,average:200,hot:0},down:{ceil:100000,mode:'Normal',measured:300,average:300,hot:0}});
const fresh=()=>({ready:true,call:{destroyed:false},last:100,sequence:0});
function open(rows){const l=fresh();lease(l,100);assert.ok(acceptDelta(l,{subscription:l.subscription,sequence:1,full:true,total:rows.length,upsert:rows},100));return l}
const query=new URLSearchParams({page:'1',size:'100'});
test('8 agents with 1500 accounts each: isolation, full updates, paging, deltas and reconnects',()=>{
 const live=new Map();for(let n=0;n<8;n++)live.set(n,open(Array.from({length:1500},(_,i)=>row(i,`node${n}-`))));
 for(let tick=1;tick<=10;tick++){const now=100+tick*2000;for(const [n,l] of live){lease(l,now);const patches=Array.from(l.accounts.values(),r=>({email:r.email,inbound:r.inbound,mask:0,down:{mask:6,mode:tick%2?'Limited':'Normal',measured:tick}}));assert.ok(acceptDelta(l,{subscription:l.subscription,sequence:tick+1,total:1500,patches},now));const p=accountPage(l,query,now,true);assert.equal(p.users.total,1500);assert.equal(p.users.accounts.length,100);assert.ok(p.users.accounts.every(r=>r.email.startsWith(`node${n}-`)&&r.down.measured===tick));const last=accountPage(l,new URLSearchParams({page:'999',size:'100',q:`node${n}-`}),now,true);assert.equal(last.users.page,15);assert.equal(last.users.accounts.length,100);}}
 for(const [n,l] of live){const old=l.accounts,now=21000;const next=fresh();inheritAccounts(next,l,now);assert.equal(next.accounts,old);assert.equal(accountMeta(next,now,true).stale,true);assert.ok(acceptDelta(next,{subscription:next.subscription,sequence:1,full:true,total:1500,upsert:[...old.values()]},now));assert.equal(accountMeta(next,now,true).stale,false);live.set(n,next);}
 assert.equal([...live.values()].reduce((s,l)=>s+l.accounts.size,0),12000);
 for(const l of live.values())expire(l,21000+LEASE_MS);pruneAccountCaches(live,21000+LEASE_MS);assert.ok([...live.values()].every(l=>l.accounts.size===1500));
});
test('all 8 agents can retain the complete 4096-row telemetry cap independently',()=>{
 const live=new Map(Array.from({length:8},(_,n)=>[n,open(Array.from({length:ACCOUNT_LIMIT},(_,i)=>row(i,`n${n}-`)))]));
 for(const l of live.values()){assert.equal(l.accounts.size,4096);const p=accountPage(l,new URLSearchParams({page:'41',size:'100'}),100,true);assert.equal(p.users.accounts.length,96);const unchanged=accountResponse(l,new URLSearchParams({page:'41',size:'100',since:p.revision}),100,true);assert.equal(unchanged.unchanged,true);expire(l,100+LEASE_MS)}
 pruneAccountCaches(live,100+LEASE_MS);assert.equal([...live.values()].reduce((n,l)=>n+l.accounts.size,0),32768);
});
test('oversize operation lists, duplicate keys, invalid identities and nonfinite counters cannot replace cache',()=>{
 const l=open([row(0)]),old=l.accounts,rev=l.accountRevision;
 const base={subscription:l.subscription,sequence:2,total:1};
 for(const delta of [
  {removed:Array.from({length:ACCOUNT_LIMIT+1},(_,i)=>row(i))},
  {upsert:Array.from({length:ACCOUNT_LIMIT+1},(_,i)=>row(i))},
  {patches:Array.from({length:ACCOUNT_LIMIT+1},()=>({email:row(0).email,inbound:'WS',mask:0}))},
  {upsert:[row(0),row(0)]},{removed:[row(0)],upsert:[row(0)]},
  {upsert:[{...row(1),email:'é'.repeat(129)}]},{upsert:[{...row(1),inbound:'a\u0000b'}]},
  {upsert:[{...row(1),class:'x'.repeat(33)}]},
  {patches:[{email:row(0).email,inbound:'WS',mask:0,down:{mask:4,measured:Infinity}}]},
  {total:-1},{total:0},{total:2},{total:1,truncated:true}
 ]){assert.equal(acceptDelta(l,{...base,...delta},101),false);assert.equal(l.accounts,old);assert.equal(l.accountRevision,rev);assert.equal(l.sequence,1)}
 assert.ok(acceptDelta(l,{...base,patches:[{email:row(0).email,inbound:'WS',mask:0,down:{mask:4,measured:0}}]},102));
});
test('maximum legitimate delta can replace all 4096 rows without dropping the snapshot',()=>{
 const l=open(Array.from({length:ACCOUNT_LIMIT},(_,i)=>row(i,'old')));const upsert=Array.from({length:ACCOUNT_LIMIT},(_,i)=>row(i,'new'));
 assert.ok(acceptDelta(l,{subscription:l.subscription,sequence:2,total:ACCOUNT_LIMIT,removed:[...l.accounts.values()].map(({email,inbound})=>({email,inbound})),upsert},101));assert.equal(l.accounts.size,ACCOUNT_LIMIT);assert.ok([...l.accounts.values()].every(r=>r.email.startsWith('new')));
});
test('fair_use retains the wire value and displays the Russian label',()=>{assert.equal(modeLabel('fair_use'),'Общий канал');assert.ok(policyFields[0].options.some(([k,v])=>k==='fair_use'&&v==='Общий канал'))});

test('truncated snapshots report total accurately and retain only supported rows',()=>{
 const l=fresh();lease(l,100);const upsert=Array.from({length:ACCOUNT_LIMIT},(_,i)=>row(i));
 assert.ok(acceptDelta(l,{subscription:l.subscription,sequence:1,full:true,total:5000,truncated:true,upsert},100));const p=accountPage(l,query,100,true);assert.equal(p.users.total,5000);assert.equal(p.users.matched,4096);assert.equal(p.users.truncated,true);
});

// Account identity is exact, including leading zeroes, case and inbound tag.
test('opaque Xray account IDs survive full snapshots, deltas and search unchanged',()=>{
 const ids=['123','000123','AbC','abc','user-42','пользователь','user@example.test'];
 const l=open([...ids.map((email,i)=>({...row(i),email})),{...row(ids.length),email:'000123',inbound:'RAW'}]);
 assert.equal(l.accounts.size,ids.length+1);
 const page=accountPage(l,query,100,true);
 assert.deepEqual(new Set(page.users.accounts.map(r=>r.email)),new Set(ids));
 assert.ok(page.users.accounts.every(r=>typeof r.email==='string'));
 const matching=accountPage(l,new URLSearchParams({q:'000123'}),100,true).users.accounts;
 assert.deepEqual(new Set(matching.map(r=>r.inbound)),new Set(['WS','RAW']));
 assert.ok(acceptDelta(l,{subscription:l.subscription,sequence:2,total:ids.length+1,patches:[{email:'000123',inbound:'WS',mask:0,down:{mask:4,measured:42}}]},101));
 const changed=accountPage(l,query,101,true).users.accounts;
 assert.equal(changed.find(r=>r.email==='000123'&&r.inbound==='WS').down.measured,42);
 assert.equal(changed.find(r=>r.email==='000123'&&r.inbound==='RAW').down.measured,300);
 assert.equal(changed.find(r=>r.email==='123').down.measured,300);
});
