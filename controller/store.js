import {DatabaseSync} from 'node:sqlite';
import {initial,migrate,recompute} from './model.js';
import {MINUTE_MS,DAY_MS} from '../shared/history.js';
import {historyCutoffs,floorBucket,newAggregate,mergeAggregate,validAggregate} from './history.js';

export function openStore(path) {
  const db=new DatabaseSync(path);
  db.exec(`PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA busy_timeout=5000;
    CREATE TABLE IF NOT EXISTS shape_state (id INTEGER PRIMARY KEY CHECK(id=1), payload TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS shape_state_migrations (id INTEGER PRIMARY KEY, at TEXT NOT NULL, payload TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS shape_admin (id INTEGER PRIMARY KEY CHECK(id=1), payload TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS shape_audit (id INTEGER PRIMARY KEY, at TEXT NOT NULL, action TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS shape_agent_status (node_id TEXT PRIMARY KEY, applied INTEGER NOT NULL, error TEXT, last_seen INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS shape_history (node_id TEXT NOT NULL, t INTEGER NOT NULL, payload TEXT NOT NULL, PRIMARY KEY(node_id,t));
    CREATE INDEX IF NOT EXISTS shape_history_time ON shape_history(t);
    CREATE TABLE IF NOT EXISTS shape_history_raw (node_id TEXT NOT NULL,t INTEGER NOT NULL,payload TEXT NOT NULL,PRIMARY KEY(node_id,t));
    CREATE INDEX IF NOT EXISTS shape_history_raw_time ON shape_history_raw(t);
    CREATE TABLE IF NOT EXISTS shape_history_5m (node_id TEXT NOT NULL,t INTEGER NOT NULL,payload TEXT NOT NULL,PRIMARY KEY(node_id,t));
    CREATE INDEX IF NOT EXISTS shape_history_5m_time ON shape_history_5m(t);
    CREATE TABLE IF NOT EXISTS shape_history_15m (node_id TEXT NOT NULL,t INTEGER NOT NULL,payload TEXT NOT NULL,PRIMARY KEY(node_id,t));
    CREATE INDEX IF NOT EXISTS shape_history_15m_time ON shape_history_15m(t);`);
  db.prepare('INSERT OR IGNORE INTO shape_state(id,payload) VALUES(1,?)').run(JSON.stringify(initial()));
  function transaction(fn){db.exec('BEGIN IMMEDIATE');try{const r=fn();db.exec('COMMIT');return r}catch(e){db.exec('ROLLBACK');throw e}}
  const audit=action=>db.prepare('INSERT INTO shape_audit(at,action) VALUES(?,?)').run(new Date().toISOString(),action);
  const tiers=[['shape_history',MINUTE_MS],['shape_history_5m',5*MINUTE_MS],['shape_history_15m',15*MINUTE_MS]];
  const put=table=>db.prepare(`INSERT INTO ${table}(node_id,t,payload) VALUES(?,?,?) ON CONFLICT(node_id,t) DO UPDATE SET payload=excluded.payload`);
  const readPayload=payload=>{try{return JSON.parse(payload)}catch{return null}};
  const encode=r=>JSON.stringify({sums:r.sums,counts:r.counts,mins:r.mins,maxs:r.maxs});
  // Move only complete UTC-aligned buckets. Source deletion and destination
  // writes share the same transaction, so restart/retry cannot count them twice.
  function compact(source,target,step,cutoff,oldest){
    const write=put(target),existing=db.prepare(`SELECT payload FROM ${target} WHERE node_id=? AND t=?`);
    let id=null,bin=null;
    function finish(){if(bin){const old=readPayload(existing.get(id,bin.t)?.payload);if(validAggregate(old))mergeAggregate(bin,old);write.run(id,bin.t,encode(bin))}}
    for(const row of db.prepare(`SELECT node_id,t,payload FROM ${source} WHERE t>=? AND t<? ORDER BY node_id,t`).iterate(oldest,cutoff)){
      const value=readPayload(row.payload);if(!validAggregate(value))continue;
      const t=floorBucket(row.t,step);
      if(!bin||id!==row.node_id||bin.t!==t){finish();id=row.node_id;bin=newAggregate(t)}
      mergeAggregate(bin,value);
    }
    finish();db.prepare(`DELETE FROM ${source} WHERE t<?`).run(cutoff);
  }
  function saveHistory(rows,since){return transaction(()=>{
    const now=since+DAY_MS,cut=historyCutoffs(now),minute=put('shape_history'),raw=put('shape_history_raw');
    const fiveExists=db.prepare('SELECT 1 FROM shape_history_5m WHERE node_id=? AND t=?'),fifteenExists=db.prepare('SELECT 1 FROM shape_history_15m WHERE node_id=? AND t=?');
    for(const r of rows){
      if(!validAggregate(r)||!Number.isSafeInteger(r.t)||r.t<0||r.t%MINUTE_MS||r.t<cut.fifteen)continue;
      // A repeated snapshot for an already archived bucket must not recreate it.
      if(r.t<cut.minute&&(fiveExists.get(r.id,floorBucket(r.t,5*MINUTE_MS))||fifteenExists.get(r.id,floorBucket(r.t,15*MINUTE_MS))))continue;
      minute.run(r.id,r.t,encode(r));if(r.t>=cut.raw&&r.raw?.length)raw.run(r.id,r.t,JSON.stringify(r.raw));
    }
    compact('shape_history','shape_history_5m',5*MINUTE_MS,cut.minute,cut.fifteen);
    compact('shape_history_5m','shape_history_15m',15*MINUTE_MS,cut.five,cut.fifteen);
    db.prepare('DELETE FROM shape_history_15m WHERE t<?').run(cut.fifteen);
    db.prepare('DELETE FROM shape_history_raw WHERE t<?').run(cut.raw);
  })}
  function archivedHistory(id,start,end){
    const records=[];
    for(const [table,interval] of tiers){
      for(const row of db.prepare(`SELECT t,payload FROM ${table} WHERE node_id=? AND t>=? AND t<=? ORDER BY t`).iterate(id,floorBucket(start,interval),end)){
        const value=readPayload(row.payload);if(validAggregate(value))records.push({...value,t:row.t,interval});
      }
    }
    return records;
  }
  return {
    loadState:()=>transaction(()=>{
      const {payload}=db.prepare('SELECT payload FROM shape_state WHERE id=1').get();
      const state=JSON.parse(payload);
      if(state.schema!==1)throw new Error('unsupported database schema');
      const removed=new Set();
      const migrated=migrate(state,removed);
      // Compare against the original desired payload so agents get a new
      // revision when fields disappear. Persist before exposing the revision.
      recompute(state);
      const next=JSON.stringify(state);
      if(next!==JSON.stringify(JSON.parse(payload))){
        db.prepare('INSERT INTO shape_state_migrations(at,payload) VALUES(?,?)').run(new Date().toISOString(),payload);
        db.prepare('UPDATE shape_state SET payload=? WHERE id=1').run(next);
        audit(migrated?'Восстановление и миграция настроек':'Обновление конфигурации при запуске');
      }
      return {state,removed:[...removed].sort()};
    }),
    state:()=>JSON.parse(db.prepare('SELECT payload FROM shape_state WHERE id=1').get().payload),
    admin:()=>{const r=db.prepare('SELECT payload FROM shape_admin WHERE id=1').get();return r?JSON.parse(r.payload):null},
    setup:config=>transaction(()=>{db.prepare('INSERT INTO shape_admin(id,payload) VALUES(1,?)').run(JSON.stringify(config));audit('Создание администратора')}),
    updateAdmin:(config,action=null)=>transaction(()=>{const r=db.prepare('UPDATE shape_admin SET payload=? WHERE id=1').run(JSON.stringify(config));if(r.changes!==1)throw Error('administrator missing');if(action)audit(action)}),
    save:(state,action)=>transaction(()=>{db.prepare('UPDATE shape_state SET payload=? WHERE id=1').run(JSON.stringify(state));audit(action)}),
    statuses:()=>db.prepare('SELECT * FROM shape_agent_status').all(),
    status:(id,l)=>db.prepare(`INSERT INTO shape_agent_status(node_id,applied,error,last_seen) VALUES(?,?,?,?) ON CONFLICT(node_id) DO UPDATE SET applied=excluded.applied,error=excluded.error,last_seen=excluded.last_seen`).run(id,l.applied||0,l.error||null,l.last||Date.now()),
    history:(id,since)=>db.prepare('SELECT h.t,h.payload,r.payload AS raw FROM shape_history h LEFT JOIN shape_history_raw r ON h.node_id=r.node_id AND h.t=r.t WHERE h.node_id=? AND h.t>=? ORDER BY h.t').all(id,since).flatMap(r=>{try{return [{t:r.t,...JSON.parse(r.payload),raw:r.raw?JSON.parse(r.raw):[]}]}catch{return []}}),
    saveHistory,archivedHistory,
    deleteStatus:id=>transaction(()=>{db.prepare('DELETE FROM shape_agent_status WHERE node_id=?').run(id);for(const [table] of tiers)db.prepare(`DELETE FROM ${table} WHERE node_id=?`).run(id);db.prepare('DELETE FROM shape_history_raw WHERE node_id=?').run(id)}),
    audit:()=>db.prepare('SELECT at,action FROM shape_audit ORDER BY id DESC LIMIT 200').all(),
    close:()=>db.close()
  };
}
