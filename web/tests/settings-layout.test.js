import {test} from 'node:test';
import assert from 'node:assert/strict';
import {defaults,settingFields,policyFields} from '../../shared/schema.js';
import {settingHeaderField,visibleSettingGroups,availableProfileFields,selectedProfileFields,addProfileField,removeProfileField,quotaWarnings} from '../src/settings-layout.js';

const policyKeys=values=>visibleSettingGroups(values).flatMap(g=>g.fields).map(f=>f.key).filter(k=>policyFields.some(f=>f.key===k));
const common=['mode','speed_client','speed_client_min'];
const timed=['shape','threshold','average_window','decay'];
const recovery=['ramp','recovery','idle_pct','recovery_ramp'];
for(const [mode,expected] of Object.entries({fixed:common,adaptive:[...common,...timed,...recovery],congestion:[...common,...timed,...recovery,'congestion_threshold'],hybrid:[...common,...timed,...recovery,'congestion_threshold'],quota:[...common,'quota_mb','quota_window','quota_penalty'],fair_use:['mode']})){
  test(`settings show exactly the policy fields for ${mode}`,()=>{
    const values={...defaults,mode,quota_mb:4321};const before={...values};
    const groups=visibleSettingGroups(values);
    assert.deepEqual(policyKeys(values).sort(),expected.sort());
    assert.ok(groups.every(g=>g.fields.length));assert.deepEqual(values,before);
    assert.equal(new Set(groups.flatMap(g=>g.fields.map(f=>f.key))).size,groups.flatMap(g=>g.fields).length);
  });
}
test('all schema fields remain reachable; only unix socket follows the event transport',()=>{
  const all=new Set([settingHeaderField.key]);for(const [mode] of policyFields[0].options){for(const transport of ['unix','http']){
    const keys=visibleSettingGroups({...defaults,mode,event_backend:transport}).flatMap(g=>g.fields.map(f=>f.key));keys.forEach(k=>all.add(k));
    assert.equal(keys.includes('unix_socket'),transport==='unix');assert.ok(!keys.includes(settingHeaderField.key));assert.ok(keys.includes('webhook_port'));assert.ok(keys.includes('state_ttl'));
  }}assert.deepEqual([...all].sort(),settingFields.map(f=>f.key).sort());
});
test('profile parameters are sparse, unique, removable and keep existing values',()=>{
  const original={mode:'fixed',speed_client:42};
  assert.ok(availableProfileFields(original).some(f=>f.key==='quota_mb'));
  assert.deepEqual(selectedProfileFields(original).map(f=>f.key),['mode','speed_client']);
  let values=addProfileField(original,'quota_mb');assert.equal(values.quota_mb,defaults.quota_mb);assert.equal(values.speed_client,42);
  assert.equal(addProfileField(values,'quota_mb'),values);assert.equal(addProfileField(values,'unknown'),values);
  assert.ok(!availableProfileFields(values).some(f=>f.key==='quota_mb'));
  values=removeProfileField(values,'quota_mb');assert.deepEqual(values,original);
  assert.ok(availableProfileFields(values).some(f=>f.key==='quota_mb'));
  for(const field of policyFields)values=addProfileField(values,field.key);
  assert.equal(availableProfileFields(values).length,0);assert.equal(selectedProfileFields(values).length,policyFields.length);
  assert.equal(original.speed_client,42);
});

test('settings header contains dry run; channel and state fields are ordered for the two-column layout',()=>{
  assert.equal(settingHeaderField.key,'dry_run');assert.equal(settingHeaderField.type,'boolean');
  const groups=visibleSettingGroups(defaults);
  const keys=name=>groups.find(g=>g.name===name).fields.map(f=>f.key);
  assert.deepEqual(keys('Канал и скорости'),['max_limit','interface']);
  assert.deepEqual(keys('Состояние и метрики'),['persist_state','metrics','state_ttl']);
});

 test('quota warnings never guess inherited settings and never block saving',()=>{
 assert.deepEqual(quotaWarnings({mode:'quota',quota_mb:1000}),[]);
 assert.deepEqual(quotaWarnings({...defaults,mode:'fixed'}),[]);
 assert.ok(quotaWarnings({...defaults,mode:'quota'}).some(t=>t.includes('не исчерпываться')));
 assert.ok(quotaWarnings({...defaults,mode:'quota',quota_window:1,quota_penalty:1}).some(t=>t.includes('менее 10')));
 assert.ok(quotaWarnings({...defaults,mode:'quota',quota_window:1}).some(t=>t.includes('500 мс')));
});
