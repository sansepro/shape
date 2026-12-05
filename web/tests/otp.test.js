import test from 'node:test';
import assert from 'node:assert/strict';
import {completeCode,fillSlots} from '../src/otp.js';
const empty=()=>Array(6).fill('');
test('paste all six digits from any input, preserving leading zeros',()=>{
 for(let i=0;i<6;i++)assert.equal(completeCode(fillSlots(empty(),'012 345',i).slots),'012345');
});
test('partial input never submits and keeps positional holes',()=>{
 const a=fillSlots(empty(),'123',3);assert.equal(completeCode(a.slots),'');assert.equal(a.focus,5);assert.equal(completeCode(fillSlots(a.slots,'456',0).slots),'456123');
});
test('only six complete numeric positions can be submitted',()=>{
 assert.equal(completeCode(['1','2','3','','4','5']),'');assert.equal(completeCode(['1','2','x','3','4','5']),'');assert.equal(completeCode(fillSlots(empty(),'000-001',0).slots),'000001');
});
