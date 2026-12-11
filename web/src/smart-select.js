let nextId=0;

// Use viewport coordinates so menus work in scrollable tables and transformed modals.
export function menuGeometry(rect,viewport,desiredHeight){
  const gap=5,padding=8;
  const below=Math.max(0,viewport.height-rect.bottom-gap-padding);
  const above=Math.max(0,rect.top-gap-padding);
  const up=below<desiredHeight&&above>below;
  const maxHeight=Math.min(desiredHeight,up?above:below);
  const width=Math.min(Math.max(rect.width,120),Math.max(0,viewport.width-2*padding));
  const left=Math.max(padding,Math.min(rect.left,viewport.width-padding-width));
  return {up,maxHeight,width,left,top:up?rect.top-gap:rect.bottom+gap};
}

export function smartSelect(button,initial){
  let config=initial,menu=null,active=-1;
  const id=`shape-select-${++nextId}`;
  const doc=button.ownerDocument,win=doc.defaultView;
  button.setAttribute('aria-haspopup','listbox');
  button.setAttribute('aria-expanded','false');
  const selected=()=>config.options.findIndex(([value])=>Object.is(value,config.value));
  function highlight(index,scroll=true){
    if(!menu||!config.options.length)return;
    active=Math.max(0,Math.min(index,config.options.length-1));
    Array.from(menu.children).forEach((el,i)=>el.classList.toggle('is-active',i===active));
    const el=menu.children[active];
    button.setAttribute('aria-activedescendant',el.id);
    if(scroll){
      if(el.offsetTop<menu.scrollTop)menu.scrollTop=el.offsetTop;
      else if(el.offsetTop+el.offsetHeight>menu.scrollTop+menu.clientHeight)menu.scrollTop=el.offsetTop+el.offsetHeight-menu.clientHeight;
    }
  }
  function close(){
    if(!menu)return;
    menu.remove();menu=null;active=-1;
    button.setAttribute('aria-expanded','false');
    button.removeAttribute('aria-controls');button.removeAttribute('aria-activedescendant');
    doc.removeEventListener('pointerdown',outside,true);
    doc.removeEventListener('scroll',scrolled,true);
    win.removeEventListener('scroll',scrolled,true);
    win.removeEventListener('resize',close);
    win.visualViewport?.removeEventListener('resize',close);
    win.visualViewport?.removeEventListener('scroll',close);
  }
  function outside(e){if(!button.contains(e.target)&&!menu?.contains(e.target))close()}
  function scrolled(e){if(menu&&(!(e.target instanceof win.Node)||!menu.contains(e.target)))close()}
  function choose(index){
    const option=config.options[index];if(!option)return;
    close();button.focus({preventScroll:true});
    if(!Object.is(option[0],config.value))config.onChange(option[0]);
  }
  function open(preferred){
    if(menu||config.disabled||!config.options.length)return;
    menu=doc.createElement('div');menu.id=id;menu.className='smart-select-menu';
    menu.setAttribute('role','listbox');menu.setAttribute('aria-label',config.label||'Варианты');
    for(const [index,[value,label]] of config.options.entries()){
      const option=doc.createElement('div');option.id=`${id}-${index}`;option.className='smart-select-option';
      option.setAttribute('role','option');option.setAttribute('aria-selected',String(Object.is(value,config.value)));
      const text=doc.createElement('span');text.textContent=label;option.append(text);
      if(Object.is(value,config.value)){const mark=doc.createElement('span');mark.textContent='✓';mark.setAttribute('aria-hidden','true');option.append(mark)}
      option.addEventListener('pointermove',()=>highlight(index,false));
      option.addEventListener('click',()=>choose(index));menu.append(option);
    }
    // Prevent mouse focus from leaving the trigger, while allowing touch and scrolling.
    menu.addEventListener('mousedown',e=>{if(e.target.closest('[role="option"]'))e.preventDefault()});
    doc.body.append(menu);
    const rect=button.getBoundingClientRect();
    const viewport={width:doc.documentElement.clientWidth,height:doc.documentElement.clientHeight};
    const base=menuGeometry(rect,viewport,280);
    menu.style.width=`${base.width}px`;
    const g=menuGeometry(rect,viewport,Math.min(280,menu.scrollHeight+2));
    Object.assign(menu.style,{left:`${g.left}px`,width:`${g.width}px`,maxHeight:`${g.maxHeight}px`,top:`${g.top}px`,transform:g.up?'translateY(-100%)':'none'});
    button.setAttribute('aria-expanded','true');button.setAttribute('aria-controls',id);
    highlight(preferred??Math.max(0,selected()));
    doc.addEventListener('pointerdown',outside,true);
    doc.addEventListener('scroll',scrolled,true);win.addEventListener('scroll',scrolled,true);
    win.addEventListener('resize',close);win.visualViewport?.addEventListener('resize',close);win.visualViewport?.addEventListener('scroll',close);
  }
  function click(){if(menu)close();else{button.focus({preventScroll:true});open()}}
  function keydown(e){
    const key=e.key;
    if(key==='Escape'&&menu){e.preventDefault();e.stopPropagation();close();return}
    if(key==='Tab'){close();return}
    if(['ArrowDown','ArrowUp','Home','End','Enter',' '].includes(key)){
      e.preventDefault();
      if(!menu){open(key==='End'||(key==='ArrowUp'&&selected()<0)?config.options.length-1:key==='Home'?0:undefined);return}
      if(key==='Enter'||key===' '){choose(active);return}
      highlight(key==='Home'?0:key==='End'?config.options.length-1:active+(key==='ArrowDown'?1:-1));return;
    }
    if(key.length===1&&!e.ctrlKey&&!e.metaKey&&!e.altKey){
      const start=menu?active+1:Math.max(0,selected()+1);
      const list=config.options;const match=Array.from({length:list.length},(_,i)=>(i+start)%list.length).find(i=>String(list[i][1]).toLocaleLowerCase().startsWith(key.toLocaleLowerCase()));
      if(match!==undefined){e.preventDefault();if(!menu)open(match);else highlight(match)}
    }
  }
  button.addEventListener('click',click);button.addEventListener('keydown',keydown);button.addEventListener('blur',close);
  return {update(next){
    const changed=!Object.is(next.value,config.value)||next.disabled||next.label!==config.label||next.options.length!==config.options.length||next.options.some(([v,l],i)=>!Object.is(v,config.options[i]?.[0])||l!==config.options[i]?.[1]);
    config=next;if(changed)close();
  },destroy(){close();button.removeEventListener('click',click);button.removeEventListener('keydown',keydown);button.removeEventListener('blur',close)}};
}
