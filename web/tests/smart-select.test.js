import {test} from 'node:test';
import assert from 'node:assert/strict';
import {menuGeometry} from '../src/smart-select.js';
const viewport={width:800,height:600};
test('select opens down with space, or up when the bottom does not fit',()=>{
  assert.equal(menuGeometry({top:50,bottom:90,left:50,width:200},viewport,280).up,false);
  const up=menuGeometry({top:530,bottom:570,left:50,width:200},viewport,280);
  assert.equal(up.up,true);assert.equal(up.top,525);assert.equal(up.maxHeight,280);
});
test('select limits height and clamps the horizontal position',()=>{
  const result=menuGeometry({top:50,bottom:90,left:300,width:210},{width:320,height:170},280);
  assert.equal(result.up,false);assert.equal(result.maxHeight,67);assert.equal(result.left,102);
  assert.equal(menuGeometry({top:0,bottom:40,left:0,width:500},{width:320,height:170},280).width,304);
});
