// Only included by --features workbench-check in a verified synthetic folder.
(() => {
  const pause=ms=>new Promise(r=>setTimeout(r,ms));
  const result={checks:[],errors:[]};
  const end=()=>window.ipc.postMessage(JSON.stringify({id:4294967290,op:'finish',data:result}));
  window.addEventListener('error',e=>result.errors.push(e.message+' ('+e.lineno+')'));
  window.addEventListener('unhandledrejection',e=>result.errors.push(String(e.reason)));
  document.addEventListener('DOMContentLoaded',async()=>{
    setTimeout(()=>{result.errors.push('test timed out');end()},60000);
    try{
      const wait=async(test,label)=>{
        for(let i=0;i<415;i++){if(test()){result.checks.push(label);return}await pause(55)}
        throw new Error(label);
      };
      const shot=async label=>{
        if($('#crumbs')&&!disk.hidden)actions.hidePath();
        await pause(370);
        if($('main').scrollWidth>$('main').clientWidth||$('#body').scrollWidth>$('#body').clientWidth+2)result.errors.push('overflow '+label);
        await request('capture',label);
      };
      await wait(()=>live.data,'native sample');
      await wait(()=>live.data?.cpu!=null,'second CPU sample');
      result.count=live.data.count;
      result.viewport=[innerWidth,innerHeight,devicePixelRatio];
      // Never save a screenshot of local process data.
      await request('title','paused');
      clearTimeout(live.timer);
      const rows=[];
      const names=[['Orca','ai',8,2840],['Code','editor',9,1459],['chrome','web',10,1172],['Codex','ai',3,820],['node','node',4,635],['rustc','rust',2,335],['python','python',1,142],['cargo','rust',1,87],['claude','ai',1,63],['git','tools',1,6]];
      for(const [name,group,count,mib] of names) for(let i=0;i<count;i++)rows.push({name:name+'.exe',group,bytes:Math.round(mib*1048576/count),pid:1000+rows.length,delta:[2,-1,0,1,4,-3,0][rows.length%7]*524288,cpu:((mib%17)+.4)/count});
      const first=new Map();
      for(const r of rows){
        r.started=1000000+r.pid;
        r.parent=first.get(r.group);
        if(!r.parent)first.set(r.group,r.pid);
      }
      live.grouped='app';liveToolbar();
      live.paths.clear();
      const actual=rows.map(r=>r.bytes);
      for(let sec=0;sec<=60;sec+=2){
        rows.forEach((r,i)=>r.bytes=Math.round(actual[i]*(1+Math.sin(sec*(1+i%3)*.15+i)*.036+(sec-60)*(i%5===0?.003:.0004))));
        trackWaves({rows},sec*1000);
      }
      rows.forEach((r,i)=>r.bytes=actual[i]);
      live.data={rows,cores:16,count:rows.length,total:32*1073741824,sum:rows.reduce((s,r)=>s+r.bytes,0),used:19.85*1073741824,cpu:32.4};
      live.samples=Array.from({length:25},(_,i)=>({cpu:18+(i*7%8)+(i%5===2?15:0),used:16+i*.13+Math.sin(i*1.3)*.58+Math.cos(i/2),sum:3+i*.12+Math.cos(i/2)+Math.sin(i*2)*.8}));
      liveSummary(live.data);liveRows();
      setTheme('dark');await shot('overview');
      setTheme('light');await shot('light');
      live.grouped='tree';liveRows();
      await wait(()=>document.querySelectorAll('.proc.line').length<names.length,'parent process tree');
      live.grouped='app';liveRows();
      actions.expand('orca');
      await wait(()=>$('.proc.sub'),'group expansion');
      $('#live-search').value='Codex';$('#live-search').dispatchEvent(new Event('input'));
      await wait(()=>$$('.proc.line').length===1,'search');
      actions.resetLive();
      if(boot.suite==='perf'){
        const stamps=[],area=$('#body'),distance=area.scrollHeight-area.clientHeight;
        const measure=new Promise(resolve=>{
          function frame(t){
            stamps.push(t);
            area.scrollTop=distance*(1-Math.cos(stamps.length/12))/2;
            if(stamps.length>=122)resolve();else requestAnimationFrame(frame);
          }
          requestAnimationFrame(frame);
        });
        await Promise.race([measure,pause(9000)]);
        const gaps=stamps.slice(2).map((t,i)=>t-stamps[i+1]).sort((a,b)=>a-b);
        if(gaps.length!==120||distance<1)throw new Error(`frames ${gaps.length}/120, scroll ${distance}`);
        result.frames={
          count:gaps.length,scroll:distance,medianMs:gaps[60],p95Ms:gaps[113],
          over25Ms:gaps.filter(n=>n>25).length,rate:120000/(stamps.at(-1)-stamps[1])
        };
        result.checks.push('120 animation frame intervals on scrolling list');
        area.scrollTop=0;
      }
      if(boot.suite==='history'){
        openPage('vault');
        await wait(()=>$('.steps'),'vault guide');
        await shot('vault');
        actions.launch();
        const form=$('#launch-form');
        const probe='"'+boot.cwd+'\\sample probe.exe"';
        form.elements.command.value=probe+' --file "中文 样本.bin" 2097152 --work-file work.bin 1048576 --resource-case growth --sleep-ms 2800';
        form.elements.label.value='依赖安装 · 模拟构建';
        form.elements.watch.value='10';
        form.requestSubmit();
        await wait(()=>ui.page==='history'&&historyPage.run,'launch command');
        const id=historyPage.run;
        await wait(()=>historyPage.details?.resources?.trace?.points.length>0,'live task trace');
        await wait(()=>!ui.running.has(id)&&historyPage.details?.resources?.trace?.provisional===false,'stored trace');
        await wait(()=>$('#plot .series'),'two series');
        if(historyPage.details.row.exit_code!==0)throw new Error('exit code');
        if(!$('.exit'))throw new Error('no exit mark');
        const mark=$('#plot').getBoundingClientRect();
        $('#plot').dispatchEvent(new PointerEvent('pointermove',{clientX:mark.left+120}));
        await wait(()=>$$('.cross').length===2&&$$('.cross').every(n=>n.getAttribute('x1')===$('.cross').getAttribute('x1')),'shared cursor');
        setTheme('dark');await shot('history');
        actions.billMemory('working');
        await wait(()=>$('#plot .label')?.textContent.includes('工作集')&&$('#plot .series polyline'),'working set series');
        actions.billMemory('private');
        if($$('#pids [data-do=member]').length>1){
          $$('#pids [data-do=member]')[1].click();
          await wait(()=>historyPage.member!=null,'select process');
          await shot('process');
        }
        setTheme('light');await shot('bill');
        actions.measure();
        await wait(()=>$('#current .rank'),'live allocation ranking');
        await shot('ranking');
        await actions.verify();
        const verify=await request('verify',{run:id});
        if(!verify.comparable||verify.after_bytes!==18*1048576||verify.decrease_bytes!==verify.before_bytes-verify.after_bytes)throw new Error('unexpected original baseline');
        result.comparison=[verify.before_bytes,verify.after_bytes,verify.decrease_bytes];
        const expected=verify.decrease_bytes<0?'增加 '+size(-verify.decrease_bytes):'无变化';
        await wait(()=>$('#check-result')?.textContent.includes(expected),'first report versus current directory');
        actions.billFilter('abnormal');
        if(!$('.receipt'))throw new Error('anomaly filter');
        actions.taskPath('temp');
        await wait(()=>ui.page==='disk'&&disk.view&&disk.view.logical>=12*1048576,'confirmed task directory');
        if(!disk.view.rows.every(r=>r.block))throw new Error('task data selectable');
        if(!disk.hidden)actions.hidePath();
        actions.chooseDisk();
        await wait(()=>$('.dropzone'),'disk home');
      }
      if(boot.suite==='vault'){
        actions.launch();
        const form=$('#launch-form');
        const files=['test/node_modules/.vite/deps/_metadata.json 2','test/node_modules/.vite/deps/chunk-1.js 101','test/node_modules/lib.js 10','test/package.json 6','test/package-lock.json 13'];
        form.elements.command.value='"'+boot.cwd+'\\sample probe.exe" '+files.map(arg=>'--file '+arg).join(' ');
        form.elements.label.value='合成缓存 · 隔离和恢复';
        form.elements.watch.value='2';
        form.requestSubmit();
        await wait(()=>ui.page==='history'&&historyPage.run,'launch synthetic dependency');
        const run=historyPage.run;
        await wait(()=>!ui.running.has(run)&&!!$('#plan'),'recoverable receipt');
        await actions.plan();
        if(historyPage.plan[0]?.state!=='eligible')throw new Error('missing eligible entry '+historyPage.plan[0]?.state);
        const consent=()=>{
          if(!$('#approve')?.disabled)throw new Error('expected consent gate');
          $('#ack').click();
          $('#approve').click();
        };
        await actions.hold(0);consent();
        await wait(()=>$('.vault-item')&&vault.entries[0]?.bytes===103,'same-volume quarantine');
        await shot('held');
        await actions.discard(0);
        if(!$('#approve')?.disabled||!$('.hint.selectable').textContent.includes('held-'))throw new Error('discard preview');
        dialog.close();await pause(100);
        const list=await request('vault');
        if(list.entries.length!==1)throw new Error('cancelled discard should retain cache');
        result.checks.push('discard cancelled');
        await actions.restore(0);consent();
        await wait(()=>$('.steps')&&!vault.entries.length,'restore original cache');
        const checked=await request('verify',{run});
        if(!checked.comparable||checked.decrease_bytes!==0||checked.after_bytes!==132)throw new Error('cache retained size');
        result.checks.push('same bytes after restoration');
      }
      if(!['live','perf','vault'].includes(boot.suite)){
        if(ui.page!=='disk')openPage('disk');
        await wait(()=>$('.dropzone'),'disk shortcuts');
        if(await request('sample')!==null)throw new Error('sample active outside overview');
        result.checks.push('live polling gated off page');
        await shot('places');
        const root=boot.suite==='cart'?disk.places.temp.replace(/\\$/,''):boot.cwd+'\\scratch';
        if(boot.suite==='cart'&&!root.endsWith('\\taskfoot-cart-'+boot.cwd.split('\\').pop()))throw new Error('missing synthetic cart directory');
        if(disk.places.temp.replace(/\\$/,'').toLowerCase()!==root.toLowerCase())throw new Error('test TEMP was not redirected');
        await scanFolder(root);
        await wait(()=>$('#map rect'),'NTFS treemap');
        if(disk.view.rows.length<6) throw new Error('missing scan data');
        await shot('space');
        if($('#crumbs').innerHTML.includes('\\')||!disk.hidden)throw new Error('address was not masked');
        result.checks.push('root path mask');
        const revision=disk.view.revision;
        await scanFolder(disk.view.root);
        if(revision!==disk.view.revision||disk.view.difference.logical!==0)throw new Error('unmodified refresh');
        actions.showDifferences();
        await wait(()=>$('.rationale .facts'),'same identity F5 comparison');
        dialog.close();await pause(100);
        setTheme('dark');
        const item=disk.view.rows.find(r=>r.dir&&r.name==='build');
        const tile=$(`#map [data-key="${item.key}"]`);
        tile.dispatchEvent(new PointerEvent('pointerover',{bubbles:true}));
        await wait(()=>$('.drow.linked')?.dataset.key===item.key,'linked treemap');
        tile.dispatchEvent(new PointerEvent('pointerleave'));
        await shot('map-dark');
        tile.dispatchEvent(new MouseEvent('click',{bubbles:true}));
        await wait(()=>disk.trail.length===2,'treemap drilldown');
        actions.viewMode('sun');
        await wait(()=>$('#map path'),'sunburst drilldown');
        $('.sun-core').dispatchEvent(new MouseEvent('click',{bubbles:true}));
        await wait(()=>disk.trail.length===1&&$('#map .sun-core'),'return via center');
        await shot('sunburst');
        actions.viewMode('large');
        await wait(()=>$('#map').hidden&&$$('.drow.line').length>0&&!$('[data-mark]'),'safe Top 50');
        await shot('largest');
        actions.viewMode('list');
        await wait(()=>$('#map').hidden&&$('[data-mark]'),'list mode');
        actions.health();
        await wait(()=>$('.health-row'),'ecosystem summary');
        $('.health-row').click();
        await wait(()=>disk.eco&&$$('.drow.line').length===1,'ecosystem filter');
        actions.eco('');
        actions.viewMode('tree');
        const log=disk.view.rows.find(r=>r.name==='build.log');
        await actions.probe(log.key);
        await wait(()=>$('#modal-title')?.textContent==='占用进程','occupancy inspection');
        dialog.close();await pause(100);
        actions.dsort('date');
        const held=disk.view.rows.find(r=>r.protected>0);
        if(!held||!$(`[data-mark="${held.key}"]`)?.disabled)throw new Error('missing protected item');
        actions.explainItem(held.key);
        await wait(()=>$('.rationale .facts'),'protected bytes and reasons');
        dialog.close();await pause(80);
        await actions.recycle(held.key);
        await wait(()=>$('#modal .notice')&&!$('#approve'),'protected item blocked');
        dialog.close();await pause(80);
        if(boot.suite==='cart'){
          const find=name=>disk.view.rows.find(r=>r.name===name);
          const checkbox=name=>$(`[data-mark="${find(name).key}"]`);
          if(!find('scratch.tmp')||checkbox('scratch.tmp').disabled)throw new Error('temporary item blocked '+find('scratch.tmp')?.block);
          if(find('__pycache__')?.grade!=='green'||find('logs')?.grade!=='amber')throw new Error('safety grading');
          result.checks.push('verified Python source and flat logs');
          await actions.probe(find('locked.tmp').key);
          await wait(()=>$('.holder code')?.textContent.includes('PID '),'Restart Manager identifies the holder');
          dialog.close();await pause(80);
          checkbox('locked.tmp').click();
          await wait(()=>disk.basket.length===1,'select busy file for inspection');
          await actions.previewBasket();
          await wait(()=>$('.preview-items .warning')&&!$('#submit-batch'),'locked file never approved');
          dialog.close();await pause(80);
          await actions.clearBasket();
          checkbox('logs').click();checkbox('build.log').click();
          await wait(()=>disk.basket.length===2,'select two entries');
          if(disk.basket.reduce((sum,e)=>sum+e.bytes,0)!==(293+145)*1024)throw new Error('selected bytes');
          const denied=key=>request('mark',{key}).then(()=>false,()=>true);
          if(!await denied(find('build.log').key))throw new Error('duplicate selected');
          if(!await denied(find('test.db').key))throw new Error('database selected');
          await shot('selection');
          actions.drill(find('logs').key);
          await wait(()=>disk.trail.length===2,'retain selection through drill');
          if(!await denied(find('output.log').key))throw new Error('nested item selected');
          actions.up();
          await wait(()=>disk.trail.length===1&&disk.basket.length===2,'keep selection on return');
          if(!checkbox('logs').checked||!checkbox('build.log').checked)throw new Error('lost mark');
          actions.viewMode('list');
          checkbox('scratch.tmp').click();
          await wait(()=>disk.basket.length===3,'third selection');
          await actions.previewBasket();
          if(!$('#submit-batch')?.disabled||!$('#ack-batch')||$$('.preview-items>div').length!==3)throw new Error('batch confirmation gate '+$('#modal-title')?.textContent);
          const ticket=dialog.dataset.ticket;
          $('#ack-batch').click();
          if($('#submit-batch').disabled)throw new Error('batch acknowledgement');
          $('#ack-batch').click();
          await actions.unmarkPreview(disk.basket[0].key);
          await wait(()=>dialog.dataset.ticket!==ticket&&$('#submit-batch')?.disabled&&$$('.preview-items>div').length===2,'removing resets approval');
          dialog.close();await pause(100);
          await actions.clearBasket();
          if(disk.basket.length||!$('#basket').hidden||$('[data-mark]:checked'))throw new Error('clear selection');
          result.checks.push('preview cancelled without a move');
          actions.viewMode('tree');
        }
        await request('resize');await pause(150);
        await shot('space-small');
      }
      if(boot.suite==='live') {
        await request('resize');await shot('small');
      }
    }catch(e){result.errors.push(String(e)+' '+String(e.stack||'').slice(0,350))}
    end();
  });
})();
