import {test} from 'node:test';
import assert from 'node:assert/strict';
import {THEME_KEY,normalizeTheme,readTheme,applyTheme} from '../src/theme.js';
test('dark is default regardless of system theme; unknown values fall back',()=>{
 for(const value of [null,undefined,'system','LIGHT','invalid'])assert.equal(normalizeTheme(value),'dark');
 assert.equal(readTheme({getItem:()=>null}),'dark');assert.equal(normalizeTheme('light'),'light');
});
test('theme changes document and persists across reload',()=>{
 const data=new Map(),storage={getItem:k=>data.get(k),setItem:(k,v)=>data.set(k,v)},root={dataset:{}};
 assert.equal(applyTheme('light',root,storage),'light');assert.equal(root.dataset.theme,'light');assert.equal(data.get(THEME_KEY),'light');assert.equal(readTheme(storage),'light');
 applyTheme('dark',root,storage);assert.equal(readTheme(storage),'dark');
});
test('disabled storage does not prevent changing theme',()=>{
 const storage={getItem(){throw Error('blocked')},setItem(){throw Error('blocked')}},root={dataset:{}};
 assert.equal(readTheme(storage),'dark');assert.equal(applyTheme('light',root,storage),'light');assert.equal(root.dataset.theme,'light');
});
