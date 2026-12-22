// Only included by --features workbench-check in a verified synthetic folder.
(() => {
  const pause=ms=>new Promise(r=>setTimeout(r,ms));
  const result={checks:[],errors:[]};
  const end=()=>{
    if(boot.suite!=='live'&&ui.graphicsFailed)result.graphicsFailureObserved=true;
    window.ipc.postMessage(JSON.stringify({id:4294967290,op:'finish',data:result}));
  };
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
      const walkPage=async(label,steps,shotAt=0)=>{
        const epoch=ui.epoch,running=ui.running.size;
        actions.about();
        if($('#guide-topic')?.dataset.topic!==ui.page)throw new Error('wrong contextual guide '+label);
        $('[data-do=guideGo][data-id=tour]').click();
        await wait(()=>$('#walk')?.open,'open '+label+' tour');
        for(let step=1;step<=steps;step++){
          await wait(()=>$('.walk-card small')?.textContent.includes(step+' / '+steps),label+' tour '+step);
          const card=$('.walk-card').getBoundingClientRect(),ring=$('.walk-ring').getBoundingClientRect();
          if(card.left<0||card.right>innerWidth||card.top<0||card.bottom>innerHeight||ring.bottom<0||ring.top>innerHeight||
             card.bottom>ring.top&&card.top<ring.bottom)throw new Error('obscured guide '+label+' '+step);
          if(step===shotAt)await shot('tour-'+label);
          if(step===2){
            $('[data-prev]').click();
            if(!$('.walk-card small').textContent.includes('1 / '+steps))throw new Error('previous step');
            $('[data-next]').click();
          }
          $('[data-next]').click();
        }
        await wait(()=>!$('#walk'),'release '+label+' tour');
        if(ui.epoch!==epoch||ui.running.size!==running||dialog.open)throw new Error('tour activated a task');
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
      let initialCache;
      if(boot.platform==='windows'){
        await wait(()=>balance.data?.drives?.length&&!balance.job,'fixed drive summary available');
        if(boot.suite==='balance'){
          $('#balance [data-do=discoverSpace]').click();
          await wait(()=>balance.mode==='discover'&&!balance.job&&balance.data.saved,'bounded directory check');
          if(!balance.data.locations.some(r=>r.kind==='temp'&&r.allocated_bytes>0))throw new Error('fixture was not measured');
          const today=balance.data.today, update=today?.locations.find(r=>r.area==='docker_update');
          if(today?.observations!==2||update?.change_bytes!==5*2**20||!update?.key||
              today.copies.find(c=>c.area==='review')?.seen_today!==2)throw new Error('daily journal or location mismatch');
          $('#balance [data-do=dailyDetails]').click();
          await wait(()=>$('#growth-evidence .daily-place [data-do=locateGrowth]'),'show verified daily location');
          if(!$('#growth-evidence').textContent.includes('增加 5 MiB'))throw new Error('daily change missing');
          const before=balance.data;
          $('#growth-evidence [data-do=inspectCopies][data-id=review]').click();
          await wait(()=>$$('.daily-focus .balance-row').length===2,'inspect only the sampled review copies');
          if($$('.daily-focus .balance-row').some(el=>!el.textContent.includes('review-')))throw new Error('included unrelated copies');
          $('#balance [data-do=showAllLocations]').click();
          await wait(()=>!$('.daily-focus')&&balance.data===before&&!balance.job,'copy inspection preserves the snapshot');
          const lead=balance.data.caches[0];
          if(lead.tool!=='Webpack'||lead.state!=='grown'||lead.change_bytes!==8*2**20||lead.previous_allocated_bytes!==4*2**20||
             lead.path!=='motion/demo/node_modules/.cache/webpack'||!lead.key)throw new Error('missing nested cache growth');
          initialCache={time:balance.data.observed_at_ms,key:lead.key};
          if(!$('.measured-cache .cache-route').textContent.includes(lead.path)||!$('.cache-facts').textContent.includes('增加 8 MiB')||
             !$('[data-do=revealMeasuredCache]')||$$('.measured-cache').length!==1)throw new Error('missing growth evidence');
          $('#balance [data-do=balanceCaches]').click();
          await wait(()=>$$('.measured-cache').length===balance.data.caches.length&&balance.cacheMore,'expand cache evidence');
          $('#balance [data-do=balanceCaches]').click();
          await wait(()=>$$('.measured-cache').length===1&&!balance.cacheMore,'collapse cache evidence');
          result.checks.push('measured Webpack 4 to 12 MiB and rendered the reveal action');
          await wait(()=>$('#balance [data-do=balanceOpen]'),'open measured location');
          actions.balanceMore();
          if($$('.balance-row').length!==balance.data.locations.length)throw new Error('storage list incomplete');
          actions.balanceMore();
          const latest=balance.data;
          $('#balance [data-do=balanceCompact]').click();
          await Promise.resolve();
          if($('#balance .balance-row')||balance.job)throw new Error('collapse should only hide details');
          $('#balance [data-do=balanceCompact]').click();
          await Promise.resolve();
          if(!$('#balance .balance-row')||balance.job||balance.data!==latest)throw new Error('lost comparison');
          result.checks.push('fold and expand without updating the record');
        }
        // Only synthetic volume readings may appear in screenshots.
        balance.data.drives=['C','D'].map((drive,i)=>({drive,system:!i,total_bytes:(i?512:256)*2**30,
          free_bytes:(i?184:62)*2**30,free_change_bytes:(i?1:-3)*2**30,state:'comparable',
          recycle:{items:3,logical_bytes:745*2**20},recycle_change_bytes:100*2**20}));
        balance.data.observed_at_ms=Date.now();balance.data.previous_at_ms=Date.now()-24*3600*1000;
        if(balance.data.today){
          const today=balance.data.today;
          // Remove machine-specific free-space and Shell readings from the
          // screenshot. Directory measurements above use actual scratch data.
          today.suggestions=today.suggestions.filter(a=>a.action!=='bin');
          if(boot.suite==='balance'){
            today.free_change_bytes=-64*2**20;today.system_drive='C';
            // Fixture only. Never modify the real bin to exercise the time and size breakdown.
            const copies=today.copies.find(c=>c.area==='review');
            Object.assign(copies,{recycled_items:3,recycled_logical_bytes:745*2**20,
              recycled_today:{items:2,logical_bytes:640*2**20,first_ms:Date.now()-300000,last_ms:Date.now()}});
            today.suggestions.splice(1,0,{action:'bin',label:'回收站 · 含 3 份开发副本线索',drive:'C',basis:'logical',bytes:745*2**20,
              risk:'review',note:'今天移入的审查副本仍有 2 份，共 640 MiB。先核对再处理'});
          }
        }
        paintBalance();
        if(boot.suite==='balance'){
          if($$('.daily-advice').length!==3||!$('.daily-advice [data-do=locateGrowth]'))throw new Error('priority suggestions not actionable');
          const box=$('#balance');
          box.style.maxWidth='565px';
          actions.dailyDetails();
          await pause(80);
          const text=$('#growth-evidence').textContent;
          if(!text.includes('移入且仍在的有 2 份，共 640 MiB')||!text.includes('745 MiB'))throw new Error('lost bin evidence');
          result.checks.push('today in bin separated from total, no recycle operation');
          if(box.scrollWidth>box.clientWidth+2)throw new Error('daily panel overflow');
          actions.dailyDetails();
          box.style.maxWidth='';
          result.checks.push('three priorities fit the narrow daily panel');
        }
      }
      if(boot.suite==='memory'){
        await measureMemory(wait,rows,pause,result);
        await measureNavigation(wait);
        end();
        return;
      }
      setTheme('dark');await shot('overview');
      setTheme('light');await shot('light');
      if(boot.suite==='balance'){
        $('#balance [data-do=remeasure]').click();
        await wait(()=>!balance.job&&balance.data.previous_at_ms===initialCache.time,'repeat same storage scope');
        if($('#balance').textContent.includes('时间未知'))throw new Error('invalid previous timestamp');
        if(!balance.data.locations.some(r=>r.state==='unchanged'&&r.change_bytes===0))throw new Error('missing comparable folder');
        const after=balance.data.caches.find(c=>c.tool==='Webpack');
        if(after?.state!=='unchanged'||after.change_bytes!==0||after.key===initialCache.key||balance.cacheMore)
          throw new Error('cache recheck did not renew readings and location keys');
        result.checks.push('repeat cache comparison with a new verified reveal target');
        const root=balance.data.locations.find(r=>r.root)?.root;
        if(!root)throw new Error('no safe navigation target');
        $('#balance [data-do=balanceOpen]').click();
        await wait(()=>ui.page==='disk'&&disk.view&&!disk.job,'open disk details from growth result');
        openPage('live');
        await wait(()=>balance.mode==='discover'&&$('#balance .balance-row'),'retain comparison on return');
        await measureBalance('folder',root);
        if(balance.data.scope!=='folder')throw new Error('folder scope not selected');
        await actions.remeasure();
        if(balance.data.locations[0].change_bytes!==0)throw new Error('custom scope recheck failed');
        const requestInFlight=measureBalance('discover');
        leaveBalance();
        await requestInFlight;
        if(balance.job||balance.mode!=='folder')throw new Error('stale response replaced selection');
        result.checks.push('selected folder rechecked','cancel ignores stale result');
        end();return;
      }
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
        if(!form||!dialog.open||ui.running.size||!$('[data-do=browseProgram]',form)||$('#lite-home'))throw new Error('intro shortcuts');
        const input=form.elements,preview=$('#example-plan',form),editor=$('#launch-editor',form);
        if(input.command.value||!preview?.hidden||editor.hidden)throw new Error('unexpected default command');
        await actions.liteHome();
        if(!dialog.open||switchingHome)throw new Error('left an open form');
        const guard=$('#guard-panel'),floor=$('#guard-min'),saveGuard=$('#guard-save');
        const refreshGuard=()=>input.cwd.dispatchEvent(new Event('change'));
        await wait(()=>!$('#guard-fields').disabled,'load local storage defaults');
        if(guard.open||!$('#guard-off').hidden||saveGuard.disabled)throw new Error('guard defaults');
        input.cwd.value=boot.cwd+'\\demo-project';
        refreshGuard();
        await wait(()=>!$('#guard-fields').disabled,'switch to a fresh project');
        guard.open=true;
        // Suppress the absolute test path in the guide screenshot only.
        const selectedProject=input.cwd.value;
        input.cwd.value='D:\\Projects\\demo';
        await shot('storage-guard');
        input.cwd.value=selectedProject;
        if(dialog.scrollWidth>dialog.clientWidth+1)throw new Error('guard dialog overflow');
        result.checks.push('guard form fits available width');
        floor.value='1048576';floor.dispatchEvent(new Event('input'));
        saveGuard.click();
        await wait(()=>!dialog.dataset.busy&&$('#guard-label').textContent==='空间不足','show low-space block');
        const sampleCommand=await request('example');
        input.command.value=sampleCommand;
        form.requestSubmit();
        await wait(()=>!dialog.dataset.busy&&!$('.dialog-error',form).hidden,'block low-space launch');
        if(ui.running.size||!$('.dialog-error',form).textContent.includes('门槛'))throw new Error('launched under floor');
        $('#guard-off').click();
        await wait(()=>!dialog.dataset.busy&&$('#guard-off').hidden,'disable without deleting');
        guard.open=true;
        $('#guard-storage').value=boot.cwd+'\\scratch';
        $('#guard-reuse').click();
        floor.value='0';floor.dispatchEvent(new Event('input'));
        form.requestSubmit();
        if($('.dialog-error',form).hidden||ui.running.size||dialog.dataset.busy)throw new Error('unsaved guard launched');
        result.checks.push('unsaved changes prevent accidental launch');
        saveGuard.click();
        await wait(()=>!dialog.dataset.busy&&!guard.open&&$('#guard-label').textContent.includes('复用 Cargo'),'apply per-project storage');
        input.command.value='';
        refreshGuard();
        await wait(()=>!$('#guard-fields').disabled&&$('#guard-reuse').checked,'read saved guard back');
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
        if(!historyPage.details.prevention?.relocated||!$('.guard-receipt')?.textContent.includes('Cargo 项目缓存'))throw new Error('guard missing from receipt');
        result.checks.push('dedicated files and reused cache reported separately');
        const points=historyPage.details.resources.trace.points;
        const values=points.filter(p=>!p.after_exit).map(p=>p.memory?.private_bytes).filter(Number.isFinite);
        if(historyPage.details.row.exit_code!==0||values.length<4||Math.max(...values)-values.at(-1)<8*1048576)throw new Error('memory example did not come back down');
        if(points.some(p=>p.disk?.logical_bytes>0))throw new Error('unexpected leftover');
        result.checks.push('private memory comes back down','no files left in dedicated folders');
        await wait(()=>$('#plot .series polyline'),'sample plotted');
        if(!$('.receipt-sum .sentence')?.textContent.includes('回落至'))throw new Error('missing peak to last comparison');
        result.checks.push('peak-to-last text agrees with the curve');
        await shot('first-bill');
        openPage('live');
        await wait(()=>!balance.job && balance.data?.today?.latest_pair?.run_id===id,'overview updates after a tracked command');
        if(balance.data.today.observations!==2)throw new Error('unexpected extra disk observations');
        actions.dailyDetails();
        await wait(()=>$('#growth-evidence [data-do=openReceipt]'),'previous task link is visible');
        $('#growth-evidence [data-do=openReceipt]').click();
        await wait(()=>ui.page==='history'&&historyPage.run===id,'daily link opens the correct bill');
      }
      if(boot.suite==='history'){
        $('#welcome [data-do=about]').click();
        await wait(()=>$('#guide-topic')?.dataset.topic==='live','guide opens from overview');
        await shot('guide');
        actions.close();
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
        await wait(()=>$('.vault-start'),'vault guide');
        await shot('vault');
        await walkPage('vault',2);
        if($('#cache-results').textContent)throw new Error('tour searched without input');
        $('#cache-finder').click();
        await wait(()=>$('.none-found'),'empty cache search has a next step');
        if($('[data-do=hold]')||$('[data-do=inspectCache]')||ui.running.size)throw new Error('unsafe empty cache search');
        $('.none-found [data-do=launch]').click();
        await wait(()=>$('#launch-form'),'launch from no cache results');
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
        if(historyPage.observer||historyPage.details||historyPage.report||historyPage.list.length)throw new Error('chart retained on page change');
        result.checks.push('release chart observer, details and rows on departure');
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
        const row={source:'codex',label:'Codex',run_id:'7d2a2746-8741-4b8d-834c-ee0d9922b429',outcome:'interrupted',
          started_at:'2026-12-15T01:00:00Z',codex_turns:true,temp:null,work:null};
        const command=historyPage.details;
        historyPage.details={row,resources:{current:null},notes:['只记录会话目录']};
        historyPage.run=row.run_id;
        historyPage.list=[row,{...row,label:'Orca',source:'orca',outcome:'unfinished',run_id:'6aec36d2-7312-4e50-b497-9fab03d52cda'},command.row];
        historyPage.filter='all';
        historyPage.report={found:3,rows:historyPage.list};
        renderNav();renderDetails();
        if(!$('.session-folders')||$('.values')||$('#plot')||historyPage.observer||/—|未知|峰值提交/.test($('#receipt-body').textContent)||
            !$('.session-row').textContent.includes('未记录'))throw new Error('misleading session metrics');
        await shot('session');
        await walkPage('session',3,2);
        $('.session-next [data-do=tryExample]').click();
        await wait(()=>dialog.open&&$('#example-plan')&&!$('#example-plan').hidden,'session offers preview without launching');
        if(ui.running.size)throw new Error('session launched example');
        actions.close();
        row.work={complete:true,logical_bytes:0};
        row.temp={complete:false,logical_bytes:3};
        renderDetails();
        if(!$('.session-folders').textContent.includes('0 B')||!$('.session-folders').textContent.includes('统计不完整'))throw new Error('empty vs partial session');
        for(const [data,expected] of [
          [{logical_bytes:0,temp_bytes:0,work_bytes:0},'0 B'],
          [{logical_bytes:1024,shared:true},'已合并'],
          [{logical_bytes:null,warnings:['incomplete_scan']},'无法测量'],
          [{logical_bytes:null,warnings:['identity_changed']},'无法核对目录']
        ]){
          historyPage.details.resources.current=data;renderDetails();
          if(!$('.session-folders').textContent.includes(expected))throw new Error('session reading '+expected);
        }
        historyPage.list=historyPage.list.slice(0,2);
        actions.billFilter('command');
        if(!$('#receipt-body .empty [data-do=tryExample]')||$('#plot'))throw new Error('sessions lack an example entry');
        result.checks.push('program filter with only session records');
        historyPage.list.push(command.row);
        actions.billFilter('command');
        await wait(()=>historyPage.run===id&&$('#plot .series')&&$$('.receipt').length===1,'program filter returns to real plot');
        actions.taskPath('temp');
        await wait(()=>ui.page==='disk'&&disk.view&&disk.view.logical>=12*1048576,'confirmed task directory');
        if(!disk.view.rows.every(r=>r.block))throw new Error('task data selectable');
        if(!disk.hidden)actions.hidePath();
        actions.chooseDisk();
        await wait(()=>$('.dropzone'),'disk home');
        if(disk.observer||historyPage.details||historyPage.observer)throw new Error('detached disk or chart observer');
        result.checks.push('release detached map and chart observers');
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
        openPage('vault');
        await wait(()=>$('#cache-finder'),'vault with candidate waiting');
        $('#cache-finder').click();
        await wait(()=>$('[data-do=inspectCache]')?.dataset.id===run,'only the synthetic command is a cache candidate');
        await shot('cache-search');
        if(dialog.open||(await request('vault')).entries.length)throw new Error('finder moved files');
        $('[data-do=inspectCache]').click();
        await wait(()=>historyPage.run===run&&$('#plan .plan-entry'),'read-only cache check from vault');
        if(dialog.open||(await request('vault')).entries.length)throw new Error('checking moved files');
        if(historyPage.plan[0]?.state!=='eligible')throw new Error('missing eligible entry '+historyPage.plan[0]?.state);
        const consent=()=>{
          if(!$('#approve')?.disabled)throw new Error('expected consent gate');
          $('#ack').click();
          $('#approve').click();
        };
        await actions.hold(0);consent();
        await wait(()=>$('.vault-item')&&vault.entries[0]?.bytes===103,'same-volume quarantine');
        await shot('held');
        await walkPage('held',3);
        await actions.discard(0);
        if(!$('#approve')?.disabled||!$('.hint.selectable').textContent.includes('held-'))throw new Error('discard preview');
        dialog.close();await pause(100);
        const list=await request('vault');
        if(list.entries.length!==1)throw new Error('cancelled discard should retain cache');
        result.checks.push('discard cancelled');
        await actions.restore(0);consent();
        await wait(()=>$('.vault-start')&&!vault.entries.length,'restore original cache');
        const checked=await request('verify',{run});
        if(!checked.comparable||checked.decrease_bytes!==0||checked.after_bytes!==132)throw new Error('cache retained size');
        result.checks.push('same bytes after restoration');
      }
      if(boot.suite==='review'){
        openPage('disk');
        await wait(()=>$('.dropzone'),'review entry point');
        const root=disk.places.temp.replace(/\\$/,'');
        if(!root.endsWith('\\taskfoot-review-'+boot.cwd.split('\\').pop()))throw new Error('missing isolated review fixture');
        await scanFolder(root);
        await wait(()=>$('#review-entry')&&disk.view.products.items.length===3,'exact nested products');
        const initial=disk.view.logical;
        await shot('review-summary');
        const parent=disk.view.rows.find(r=>r.name==='build-42');
        $('#disk-list [data-do=explainItem][data-id="'+parent.key+'"]').click();
        await wait(()=>$('#modal .rationale [data-do=inspectProduct]'),'protected parent links to individual dependency');
        $('#modal .rationale [data-do=inspectProduct]').click();
        await wait(()=>$('#inspection h3')?.textContent.includes('build-42')&&$('#approve')?.disabled,'individual check from locked parent, no move');
        dialog.close();await pause(90);
        const open=()=>{
          $('#review-entry').click();
          return wait(()=>$$('.review-content [data-do=inspectProduct]').length===3,'prioritized review sheet');
        };
        await open();
        if(disk.basket.length||!$('.review-content .review-row').textContent.includes('build-42/node_modules'))throw new Error('initial review');
        await shot('review-list');
        if(!$('.review-content .review-label small').textContent.includes('修改'))throw new Error('missing dependency age');
        const press=name=>{
          const key=disk.view.products.items.find(x=>x.path.startsWith(name+'/')).key;
          $('#modal [data-id="'+key+'"][data-do=inspectProduct]').click();
        };
        press('preview');
        await wait(()=>$('#inspection .holder code')?.textContent.includes('PID '),'nested holder identified');
        if($$('#inspection .holder').length!==1 || /TaskFoot/i.test($('#inspection .holder b').textContent))throw new Error('probe reported itself as a lock holder');
        if($('#approve')||dialog.dataset.ticket)throw new Error('busy item got confirmation');
        await shot('review-in-use');
        $('#modal [data-do=reviewList]').click();
        await wait(()=>$('.review-content'),'back to list');
        press('sandbox');
        await wait(()=>$('#inspection .notice')?.textContent.includes('锁文件'),'missing rebuild evidence');
        if($('#approve')||dialog.dataset.ticket)throw new Error('no lockfile got confirmation');
        $('#modal [data-do=reviewList]').click();
        await wait(()=>$('.review-content'),'review again');
        $('.review-content [data-do=pickRegular]').click();
        await wait(()=>disk.basket.length===1&&$('#modal [data-do=previewBasket]'),'add ordinary file only');
        $('.review-content [data-do=pickRegular]').click();
        await wait(()=>!disk.basket.length&&!$('#modal [data-do=previewBasket]'),'unmark ordinary file');
        press('build-42');
        await wait(()=>$('#inspection')&&$('#approve')?.disabled,'no preapproved folder');
        await shot('review-inspected');
        const ticket=dialog.dataset.ticket;
        $('#modal [data-do=reviewList]').click();
        await wait(()=>$('.review-content')&&!dialog.dataset.ticket,'cancel confirmation');
        if(await request('confirm',{ticket,approved:true}).then(()=>true,()=>false))throw new Error('cancelled ticket accepted');
        if((await request('vault')).entries.length)throw new Error('preview moved data');
        press('build-42');
        await wait(()=>$('#approve')?.disabled,'fresh confirmation gate');
        $('#ack').click();$('#approve').click();
        await wait(()=>ui.page==='vault'&&$('.vault-item')&&vault.entries[0]?.recovery,'isolated one dependency only');
        if(disk.view||vault.entries.length!==1)throw new Error('stale view or extra hold');
        await actions.discard(0);
        if(!$('#approve')?.disabled)throw new Error('discard bypass');
        dialog.close();await pause(90);
        await actions.restore(0);
        if(!$('#approve')?.disabled)throw new Error('restore bypass');
        $('#ack').click();$('#approve').click();
        await wait(()=>$('.vault-start')&&vault.entries.length===0,'restored out of persistent storage');
        openPage('disk',root);
        await wait(()=>disk.view?.logical===initial&&disk.view.products.items.length===3,'restored original bytes and list');
        actions.viewMode('large');
        await open();
        $('#modal details:last-of-type summary').click();
        $('#modal [data-do=explainItem][data-id="'+disk.view.rows.find(r=>r.name==='build-42').key+'"]').click();
        await wait(()=>$('#modal .rationale [data-do=inspectProduct]'),'parent explanation from largest-file view');
      }
      if(['history','disk','cart'].includes(boot.suite)){
        if(ui.page!=='disk')openPage('disk');
        await wait(()=>$('.dropzone'),'disk shortcuts');
        if(await request('sample')!==null)throw new Error('sample active outside overview');
        result.checks.push('live polling gated off page');
        await shot('places');
        if(boot.suite==='disk')await walkPage('places',2);
        const root=boot.suite==='cart'?disk.places.temp.replace(/\\$/,''):boot.cwd+'\\scratch';
        if(boot.suite==='cart'&&!root.endsWith('\\taskfoot-cart-'+boot.cwd.split('\\').pop()))throw new Error('missing synthetic cart directory');
        if(disk.places.temp.replace(/\\$/,'').toLowerCase()!==root.toLowerCase())throw new Error('test TEMP was not redirected');
        await scanFolder(root);
        await wait(()=>$('#map rect'),'NTFS treemap');
        if(disk.view.rows.length<6) throw new Error('missing scan data');
        await shot('space');
        if(boot.suite==='disk')await walkPage('space',4);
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
          if(switchingHome||disk.basket.length!==2)throw new Error('left with selections');
          result.checks.push('home request keeps the basket');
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
        const frame=async()=>({
          viewport:[innerWidth,innerHeight,devicePixelRatio],
          compact:ui.compact,suspended:ui.suspended,hidden:document.hidden,
          parent:await request('test_frame')
        });
        result.tray={original:await frame()};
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
        result.tray.small=await frame();
        await actions.expandTray();
        // A transient first resize can still use the previous monitor's
        // rasterization scale. Verify the settled layout after the callback.
        await pause(450);
        try{
          await wait(()=>!ui.compact&&!ui.suspended&&innerWidth===fullWidth&&
            innerHeight===result.tray.original.viewport[1]&&
            devicePixelRatio===result.tray.original.viewport[2],'restore size after compact');
        }finally{
          result.tray.restored=await frame();
        }
        if(result.tray.original.parent.some((v,i)=>result.tray.restored.parent[i]!==v)){
          throw new Error('native window size after compact');
        }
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
        if($('#lite-home')||boot.legacyHome||!$('#welcome'))throw new Error('unexpected home switch');
        document.body.dispatchEvent(new KeyboardEvent('keydown',{bubbles:true,key:'F6'}));
        if(switchingHome)throw new Error('F6 switched the default overview');
        $('#welcome [data-do=dismissWelcome]').click();
        await wait(()=>!$('#welcome')&&!welcomeTip(),'dismissible starter tip');
        document.body.dispatchEvent(new KeyboardEvent('keydown',{bubbles:true,key:'F1'}));
        await wait(()=>$('#guide-topic')?.dataset.topic==='live','F1 opens the relevant topic');
        for(const id of ['disk','vault','history','live']){
          $('[data-do=guideTopic][data-id='+id+']').click();
          await wait(()=>$('#guide-topic')?.dataset.topic===id,'switch guide to '+id);
          if($$('#guide-topic li').length!==3||dialog.scrollWidth>dialog.clientWidth+1||
            $$('#guide-topic .btn').some(el=>el.getBoundingClientRect().bottom>dialog.getBoundingClientRect().bottom+1))throw new Error('small guide layout');
        }
        await shot('guide-small');
        dialog.close();
        await walkPage('live',boot.platform==='windows'?5:3,2);
        actions.about();
        $('[data-do=guideGo][data-id=example]').click();
        await wait(()=>dialog.open&&$('#example-plan')&&!$('#example-plan').hidden,'guide opens a preview only');
        if(ui.running.size)throw new Error('guide started a command');
        actions.close();
        $('#about').click();
        await wait(()=>$('#guide-topic'),'reopen guide after cancelling');
        $('[data-do=guideGo][data-id=live]').click();
        await wait(()=>!dialog.open&&document.activeElement===$('#live-search'),'focus real search without running');
        const epoch=ui.epoch, active=ui.running.size;
        actions.launch();
        const draft=$('#launch-form').elements.label;
        draft.value='preserve draft';
        await request('test_graphics_fault');
        await wait(()=>ui.graphicsFailed,'graphics event delivered');
        await request('test_graphics_fault');
        if(!dialog.open||draft.value!=='preserve draft'||ui.epoch!==epoch||ui.running.size!==active)
          throw new Error('graphics event changed an action or a draft');
        actions.close();
        await pause(40);
        actions.about();
        if(!dialog.textContent.includes('图形进程曾意外退出')||!dialog.textContent.includes('最小化时将保留页面')||
            dialog.textContent.includes('软件绘制测试版')!==!!boot.softwareTest)throw new Error('graphics help');
        actions.close();
        result.checks.push('graphics recovery preserves work and identifies the test build');
      }
    }catch(e){result.errors.push(String(e)+' '+String(e.stack||'').slice(0,350))}
    end();
  });

  // Exercise the actual rendering path without waiting two seconds per
  // synthetic reading. GC is only used to compare retained objects here.
  async function counters(){
    await pause(60);
    await request('memory_probe','gc');
    const heap=await request('memory_probe','heap');
    const dom=await request('memory_probe','nodes');
    if(!Number.isFinite(heap.usedSize)||!Number.isFinite(dom.nodes))throw new Error('missing renderer counters');
    return {...heap,...dom,elements:document.getElementsByTagName('*').length,
      points:[...live.paths.values()].reduce((s,v)=>s+v.points.length,0),streams:live.paths.size};
  }
  async function measureNavigation(wait){
    // Only the embedded sample and the test runner's private scratch folder.
    await wait(()=>$('.vault-start')&&pending.size===0,'settled on empty test vault');
    const start=performance.now();
    openPage('disk',boot.cwd+'\\scratch');
    await wait(()=>disk.view?.rows?.length&&disk.observer&&!disk.job,'open synthetic disk view');
    result.memory.firstDiskMs=Math.round(performance.now()-start);
    actions.launch();
    await actions.fillExample();
    if($('#example-plan').hidden||!$('#launch-form').elements.command.value.endsWith('taskfoot-gui.exe" --memory-example'))throw new Error('expected built-in example');
    $('#launch-form').requestSubmit();
    await wait(()=>ui.page==='history'&&historyPage.run,'start synthetic bill for navigation');
    const run=historyPage.run;
    await wait(()=>!ui.running.has(run)&&historyPage.details?.resources?.trace?.provisional===false&&$('#plot .series'),'completed chart fixture');
    const until=async(test,label)=>{
      const end=performance.now()+3000;
      while(!test()){
        if(performance.now()>end||result.errors.length)throw new Error(label);
        await pause(10);
      }
    };
    const pass=async()=>{
      openPage('disk');
      if(!disk.observer||historyPage.observer||historyPage.details||historyPage.list.length||historyPage.report)throw new Error('retained receipt on disk page');
      actions.palette();
      if(!finder.open)throw new Error('missing palette');
      finder.close();
      await until(()=>finder.childElementCount===0,'retained palette results');
      live.paused=true;
      openPage('live');
      if(disk.observer||canReleaseOverview())throw new Error('retained disk map or ignored navigation');
      const started=performance.now();
      openPage('history',{run});
      await until(()=>historyPage.observer&&$('#plot .series'),'receipt failed to repaint');
      const elapsed=performance.now()-started;
      actions.billMemory('working');actions.billMemory('private');
      openPage('vault');
      await until(()=>$('.vault-start')&&!pending.size,'pending work after navigation');
      if(historyPage.observer||historyPage.details||historyPage.list.length||live.data||disk.observer)throw new Error('retained offscreen data');
      return elapsed;
    };
    for(let i=0;i<3;i++)await pass();
    const samples=[await counters()],timings=[];
    for(let batch=0;batch<3;batch++){
      stage('navigation batch '+batch);
      for(let i=0;i<10;i++)timings.push(await pass());
      samples.push(await counters());
    }
    timings.sort((a,b)=>a-b);
    result.memory.navigation={cycles:timings.length,samples,billMedianMs:Math.round(timings[15])};
    const first=samples[0];
    if(samples.some(s=>s.nodes>first.nodes+128||s.documents!==first.documents||
       s.jsEventListeners>first.jsEventListeners+4||s.usedSize>first.usedSize+2*1048576))throw new Error('retained views after repeated navigation');
    result.checks.push('30 navigation cycles release charts, palettes and observers');
  }
  async function measureMemory(wait,source,pause,result){
    live.grouped='tree';liveToolbar();
    if(!canReleaseOverview())throw new Error('fresh overview cannot park');
    const blocks=(target,key,value)=>{
      const old=target[key];
      target[key]=value;
      try{if(canReleaseOverview())throw new Error('discarded '+key)}
      finally{target[key]=old}
    };
    blocks(ui,'epoch',3);
    blocks(ui,'graphicsFailed',true);
    result.checks.push('a recovered graphics fault prevents automatic view recreation');
    blocks(ui,'running',new Set(['synthetic']));
    blocks(trayState,'on',true);
    blocks(disk,'job',1);
    blocks(disk,'basket',[{}]);
    blocks(balance,'daily',true);
    blocks(live,'paused',true);
    blocks(live,'open',new Set(['synthetic']));
    blocks(live,'filter','web');
    blocks(live,'order','cpu');
    blocks(live,'ascending',true);
    blocks(live,'query','node');
    blocks($('#live-search'),'value','draft');
    pending.set(-1,{op:'sample'});
    if(!canReleaseOverview())throw new Error('read-only sample prevented standby');
    pending.set(-1,{op:'launch'});
    if(canReleaseOverview())throw new Error('launch in flight');
    pending.delete(-1);
    actions.launch();
    $('#launch-form input[name=command]').value='draft';
    if(canReleaseOverview())throw new Error('dropped command draft');
    dialog.close();
    await pause(40);
    result.checks.push('standby excludes user edits, dialogs, tray, navigation and active tasks');
    live.paused=true;
    clearTimeout(live.timer);
    live.grouped='flat';
    liveToolbar();
    live.paths.clear();live.open.clear();
    const rows=Array.from({length:96},(_,i)=>({
      name:source[i%source.length].name,group:source[i%source.length].group,
      started:55000000+i,pid:90000+i,cpu:0,bytes:0,delta:null
    }));
    const data={...live.data,count:rows.length,rows};
    live.data=data;
    let offset=0;
    const advance=()=>{
      const n=++offset;
      for(let i=0;i<rows.length;i++){
        const r=rows[i],bytes=(146-i)*1048576+((n+i)%8)*65536;
        r.delta=bytes-r.bytes;r.bytes=bytes;r.cpu=(i+n)%5/10;
      }
      trackWaves(data,n*2000);
      data.sum=rows.reduce((s,r)=>s+r.bytes,0);data.cpu=18+n%8;
      live.samples.push({cpu:data.cpu,used:data.used,sum:data.sum});
      if(live.samples.length>32)live.samples.shift();
      liveSummary(data);
      liveRows();
    };
    stage('renderer warmup');
    for(let i=0;i<36;i++)advance();
    const samples=[await counters()];
    let changed=0;
    const mutations=new MutationObserver(list=>{
      for(const m of list)if(m.target.id==='live-list')changed+=m.addedNodes.length+m.removedNodes.length;
    });
    mutations.observe($('#live-list'),{childList:true});
    const duration=[];
    for(let batch=0;batch<3;batch++){
      stage('render batch '+batch);
      for(let i=0;i<100;i++){
        const t=performance.now();
        advance();
        duration.push(performance.now()-t);
        if(i%8===7)await pause(6);
      }
      samples.push(await counters());
    }
    mutations.disconnect();
    duration.sort((a,b)=>a-b);
    result.memory={samples,changed,ticks:duration.length,rows:rows.length,
      medianMs:duration[150],p95Ms:duration[284]};
    await wait(()=>samples.every(s=>s.streams<=rows.length*3&&s.points<=s.streams*32),'bounded live series');
    await wait(()=>samples.at(-1).documents<=samples[0].documents+1&&
      samples.at(-1).nodes<=samples[0].nodes+128,'no accumulating detached process lists');
    await wait(()=>samples.at(-1).usedSize<=samples[0].usedSize+2*1048576,'retained heap within 2 MiB of warmup');
    await wait(()=>pending.size===0,'no pending IPC after stress');
    if(changed!==0)throw new Error('stable process rows recreated');
    result.checks.push('stable process list reuses visible rows');
    // Exercise the full native cap without launching 2048 real processes.
    rows.length=0;
    for(let i=0;i<2048;i++)rows.push({
      name:'node.exe',group:'node',pid:5000+i,started:100000+i,cpu:0,delta:0,bytes:(4096-i)*1000
    });
    data.count=rows.length;
    const render=()=>{
      trackWaves(data,++offset*2000);
      liveRows();
    };
    render();
    const area=$('#body'),list=$('#live-list');
    const firstPid=()=>$('.proc.line small')?.textContent;
    await wait(()=>firstPid()==='5000'&&$$('.proc.line').length<96,'2048 rows use bounded DOM');
    // Fill every retained series. A single frame underestimates the cost of
    // 60 seconds of history when most processes have no visible DOM nodes.
    for(let i=0;i<40;i++){
      for(const r of rows)r.bytes+=1024;
      render();
      if(i%5===4)await pause(6);
    }
    result.memory.dense=await counters();
    if(result.memory.dense.points!==result.memory.dense.streams*30)throw new Error('incomplete 60-second histories');
    result.checks.push('2048 processes retain one rolling minute');
    area.scrollTop=area.scrollHeight;
    await wait(()=>$$('.proc.line small').at(-1)?.textContent==='7047','scroll to last process');
    await request('resize');await pause(160);
    area.scrollTop=area.scrollHeight;
    await wait(()=>$$('.proc.line small').at(-1)?.textContent==='7047','last process after compact resize');
    actions.order('bytes');
    area.scrollTop=0;
    await wait(()=>firstPid()==='7047','reverse ordering after virtualization');
    live.query='6391';liveRows();
    await wait(()=>firstPid()==='6391'&&$$('.proc.line').length===1,'search outside viewport');
    const hit=rows[1391],prior=hit.selfKey;
    hit.started++;
    render();
    if(live.paths.has(prior)||live.paths.get(hit.selfKey)?.points.length!==1)throw new Error('PID reused an old wave');
    hit.started=0;
    render();render();
    if(live.paths.get(hit.selfKey)?.points.length!==1)throw new Error('unknown identity accumulated growth');
    result.checks.push('new and unknown process identities reset trends');
    live.query='';live.grouped='app';
    liveRows();
    const parent=$('.proc.expandable');
    parent.focus();
    parent.click();
    await wait(()=>document.activeElement===parent&&parent.getAttribute('aria-expanded')==='true'&&$('.proc.sub'),'keyboard focus and expanded children');
    area.scrollTop=area.scrollHeight;
    await wait(()=>$$('.proc.sub').at(-1)?.textContent.includes('PID 5000'),'scroll through 2048 sub-rows');
    if(list.pool.size>=96)throw new Error('virtual row cache exceeds viewport');
    const tiny=rows.slice(0,2),[a,b]=tiny;
    live.paths.clear();live.times=[];
    for(const t of [0,2000,4500,7000,9000,12000,16000,20000,25000,30000,35000,40000,45000,50000,55000,59000,61100]){
      a.bytes=t*1024;
      trackWaves({rows:t<55000?[a]:tiny},t);
    }
    const pointsFor=k=>live.paths.get(k)?.points;
    if(live.times[0]!==2000||pointsFor(a.selfKey)[0]!==2048000||pointsFor(b.selfKey).length!==3||
       pointsFor('node').length!==3)throw new Error('misaligned wave after late join');
    const cell=document.createElement('span');
    paintWave(cell,b.selfKey);
    if(!cell.title.startsWith('6 秒内')||!cell.querySelector('polyline').getAttribute('points').startsWith('88.24,'))throw new Error('late wave uses earlier timestamps');
    trackWaves({rows:[b,a]},63000);
    if(pointsFor('node').length!==4)throw new Error('order changed series identity');
    trackWaves({rows:[a]},69600);
    if(live.times.length!==1||pointsFor('node').length!==1||live.samples.length)throw new Error('stale trend after suspend');
    result.checks.push('shared clock respects late arrivals, reordered members, 60-second expiry and gaps');
    openPage('vault');
    if(list.pool||list.view||live.paths.size||live.times.length||live.data||live.samples.length)throw new Error('retained live page state');
    result.checks.push('discard live page after navigation');
  }
})();
