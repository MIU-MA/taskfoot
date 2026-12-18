// Only included by --features workbench-check in a verified synthetic folder.
(() => {
  const pause=ms=>new Promise(r=>setTimeout(r,ms));
  const result={checks:[],errors:[]};
  const end=()=>window.ipc.postMessage(JSON.stringify({id:4294967290,op:'finish',data:result}));
  // Record only test stages and visibility. Never include native readings,
  // input text, the command, a process name or a path in a timeout report.
  const stage=name=>window.ipc.postMessage(JSON.stringify({id:4294967289,op:'test_stage',
    data:{name,hidden:document.hidden,atMs:Math.round(performance.now())}}));
  window.addEventListener('error',e=>result.errors.push(e.message+' ('+e.lineno+')'));
  window.addEventListener('unhandledrejection',e=>result.errors.push(String(e.reason)));
  document.addEventListener('DOMContentLoaded',async()=>{
    stage('loaded');
    setTimeout(()=>{result.errors.push('test timed out');end()},60000);
    try{
      const wait=async(test,label)=>{
        stage(label);
        const until=performance.now()+23000;
        while(performance.now()<until){
          if(result.errors.length)throw new Error(label);
          if(test()){result.checks.push(label);return}
          await pause(55);
        }
        throw new Error(label);
      };
      const shot=async label=>{
        stage('before '+label);
        if($('#crumbs')&&!disk.hidden)actions.hidePath();
        await pause(370);
        if($('main').scrollWidth>$('main').clientWidth||$('#body').scrollWidth>$('#body').clientWidth+2)result.errors.push('overflow '+label);
        await request('capture',label);
        stage('after '+label);
      };
      await wait(()=>live.data,'native sample');
      await wait(()=>live.data?.cpu!=null||live.data?.cores>64&&live.samples.length>1,'second CPU sample');
      result.count=live.data.count;
      result.viewport=[innerWidth,innerHeight,devicePixelRatio];
      // Never save a screenshot of local process data.
      await request('title','paused');
      clearTimeout(live.timer);
      const rows=[];
      const names=[['Orca','ai',8,2840],['Code','editor',9,1459],['chrome','web',10,1172],['Codex','ai',3,820],['node','node',4,635],['rustc','rust',2,335],['python','python',1,142],['cargo','rust',1,87],['claude','ai',1,63],['git','tools',1,6]];
      for(const [name,group,count,mib] of names) for(let i=0;i<count;i++)rows.push({name:name+'.exe',group,bytes:Math.round(mib*1048576/count),pid:1000+rows.length,delta:[2,-1,0,1,4,-3,0][rows.length%7]*524288,cpu:((mib%17)+.4)/count/3});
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
      const hotkey=()=>document.body.dispatchEvent(new KeyboardEvent('keydown',{bubbles:true,ctrlKey:true,key:'k'}));
      const key=k=>$('#find-all').dispatchEvent(new KeyboardEvent('keydown',{bubbles:true,cancelable:true,key:k}));
      const type=value=>{const field=$('#find-all');field.value=value;field.dispatchEvent(new Event('input'))};
      if(boot.suite==='starter'){
        const form=$('#launch-form');
        if(!form||!dialog.open||ui.running.size||!$('[data-do=browseProgram]',form)||$('#lite-home').hidden)throw new Error('intro shortcuts');
        const input=form.elements,preview=$('#example-plan',form),editor=$('#launch-editor',form);
        if(input.command.value||!preview?.hidden||editor.hidden)throw new Error('unexpected default command');
        await actions.liteHome();
        if(!dialog.open||$('#lite-home').disabled)throw new Error('left an open form');
        const fill=async()=>{
          $('[data-do=fillExample]',form).click();
          await wait(()=>!preview.hidden&&editor.hidden,'example plan, no typed arguments required');
        };
        input.label.value='saved';
        input.watch.value='30';
        await fill();
        $('[data-do=customLaunch]',form).click();
        await wait(()=>!editor.hidden&&preview.hidden,'restore custom program form');
        if(input.command.value||input.label.value!=='saved'||input.watch.value!=='30'||editor.hidden||!preview.hidden)throw new Error('lost custom settings');
        result.checks.push('switching back restores unfinished form');
        input.label.value='';
        await fill();
        $('[data-do=showExampleDetails]',form).click();
        await wait(()=>!editor.hidden&&preview.hidden,'expand example parameters');
        if(editor.hidden||!input.command.value.endsWith('taskfoot-gui.exe" --memory-example'))throw new Error('cannot inspect program');
        result.checks.push('program and arguments available before starting');
        const clear=()=>{input.command.value='';input.command.dispatchEvent(new Event('input'))};
        clear();
        await fill();
        input.label.value='changed';
        form.requestSubmit();
        if(editor.hidden||$('.dialog-error',form).hidden||ui.running.size||dialog.dataset.busy)throw new Error('modified hidden parameters submitted');
        result.checks.push('changed plan requires another review');
        input.label.value='';clear();
        await fill();
        if(ui.running.size||!input.command.value.endsWith('taskfoot-gui.exe" --memory-example')||input.watch.value!=='2')throw new Error('sample must wait for user');
        result.checks.push('starter opens without launching','modal blocks switch','fill before confirmation');
        await request('resize');
        await wait(()=>innerWidth<=830,'compact launch form');
        await shot('start-here');
        if(dialog.scrollWidth>dialog.clientWidth+1||dialog.scrollHeight>dialog.clientHeight+1)throw new Error('example dialog overflow');
        result.checks.push('plan fits the small window');
        $('[type=submit]',form).click();
        await wait(()=>ui.page==='history'&&historyPage.run,'launch memory example');
        const id=historyPage.run;
        await wait(()=>!ui.running.has(id)&&historyPage.details?.resources?.trace?.provisional===false,'store memory example');
        const points=historyPage.details.resources.trace.points;
        const values=points.filter(p=>!p.after_exit).map(p=>p.memory?.private_bytes).filter(Number.isFinite);
        if(historyPage.details.row.exit_code!==0||values.length<4||Math.max(...values)-values.at(-1)<8*1048576)throw new Error('memory example did not come back down');
        if(points.some(p=>p.disk?.logical_bytes>0))throw new Error('unexpected leftover');
        result.checks.push('private memory comes back down','no files left in dedicated folders');
        await wait(()=>$('#plot .series polyline'),'sample plotted');
        if(!$('.receipt-sum .sentence')?.textContent.includes('回落至'))throw new Error('missing peak to last comparison');
        result.checks.push('peak-to-last text agrees with the curve');
        await shot('first-bill');
      }
      if(boot.suite==='history'){
        hotkey();
        await wait(()=>finder.open&&document.activeElement===$('#find-all'),'keyboard launcher');
        key('ArrowDown');
        if(!$('#opt-1[aria-selected=true]'))throw new Error('launcher movement');
        await shot('palette');
        type('cdx');
        await wait(()=>$('#find-list [aria-selected=true]')?.textContent.includes('Codex'),'fuzzy local process match');
        key('Enter');
        await wait(()=>live.exact&&$$('.proc.line').length===1,'process instance filter');
        const process=live.data.rows.find(r=>live.exact===keyOf(r));
        process.started++;
        if(groupRows(live.data).length)throw new Error('reused PID');
        process.started--;actions.resetLive();
        hotkey();
        type('深色主题');key('Enter');
        await wait(()=>ui.theme==='dark'&&!finder.open,'theme via palette');
        actions.theme('light');
        hotkey();type('启动追踪');key('Enter');
        await wait(()=>dialog.open&&$('#launch-form'),'launch opens form only');
        hotkey();
        if(finder.open||ui.running.size)throw new Error('command or shortcut bypass');
        dialog.close();await pause(60);
      }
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
        const beforeFind=ui.epoch;
        hotkey();type('依模');
        await wait(()=>$('#find-list [role=option]')?.textContent.includes('模拟构建'),'search recent task by label');
        key('Enter');
        await wait(()=>!finder.open&&ui.epoch>beforeFind&&historyPage.details?.row?.run_id===id&&$('#plot .series'),'task selection by stored ID');
        const oldPlot=$('#plot'),cursor=historyPage.member;
        await actions.refreshHistory();
        await wait(()=>oldPlot.isConnected&&$('#plot')===oldPlot&&historyPage.member===cursor,'unchanged bill retains chart and process');
        // Simulate a selected older run falling out of the capped index.
        historyPage.list=[];
        await actions.refreshHistory();
        await wait(()=>historyPage.list[0]?.run_id===id&&historyPage.details?.row.run_id===id,'explicit receipt survives an index miss');
        actions.historyMode('activity');
        await wait(()=>$('#day-list .act-row[data-id] .strip')&&historyPage.report.series?.[id]?.length>0,'daily chart with real series');
        const real=historyPage.report;
        const last=real.series[id].at(-1);
        if(last[0]<real.rows[0].elapsed_ms||last[2]!==19*1048576)throw new Error('timeline sample coordinates: '+JSON.stringify(last));
        const event=real.rows[0];
        if(!real.patterns[id]?.includes('growing')||!$('.act-amount small')?.title.includes('持续增长'))throw new Error('missing process trend on timeline');
        result.checks.push('per-process growth survives a zero final memory total');
        if(!(event.remaining>0)||event.resources.last_process_count!==0)throw new Error('distinct process snapshots');
        const lifecycle={...event,resources:{last_process_count:0,complete:true}};
        if(warningRow(lifecycle)||statusRow(lifecycle)!=='后来已退出')throw new Error('reported a departed process');
        lifecycle.resources.last_process_count=null;
        if(!warningRow(lifecycle)||statusRow(lifecycle)!=='末次未知')throw new Error('lost unknown final reading');
        lifecycle.resources.last_process_count=1;
        if(!warningRow(lifecycle)||statusRow(lifecycle)!=='末次仍运行')throw new Error('ignored last process');
        if(!warningRow(event)||statusRow(event)!=='曾有增长')throw new Error('lost historical growth');
        result.checks.push('first, last, unknown and departed process snapshots stay distinct');
        const day=activity.day,nextDay=localDay(day,1);
        const spans=[{start:day-1000,end:day},{start:day-600,end:day+1},{start:day,end:day},{start:nextDay,end:nextDay}];
        if(visibleSlots(spans,day,nextDay).length!==2)throw new Error('day boundaries');
        if(visibleSlots(spans,nextDay,localDay(nextDay,1)).length!==1)throw new Error('next day boundaries');
        const gap=strip([[0,4],[6,null],[8,8],[10,9,true,true]],1);
        if(gap.includes('L')||!gap.includes('circle'))throw new Error('line across missing sample');
        const noDuration=activitySlot({started_at:new Date(day).toISOString(),elapsed_ms:null});
        if(noDuration.end!==day||noDuration.known)throw new Error('unknown duration');
        result.checks.push('time ranges, missing readings, gap markers and events');
        actions.yesterday();
        await wait(()=>!$('.act-row[data-id]'),'previous day excludes later events');
        actions.tomorrow();
        actions.activityZoom('full');
        await wait(()=>$('.act-times')?.textContent.includes('24:00'),'local day ticks');
        actions.activityZoom('fit');
        const fake=[],series={};
        for(const [i,[name,source,start,length,peak,files]] of [
          ['前端依赖 · 检查','command',0,11,186,68],
          ['Codex · 修复测试','codex',8,56,null,12],
          ['Rust · 增量构建','command',24,19,645,187],
          ['变更审查','orca',43,34,null,26],
          ['集成测试','command',62,23,382,53],
          ['打包 · Windows','command',89,14,256,116]
        ].entries()){
          const run_id='example-'+i;
          const started_at=new Date(day+9*3600000+start*60000).toISOString();
          fake.push({run_id,label:name,source,started_at,elapsed_ms:length*60000,outcome:'succeeded',
            temp:{complete:true,logical_bytes:files*1048576},resources:peak?{growth_before_exit:i===2}:null});
          if(peak)series[run_id]=Array.from({length:17},(_,j)=>[length*60000*j/16,Math.floor(peak*1048576*(i===2?(2+j)/18:(1+.21*Math.sin(j*.9+i)+.36*Math.sin(j*.24))/1.57)),Math.floor(files*1048576*Math.min(1,Math.ceil(j/3)/5)),false]);
        }
        historyPage.list=fake;
        historyPage.report={rows:fake,series,found:6,patterns:{
          'example-0':['stable'],'example-2':['growing'],'example-4':['declined'],'example-5':['variable']
        }};
        drawActivity();
        await shot('timeline');
        actions.dayFilter('abnormal');
        await wait(()=>$$('.act-row[data-id]').length===1,'daily anomaly filter');
        historyPage.report=real;
        historyPage.list=real.rows;
        actions.dayFilter('all');
        $('.act-row[data-id]').click();
        await wait(()=>historyPage.details?.row?.run_id===id&&$('#plot .series'),'timeline opens original trace');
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
      if(['history','disk','cart'].includes(boot.suite)){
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
        dialog.close();
        await actions.recycle(held.key);
        if($('#approve'))throw new Error('protected confirmation exposed');
        if(!$('#modal .notice'))throw new Error('missing rejection '+$('#modal-title')?.textContent);
        await wait(()=>$('#modal .notice')&&!$('#approve'),'protected item blocked');
        dialog.close();await pause(80);
        if(boot.suite==='cart'){
          const find=name=>disk.view.rows.find(r=>r.name===name);
          const checkbox=name=>$(`[data-mark="${find(name).key}"]`);
          if(!find('scratch.tmp')||checkbox('scratch.tmp').disabled)throw new Error('temporary item blocked '+find('scratch.tmp')?.block);
          if(find('__pycache__')?.grade!=='green'||find('logs')?.grade!=='amber')throw new Error('safety grading');
          result.checks.push('verified Python source and flat logs');
          if(!checkbox('state').disabled||!checkbox('000007.log').disabled)throw new Error('database log exposed');
          result.checks.push('database log and manifest tree blocked');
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
          await actions.liteHome();
          if($('#lite-home').disabled||disk.basket.length!==2)throw new Error('left with selections');
          result.checks.push('home button keeps the basket');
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
          // Test builds have no OS recycle call. A changed item must stop the
          // batch before even reaching that boundary, consuming its ticket.
          checkbox('scratch.tmp').click();checkbox('build.log').click();
          await wait(()=>disk.basket.length===2,'fresh selection for revalidation');
          await actions.previewBasket();
          const changed=dialog.dataset.ticket;
          if(!changed||!await request('test_lock',true))throw new Error('late conflict fixture');
          $('#ack-batch').click();
          $('#submit-batch').click();
          await wait(()=>!dialog.dataset.busy&&$('#modal .notice')?.textContent.includes('项目已变化'),'new sharing conflict stops entire batch');
          if(await request('test_lock',false))throw new Error('test lock retained');
          const deniedAgain=await request('confirm',{ticket:changed,approved:true}).then(()=>false,()=>true);
          if(!deniedAgain||disk.basket.length!==2)throw new Error('reused ticket or lost selection');
          result.checks.push('changed ticket cannot be replayed');
          dialog.close();
          await actions.previewBasket();
          $('#ack-batch').click();
          $('#submit-batch').click();
          await wait(()=>!dialog.dataset.busy&&$('#modal-title')?.textContent.includes('已移入回收站 0 项')&&
            $$('.preview-items .warning').length===2&&$$('.preview-items .warning').every(el=>el.textContent.includes('测试版本已拦截')),'shell failures keep both entries for review');
          dialog.close();
          await wait(()=>!disk.job&&disk.basket.length===2,'rescan after refusal');
          await actions.clearBasket();
          actions.viewMode('tree');
        }
        if(boot.suite==='history'){
          hotkey();type('node_modules');
          await wait(()=>$('#find-list [role=option]')?.textContent.includes('扫描结果'),'find existing scanned folder');
          key('Enter');
          await wait(()=>disk.mode==='list'&&disk.q==='node_modules'&&$$('.drow.line').length===1,'select scanned result without move');
          disk.q='';actions.viewMode('tree');
        }
        await request('resize');await pause(150);
        await shot('space-small');
      }
      if(boot.suite==='tray'){
        if(await request('tray'))throw new Error('unexpected opt-in');
        result.checks.push('tray off by default');
        await actions.toggleTray();
        await wait(()=>trayState.on,'hidden test icon registered');
        const fullWidth=innerWidth;
        if(!await request('test_park'))throw new Error('not paused in notification area');
        await wait(()=>ui.compact&&!ui.suspended&&innerWidth<450&&trayState.readings>0,'notification callback opens one compact window');
        if($$('.mini-process').length>3)throw new Error('tray row budget');
        // Do not capture the native readings. Keep only the synthetic processes.
        clearTimeout(trayState.timer);
        ui.suspended=true;trayState.sequence++;
        const top=['Orca.exe','Code.exe','Codex.exe'].map(name=>rows.find(r=>r.name===name));
        miniContent({...live.data,rows:top.sort((a,b)=>b.bytes-a.bytes)});
        if($$('.mini-process').length!==3)throw new Error('missing synthetic readings');
        if($('#mini').scrollHeight>$('#mini').clientHeight+1)throw new Error('mini clipped');
        await shot('compact');
        await actions.expandTray();
        await wait(()=>!ui.compact&&!ui.suspended&&innerWidth===fullWidth,'restore size after compact');
        await actions.toggleTray();
        if(await request('tray'))throw new Error('still registered');
        result.checks.push('unregister this window only');
      }
      if(boot.suite==='worktrees'){
        openPage('disk');
        await wait(()=>$('.shortcut')&&disk.places?.temp,'disk ready for git repo');
        actions.shortcut('temp');
        await wait(()=>!disk.job&&disk.view?.is_git&&$('.wt-trigger'),'git repo detected with worktree trigger');
        setTheme('light');await shot('disk-git');
        $('.wt-trigger').click();
        await wait(()=>dialog.open&&$$('.wt-card').length===3&&$('.wt-callout')&&$('.wt-branch-row')&&$$('[data-do=copyWtCmd]',dialog).length>=2,'worktree health modal loaded with green reclaimable worktree and branch');
        if(dialog.scrollWidth>dialog.clientWidth+2)result.errors.push('overflow wt-modal');
        await shot('worktrees-light');
        setTheme('dark');await shot('worktrees-dark');
        setTheme('light');
        const scanBtn=$$('[data-do=worktreeScan]',dialog).at(1);
        if(!scanBtn)throw new Error('missing worktree scan button');
        const prevRoot=disk.view.root;
        scanBtn.click();
        await wait(()=>!dialog.open&&!disk.job&&disk.view?.root&&disk.view.root!==prevRoot,'opaque key switches disk scan to linked worktree');
        await request('resize');await pause(150);
        await shot('worktrees-small');
      }
      if(boot.suite==='live') {
        await request('resize');await shot('small');
      }
    }catch(e){result.errors.push(String(e)+' '+String(e.stack||'').slice(0,350))}
    end();
  });
})();
