import {DatabaseSync} from 'node:sqlite';
import {initial} from './model.js';

export function openStore(path) {
  const db=new DatabaseSync(path);
  db.exec(`PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA busy_timeout=5000;
    CREATE TABLE IF NOT EXISTS shape_state (id INTEGER PRIMARY KEY CHECK(id=1), payload TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS shape_admin (id INTEGER PRIMARY KEY CHECK(id=1), payload TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS shape_audit (id INTEGER PRIMARY KEY, at TEXT NOT NULL, action TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS shape_agent_status (node_id TEXT PRIMARY KEY, applied INTEGER NOT NULL, error TEXT, last_seen INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS shape_history (node_id TEXT NOT NULL, t INTEGER NOT NULL, payload TEXT NOT NULL, PRIMARY KEY(node_id,t));
    CREATE INDEX IF NOT EXISTS shape_history_time ON shape_history(t);
    CREATE TABLE IF NOT EXISTS shape_history_raw (node_id TEXT NOT NULL,t INTEGER NOT NULL,payload TEXT NOT NULL,PRIMARY KEY(node_id,t));
    CREATE INDEX IF NOT EXISTS shape_history_raw_time ON shape_history_raw(t);`);
  db.prepare('INSERT OR IGNORE INTO shape_state(id,payload) VALUES(1,?)').run(JSON.stringify(initial()));
  function transaction(fn){db.exec('BEGIN IMMEDIATE');try{const r=fn();db.exec('COMMIT');return r}catch(e){db.exec('ROLLBACK');throw e}}
  const audit=action=>db.prepare('INSERT INTO shape_audit(at,action) VALUES(?,?)').run(new Date().toISOString(),action);
  return {
    state:()=>JSON.parse(db.prepare('SELECT payload FROM shape_state WHERE id=1').get().payload),
    admin:()=>{const r=db.prepare('SELECT payload FROM shape_admin WHERE id=1').get();return r?JSON.parse(r.payload):null},
    setup:config=>transaction(()=>{db.prepare('INSERT INTO shape_admin(id,payload) VALUES(1,?)').run(JSON.stringify(config));audit('Создание администратора')}),
    updateAdmin:(config,action=null)=>transaction(()=>{const r=db.prepare('UPDATE shape_admin SET payload=? WHERE id=1').run(JSON.stringify(config));if(r.changes!==1)throw Error('administrator missing');if(action)audit(action)}),
    save:(state,action)=>transaction(()=>{db.prepare('UPDATE shape_state SET payload=? WHERE id=1').run(JSON.stringify(state));audit(action)}),
    statuses:()=>db.prepare('SELECT * FROM shape_agent_status').all(),
    status:(id,l)=>db.prepare(`INSERT INTO shape_agent_status(node_id,applied,error,last_seen) VALUES(?,?,?,?) ON CONFLICT(node_id) DO UPDATE SET applied=excluded.applied,error=excluded.error,last_seen=excluded.last_seen`).run(id,l.applied||0,l.error||null,l.last||Date.now()),
    history:(id,since)=>db.prepare('SELECT h.t,h.payload,r.payload AS raw FROM shape_history h LEFT JOIN shape_history_raw r ON h.node_id=r.node_id AND h.t=r.t WHERE h.node_id=? AND h.t>=? ORDER BY h.t').all(id,since).flatMap(r=>{try{return [{t:r.t,...JSON.parse(r.payload),raw:r.raw?JSON.parse(r.raw):[]}]}catch{return []}}),
    saveHistory:(rows,since)=>transaction(()=>{const put=db.prepare('INSERT INTO shape_history(node_id,t,payload) VALUES(?,?,?) ON CONFLICT(node_id,t) DO UPDATE SET payload=excluded.payload');const raw=db.prepare('INSERT INTO shape_history_raw(node_id,t,payload) VALUES(?,?,?) ON CONFLICT(node_id,t) DO UPDATE SET payload=excluded.payload');const rawSince=since+86400000-960000;for(const r of rows){put.run(r.id,r.t,JSON.stringify({sums:r.sums,counts:r.counts}));if(r.t>=rawSince&&r.raw?.length)raw.run(r.id,r.t,JSON.stringify(r.raw));}db.prepare('DELETE FROM shape_history WHERE t<?').run(since);db.prepare('DELETE FROM shape_history_raw WHERE t<?').run(rawSince)}),
    deleteStatus:id=>transaction(()=>{db.prepare('DELETE FROM shape_agent_status WHERE node_id=?').run(id);db.prepare('DELETE FROM shape_history WHERE node_id=?').run(id);db.prepare('DELETE FROM shape_history_raw WHERE node_id=?').run(id)}),
    audit:()=>db.prepare('SELECT at,action FROM shape_audit ORDER BY id DESC LIMIT 200').all(),
    close:()=>db.close()
  };
}
