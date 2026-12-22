'use strict';
const historyPage={
  mode:'detail',list:[],filter:'all',query:'',run:null,details:null,member:null,memory:'private',disk:'allocated_bytes',
  token:0,timer:null,observer:null,measuring:null,workspace:null,bill:false,refreshing:false,report:null,wasLive:false
};
const outcomes={succeeded:'正常结束',failed:'执行失败',stopped:'已停止',interrupted:'已中断',running:'追踪中',unfinished:'未结算'};
const sources={command:'命令',orca:'Orca',codex:'Codex'};
const trends={growing:'持续增长',rising_floor:'低位逐次抬升',slow_rise:'缓慢增长',high_plateau:'增长后趋稳',declined:'已经回落',stable:'相对稳定',variable:'有波动',insufficient:'样本较少'};
const activeRow = r=>ui.running.has(r.run_id)||r.resources?.provisional||r.outcome==='running';
// The two-second snapshot is permanent evidence, including its safety holds.
// For the visible status, prefer the end of the trace. A missing last count
// cannot turn the earlier count into a live process list.
function processStatus(r){
  const count=r.resources?r.resources.last_process_count:r.remaining;
  if(count>0)return r.resources?'末次仍运行':'初查有留存';
  if(r.remaining>0)return count===0?'后来已退出':'末次未知';
  return '';
}
function warningRow(r){
  const a=r.resources;
  const observed=a?a.last_process_count:r.remaining;
  return !activeRow(r)&&(r.outcome!=='succeeded'||observed>0||observed==null&&r.remaining>0||
    a?.growing_at_end>0||a?.slow_rise_at_end>0||a?.rising_floor_at_end>0||a?.growth_before_exit||
    a?.complete===false||r.temp?.complete===false||r.work?.complete===false);
}
function statusRow(r){
  if(activeRow(r))return '追踪中';
  const a=r.resources;
  if(a?.slow_rise_at_end)return '内存慢涨';
  if(a?.growing_at_end||a?.rising_floor_at_end)return '内存增长';
  if(a?.growth_before_exit)return '曾有增长';
  if(r.outcome!=='succeeded')return outcomes[r.outcome]||'未知';
  if(r.temp?.complete===false||r.work?.complete===false)return '扫描不完整';
  if(a?.complete===false&&a.last_process_count!=null)return '采样不完整';
  if(processStatus(r))return processStatus(r);
  if(a?.complete===false)return '采样不完整';
  return outcomes[r.outcome]||'未知';
}
const shortSource=row=>sources[row.source]||'任务';
function filters(){
  const h=historyPage;
  return h.list.filter(r=>{
    if(h.filter==='abnormal'&&!warningRow(r))return false;
    if(h.filter==='command'&&r.source!=='command')return false;
    return !h.query||`${r.label} ${shortSource(r)} ${r.run_id}`.toLowerCase().includes(h.query);
  });
}
function preventionCard(d){
  const g=d.prevention,c=d.closeout;
  if(!g&&!c)return '';
  const lines=[],amount=n=>Number.isFinite(n)?size(n):'未量完';
  if(g){
    const low=Number.isFinite(g.free_after_bytes)&&g.free_after_bytes<g.min_free_gib*1073741824;
    lines.push(`<p class="prose">${esc(g.drive)} 盘 · ${g.relocated?'指定存储区':'默认位置'} · 启动时可用 ${amount(g.free_before_bytes)}，结束时 ${amount(g.free_after_bytes)}</p>`);
    if(low)lines.push('<p class="notice">余量已低于启动门槛，请先核对磁盘占用。</p>');
    if(g.reuse_cargo)lines.push(`<p class="prose">Cargo 项目缓存 ${amount(g.cache_before_bytes)} → ${amount(g.cache_after_bytes)} · 共享保留，单独统计</p>`);
  }
  if(c&&d.row.source==='command'){
    const why=d.holds?.[0]?' · '+d.holds[0]:'';
    const text={
      empty:'本次临时目录与工作目录没有留下文件。',
      review:'请打开目录核对成果和未分类文件，确认用途前保留。',
      check_cache:amount(c.cache_review_bytes)+' 缓存可复核。点「检查缓存」查看能否先隔离。',
      keep:'先保留这次的文件'+why
    }[c.advice];
    if(text)lines.push(`<p class="prose">${esc(text)}${c.protected_bytes>0?' · 受保护 '+amount(c.protected_bytes):''}</p>`);
  }
  if(!lines.length)return '';
  return `<section class="panel block guard-receipt"><h3>${g?'存储防护':'收尾检查'}</h3>${lines.join('')}</section>`;
}

function receiptList(){
  const h=historyPage;
  if(!$('#records'))return;
  const list=filters();
  const node=$('#records');
  const scroll=node.scrollTop;
  const html=list.map(r=>`<button class="receipt" data-do="receipt" data-id="${esc(r.run_id)}" aria-current="${h.run===r.run_id}">
     <span class="split"><b class="ellipsis" title="${esc(r.label)}">${esc(r.label)}</b><small>${r.source==='command'?'程序':r.label===shortSource(r)?'会话 · '+esc(r.run_id.slice(0,6)):shortSource(r)}</small></span>
     <span class="split"><span class="${warningRow(r)?'warning':activeRow(r)?'positive':'muted'}">${esc(statusRow(r))}</span>
     <span title="${esc(r.started_at)}">${dateText(r.started_at)}</span></span></button>`).join('')||
     `<p class="muted mini no-record">${h.filter==='abnormal'?'没有需要关注的任务':'没有匹配的任务'}</p>`;
  if(node.contents!==html){node.innerHTML=html;node.contents=html;node.scrollTop=scroll}
  const f=h.report;
  $('#history-foot').textContent=`${list.length}${f?.found>list.length?' / '+num(f.found):''} 条${f?.invalid?' · '+f.invalid+' 条无法读取':''}`;
}
function renderNav(){
  const h=historyPage;
  $('#book-filter').innerHTML=tabs('billFilter',{all:'全部',abnormal:'需关注',command:'程序'},h.filter)+search('find-task','搜索名称或编号',h.query);
  $('#find-task').oninput=e=>{h.query=e.target.value.toLowerCase().trim();chooseFirst()};
  receiptList();
}
// A disconnected observer can still hold the old SVG and all its samples
// through the paint closure if the page retains the observer itself.
function releaseChart(){
  historyPage.observer?.disconnect();
  historyPage.observer=null;
}
function firstProgram(title){
  const demo=boot.platform==='windows';
  return empty('history',title,'从「启动追踪」运行程序，就能看到内存曲线和留下的文件。'+(demo?'先试试内置示例，无需填写命令。':''),
    demo?action('tryExample','预览 10 秒示例','play','primary'):launchBtn());
}
function chooseFirst(){
  const list=filters(),h=historyPage;
  if(list.length===0){
    clearTimeout(h.timer);cancelMeasure();releaseChart();h.token++;h.run=null;h.details=null;
    $('#receipt-body').innerHTML=h.filter==='command'&&!h.query?
      firstProgram('最近没有程序账单'):empty('search','没有匹配的任务','试试其他关键词，或清除筛选。',action('allBills','查看全部'));
    receiptList();return;
  }
  if(!list.some(r=>r.run_id===h.run))actions.receipt(list[0].run_id);
  else receiptList();
}
async function reloadHistory(options={}){
  const h=historyPage;
  const epoch=ui.epoch;
  try{
    const report=await request('history');
    if(epoch!==ui.epoch||ui.page!=='history')return;
    h.list=report.rows;h.report=report;
    const first=options.run||filters()[0]?.run_id;
    if(!h.list.length&&!options.run){
      h.run=null;
      $('#body').innerHTML=`<section class="panel intro">${firstProgram('还没有任务账单')}</section>`;
      return;
    }
    $('#body').innerHTML=`<section class="receipts">
      <div class="index panel"><div id="book-filter"></div><div id="records"></div><small id="history-foot"></small></div>
      <div id="receipt-body"></div>
    </section>`;
    renderNav();
    if(first)actions.receipt(first,null,null,!!options.bill,!!options.inspectCache);
    else chooseFirst();
  }catch(err){
    if(epoch===ui.epoch)$('#body').innerHTML=empty('alert','任务历史无法读取',err.message,action('refreshHistory','重试','refresh'));
  }
}
async function refreshBook(){
  const h=historyPage, epoch=ui.epoch;
  if(h.refreshing||h.measuring||ui.page!=='history')return;
  if(!$('#records')){openPage('history',{run:h.run,bill:h.bill});return}
  h.refreshing=true;
  try{
    const report=await request('history',{seen:h.report?.revision});
    if(epoch!==ui.epoch)return;
    if(report){
      h.report=report;h.list=report.rows;
      if(!h.run){
        chooseFirst();
        return;
      }
      receiptList();
    }
    if(h.run&&!h.measuring)await fetchDetails(h.run,false,true);
  }catch(e){
    if(epoch===ui.epoch)fail(e);
  }finally{
    if(epoch===ui.epoch)h.refreshing=false;
  }
}
function cancelMeasure(){
  const h=historyPage;
  if(h.measuring)request('cancel',h.measuring.id).catch(()=>{});
  h.measuring=null;
}
function schedule(id){
  const h=historyPage;
  clearTimeout(h.timer);
  if(ui.page==='history'&&!ui.compact&&!ui.suspended&&!document.hidden&&h.run===id)
    h.timer=setTimeout(()=>fetchDetails(id,false,true),1700);
}
async function fetchDetails(id,now=false,refresh=false){
  const h=historyPage;
  if(ui.page!=='history'||h.run!==id||!$('#receipt-body'))return;
  const token=++h.token;
  clearTimeout(h.timer);
  // F5 must keep the requested ID, even if it has fallen out of the recent
  // window. Fetch it directly and pin its row only after a successful read.
  const canReuse=refresh&&!now&&h.details&&h.wasLive===ui.running.has(id)&&
    h.list.some(r=>r.run_id===id)&&$('#receipt-body .bill-title');
  const requestTrace=request('trace',{run:id,now,seen:canReuse?h.details.revision:null});
  if(now){
    h.measuring=requestTrace;
    if($('#measure-action'))$('#measure-action').innerHTML=action('cancelMeasure','停止复测','close','tight');
  }
  try{
    const details=await requestTrace;
    if(token!==h.token||ui.page!=='history')return;
    if(!details){
      if(activeRow(h.details.row)||h.details.resources?.collecting)schedule(id);
      return;
    }
    const row=details.row;
    h.wasLive=ui.running.has(id);
    h.details=details;
    const index=h.list.findIndex(r=>r.run_id===id);
    if(index<0)h.list.unshift(row);else h.list[index]=row;
    const live=activeRow(row)||details.resources?.collecting;
    title(live?'running':'history');
    receiptList();
    renderDetails(refresh);
    if(live)schedule(id);
    if(now)$('#current')?.scrollIntoView({behavior:'smooth',block:'nearest'});
  }catch(err){
    if(token!==h.token||ui.page!=='history')return;
    const running=ui.running.has(id);
    if(now&&h.details){fail(err);renderDetails(true)}
    else{
      releaseChart();h.details=null;h.plan=[];
      $('#receipt-body').innerHTML=running?loading('正在登记任务…'):empty('alert','还没有完整账单',err.message,action('reloadOne','重新读取','refresh'));
    }
    if(running)schedule(id);
  }finally{
    if(h.measuring===requestTrace)h.measuring=null;
  }
}
function noteSignal(s){
  if(!s)return '';
  const before=s.present_at_end===false?'退出前私有内存':'私有内存';
  if(s.trend==='declined'&&Number.isFinite(s.max_bytes)&&s.max_bytes>s.last_bytes){
    return `${before}从 ${size(s.max_bytes)} 回落至 ${size(s.last_bytes)}`;
  }
  const reason=trends[s.trend]||'样本较少';
  const growth=s.slow_rise||s.floor_rise;
  const data=growth?.minima_bytes;
  let evidence=Array.isArray(data)?` · 各段低点 ${data.map(n=>size(n)).join(' → ')}`:` · ${size(s.first_bytes)} → ${size(s.last_bytes)}`;
  if(s.trend==='insufficient')evidence=` · ${s.samples} 个样本`;
  return before+reason+evidence;
}
function gitRefPills(g){
  if(!g)return '';
  const items=[`<span class="tag mono">${icon('branch',12)}${esc(g.branch||'游离 HEAD')} @ ${esc(g.head)}</span>`];
  const base=g.base||'基准';
  if(g.behind>0)items.push(`<span class="tag warn">落后 ${esc(base)} ${num(g.behind)} 版</span>`);
  else if(g.base&&g.behind===0&&g.ahead===0)items.push(`<span class="tag good">与 ${esc(base)} 同步</span>`);
  if(g.ahead>0)items.push(`<span class="tag">领先 ${esc(base)} ${num(g.ahead)} 版</span>`);
  if(g.upstream_gone)items.push('<span class="tag warn">远程上游已删</span>');
  return `<div class="git-ref-bar">${items.join('')}</div>`;
}
// Automatic sessions register folders only. Treat missing, incomplete and
// empty snapshots as different states, and do not add up possible hard links.
function sessionDetails(d,notes,expanded){
  const {row:r,resources:a}=d;
  const now=a?.current;
  const known=Number.isFinite(now?.logical_bytes);
  const folders=[['temp','临时文件'],['work','工作文件']];
  const recorded=folders.some(([key])=>r[key]?.complete);
  const shared=r.codex_turns?'同一会话的多次操作可能共用这些文件。':'这里只统计登记的两个目录，不含整个项目。';
  const context={
    interrupted:'会话已中断',unfinished:'没有收到结束记录',stopped:'会话已停止',failed:'会话执行失败',
    succeeded:'会话已结束',running:'会话仍在进行'
  }[r.outcome]||'状态未记录';
  let tip=recorded?'下方是当时的记录。':'当时没有完整记录。点「查看当前占用」重新测量。';
  if(now){
    tip=known?(now.shared?'存在硬链接，已合并去重，无法按目录拆分。':'显示本次测量的文件大小。'):
      now.warnings?.includes('permission_denied')?'没有读取权限，无法确认当前大小。':
      now.warnings?.includes('incomplete_scan')?'有文件未能读取，无法确认完整大小。':
      '无法核对目录。它可能已移动、被替换或无法访问。';
  }
  const rows=folders.map(([key,name])=>{
    const value=now?now[key+'_bytes']:r[key]?.logical_bytes;
    const text=now&&now.shared?'已合并':now&&!known?'无法测量':
      !now&&r[key]?.complete===false?'统计不完整':Number.isFinite(value)?size(value):'未记录';
    return `<div class="session-row"><span>${icon('folder',17)}${name}</span><b>${text}</b>
      ${boot.platform==='windows'?btn('taskPath','查看'+name+'的当前内容','right','plain tight',key,'查看文件'):''}</div>`;
  }).join('');
  return `<div class="bill-title split">
    <div><h2 class="ellipsis" title="${esc(r.label)}">${esc(r.label)}${r.label===shortSource(r)?' 会话':''}</h2>
      <p class="mini muted">${dateText(r.started_at)} · ${shortSource(r)} 自动登记 · ${esc(r.run_id.slice(0,8))}</p>${gitRefPills(r.git_ref)}</div>
    <span class="tag ${warningRow(r)?'warn':'good'}"><i class="dot"></i>${context}</span></div>
    ${preventionCard(d)}
    <section class="panel block session-folders">
      <div class="split"><h3>${now?'当前文件':'会话文件'}${known?' · '+size(now.logical_bytes):''}</h3>
        <div id="measure-action">${action('measure',now?'重新测量':'查看当前占用','refresh','primary')}</div></div>
      <p class="prose" role="status" ${now?'id="current"':''}>${tip}${shared}</p>
      ${rows}
      ${known?fileRanking(a.file_ranking?.files):''}
    </section>
    <div class="session-next"><span>${icon('live',18)}</span><div><h3>想看内存曲线？</h3>
      <p>自动登记只记录目录。用「启动追踪」运行程序，就能看内存变化和退出后仍在运行的进程。</p></div>
      ${boot.platform==='windows'?action('tryExample','预览 10 秒示例','play','tight'):action('about','查看指南','info','tight')}</div>
    <details class="panel block proof" ${expanded?'open':''}><summary>记录详情与限制${notes.length?' · '+notes.length+' 条提示':''}</summary>
      <div class="prose"><span class="selectable mono">${esc(r.run_id)}</span>
      ${r.git_after?`<p>Git ${esc(r.git_after)}</p>`:''}
      ${folders.map(([key,name])=>r[key]?`<p>当时的${name} ${size(r[key].logical_bytes)}${r[key].complete?'':'（统计不完整）'}</p>`:'').join('')}
      ${notes.map(n=>`<p>${esc(n)}</p>`).join('')}</div></details>`;
}
function fileRanking(files){
  return files?.length?`<div class="rank"><div class="split muted mini"><span>按当前文件分配量排行</span><span>分配量 / 文件大小</span></div>
      ${files.map(f=>`<div class="split"><span class="ellipsis selectable" title="${esc(f.path)}">${esc(f.path)}</span><span>${size(f.allocated_bytes)} / ${size(f.logical_bytes)}</span></div>`).join('')}</div>`:
    `<p class="prose">${Array.isArray(files)?'当前目录没有可列出的文件。':'本次未取得完整文件排行。'}</p>`;
}
function renderDetails(refresh=false){
  const h=historyPage,d=h.details;
  if(!d||!$('#receipt-body'))return;
  const {row:r,resources:a}=d;
  const pane=$('#receipt-body');
  const was=pane.scrollTop, pills=$('#pids')?.scrollLeft||0;
  const reason=[...new Set([...(d.holds||[]),...(d.notes||[])])].filter(Boolean);
  if(r.source!=='command'){
    releaseChart();
    pane.innerHTML=sessionDetails(d,reason,h.bill);
    if(refresh)pane.scrollTop=was;
    return;
  }
  const t=a?.trace,summary=a?.summary;
  const selected=h.member;
  const points=t?.points||[];
  const last=points.at(-1);
  const signals=summary?.signals||[];
  const running=activeRow(r)||a?.collecting;
  const tmp=last?.disk?.temp_bytes??(r.temp?.complete?r.temp.logical_bytes:null);
  const workingSet=h.memory==='working'&&boot.platform==='windows'&&points.length>0;
  const peak=workingSet?summary?.max_sampled_working_set_sum_bytes:summary?.max_sampled_private_bytes??summary?.max_rss??r.peak_commit_bytes;
  const remaining=summary?summary.last_process_count:r.remaining;
  const label=running?'追踪中':r.outcome==='succeeded'?statusRow(r):outcomes[r.outcome]||'状态未知';
  const marks=signals.filter(s=>['growing','slow_rise','rising_floor'].includes(s.trend));
  const mainSignal=selected==null?(marks.find(s=>s.present_at_end)||marks[0]||
    signals.find(s=>s.trend==='high_plateau')||signals.find(s=>s.trend==='declined')):signals.find(s=>s.instance===selected);
  const issue=marks.includes(mainSignal);
  const state=[Number.isFinite(r.elapsed_ms)?'耗时 '+duration(r.elapsed_ms):'程序追踪',r.exit_code==null?'':'退出码 '+r.exit_code].filter(Boolean).join(' · ');
  const stats=[
    [boot.platform!=='windows'?'根进程驻留峰值':workingSet?'采样工作集峰值':summary?.max_sampled_private_bytes!=null?'采样私有内存峰值':'峰值提交内存',size(peak),'memory'],
    [last?.disk?.temp_bytes!=null?'末次临时文件':'结算临时文件',size(tmp),'disk'],
    [summary?'末次仍在运行':'退出后初查',remaining==null?'未知':remaining===0?'0 个':`${remaining} 个`,'layers']
  ];
  const summaryText=running?'正在跟踪内存和目录变化':mainSignal?`${mainSignal.name||'进程'} ${mainSignal.pid} · ${noteSignal(mainSignal)}`:
    remaining>0?'当时仍有进程运行，先确认是否需要保留。':
    r.remaining>0&&remaining===0?'初查时还有进程运行，末次采样时已全部退出。':
    r.remaining>0&&remaining==null?'初查时还有进程运行，末次采样无法确认状态。':
    r.outcome==='unfinished'?'没有结束记录，请检查程序路径、权限或中断情况。':
    !points.length?'这条记录没有采样曲线。启动追踪后可查看变化。':
    Number.isFinite(summary?.observed_logical_delta_bytes)?`观察期间专用目录${summary.observed_logical_delta_bytes===0?'大小未变':'变化 '+diff(summary.observed_logical_delta_bytes)}`:'部分读数缺失，变化无法比较。';
  pane.innerHTML=`<div class="bill-title split"><div><h2 class="ellipsis" title="${esc(r.label)}">${esc(r.label)}</h2>
    <p class="mini muted">${dateText(r.started_at)} · ${esc(state)}</p>${gitRefPills(r.git_ref)}</div>
    <span class="tag ${running||!warningRow(r)?'good':'warn'}"><i class="dot"></i>${esc(label)}</span></div>
    <div class="panel receipt-sum">
      <div class="values">${stats.map(([name,value,sym])=>`<div><span class="label">${icon(sym,15)}${name}</span><strong>${esc(value==='—'?'未记录':value)}</strong></div>`).join('')}</div>
      <p class="sentence ${issue?'warning':''}">${icon(issue?'alert':'live',16)}<span>${esc(summaryText)}</span></p>
    </div>
    ${preventionCard(d)}
    ${r.recoverable_count>0?`<div class="panel block"><div class="split"><h3>任务缓存 · ${r.recoverable_count}</h3>${action('plan','检查缓存','vault','tight')}</div><div id="plan"></div></div>`:''}
    ${h.bill?receiptEvidence(d,reason,true):''}
    ${points.length?`<div class="panel trace">
      <div class="split trace-head"><h3>占用变化</h3>
        <div class="inline"><span id="trace-clock" class="mini muted"></span>
        ${boot.platform==='windows'?tabs('billMemory',{private:'私有内存',working:'工作集'},h.memory):''}</div></div>
      <div id="pids">${tabs('member',{total:'全部进程'},selected==null?'total':'')}
       ${signals.map(s=>`<button type="button" data-do="member" data-id="${s.instance}" aria-pressed="${selected===s.instance}" title="${esc(noteSignal(s))}">
        ${marks.includes(s)?'<i class="dot warning"></i>':''}<span class="ellipsis">${esc(s.name||'进程')}</span> ${s.pid}</button>`).join('')}
      </div>
      <div id="plot" role="group" aria-label="内存及磁盘采样，左右键移动读数" tabindex="0"></div>
      <div class="split chart-foot"><small>${points.length} 个采样点${summary?.last_after_ms!=null?' · 退出后观察 '+duration(summary.last_after_ms):''}</small>
        ${tabs('billDisk',{allocated_bytes:'分配量',logical_bytes:'文件大小'},h.disk)}</div>
      </div>`:''}
    ${directoryDetails(r,a,running)}
    ${!h.bill?receiptEvidence(d,reason,false):''}`;
  if(refresh){pane.scrollTop=was;$('#pids')?.scrollTo(pills,0)}
  releaseChart();
  if(points.length){
    const node=$('#plot');
    let width;
    const paint=()=>{
      if(!node.isConnected||width===node.clientWidth)return;
      width=node.clientWidth;
      plotTrace(t,h.member,h.disk,workingSet);
    };
    h.observer=new ResizeObserver(paint);
    h.observer.observe($('#plot'));
    paint();
  }
}
function directoryDetails(row,a,running){
  const summary=a?.summary;
  const last=a?.trace?.points.at(-1)?.disk;
  const measure=a?.current;
  const files=a?.file_ranking?.files;
  const dirs=[['temp','临时目录'],['work','工作目录']];
  const parts=dirs.map(([key,name])=>{
    const before=last?.[key+'_bytes']??(row[key]?.complete?row[key].logical_bytes:null);
    const delta=summary?.observed_directory_delta?.[key];
    const trend=summary?.directory_trends?.[key];
    const growth=trend?.largest_allocation_growth||trend?.largest_file_growth;
    const physical=!!trend?.largest_allocation_growth;
    return `<div class="dirline"><div class="split"><span class="inline">${icon('folder',16)}${name}</span><span class="mini muted">${delta?'期间 '+diff(delta.logical_bytes):''}</span>
     <span class="inline"><b>${size(before)}</b>${boot.platform==='windows'?btn('taskPath','查看当前目录','right','tight plain',key):''}</span></div>
     ${growth?`<small>${atTime(growth.from_ms)} – ${atTime(growth.to_ms)} · ${physical?'分配量':'文件'}增长最多 ${diff(growth.change[physical?'allocated_bytes':'logical_bytes'])}</small>`:''}</div>`;
  }).join('');
  const compared=measure?`<div class="current" id="current"><h3>当前占用</h3>
    <p class="prose">分配量 ${size(measure.allocated_bytes)} · 文件 ${size(measure.logical_bytes)} · ${a.logical_delta_bytes==null?'与末次采样不可比较':'比末次采样 '+diff(a.logical_delta_bytes)}</p>
    ${a.directory_delta?`<p class="mini muted">临时目录 ${diff(a.temp_delta_bytes)} · 工作目录 ${diff(a.work_delta_bytes)}</p>`:''}
    ${fileRanking(files)}</div>`:'';
  return `<div class="panel block dirs">
    <div class="split"><h3>专用目录</h3><div id="measure-action">${!running?action('measure','复测当前占用','refresh','tight'):''}</div></div>
    ${parts}${compared}
    ${boot.platform==='windows'&&row.source==='command'&&!running?`<div class="split"><span class="mini muted" id="check-result">仅统计登记范围内的文件</span>${action('verify','一键复测',null,'plain tight')}</div>`:''}
   </div>`;
}
function receiptEvidence(d,notes,expanded){
  const r=d.row;
  return `<details class="panel block proof" ${expanded?'open':''}><summary>账单依据${notes.length?' · '+notes.length+' 条提示':''}</summary>
    <div class="prose">
      <span class="selectable mono">${esc(r.run_id)}</span><br>
      ${shortSource(r)} · CPU 累计 ${duration(r.cpu_ms)} · 结算时峰值提交 ${size(r.peak_commit_bytes)} ${r.git_after?'· Git '+esc(r.git_after):''}
      ${r.git_ref?`<p>分支基准 ${esc(r.git_ref.branch||'游离 HEAD')} @ <span class="mono">${esc(r.git_ref.head)}</span>${r.git_ref.base?` · 相对 ${esc(r.git_ref.base)} 落后 ${num(r.git_ref.behind??0)} / 领先 ${num(r.git_ref.ahead??0)}`:''}${r.git_ref.upstream_gone?' · 远程上游已删':''}</p>`:''}
      <p>首次结算临时文件 ${size(r.temp?.logical_bytes)}${r.temp?.complete===false?'（未完整统计）':''}</p>
      ${r.remaining!=null?`<p>退出后 ${duration(d.recordedAfter)} 仍运行 ${r.remaining} 个进程</p>`:''}
      ${d.processes?.length?`<p>${d.processes.map(p=>`${esc(p.name||'进程')} (${p.pid})`).join('、')}${d.further?' 等':''}</p>`:''}
      ${notes.map(n=>`<p>${esc(n)}</p>`).join('')}
      <p>内存趋势用于定位可疑增长，单次曲线不能证明泄漏。历史进程状态以采样时刻为准。</p>
      ${boot.platform==='windows'?'<p>趋势判断采用私有提交。工作集表示驻留的内存页，进程合计可能重复计算共享页。</p>':''}
    </div></details>`;
}

views.history={
  enter(options={}){
    const h=historyPage;
    h.mode=options.mode|| (options.run?'detail':h.mode);
    if(options?.run&&!options.keep){h.filter='all';h.query='';activity.day=null}
    heading('任务账单',tabs('historyMode',{detail:'明细',activity:'时间轴'},h.mode),btn('refreshHistory','刷新账单','refresh','plain')+launchBtn());
    $('#body').innerHTML=loading('正在读取本地账单…');
    if(h.mode==='activity')loadActivity();else reloadHistory(options);
  },
  leave(){
    const h=historyPage;
    h.token++;h.refreshing=false;clearTimeout(h.timer);cancelMeasure();releaseChart();
    h.details=null;h.report=null;h.list=[];h.plan=[];h.workspace=null;
  },
  finished({run}){
    if(historyPage.mode==='activity')loadActivity(true);
    else if(historyPage.run===run)fetchDetails(run,false,true);
    else toast('有任务结束，刷新可查看最新账单');
  },
  resume(){
    const h=historyPage;
    if(h.run&&(!h.details||activeRow(h.details.row)||h.details.resources?.collecting))fetchDetails(h.run,false,true);
  }
};
async function showPlan(){
  const h=historyPage,id=h.run;
  if(!$('#plan'))return;
  const box=$('#plan');
  box.innerHTML=loading('正在重新核对缓存与工作目录…');
  try{
    const entries=await request('plan',{run:id,cwd:h.workspace});
    box.innerHTML=entries.map((item,i)=>{
      const control=item.state==='eligible'?action('hold','隔离','vault','tight',i):
        item.state==='isolated'?action('nav','查看隔离项','next','tight','vault'):
        item.state==='workspace_changed'?action('matchProject','选择原工作目录','folder','tight'):'';
      return `<div class="plan-entry"><div class="split"><span class="selectable">${esc(item.path)}</span>${control}</div>
        <small>${size(item.bytes)} · ${item.state==='eligible'?'通过检查':item.state==='isolated'?'已隔离':esc(item.note)}</small></div>`;
    }).join('')||'<p class="mini muted">当前没有符合隔离条件的缓存。</p>';
    if(id===h.run&&box===$('#plan'))h.plan=entries;
  }catch(err){box.innerHTML=`<p class="notice">${esc(err.message)}</p>`}
  box.scrollIntoView({block:'nearest'});
}
Object.assign(actions,{
  async receipt(id,target,e,bill=false,inspectCache=false){
    const h=historyPage;
    cancelMeasure();releaseChart();
    h.run=id;h.workspace=null;h.member=null;h.details=null;h.bill=bill;h.plan=[];
    $('#receipt-body').scrollTop=0;
    $('#receipt-body').innerHTML=loading('正在读取任务…');
    receiptList();
    const epoch=ui.epoch;
    await fetchDetails(id);
    if(inspectCache&&epoch===ui.epoch&&h.run===id&&h.details?.row.run_id===id){
      if($('#plan'))await showPlan();
      else toast('此任务当前没有可检查的缓存。');
    }
  },
  refreshHistory(){return historyPage.mode==='activity'?loadActivity(true):refreshBook()},
  reloadOne(){fetchDetails(historyPage.run)},
  allBills(){historyPage.query='';actions.billFilter('all')},
  billFilter(id){historyPage.filter=id;renderNav();chooseFirst()},
  member(id){historyPage.member=id==='total'?null:+id;renderDetails(true)},
  billMemory(id){historyPage.memory=id;renderDetails(true)},
  billDisk(id){historyPage.disk=id;renderDetails(true)},
  measure(){fetchDetails(historyPage.run,true,true)},
  cancelMeasure(){historyPage.token++;cancelMeasure();renderDetails(true)},
  async verify(){
    const id=historyPage.run;
    const result=await request('verify',{run:id});
    const node=$('#check-result');
    if(historyPage.run!==id||!node)return;
    const change=result.decrease_bytes;
    const comparable=result.comparable&&change!=null;
    const headline=comparable?(change===0?'目录内容未变化':change>0?'目录内容减少 '+size(change):'目录内容增加 '+size(-change)):'无法确认目录变化';
    const advice=!comparable||result.warnings?.length?'先解决提示并确认原目录身份，再把变化当作证据':
      change>0?'先确认减少的是可重建缓存，再人工处理剩余复核项':
      change<0?'先查看新增文件和运行中的进程':'无需按这次结果处理';
    node.textContent=`${headline} ? ${advice}`;
  },
  taskPath(dir){openPage('disk',{run:historyPage.run,dir})},
  plan:showPlan,
  async matchProject(){
    const path=await request('pick');
    if(path){historyPage.workspace=path;await showPlan()}
  },
  hold(i){
    const h=historyPage;
    const item=h.plan?.[+i];
    if(item?.state==='eligible')return reviewAction({kind:'hold',run:h.run,token:item.token,cwd:h.workspace},()=>openPage('vault'));
  },
});

function cacheSearch(){
  return `<div class="cache-search">
    <button type="button" id="cache-finder" class="btn primary" data-do="findCaches">${icon('search',16)}查找任务缓存</button>
    <div id="cache-results" role="status"></div></div>`;
}
async function findCaches(){
  const box=$('#cache-results'),button=$('#cache-finder');
  if(!box||!button||button.disabled)return;
  button.disabled=true;
  box.innerHTML=loading('正在查找最近的本地账单…');
  try{
    const report=await request('history');
    if(!box.isConnected)return;
    // Only cached *hints* from completed command receipts. Eligibility is
    // checked afresh by plan and again by the original confirmation flow.
    const candidates=report.rows.filter(r=>r.source==='command'&&r.recoverable_count>0&&!r.holds?.length&&!activeRow(r));
    const scope=report.rows.length?`最近 ${num(report.rows.length)} 条可读记录`:'本机可读记录';
    const note=report.invalid?`<p class="notice">${num(report.invalid)} 条记录未能读取，已跳过。</p>`:'';
    button.classList.remove('primary');
    button.innerHTML=icon('refresh',16)+'重新查找';
    if(!candidates.length){
      box.innerHTML=`<div class="none-found"><h3>${scope}中没找到任务缓存</h3>
        <p>只有通过「启动追踪」运行的程序，在专用临时目录留下符合条件的缓存，才会出现在这里。自动登记的会话和内存示例不会产生这类记录。</p>
        ${action('launch','启动追踪','plus','tight')}</div>${note}`;
      return;
    }
    box.innerHTML=`<div class="cache-matches"><p>找到 ${num(candidates.length)} 条缓存记录，检查不会移动文件。</p>${note}
      ${candidates.map(r=>`<div class="split"><div><b class="ellipsis">${esc(r.label)}</b>
        <small>${dateText(r.started_at)} · ${num(r.recoverable_count)} 处待核对 · ${esc(r.run_id.slice(0,8))}</small></div>
        ${action('inspectCache','检查缓存','right','tight',r.run_id)}</div>`).join('')}</div>`;
  }catch(err){if(box.isConnected)box.innerHTML=`<p class="notice">${esc(err.message)}</p>`}
  finally{button.disabled=false}
}
const vault={entries:[],revision:0};
async function readVault(){
  const epoch=ui.epoch,revision=++vault.revision;
  heading('隔离与恢复','',btn('refreshVault','重新核对','refresh','plain'));
  $('#body').innerHTML=loading('正在核对隔离记录…');
  try{
    const answer=await request('vault');
    if(ui.epoch!==epoch||revision!==vault.revision)return;
    const entries=answer.entries;
    vault.entries=entries;
    const header=answer.uncertain?`<p class="notice">${num(answer.uncertain)} 项无法核验，已保留原样。</p>`:'';
    if(boot.platform!=='windows'){
      $('#body').innerHTML=empty('vault','此平台没有 Windows 隔离区','可在磁盘空间中查看目录，或在系统文件管理器中定位文件。',action('nav','查看磁盘空间','disk','primary','disk'));return;
    }
    if(!entries.length){
      $('#body').innerHTML=`<section class="vault-home">${header}
        <div class="panel vault-start">
          <div class="empty-ico">${icon('vault',26)}</div>
          <h2>还没有隔离的内容</h2>
          <p>从磁盘空间的复核清单检查 Node 依赖，或在这里查找任务缓存。<br>隔离后仍占磁盘空间，需要时可原地恢复。</p>
          ${cacheSearch()}
          <div class="vault-links">${action('about','如何隔离和恢复？','info','plain tight')}${action('nav','去磁盘空间检查依赖','disk','plain tight','disk')}</div>
        </div></section>`;
      return;
    }
    $('#body').innerHTML=`<section class="vault-home">${header}
      <div class="panel vault-top"><div class="empty-ico">${icon('vault',23)}</div><div><h2>${entries.length} 项暂存 · ${size(entries.reduce((s,e)=>s+e.bytes,0))}</h2><small>隔离时记录，仍占用原磁盘。操作前会再次检查。</small></div></div>
      <div class="panel vault-list">${entries.map((r,i)=>`<div class="vault-item">
        <div><div class="inline"><span class="tag">${esc(r.kind)}</span><b>${size(r.bytes)}</b></div>
          <p class="selectable">${esc(r.path)}</p>${r.recovery?
            `<small>${r.original_missing?'无法定位原项目，已显示隔离位置。请先核对原目录。':'来自磁盘复核 · 只隔离了依赖'}</small>`:
            `<button class="task-ref" data-do="openReceipt" data-id="${esc(r.run)}">查看任务 ${esc(r.run.slice(0,8))} ${icon('right',12)}</button>`}</div>
        <div class="inline">${action('restore','原地恢复','restore','',i)}${action('discard','移入回收站','trash','plain risky',i)}</div></div>`).join('')}</div>
      ${cacheSearch()}</section>`;
  }catch(err){if(ui.epoch===epoch&&revision===vault.revision)$('#body').innerHTML=empty('alert','无法核对隔离记录',err.message,action('refreshVault','重试','refresh'))}
}
views.vault={enter:readVault,leave(){vault.entries=[]}};
const vaultOp=(kind,i)=>{
  const entry=vault.entries[+i];
  if(entry?.recovery)return reviewAction({kind:kind+'_project',recovery:entry.recovery},()=>{forgetScan();return readVault()});
  if(entry)return reviewAction({kind,run:entry.run,token:entry.token},readVault);
};
Object.assign(actions,{
  refreshVault:readVault,findCaches,
  inspectCache(run){openPage('history',{run,inspectCache:true})},
  openReceipt(run){openPage('history',{run,bill:true})},
  restore:i=>vaultOp('restore',i),
  discard:i=>vaultOp('discard',i)
});
