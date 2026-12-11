import {historyRefresh} from '../../shared/history.js';
// SSE and polling may both trigger history updates. The selected period owns
// its refresh cadence; a new node or period always loads immediately.
export function shouldFetchHistory({key,lastKey,minutes,now,lastCheck,failed=false}){
  if(key!==lastKey)return true;
  if(now<lastCheck)return true;
  return now-lastCheck>=(failed?Math.max(5000,Math.min(30000,historyRefresh(minutes))):historyRefresh(minutes));
}
