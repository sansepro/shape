import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp,rm,writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {X509Certificate} from 'node:crypto';
import {createServer,connect} from 'node:tls';
import {execFileSync} from 'node:child_process';
import {createAdmin,verifyAdmin,httpsOrigin,grpcDefault,certificateSan} from './setup.js';
import {openStore} from './store.js';
import {initializeCA,serverCredentials} from './pki.js';
import {deployment} from './deployment.js';
import {initial,createNode,recompute} from './model.js';
const origin='https://shape.example.com',code='a'.repeat(64),password='long test password 123';
const request={public_url:origin,grpc_url:'https://grpc.example.com:9443',username:'admin',password,code};
test('setup code, origin, password and URL validation',async()=>{
  await assert.rejects(createAdmin({...request,code:'b'.repeat(64)},origin,code));
  await assert.rejects(createAdmin(request,'https://other.example.com',code));
  await assert.rejects(createAdmin({...request,password:'short'},origin,code));
  assert.throws(()=>httpsOrigin('http://example.com'));assert.throws(()=>httpsOrigin('https://x.example/a'));assert.throws(()=>httpsOrigin('https://user@x.example'));
  assert.equal(grpcDefault(origin),origin);assert.equal(certificateSan('https://[::1]:9443'),'IP:::1');
  const admin=await createAdmin(request,origin,code);assert.equal(admin.grpcUrl,origin);assert.ok(!JSON.stringify(admin).includes(password));assert.ok(await verifyAdmin(admin,'admin',password));assert.ok(!await verifyAdmin(admin,'admin','bad'));assert.ok(!await verifyAdmin(admin,'other',password));
});
test('persistent administrator, one-time setup and atomic state/audit',async()=>{
  const d=await mkdtemp(join(tmpdir(),'shape-store-'));try{const path=join(d,'db.sqlite');let store=openStore(path);assert.equal(store.admin(),null);const admin=await createAdmin(request,origin,code);store.setup(admin);assert.throws(()=>store.setup(admin));const state=store.state();const n=createNode(state,{name:'Node',setting_id:state.settings[0].id});recompute(state);store.save(state,'create');store.status(n.id,{applied:1,last:123});store.close();store=openStore(path);assert.deepEqual(store.admin(),admin);assert.equal(store.state().nodes[0].id,n.id);assert.equal(deployment(store.state().nodes[0],null,origin).token,n.token);assert.equal(store.statuses()[0].applied,1);assert.equal(store.audit().length,2);store.deleteStatus(n.id);assert.equal(store.statuses().length,0);store.close()}finally{await rm(d,{recursive:true,force:true})}
});
test('generated agent compose and Xray rule use actual credentials',()=>{let s=initial();const n=createNode(s,{name:'DE',setting_id:s.settings[0].id});recompute(s);let out=deployment(s.nodes[0],n.token,origin);assert.ok(out.compose.includes(`SHAPE_CONTROLLER_URL: "${origin}"`));assert.ok(out.compose.includes(n.token));assert.ok(out.compose.includes('healthcheck:'));assert.equal(JSON.parse(out.routing_rule).webhook.headers['X-API-Key'],s.webhook_default_token);assert.equal(JSON.parse(out.routing_rule).webhook.url,'@shape:/api/connection');s.settings[0].values.event_backend='http';recompute(s);assert.equal(JSON.parse(deployment(s.nodes[0],n.token,origin).routing_rule).webhook.url,'http://127.0.0.1:9876/api/connection')});
test('private CA and server certificate survive restart, mTLS rejects missing client certificate',async()=>{
 const d=await mkdtemp(join(tmpdir(),'shape-pki-'));try{const pki=await initializeCA(d);const a=await serverCredentials(pki,'https://localhost:9443');const cert=new X509Certificate(a.cert),ca=new X509Certificate(pki.ca);assert.ok(cert.verify(ca.publicKey));assert.equal(cert.checkHost('localhost'),'localhost');assert.equal(cert.checkHost('wrong.example'),undefined);assert.equal(new X509Certificate((await initializeCA(d)).ca).fingerprint256,ca.fingerprint256);
 const k=join(d,'client.key'),r=join(d,'client.csr'),c=join(d,'client.pem'),e=join(d,'client.ext');execFileSync('openssl',['req','-new','-newkey','ec','-pkeyopt','ec_paramgen_curve:P-256','-nodes','-subj','/CN=test','-keyout',k,'-out',r],{stdio:'ignore'});await writeFile(e,'basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=clientAuth\n');execFileSync('openssl',['x509','-req','-in',r,'-CA',pki.CA,'-CAkey',pki.CAKEY,'-set_serial','1','-days','1','-extfile',e,'-out',c],{stdio:'ignore'});
 const {readFile}=await import('node:fs/promises');const server=createServer({...a,ca:pki.ca,requestCert:true,rejectUnauthorized:true},s=>s.end('ok'));await new Promise((ok,no)=>{server.once('error',no);server.listen(0,'127.0.0.1',ok)});const call=credentials=>new Promise((ok,no)=>{const s=connect({host:'127.0.0.1',servername:'localhost',port:server.address().port,ca:pki.ca,...credentials});let text='';s.setTimeout(2000,()=>s.destroy(Error('timeout')));s.on('data',v=>text+=v);s.on('error',no);s.on('end',()=>ok(text))});try{assert.equal(await call({cert:await readFile(c),key:await readFile(k)}),'ok');await assert.rejects(call({}));}finally{await new Promise(ok=>server.close(ok))}
 }finally{await rm(d,{recursive:true,force:true})}
});

test('registration token persists in deployment; consumed and legacy tokens are distinguished',()=>{
 const s=initial();const {token}=createNode(s,{name:'Node',setting_id:s.settings[0].id});recompute(s);const n=s.nodes[0];
 const pending=deployment(n,null,origin);assert.equal(pending.token,token);assert.equal(pending.registration_active,true);assert.ok(pending.compose.includes(`SHAPE_REGISTRATION_TOKEN: "${token}"`));assert.ok(!pending.compose.includes(n.registration_hash));
 n.fingerprint='enrolled';n.registration_hash=null;n.registration_expires=null;
 const active=deployment(n,null,origin);assert.equal(active.token,null);assert.equal(active.registration_status,'used');assert.equal(active.registration_active,false);assert.ok(!active.compose.includes(`SHAPE_REGISTRATION_TOKEN`));assert.ok(active.compose.includes('./shape-data:/data'));
 delete n.registration_token;const legacy=deployment(n,null,origin);assert.equal(legacy.token,null);assert.ok(!legacy.compose.includes('SHAPE_REGISTRATION_TOKEN'));
});

test('deployment includes BPF capability and uses saved individual webhook token',()=>{
 const s=initial();const {id,token}=createNode(s,{name:'Node',setting_id:s.settings[0].id});
 const node=s.nodes.find(n=>n.id===id);recompute(s);
 let out=deployment(node,token,origin);assert.match(out.compose,/cap_drop: \[ALL\]/);assert.match(out.compose,/cap_add: \[NET_ADMIN, BPF\]/);
 node.webhook_token='a'.repeat(32);recompute(s);out=deployment(node,token,origin);
 assert.equal(JSON.parse(out.routing_rule).webhook.headers['X-API-Key'],node.webhook_token);
 node.webhook_token='';recompute(s);assert.equal(JSON.parse(deployment(node,token,origin).routing_rule).webhook.headers['X-API-Key'],s.webhook_default_token);
});
