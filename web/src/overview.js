const numeric=v=>typeof v==='number'&&Number.isFinite(v)&&v>=0;
// Status values come only from the latest summary of connected agents. These
// counters are per agent, not deduplicated across physical hosts or emails.
export function overviewMetrics(nodes){
 const online=nodes.filter(n=>n.online),reported=online.filter(n=>n.status);
 function sum(keys){let total=0,seen=0;for(const {status:s} of reported){for(const key of keys)if(numeric(s[key])){total+=s[key];seen++}}return seen?total:null}
 const cpu=reported.filter(({status:s})=>numeric(s.host_cpu_pct)&&numeric(s.host_cores)&&s.host_cores>0);
 const cores=cpu.reduce((a,{status:s})=>a+s.host_cores,0);
 const ram=reported.filter(({status:s})=>numeric(s.host_ram_used)&&numeric(s.host_ram_total)&&s.host_ram_total>0);
 return {
  offline:nodes.filter(n=>n.enabled&&n.enrolled&&!n.online).length,
  unregistered:nodes.filter(n=>n.enabled&&!n.enrolled).length,
  revoked:nodes.filter(n=>!n.enabled).length,
  synced:online.filter(n=>!n.error&&n.applied_revision===n.desired_revision).length,
  online:online.length,reported:reported.length,
  cpu:cores?cpu.reduce((a,{status:s})=>a+s.host_cpu_pct*s.host_cores,0)/cores:null,cores,cpuCount:cpu.length,
  ramUsed:ram.length?ram.reduce((a,{status:s})=>a+s.host_ram_used,0):null,
  ramTotal:ram.length?ram.reduce((a,{status:s})=>a+s.host_ram_total,0):null,ramCount:ram.length,
  capacity:sum(['max_kbit']),limited:sum(['limited_up','limited_down']),ramp:sum(['ramp_up','ramp_down']),
  received:sum(['received']),rejected:sum(['rejected']),queue:sum(['queue_depth']),dropped:sum(['queue_dropped']),
  errors:sum(['tc_errors','reload_errors','snapshot_errors','stats_errors','repair_errors','state_errors']),
  dry:reported.filter(n=>n.status.dry_run).length
 };
}
