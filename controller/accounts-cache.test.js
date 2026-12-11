import test from 'node:test';
import assert from 'node:assert/strict';
import {lease,expire,subscription,reset,acceptDelta,accountView,accountPage,accountResponse,accountMeta,inheritAccounts,disconnectAccounts,clearAccounts,pruneAccountCaches,LEASE_MS,ACCOUNT_CACHE_MS,ACCOUNT_STALE_MS} from './telemetry.js';
const row=(email,inbound='WS')=>({email,inbound,class:'1:10',up:{mode:'Normal',ceil:1000,measured:200},down:{mode:'Normal',ceil:1000,measured:300}});
const connected=(now=100)=>({call:{destroyed:false},ready:true,last:now});
function full(l,now=100,rows=[row('a')]){return acceptDelta(l,{subscription:l.subscription,sequence:1,full:true,total:rows.length,upsert:rows},now)}
function open(now=100,rows){const l=connected(now);lease(l,now);assert.ok(full(l,now,rows));return l}
const view=(l,now=100,online=true)=>accountView(l,now,online);
const page=(l,q={})=>accountPage(l,new URLSearchParams(q),100,true);
test('120-second lease renewal retains snapshot and sequence',()=>{
 const l=open();const rev=l.accountRevision;assert.equal(LEASE_MS,120000);assert.equal(lease(l,10000),false);assert.equal(l.sequence,1);assert.equal(l.accountRevision,rev);assert.equal(expire(l,129999),false);assert.equal(expire(l,130000),true);assert.equal(subscription(l,130000),0);assert.equal(view(l,130000).users.accounts.length,1);assert.equal(view(l,130000).stale,true);
 assert.equal(lease(l,130001),true);assert.equal(view(l,130001).pending,true);assert.equal(view(l,130001).has_snapshot,true);assert.equal(view(l,130001).users.accounts[0].email,'a');assert.ok(full(l,130002,[row('b')]));assert.equal(view(l,130002).users.accounts[0].email,'b');assert.equal(view(l,130002).stale,false);
});
test('disconnect and reconnect keep old rows and require a new full snapshot',()=>{
 const l=open();const old=l.subscription;l.call=null;disconnectAccounts(l);assert.equal(view(l,200,false).offline,true);assert.equal(view(l,200,false).stale,true);assert.equal(view(l,200,false).pending,false);assert.equal(view(l,200,false).users.accounts.length,1);
 const next=connected(300);inheritAccounts(next,l,300);assert.equal(next.subscription,old+1);assert.equal(next.leaseUntil,l.leaseUntil);assert.equal(view(next,300).pending,true);assert.ok(acceptDelta(next,{subscription:old,sequence:2,removed:[row('a')]},301));assert.equal(view(next,301).users.accounts.length,1);assert.ok(full(next,302,[]));assert.equal(view(next,302).has_snapshot,true);assert.equal(view(next,302).pending,false);assert.equal(view(next,302).users.accounts.length,0);
});
test('invalid delta and invalid full snapshot do not partially change visible rows',()=>{
 const l=open(100,[row('a'),row('b')]);const old=l.accounts,rev=l.accountRevision;
 assert.equal(acceptDelta(l,{subscription:l.subscription,sequence:2,removed:[row('a')],upsert:[row('c')],patches:[{...row('missing'),mask:0}]},101),false);assert.equal(l.accounts,old);assert.equal(l.accountRevision,rev);assert.equal(l.sequence,1);
 reset(l);assert.equal(acceptDelta(l,{subscription:l.subscription,sequence:1,full:true,upsert:[row('new'),{email:7,inbound:'WS'}]},102),false);assert.equal(l.accounts,old);assert.equal(view(l,102).pending,true);
 assert.equal(full(l,103,[row('valid')]),true);assert.deepEqual(view(l,103).users.accounts.map(a=>a.email),['valid']);
});
test('missing sequence triggers resync without empty snapshot or accepting old generation',()=>{
 const l=open();const sub=l.subscription;assert.equal(acceptDelta(l,{subscription:sub,sequence:5},101),false);reset(l);assert.ok(acceptDelta(l,{subscription:sub,sequence:2,removed:[row('a')]},102));assert.equal(view(l,102).users.accounts.length,1);assert.equal(acceptDelta(l,{subscription:l.subscription,sequence:1,full:false},103),false);assert.equal(full(l,104,[]),true);assert.equal(view(l,104).has_snapshot,true);
});
test('empty deltas update freshness without changing content revision or index',()=>{
 const l=open();page(l);const index=l.accountIndex,rev=l.accountRevision,rows=l.accounts;
 assert.equal(accountMeta(l,100+ACCOUNT_STALE_MS,true).stale,true);
 assert.ok(acceptDelta(l,{subscription:l.subscription,sequence:2,total:1},1000));assert.equal(l.accountRevision,rev);assert.equal(l.accountIndex,index);assert.equal(l.accounts,rows);assert.equal(accountMeta(l,1000,true).updated_at,1000);assert.equal(accountMeta(l,1000,true).stale,false);
});
test('index reused for patches, refreshed for membership changes and current mode filtering',()=>{
 const l=open(100,[row('z'),row('a','B'),row('a','A')]);assert.deepEqual(page(l).users.accounts.map(a=>[a.email,a.inbound]),[['a','A'],['a','B'],['z','WS']]);const index=l.accountIndex,rev=l.accountRevision;
 assert.ok(acceptDelta(l,{subscription:l.subscription,sequence:2,total:3,patches:[{email:'a',inbound:'B',mask:0,down:{mask:2,mode:'Limited'}}]},101));assert.notEqual(l.accountRevision,rev);assert.equal(page(l,{mode:'Limited'}).users.accounts[0].inbound,'B');assert.equal(l.accountIndex,index);
 assert.ok(acceptDelta(l,{subscription:l.subscription,sequence:3,total:3,removed:[row('z')],upsert:[row('0')]},102));assert.equal(page(l).users.accounts[0].email,'0');assert.notEqual(l.accountIndex,index);
});
test('oversize snapshot cannot replace valid cache',()=>{
 const l=open();reset(l);assert.equal(full(l,101,Array.from({length:4097},(_,i)=>row('u'+i))),false);assert.equal(view(l,101).users.accounts[0].email,'a');
});
test('idle caches expire after TTL and revoked caches clear immediately',()=>{
 const l=open();disconnectAccounts(l);l.call=null;const live=new Map([['a',l]]);pruneAccountCaches(live,100+ACCOUNT_CACHE_MS-1);assert.ok(view(l,100,false).has_snapshot);pruneAccountCaches(live,100+ACCOUNT_CACHE_MS);assert.equal(view(l,100,false).has_snapshot,false);assert.equal(l.accounts.size,0);
 const other=open();clearAccounts(other);assert.equal(other.leaseUntil,0);assert.equal(view(other,100,false).has_snapshot,false);assert.equal(other.accounts.size,0);
});
test('idle cache count is bounded and evicts least recent',()=>{
 const live=new Map(Array.from({length:40},(_,i)=>{const l=open(100+i);l.call=null;return [i,l]}));pruneAccountCaches(live,1000);assert.equal([...live.values()].filter(l=>l.accountUpdatedAt!==undefined).length,32);assert.equal(live.get(0).accounts.size,0);assert.equal(live.get(39).accounts.size,1);
});
test('active stale cache expiration requests new generation and notifies transport',()=>{
 const l=open();const now=100+ACCOUNT_CACHE_MS;l.leaseUntil=now+1000;let calls=0;const sub=l.subscription;pruneAccountCaches(new Map([['a',l]]),now,v=>{assert.equal(v,l);calls++});assert.equal(calls,1);assert.equal(l.subscription,sub+1);assert.equal(l.sequence,0);assert.equal(view(l,now).has_snapshot,false);assert.ok(full(l,now+1));
});

test('conditional paginated response omits rows only for matching revision and still returns status',()=>{
 const l=open();const q=new URLSearchParams({page:'1',size:'25'});const first=accountResponse(l,q,100,true);assert.equal(first.users.accounts.length,1);q.set('since',first.revision);const same=accountResponse(l,q,101,true);assert.equal(same.unchanged,true);assert.equal(same.users,undefined);assert.equal(same.stale,false);
 disconnectAccounts(l);const offline=accountResponse(l,q,200,false);assert.equal(offline.unchanged,undefined);assert.equal(offline.stale,true);assert.equal(offline.users.accounts.length,1);q.set('since',offline.revision);assert.equal(accountResponse(l,q,201,false).unchanged,true);
 clearAccounts(l);assert.equal(accountResponse(l,q,202,false).has_snapshot,false);assert.equal(accountResponse(l,q,202,false).unchanged,undefined);
});
