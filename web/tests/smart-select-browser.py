"""Standalone Chromium check for the shared select action (no npm build required)."""
import os
from pathlib import Path
from playwright.sync_api import sync_playwright
root=Path(__file__).resolve().parents[1]
code=(root/'src/smart-select.js').read_text().replace('export ','')
css=(root/'src/style.css').read_text()
html='''<!doctype html><meta name="viewport" content="width=device-width, initial-scale=1"><style>'''+css+'''</style>
<style>body{min-height:1800px}.fixture{position:fixed;top:50px;left:40px;width:240px;height:110px;overflow:auto;transform:translateZ(0);border:1px solid red}.fixture>div{height:400px}.bottom{position:fixed;bottom:15px;left:40px;width:240px}.outside{position:fixed;top:200px;left:400px}</style>
<div class="fixture"><div><button id="top" class="smart-select" role="combobox">Top</button></div></div><div class="bottom"><button id="bottom" class="smart-select" role="combobox">Bottom</button></div><button class="outside">Outside</button>
<script>'''+code+'''
window.picks=[];const config={options:Array.from({length:20},(_,i)=>[i,'Option '+i]),value:2,label:'Test',onChange:v=>picks.push(v)};
window.a=smartSelect(document.querySelector('#top'),config);window.b=smartSelect(document.querySelector('#bottom'),config);
</script>'''
with sync_playwright() as p:
 browser=p.chromium.launch(executable_path=os.environ.get('CHROMIUM_PATH','/usr/bin/chromium'),headless=True,args=['--no-sandbox'])
 page=browser.new_page(viewport={'width':800,'height':650});errors=[];page.on('pageerror',lambda e:errors.append(str(e)));page.set_content(html)
 top=page.locator('#top');bottom=page.locator('#bottom');menu=page.locator('.smart-select-menu')
 top.click();assert menu.count()==1;assert menu.bounding_box()['y']>=top.bounding_box()['y']+top.bounding_box()['height'];assert menu.bounding_box()['height']>110
 menu.evaluate('(el)=>el.scrollTop=150');page.wait_for_timeout(100);assert menu.count()==1
 page.locator('.fixture').evaluate('(el)=>el.scrollTop=10');page.wait_for_timeout(100);assert menu.count()==0
 bottom.click();assert menu.count()==1;assert menu.bounding_box()['y']+menu.bounding_box()['height']<bottom.bounding_box()['y'];page.keyboard.press('Escape');assert menu.count()==0
 top.click();page.keyboard.press('ArrowDown');page.keyboard.press('Enter');assert page.evaluate('picks')==[3];assert menu.count()==0
 top.click();page.locator('[role=option]').nth(5).click();assert page.evaluate('picks')==[3,5];assert menu.count()==0
 top.click();page.locator('.outside').click();assert menu.count()==0
 top.click();page.evaluate('window.scrollTo(0,200)');page.wait_for_timeout(100);assert menu.count()==0
 top.click();page.set_viewport_size({'width':700,'height':550});page.wait_for_timeout(100);assert menu.count()==0
 top.click();page.evaluate('a.destroy()');assert menu.count()==0
 assert not errors,errors
 print('Select: direction, overflow, internal/external scroll, keyboard, click, resize and cleanup: OK')
 touch=browser.new_page(viewport={'width':400,'height':650},has_touch=True,is_mobile=True);touch.set_content(html);touch.locator('#bottom').tap();assert touch.locator('.smart-select-menu').count()==1;touch.locator('[role=option]').nth(3).tap();assert touch.evaluate('picks')==[3];assert touch.locator('.smart-select-menu').count()==0
 print('Select: touchscreen selection: OK')
 browser.close()
