import {policyFields,settingGroups} from '../../shared/schema.js';

// Minimum speed is also the HTB reservation in fixed mode, not just a shaping limit.
const timed=['adaptive','congestion','hybrid'];
const shaping=timed;
const modeFields={
  speed_client:['fixed',...timed,'quota'],speed_client_min:['fixed',...timed,'quota'],
  shape:timed,threshold:timed,average_window:timed,decay:timed,
  ramp:shaping,recovery:shaping,idle_pct:shaping,recovery_ramp:shaping,
  congestion_threshold:['congestion','hybrid'],quota_mb:['quota'],quota_window:['quota'],quota_penalty:['quota']
};
const groups=[
  ['Канал и скорости',['max_limit','interface']],
  ['Политика по умолчанию',['mode','speed_client','speed_client_min']],
  ['Условия снижения',['threshold','congestion_threshold','shape','average_window','decay']],
  ['Квота',['quota_mb','quota_window','quota_penalty']],
  ['Снижение и восстановление',['ramp','idle_pct','recovery','recovery_ramp']],
  ['События и локальный API',['event_backend','unix_socket','webhook_port','max_http']],
  ['Сетевые backend',['socket_backend','network_backend','classifier_backend','stats_backend']],
  ['Производительность',['max_flows','sample_interval','batch_ms','socket_lookup_threshold','workers','queue_size','reconcile_interval']],
  ['Состояние и метрики',['persist_state','metrics','state_ttl']]
];
const fields=new Map(settingGroups.flatMap(g=>g.fields).map(f=>[f.key,f]));
export const settingHeaderField=fields.get('dry_run');
export function visibleSettingGroups(values){
  return groups.map(([name,keys])=>({name,fields:keys.filter(key=>{
    if(key==='unix_socket')return values.event_backend==='unix';
    return !modeFields[key]||modeFields[key].includes(values.mode);
  }).map(key=>fields.get(key))})).filter(g=>g.fields.length);
}
// Do not filter profiles by mode: a profile may inherit different modes on different agents.
export const availableProfileFields=values=>policyFields.filter(f=>!Object.hasOwn(values,f.key));
export const selectedProfileFields=values=>policyFields.filter(f=>Object.hasOwn(values,f.key));
export function addProfileField(values,key){
  const field=availableProfileFields(values).find(f=>f.key===key);
  return field?{...values,[key]:field.value}:values;
}
export function removeProfileField(values,key){
  const next={...values};delete next[key];return next;
}

export function quotaWarnings(values){
  if(values.mode!=='quota')return [];
  const messages=[];
  const {speed_client:peak,speed_client_min:min,quota_mb:quota,quota_window:window,quota_penalty:penalty,sample_interval:sample}=values;
  if([peak,min].every(Number.isFinite)&&min>=peak)return ['Минимум не ниже максимума: динамическое ограничение отключено.'];
  if([peak,quota,window].every(v=>Number.isFinite(v)&&v>0)&&peak*window/8<=quota)messages.push('При заданном максимуме квота может не исчерпываться за окно. Учитывайте реальную скорость и накладные расходы.');
  if([window,penalty,sample].every(v=>Number.isFinite(v)&&v>0)){
    const effective=Math.min(sample,Math.max(500,Math.min(window*100,penalty*200)));
    if(effective<sample)messages.push(`Agent автоматически уменьшит интервал замера до ${Math.round(effective)} мс для точности квоты.`);
    if(window*1000/effective<10)messages.push('Короткое окно квоты: менее 10 замеров за окно, границы учитываются приблизительно.');
  }
  return messages;
}
