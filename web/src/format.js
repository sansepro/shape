// Compact display only; never use formatted values for sorting, limits or API requests.
const suffixes=['','к','М','Г','Т','П','Э'];
const exact=new Intl.NumberFormat('ru-RU',{maximumFractionDigits:0});
const decimal=new Intl.NumberFormat('ru-RU',{maximumFractionDigits:1,useGrouping:false});
const valid=value=>typeof value==='number'&&Number.isFinite(value)&&value>=0;
export function exactCount(value,digits=0){
 if(!valid(value))return '—';
 return digits===0?exact.format(value):value.toLocaleString('ru-RU',{maximumFractionDigits:digits});
}
export function compactCount(value,digits=0){
 if(!valid(value))return '—';
 if(value<1000)return exactCount(value,digits);
 let scaled=value,index=0;
 while(scaled>=1000&&index<suffixes.length-1){scaled/=1000;index++;}
 let rounded=Math.round(scaled*10)/10;
 if(rounded>=1000&&index<suffixes.length-1){rounded/=1000;index++;}
 return decimal.format(rounded)+suffixes[index];
}
