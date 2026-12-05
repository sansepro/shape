import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createAdmin,verifyAdmin} from './setup.js';
import {openStore} from './store.js';
import {base32,totp,matchTotp,newFactor,activateFactor,verifyFactor,changeUsername,changePassword,userView} from './security.js';
const origin='https://shape.example.com',code='a'.repeat(64),password='long test password 123';
const makeAdmin=()=>createAdmin({username:'admin',password,code,public_url:origin},origin,code);
const secret=base32(Buffer.from('12345678901234567890'));
test('TOTP RFC 6238 SHA1 vectors (6-digit truncation), time window and replay',()=>{
 assert.equal(secret,'GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ');
 for(const [seconds,expected] of [[59,'287082'],[1111111109,'081804'],[1111111111,'050471'],[1234567890,'005924'],[2000000000,'279037'],[20000000000,'353130']])assert.equal(totp(secret,Math.floor(seconds/30)),expected);
 const now=1234567890000,step=Math.floor(now/30000);assert.equal(matchTotp(secret,totp(secret,step),-1,now),step);assert.equal(matchTotp(secret,totp(secret,step-1),-1,now),step-1);assert.equal(matchTotp(secret,totp(secret,step+1),-1,now),step+1);assert.equal(matchTotp(secret,totp(secret,step-2),-1,now),null);assert.equal(matchTotp(secret,totp(secret,step),step,now),null);assert.equal(matchTotp(secret,'bad',-1,now),null);
});
test('factor activation, invalid login code, one-use recovery and safe user view',async()=>{
 const admin=await makeAdmin(),now=1234567890000,step=Math.floor(now/30000),pending=newFactor(admin.username);assert.match(pending.secret,/^[A-Z2-7]{32}$/);assert.ok(pending.uri.startsWith('otpauth://totp/'));assert.throws(()=>activateFactor(pending.secret,'bad',now));const {factor,recovery}=activateFactor(pending.secret,totp(pending.secret,step),now);assert.equal(recovery.length,10);assert.equal(new Set(recovery).size,10);assert.ok(!JSON.stringify(factor).includes(recovery[0]));const active={...admin,totp:factor};assert.throws(()=>verifyFactor(active,'',now));assert.throws(()=>verifyFactor(active,totp(pending.secret,step),now));const next=verifyFactor(active,totp(pending.secret,step+1),now+30000);assert.equal(next.totp.last_step,step+1);const used=verifyFactor(next,recovery[0],now);assert.equal(used.totp.recovery.length,9);assert.throws(()=>verifyFactor(used,recovery[0],now));assert.deepEqual(userView(used),{username:'admin',totp_enabled:true,recovery_remaining:9});
});
test('username, password and 2FA state survive SQLite restart without changing endpoint settings',async()=>{
 const d=await mkdtemp(join(tmpdir(),'shape-user-'));try{let db=openStore(join(d,'db'));const a=await makeAdmin();db.setup(a);const renamed=changeUsername(a,'new-admin');assert.throws(()=>changeUsername(a,'bad login'));await assert.rejects(changePassword(a,'short'));const changed=await changePassword(renamed,'another secure password 123');assert.notEqual(changed.salt,a.salt);assert.ok(!await verifyAdmin(changed,'admin',password));assert.ok(await verifyAdmin(changed,'new-admin','another secure password 123'));const now=1234567890000;const {factor,recovery}=activateFactor(secret,totp(secret,Math.floor(now/30000)),now);db.updateAdmin({...changed,totp:factor},'Включение 2FA');db.close();db=openStore(join(d,'db'));const next=db.admin();assert.equal(next.publicUrl,origin);assert.equal(next.grpcUrl,origin);assert.throws(()=>verifyFactor(next,totp(secret,Math.floor(now/30000)),now));db.updateAdmin(verifyFactor(next,recovery[0],now));db.close();db=openStore(join(d,'db'));assert.throws(()=>verifyFactor(db.admin(),recovery[0],now));assert.equal(db.audit().length,2);const disabled={...db.admin()};delete disabled.totp;db.updateAdmin(disabled,'Отключение 2FA');assert.equal(userView(db.admin()).totp_enabled,false);db.close()}finally{await rm(d,{recursive:true,force:true})}
});
