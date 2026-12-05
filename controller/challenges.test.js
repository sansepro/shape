import test from 'node:test';
import assert from 'node:assert/strict';
import {Challenges} from './challenges.js';
test('enrollment grants are session-bound, expiring and single-use',()=>{
 const c=new Challenges({ttl:300,attempts:3});const token=c.issue({session:'one',secret:'test'},1000);
 assert.match(token,/^[a-f0-9]{64}$/);assert.ok(!c.entries.has(token));
 assert.throws(()=>c.attempt(token,v=>v.session==='two',1001),{status:410});
 assert.equal(c.attempt(token,v=>v.session==='one',1002).secret,'test');
 c.remove(token);assert.throws(()=>c.attempt(token,()=>true,1003),{status:410});
 const expired=c.issue({session:'one'},1000);assert.throws(()=>c.attempt(expired,()=>true,1300),{status:410});
});
test('login grants have bounded attempts, capacity and revocation',()=>{
 const c=new Challenges({ttl:100,max:1,attempts:2}),token=c.issue({username:'admin'},0);
 assert.throws(()=>c.issue({},1),{status:429});assert.equal(c.attempt(token,()=>true,2).remaining,1);assert.equal(c.attempt(token,()=>true,3).remaining,0);assert.throws(()=>c.attempt(token,()=>true,4),{status:410});
 const next=c.issue({username:'admin'},5);c.clear();assert.throws(()=>c.attempt(next,()=>true,6),{status:410});
 const last=c.issue({session:'s'},7);c.removeWhere(v=>v.session==='s');assert.throws(()=>c.attempt(last,()=>true,8),{status:410});
});
