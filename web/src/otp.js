export const digitsOnly=value=>String(value).replace(/[^0-9]/g,'');
export const completeCode=slots=>slots.length===6&&slots.every(d=>/^\d$/.test(d))?slots.join(''):'';
export function fillSlots(slots,text,index){
 const clean=digitsOnly(text),start=clean.length>=6?0:index,next=[...slots];
 for(let i=0;i<clean.length&&i+start<6;i++)next[i+start]=clean[i];
 return {slots:next,focus:Math.min(start+clean.length,5)};
}
