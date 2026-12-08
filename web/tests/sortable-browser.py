"""Optional standalone browser test: pip install playwright; install Chromium.
This exercises the actual sortable action without building Svelte or contacting a server.
"""
import os
from playwright.sync_api import sync_playwright
from pathlib import Path
root=str(Path(__file__).resolve().parents[1])
html=Path(root+'/tests/sortable-fixture.html').read_text()
helper=Path(root+'/src/reorder.js').read_text().replace('export ','')
action=Path(root+'/src/sortable.js').read_text().replace("import {moveId,equalOrder} from './reorder.js';",'').replace('export ','')
html=html.replace("import {sortable} from '../src/sortable.js';",helper+'\n'+action)
with sync_playwright() as p:
 browser=p.chromium.launch(executable_path=os.environ.get('CHROMIUM_PATH','/usr/bin/chromium'),headless=True,args=['--no-sandbox'])
 page=browser.new_page(viewport={'width':800,'height':650})
 page.set_content(html);page.wait_for_function('window.ready')
 def center(id):
  b=page.locator(f'[data-sort-id={id}]').bounding_box();return b['x']+b['width']/2,b['y']+b['height']/2
 def order():return page.locator('#list > article').evaluate_all('(xs)=>xs.map(x=>x.dataset.sortId)')
 a=center('a');d=center('d')
 page.mouse.click(*a);assert page.evaluate('clicks')==1 and not page.locator('.sort-ghost').count()
 page.mouse.move(*a);page.mouse.down();page.wait_for_timeout(380);assert page.locator('.sort-ghost').count()==1;assert page.locator('[data-sort-placeholder]').count()==1
 page.mouse.move(*d);page.wait_for_timeout(80);assert order()==['b','c','d','a'],order();page.mouse.up();assert page.evaluate('commits.length')==1;assert page.evaluate('clicks')==1;assert not page.locator('.sort-ghost').count()
 print('mouse: click vs hold, placeholder, reorder, release: OK')
 # cancel outside list
 a=center('a');b=center('b');page.mouse.move(*a);page.mouse.down();page.wait_for_timeout(380);page.mouse.move(*b);page.wait_for_timeout(40);page.mouse.move(700,300);page.mouse.up();assert order()==['b','c','d','a'];assert page.evaluate('commits.length')==1
 print('mouse: cancel outside list: OK')
 page.locator('[data-sort-id=a] .card-link').focus();page.keyboard.press('Alt+ArrowUp');assert order()==['b','c','a','d'];assert page.evaluate('commits.length')==2
 print('keyboard sorting: OK')
 # touch long press and movement on card (CDP emulates real touchscreen)
 touch=browser.new_page(viewport={'width':500,'height':650},has_touch=True,is_mobile=True)
 touch.set_content(html);touch.wait_for_function('window.ready');cdp=touch.context.new_cdp_session(touch)
 b=touch.locator('[data-sort-id=a]').bounding_box();d=touch.locator('[data-sort-id=d]').bounding_box();start={'x':b['x']+b['width']/2,'y':b['y']+b['height']/2};end={'x':d['x']+d['width']/2,'y':d['y']+d['height']/2}
 cdp.send('Input.dispatchTouchEvent',{'type':'touchStart','touchPoints':[start]});touch.wait_for_timeout(380);assert touch.locator('.sort-ghost').count()==1
 cdp.send('Input.dispatchTouchEvent',{'type':'touchMove','touchPoints':[end]});touch.wait_for_timeout(90);cdp.send('Input.dispatchTouchEvent',{'type':'touchEnd','touchPoints':[]});touch.wait_for_timeout(60);assert touch.evaluate('commits.length')==1,touch.evaluate('commits');assert touch.locator('#list > article').evaluate_all('(xs)=>xs.map(x=>x.dataset.sortId)')==['b','c','d','a'];print('touch: hold card, move, release: OK')
 # Table variant exercises the TR clone and reordering in a real TBODY.
 table_html=html.replace('<div class="agent-grid" id="list"></div>','<table style="width:460px"><tbody id="list"></tbody></table>')
 table_html=table_html.replace("const el=document.createElement('article');el.className='agent-card';", "const el=document.createElement('tr');el.style.height='52px';")
 table_html=table_html.replace('`<a class="card-link" href="#${id}"></a><button type="button" class="card-delete">delete</button><span>${id}</span>`','`<td><button class="cell-title">${id}</button></td><td>data</td>`')
 table=browser.new_page(viewport={'width':800,'height':650});table.set_content(table_html);table.wait_for_function('window.ready')
 grip=table.locator('[data-sort-id=a] .cell-title').bounding_box();row=table.locator('[data-sort-id=d]').bounding_box()
 table.mouse.move(grip['x']+grip['width']/2,grip['y']+grip['height']/2);table.mouse.down();table.wait_for_timeout(380);assert table.locator('table.sort-ghost').count()==1
 table.mouse.move(row['x']+row['width']/2,row['y']+row['height']/2);table.wait_for_timeout(80);table.mouse.up();assert table.evaluate('commits.length')==1
 assert table.locator('#list > tr').evaluate_all('(xs)=>xs.map(x=>x.dataset.sortId)')==['b','c','d','a'];print('table row: hold, cloned table, reorder: OK')
 # Fast swipe must keep native scrolling. Use a tall document on touch.
 touch=browser.new_page(viewport={'width':500,'height':650},has_touch=True,is_mobile=True)
 touch.set_content(html.replace('<div class="agent-grid" id="list"></div>','<div class="agent-grid" id="list"></div><div style="height:1600px"></div>').replace('<!doctype html>','<!doctype html><meta name="viewport" content="width=device-width, initial-scale=1">'));touch.wait_for_function('window.ready');cdp=touch.context.new_cdp_session(touch)
 cdp.send('Input.dispatchTouchEvent',{'type':'touchStart','touchPoints':[{'x':120,'y':180}]})
 for y in [150,120,90,60]:
  cdp.send('Input.dispatchTouchEvent',{'type':'touchMove','touchPoints':[{'x':120,'y':y}]});touch.wait_for_timeout(20)
 cdp.send('Input.dispatchTouchEvent',{'type':'touchEnd','touchPoints':[]});touch.wait_for_timeout(400)
 assert touch.evaluate('window.scrollY')>0 and touch.evaluate('commits.length')==0 and not touch.locator('.sort-ghost').count()
 print('touch: normal swipe scrolls without sorting: OK')
 # Holding a delete/action button must never activate drag.
 page.locator('[data-sort-id=a] .card-delete').hover();page.mouse.down();page.wait_for_timeout(400);assert not page.locator('.sort-ghost').count();page.mouse.up()
 print('action button: hold does not drag: OK')
 browser.close()

