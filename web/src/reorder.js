// Pure helpers shared by pointer and keyboard sorting.
export function moveId(ids,id,target){
 const from=ids.indexOf(id),to=ids.indexOf(target);
 if(from<0||to<0||from===to)return ids;
 const result=ids.slice();result.splice(from,1);result.splice(to,0,id);return result;
}
export function orderedRows(rows,ids){
 if(!ids)return rows;
 const map=new Map(rows.map(row=>[row.id,row]));
 if(ids.length!==rows.length||ids.some(id=>!map.has(id)))return rows;
 return ids.map(id=>map.get(id));
}
export const equalOrder=(a,b)=>a.length===b.length&&a.every((id,i)=>id===b[i]);
