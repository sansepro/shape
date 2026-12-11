import test from 'node:test';
import assert from 'node:assert/strict';
import {HISTORY_OPTIONS,HISTORY_PERIODS,historyPeriod,historyRefresh} from '../../shared/history.js';
import {shouldFetchHistory} from '../src/history-requests.js';
test('all nine periods share API resolution and bounded chart point counts',()=>{
 assert.deepEqual(HISTORY_OPTIONS.map(x=>x[0]),[5,15,60,360,1440,4320,10080,20160,43200]);
 for(const [minutes,,step] of HISTORY_PERIODS)assert.ok(Math.ceil(minutes*60000/step)<=720);
 assert.equal(historyPeriod(999999)[0],15);assert.equal(historyRefresh(43200),300000);
});
test('SSE and timer refresh only at selected cadence; new node or period loads immediately',()=>{
 for(const [minutes,,,refresh] of HISTORY_PERIODS){const context={key:'a',lastKey:'a',minutes,lastCheck:1000,now:1000+refresh-1};assert.equal(shouldFetchHistory(context),false);assert.equal(shouldFetchHistory({...context,now:1000+refresh}),true);assert.equal(shouldFetchHistory({...context,key:'b'}),true)}
 assert.equal(shouldFetchHistory({key:'a',lastKey:'a',minutes:43200,lastCheck:1000,now:30999,failed:true}),false);
 assert.equal(shouldFetchHistory({key:'a',lastKey:'a',minutes:43200,lastCheck:1000,now:31000,failed:true}),true);
});
