import test from 'node:test';
import assert from 'node:assert/strict';
import {compactCount,exactCount} from '../src/format.js';
test('compact counters only after threshold, with Russian decimal separator',()=>{
 for(const [v,expected] of [[0,'0'],[999,'999'],[1000,'1к'],[1250,'1,3к'],[10500,'10,5к'],[1000000,'1М'],[2500000,'2,5М'],[1000000000,'1Г'],[1000000000000,'1Т']])assert.equal(compactCount(v),expected);
});
test('rounding promotes suffix without displaying 1000 of lower unit',()=>{
 assert.equal(compactCount(999949),'999,9к');assert.equal(compactCount(999950),'1М');assert.equal(compactCount(999999999),'1Г');
});
test('unknown values are not mistaken for zero; exact counts remain accessible',()=>{
 for(const v of [null,undefined,NaN,Infinity,-1,'1000'])assert.equal(compactCount(v),'—');
 assert.equal(exactCount(1234567).replace(/\s/g,''),'1234567');
 assert.equal(compactCount(5.5,1),'5,5');
});
