import {moveId,equalOrder} from './reorder.js';

// Hold the row/card itself. Touch scrolling remains native until the hold
// completes; action buttons are excluded. No native HTML drag events.
export function sortable(root,options){
 let opts=options,gesture=null,hold=null,ghost=null,blockClickUntil=0,frame=0,lastPoint=null;
 const items=()=>Array.from(root.querySelectorAll('[data-sort-id]'));
 const getItem=id=>items().find(el=>el.dataset.sortId===id);
 const clearHold=()=>{clearTimeout(hold);hold=null};
 const point=(e)=>({x:e.clientX,y:e.clientY});
 const valid=()=>!opts.disabled&&opts.ids.length>1;
 const eligible=el=>!el.closest('button:not(.cell-title),input,select,textarea,summary,a:not(.card-link),[contenteditable="true"]');
 function makeGhost(el,rect){
   const clone=el.cloneNode(true);clone.removeAttribute('data-sort-id');clone.removeAttribute('data-sort-placeholder');
   let outer=clone;
   if(el.tagName==='TR'){
     outer=document.createElement('table');outer.className='catalog-table';
     outer.style.tableLayout='fixed';outer.style.borderCollapse='collapse';
     const body=document.createElement('tbody');body.append(clone);outer.append(body);
     Array.from(el.cells).forEach((cell,i)=>{clone.cells[i].style.width=`${cell.getBoundingClientRect().width}px`});
   }
   outer.classList.add('sort-ghost');outer.setAttribute('aria-hidden','true');outer.inert=true;
   Object.assign(outer.style,{width:`${rect.width}px`,height:`${rect.height}px`,left:`${rect.left}px`,top:`${rect.top}px`});
   document.body.append(outer);return outer;
 }
 function begin(){
   hold=null;const g=gesture;if(!g||!valid()||!equalOrder(opts.ids,g.base))return cancel();
   const el=getItem(g.id);if(!el)return cancel();const rect=el.getBoundingClientRect();
   g.active=true;g.dx=g.start.x-rect.left;g.dy=g.start.y-rect.top;
   ghost=makeGhost(el,rect);el.setAttribute('data-sort-placeholder','');
   root.classList.add('is-sorting');document.body.classList.add('sorting-active');
   try{root.setPointerCapture(g.pointer)}catch{}
   opts.preview(g.order.slice());lastPoint=g.start;frame=requestAnimationFrame(scroll);
 }
 function scroll(){
   if(!gesture?.active)return;
   if(lastPoint){const y=lastPoint.y,edge=76;let delta=0;if(y<edge)delta=-Math.ceil((edge-y)/5);else if(y>window.innerHeight-edge)delta=Math.ceil((y-window.innerHeight+edge)/5);if(delta){window.scrollBy(0,delta);target(lastPoint)}}
   frame=requestAnimationFrame(scroll);
 }
 function target(p){
   const g=gesture;if(!g?.active)return;
   const box=root.getBoundingClientRect();if(p.x<box.left-12||p.x>box.right+12||p.y<box.top-12||p.y>box.bottom+12)return;
   const hit=document.elementFromPoint(p.x,p.y)?.closest('[data-sort-id]');
   if(!hit||!root.contains(hit)||hit.dataset.sortId===g.id)return;
   const rect=hit.getBoundingClientRect(),to=hit.dataset.sortId;
   // Ignore the outer edges of a target to reduce oscillation when cards vary in size.
   if(p.y<rect.top+Math.min(8,rect.height/4)||p.y>rect.bottom-Math.min(8,rect.height/4))return;
   const next=moveId(g.order,g.id,to);if(next!==g.order){g.order=next;opts.preview(next.slice())}
 }
 function down(e){
   if(!valid()||gesture||e.button!==0||!e.isPrimary)return;
   const el=e.target.closest?.('[data-sort-id]');if(!el||!root.contains(el))return;
   if(!eligible(e.target))return;
   if(!opts.ids.includes(el.dataset.sortId))return;
   gesture={id:el.dataset.sortId,pointer:e.pointerId,touch:e.pointerType==='touch',start:point(e),base:opts.ids.slice(),order:opts.ids.slice(),active:false};
   hold=setTimeout(begin,320);
 }
 function move(e){
   const g=gesture;if(!g||g.pointer!==e.pointerId)return;const p=point(e);
   if(!g.active){if(Math.hypot(p.x-g.start.x,p.y-g.start.y)>9)cancel();return}
   if(e.cancelable)e.preventDefault();lastPoint=p;
   if(ghost){ghost.style.left=`${p.x-g.dx}px`;ghost.style.top=`${p.y-g.dy}px`}
   target(p);
 }
 // Prevent native scrolling only on touch moves after the hold. A swipe
 // before activation cancels the gesture and scrolls the page/table normally.
 function touchMove(e){if(!gesture?.touch)return;if(e.touches.length!==1){cancel();return}if(gesture.active&&e.cancelable)e.preventDefault()}
 function touchStart(e){if(gesture?.touch&&e.touches.length>1)cancel()}
 function finish(commit){
   clearHold();const g=gesture;gesture=null;cancelAnimationFrame(frame);frame=0;lastPoint=null;
   if(!g)return;
   if(g.active){blockClickUntil=performance.now()+400;ghost?.remove();ghost=null;getItem(g.id)?.removeAttribute('data-sort-placeholder');root.classList.remove('is-sorting');document.body.classList.remove('sorting-active');try{if(root.hasPointerCapture(g.pointer))root.releasePointerCapture(g.pointer)}catch{};
     if(commit&&!equalOrder(g.base,g.order))opts.commit(g.base,g.order);else opts.preview(null);
   }
 }
 function cancel(){finish(false)}
 function up(e){if(gesture?.pointer!==e.pointerId)return;const rect=root.getBoundingClientRect();const inside=e.clientX>=rect.left&&e.clientX<=rect.right&&e.clientY>=rect.top&&e.clientY<=rect.bottom&&!document.elementFromPoint(e.clientX,e.clientY)?.closest('.dock,.topbar,.modal-backdrop');finish(inside)}
 function pointerCancel(e){if(gesture?.pointer===e.pointerId)cancel()}
 function click(e){if(performance.now()<blockClickUntil){e.preventDefault();e.stopImmediatePropagation()}}
 function nativeDrag(e){if(e.target.closest?.('[data-sort-id]'))e.preventDefault()}
 function menu(e){if(gesture?.active||(valid()&&e.target.closest?.('[data-sort-id]')&&eligible(e.target)))e.preventDefault()}
 function key(e){
   if(e.key==='Escape'&&gesture){e.preventDefault();cancel();return}
   const focus=e.target.closest?.('.card-link,.cell-title');if(!focus||!e.altKey||!valid()||gesture)return;
   const delta=({ArrowUp:-1,ArrowLeft:-1,ArrowDown:1,ArrowRight:1})[e.key];if(!delta)return;
   const id=focus.closest('[data-sort-id]')?.dataset.sortId,base=opts.ids.slice(),index=base.indexOf(id);
   if(index<0)return;e.preventDefault();const next=moveId(base,id,base[index+delta]);if(next!==base){opts.preview(next);opts.commit(base,next)}
 }
 root.addEventListener('pointerdown',down);root.addEventListener('click',click,true);root.addEventListener('contextmenu',menu);root.addEventListener('dragstart',nativeDrag);root.addEventListener('keydown',key);
 window.addEventListener('touchmove',touchMove,{passive:false});window.addEventListener('touchstart',touchStart,{passive:true});
 window.addEventListener('pointermove',move,{passive:false});window.addEventListener('pointerup',up);window.addEventListener('pointercancel',pointerCancel);window.addEventListener('blur',cancel);
 return {update(value){opts=value;if(gesture&&(!valid()||!equalOrder(opts.ids,gesture.base)))cancel()},destroy(){cancel();root.removeEventListener('pointerdown',down);root.removeEventListener('click',click,true);root.removeEventListener('contextmenu',menu);root.removeEventListener('dragstart',nativeDrag);root.removeEventListener('keydown',key);window.removeEventListener('touchmove',touchMove);window.removeEventListener('touchstart',touchStart);window.removeEventListener('pointermove',move);window.removeEventListener('pointerup',up);window.removeEventListener('pointercancel',pointerCancel);window.removeEventListener('blur',cancel)}};
}
