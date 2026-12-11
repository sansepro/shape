import test from 'node:test';import assert from 'node:assert/strict';import {AccountRequests,accountMetaKey,shouldFetchAccounts} from '../src/account-requests.js';
const deferred=()=>{let resolve,reject;const promise=new Promise((a,b)=>{resolve=a;reject=b});return {promise,resolve,reject}};
test('identical overlapping refreshes share one request without discarding result',async()=>{
 const manager=new AccountRequests(),d=deferred();let calls=0,results=[];const task=()=>{calls++;return d.promise};const a=manager.run('a',task,r=>results.push(r),assert.fail);const b=manager.run('a',task,r=>results.push(r),assert.fail);assert.equal(a,b);d.resolve('snapshot');await Promise.all([a,b]);assert.equal(calls,1);assert.deepEqual(results,['snapshot']);assert.equal(manager.active,null);
});
test('agent or filter change aborts obsolete query and ignores late result',async()=>{
 const manager=new AccountRequests(),d=deferred();let oldSignal,results=[],settled=0;const a=manager.run('a',signal=>{oldSignal=signal;return d.promise},r=>results.push(r),assert.fail,()=>settled++);await Promise.resolve();const b=manager.run('b',()=>Promise.resolve('new'),r=>results.push(r),assert.fail,()=>settled++);assert.equal(oldSignal.aborted,true);await b;d.resolve('old');await a;assert.deepEqual(results,['new']);assert.equal(settled,1);
});
test('timeout releases the request and permits retry',async()=>{
 const manager=new AccountRequests(15);let errors=[];await manager.run('a',signal=>new Promise((resolve,reject)=>signal.addEventListener('abort',()=>reject(Error('abort')))),assert.fail,e=>errors.push(e.message));assert.deepEqual(errors,['Превышено время ожидания']);assert.equal(manager.active,null);let result;await manager.run('a',()=>1,r=>result=r,assert.fail);assert.equal(result,1);
});
test('cancel on navigation or logout ignores response and abort errors',async()=>{
 const manager=new AccountRequests(),d=deferred();let calls=0;const a=manager.run('a',()=>d.promise,()=>calls++,()=>calls++);await Promise.resolve();manager.cancel();d.reject(Error('cancelled'));await a;assert.equal(calls,0);assert.equal(manager.active,null);
});
const meta={revision:'abc',has_snapshot:true,pending:false,offline:false,stale:false};
const base={key:'a',lastKey:'a',meta,lastMeta:accountMetaKey(meta),lastCheck:1000,now:2000,eventsOnline:true,lastEvent:1900,pending:false,failed:false};
test('unchanged runtime updates skip account fetch; new revision or query fetches',()=>{
 assert.equal(shouldFetchAccounts(base),false);assert.equal(shouldFetchAccounts({...base,meta:{...meta,updated_at:1800}}),false);assert.equal(shouldFetchAccounts({...base,meta:{...meta,revision:'def'}}),true);assert.equal(shouldFetchAccounts({...base,key:'b'}),true);assert.equal(shouldFetchAccounts({...base,meta:{...meta,offline:true}}),true);
});
test('lease keepalive, SSE fallback and error retries have independent cadence',()=>{
 assert.equal(shouldFetchAccounts({...base,now:16000,lastEvent:15999}),true);assert.equal(shouldFetchAccounts({...base,eventsOnline:false,now:3999}),false);assert.equal(shouldFetchAccounts({...base,eventsOnline:false,now:4000}),true);assert.equal(shouldFetchAccounts({...base,now:20000,lastCheck:17000,lastEvent:1000}),true);assert.equal(shouldFetchAccounts({...base,pending:true,now:3000}),true);assert.equal(shouldFetchAccounts({...base,failed:true,now:2999}),false);assert.equal(shouldFetchAccounts({...base,failed:true,now:3000}),true);
});
