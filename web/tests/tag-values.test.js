import test from 'node:test';
import assert from 'node:assert/strict';
import {appendTags} from '../src/tag-values.js';
test('adds opaque identifiers without changing case or leading zeroes',()=>{
 assert.deepEqual(appendTags(['000123'],'  User-B  '),['000123','User-B']);
 assert.deepEqual(appendTags(['ABC'],'abc; user name'),['ABC','abc','user name']);
});
test('paste supports CRLF, comma and semicolon; duplicates and blanks are ignored',()=>{
 const old=['user-A'];
 assert.deepEqual(appendTags(old,'user-A\r\nuser-B, ;user-C\nuser-B'),['user-A','user-B','user-C']);
 assert.deepEqual(old,['user-A']);
 assert.deepEqual(appendTags(old,' , ; \n'),old);
});
