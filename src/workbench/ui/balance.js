'use strict';
// One observation at a time. The two-second process clock never starts a disk walk.
const balance={data:null,mode:'drives',root:null,job:null,more:false,cacheMore:false,folded:false,daily:false,focusArea:'',error:'',dirty:false};
const balanceTime=t=>new Date(t).toLocaleTimeString('zh-CN',{hour12:false,hour:'2-digit',minute:'2-digit',second:'2-digit'});
const balanceStamp=t=>new Date(t).toLocaleString('zh-CN',{month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit',second:'2-digit',hour12:false});
const balanceChange=value=>value==null?'暂无对比':value===0?'无变化':(value>0?'增加 ':'减少 ')+size(Math.abs(value));
function enterBalance(){
  if(!$('#balance'))return;
  if(balance.data&&(balance.mode!=='drives'||(!balance.dirty&&Date.now()-balance.data.observed_at_ms<60000)))paintBalance();
  else measureBalance('drives');
}
function balanceAfterTask(){
  if(boot.platform!=='windows'||balance.mode!=='drives')return;
  balance.dirty=true;
  if(ui.page==='live'&&!ui.suspended&&!ui.compact&&!balance.job)measureBalance('drives');
}
function leaveBalance(){
  if(balance.job){
    request('cancel',balance.job.id).catch(()=>{});
    balance.job=null;
  }
}
async function measureBalance(mode,root=null){
  if(!$('#balance')||balance.job||ui.compact||ui.suspended)return;
  balance.error='';
  balance.dirty=false;
  const job=balance.job=request('space_observation',{mode,root});
  const epoch=ui.epoch;
  paintBalance();
  try{
    const data=await job;
    if(ui.epoch!==epoch||balance.job!==job)return;
    balance.data=data;
    balance.mode=mode;
    balance.root=root;
    balance.more=false;
    balance.cacheMore=false;
    balance.focusArea='';
    balance.folded=false;
  }catch(error){
    if(balance.job===job&&epoch===ui.epoch)balance.error=error.message||'未能读取空间';
  }finally{
    if(balance.job===job){
      balance.job=null;
      if(ui.epoch===epoch){
        paintBalance();
        if(balance.dirty&&balance.mode==='drives'&&!balance.error)measureBalance('drives');
      }
    }
  }
}
function balanceRow(r,i){
  const label=({first_seen:'首次看到',not_seen:'原处未见',replaced:'同名位置已换',partial:'仅部分',reappeared:'再次出现',shared:'含共享文件',no_baseline:'上次不完整'})[r.state]??balanceChange(r.change_bytes);
  const kind=({app:'应用',temp:'临时',child:'目录内',folder:'合计',pip:'缓存',npm:'缓存',docker:'虚拟盘',claude:'应用'})[r.kind];
  const link=typeof r.root==='string'&&!balance.job;
  const name=r.kind==='folder'&&r.root?r.root.split(/[\\/]/).filter(Boolean).pop()||r.name:r.name;
  const detail=r.state==='partial'?'扫描不完整，已见 '+size(r.allocated_bytes):r.previous_allocated_bytes!=null?'上次 '+size(r.previous_allocated_bytes):'没有可比的上次读数';
  return `<div class="balance-row">
    <div class="balance-name"><small>${r.drive?esc(r.drive)+' · ':''}${kind}</small><b class="ellipsis" title="${esc(r.root||name)}">${esc(name)}</b></div>
    <span title="${esc(detail)}">${r.state==='partial'?'已见 ':''}${r.allocated_bytes==null?'—':size(r.allocated_bytes)}</span>
    <span class="balance-shift ${r.change_bytes>0||r.state==='partial'?'warning':r.change_bytes<0?'positive':''}">${esc(label)}</span>
    <span class="balance-note muted">${esc(r.advice)}</span>
    ${link?btn('balanceOpen','查看目录明细','right','plain tight',String(i)):''}
  </div>`;
}
function growthLocate(row){
  return row?.key&&!balance.job?btn('locateGrowth','在资源管理器中定位'+row.label,'find','plain tight',row.key,'定位'):'';
}
function growthSuggestion(a,i,t){
  const current=t.locations.find(row=>row.area===a.area);
  const label=a.basis==='logical'?'文件内容':a.basis==='lower_bound'?'仅部分':
    a.change_bytes!=null?balanceChange(a.change_bytes):'已测占用';
  const link=balance.job?'':a.action==='bin'?action('balanceBin','查看','external','plain tight'):
    current?growthLocate(current)||action('discoverSpace','复测','refresh','plain tight'):
    action('inspectCopies','查看','right','plain tight',a.area);
  const tone=a.change_bytes>0?'warning':a.change_bytes<0?'positive':'muted';
  return `<div class="daily-advice">
      <span class="daily-rank">${i+1}</span><b>${esc(a.drive)} · ${esc(a.label)}</b>
      <strong>${size(a.bytes)}</strong><span class="${tone}">${esc(label)}</span>
      <small>${a.risk==='keep'?'<em>保留</em> ':''}${esc(a.note)}</small>${link}
    </div>`;
}
function growthEvidence(t){
  const pair=t.latest_pair;
  const last=pair?.locations.map(r=>esc(r.label)+balanceChange(r.change_bytes)).join('，');
  const source=({command:'命令',codex:'Codex',orca:'Orca'})[pair?.source];
  const recent=pair?`<div class="daily-recent"><div>最近一轮 · ${source} · ${balanceTime(pair.from_ms)} – ${balanceTime(pair.to_ms)}
      <small>同期系统盘余量${balanceChange(pair.free_change_bytes)}${last?'，'+last:''}。同时发生的变化可能来自其他程序。</small></div>
      ${action('openReceipt','看任务账单','right','plain tight',pair.run_id)}</div>`:'';
  const rows=t.locations.map(r=>{
    const change=({first_seen:'首次看到',not_sampled:'本次未测到',partial:'未量完',replaced:'同名目录已换',shared:'含共享文件',no_baseline:'缺少完整起点'})[r.state]??balanceChange(r.change_bytes);
    const when=r.change_bytes==null?balanceTime(r.as_of_ms):balanceTime(r.since_ms)+' – '+balanceTime(r.as_of_ms);
    const before=r.previous_allocated_bytes==null?'':size(r.previous_allocated_bytes)+' → ';
    return `<div class="daily-place"><b>${esc(r.drive)} · ${esc(r.label)}</b><small>${when}</small>
      <span>${before}${size(r.allocated_bytes)}</span>
      <strong class="${r.change_bytes>0?'warning':r.change_bytes<0?'positive':'muted'}">${esc(change)}</strong>${growthLocate(r)}</div>`;
  }).join('');
  const copies=t.copies.map(c=>{
    const sampled=c.sampled_now?'最近抽查 '+num(c.sampled_now)+' 份，'+(c.partial?'已计 ':'')+size(c.sampled_allocated_bytes):'最近未抽到';
    const arrivals=c.recycled_today;
    const today=arrivals?'。其中今天 '+balanceTime(arrivals.first_ms)+(arrivals.last_ms!==arrivals.first_ms?' – '+balanceTime(arrivals.last_ms):'')+
      ' 移入且仍在的有 '+num(arrivals.items)+' 份'+(arrivals.logical_bytes!=null?'，共 '+size(arrivals.logical_bytes):'，大小未知')+'。移入时间不能说明创建时间。':'';
    const bin=c.recycled_items?'回收站'+(t.bin_complete?'':'已见')+' '+num(c.recycled_items)+' 份'+(c.recycled_logical_bytes!=null?'，文件内容 '+size(c.recycled_logical_bytes):'，大小未知')+(c.possible_matches?'，可能对应 '+num(c.possible_matches)+' 份':''):t.bin_complete?'回收站未见同类':'回收站信息不全';
    return `<div class="daily-copy"><div><b>${esc(c.drive)} · ${esc(c.label)}</b>　今日见过 ${num(c.seen_today)} 个目录
        <small>${sampled} · ${bin}${today}</small></div>
        ${c.sampled_now&&!balance.job?action('inspectCopies','查看副本','right','plain tight',c.area):''}</div>`;
  }).join('');
  const limits=[t.limited?'部分位置未量完':'',t.trimmed?'仅保留有限读数':'',!t.bin_complete?'回收站来源未完整核对':''].filter(Boolean);
  return `<div id="growth-evidence">${recent}${rows}${copies}
    <small>${limits.length?limits.join('，')+'。':''}只比较同一目录的完整读数，各处占用可能重叠。副本按名称归类，移入回收站仍占原盘。</small></div>`;
}
function growthPanel(t){
  if(!t)return '';
  const hint='点「查找增长」记录起点，或用本版「启动追踪」。接入新版钩子后，关着工作台也能记账。旧版钩子不会自动升级。';
  if(!t.observations&&!t.copies.length){
    return `<div class="daily-empty"><b>今日账单</b><small>${hint}</small></div>`;
  }
  const times=t.observations?(t.observations>1?balanceTime(t.from_ms)+' – ':'')+balanceTime(t.to_ms)+' · '+num(t.observations)+' 次采样':'尚无任务采样';
  const free=t.free_change_bytes!=null?' · '+esc(t.system_drive)+' 盘余量'+balanceChange(t.free_change_bytes):t.observations===1?' · 下次可对比':'';
  return `<section class="daily">
    <div class="balance-line"><b>今日账单</b><small>${times}${free}${t.limited?' · 部分读数':''}</small>
      ${action('dailyDetails',balance.daily?'收起':'查看依据',balance.daily?'up':'down','plain tight')}</div>
    ${!t.observations?' <small>'+hint+'</small>':''}
    ${t.suggestions.map((a,i)=>growthSuggestion(a,i,t)).join('')}
    ${balance.daily?growthEvidence(t):''}</section>`;
}
function cacheRoute(c){
  const drive=c.drive?c.drive+' 盘 · ':'';
  const origin=c.kind==='temp'?'临时目录 / ':c.kind==='app'?'应用 / ':'';
  return drive+origin+c.location+(c.path==='.'?'':' / '+c.path);
}
function measuredCache(c){
  const shift=({first_seen:'首次看到',no_baseline:'上次不可比',partial:'未量完',replaced:'位置已换',reappeared:'重新出现',shared:'含共享文件',protected:'受保护'})[c.state]??balanceChange(c.change_bytes);
  const tone=c.change_bytes>0?'warning':c.change_bytes<0?'positive':'muted';
  const previous=c.previous_allocated_bytes==null?'':size(c.previous_allocated_bytes)+' → ';
  const current=c.allocated_bytes==null?'':size(c.allocated_bytes);
  const root=c.root_change_bytes!=null&&c.path!=='.'?'上层合计'+balanceChange(c.root_change_bytes):'';
  const route=cacheRoute(c);
  const chars=Array.from(route);
  const path=chars.length>68&&!balance.cacheMore?chars.slice(0,20).join('')+'…'+chars.slice(-46).join(''):route;
  const reveal=c.key&&!balance.job?btn('revealMeasuredCache','在资源管理器中定位此缓存目录','find','tight',c.key,'定位'):'';
  return `<div class="measured-cache">
    <div class="cache-facts"><b>${esc(c.tool)} 缓存</b><strong class="${tone}">${esc(shift)}</strong>
      <span>${previous}${current}</span>${root?`<small>${root}</small>`:''}</div>
    <div class="cache-route" title="${esc(route)}">${icon('folder',14)}<bdi>${esc(path)}</bdi></div>
    <small class="cache-advice">${esc(c.advice)}</small>${reveal}
  </div>`;
}
function measuredCaches(d){
  const rows=d.caches||[];
  if(!rows.length)return '';
  const count=d.coverage.cache_dirs;
  const more=rows.length>1||Array.from(cacheRoute(rows[0])).length>68;
  const label=balance.cacheMore?'收起缓存':rows.length>1?'展开 '+num(rows.length)+' 处':'完整路径';
  const limit=d.coverage.cache_deferred?' · '+num(d.coverage.cache_deferred)+' 处未留对比记录':'';
  return `<div class="balance-caches">
    <div class="balance-line"><b>缓存变化</b><small>按目录名识别 ${num(count)} 处 · 已计入上层目录${limit}</small>
    ${more?action('balanceCaches',label,balance.cacheMore?'up':'down','plain tight'):''}</div>
    ${(balance.cacheMore?rows:rows.slice(0,1)).map(measuredCache).join('')}
  </div>`;
}
function balanceDetails(d){
  if(balance.focusArea){
    const rows=d.locations.filter(r=>r.area===balance.focusArea);
    return `<div class="balance-extra daily-focus"><div class="balance-line"><b>临时副本</b>
      <small>按目录名筛选 · 本次抽查 ${rows.length} 份</small>${action('showAllLocations','返回全部','left','plain tight')}</div>
      ${rows.map(r=>balanceRow(r,d.locations.indexOf(r))).join('')||'<small>本次抽查未找到对应位置。可以选择临时目录单独复测。</small>'}</div>`;
  }
  const recycling=d.recycled;
  const visible=d.locations.filter(r=>r.allocated_bytes!==0||r.previous_allocated_bytes||r.state!=='first_seen');
  const rows=balance.more?d.locations:visible.slice(0,3);
  const heading=d.scope==='folder'?'所选目录':'值得查看';
  const note=d.scope==='folder'?'合计包含下列各项':'抽查 '+num(d.coverage.inspected)+' 处 · 不覆盖全盘';
  const extra=d.coverage.skipped?' · 跳过 '+num(d.coverage.skipped)+' 项':'';
  const bin=`<details class="balance-bin"><summary>${icon('trash',14)}来自${d.scope==='folder'?'所选目录':'临时目录'}的回收站记录 · ${recycling?.partial?'已见 ':''}${num(recycling?.matched)} 项${recycling?.logical_bytes!=null?' · '+size(recycling.logical_bytes):''}</summary>
      ${(recycling?.items||[]).map(r=>`<div class="split"><span class="ellipsis" title="${esc(r.name)}">${esc(r.name)}${r.possible_match?' · 可能对应原记录':''}</span><small>${r.deleted_at_ms?balanceStamp(r.deleted_at_ms):''}　${size(r.logical_bytes)}</small></div>`).join('')}
      <p>最多列出 5 项，大小按文件长度。移入回收站仍占用原盘。</p></details>`;
  return `<div class="balance-extra">
    ${measuredCaches(d)}
    <div class="balance-line"><b>${heading}</b><small>${note}${extra}</small>
      ${d.locations.length>Math.min(visible.length,3)?action('balanceMore',balance.more?'收起':'全部 '+d.locations.length+' 项',balance.more?'up':'down','plain tight'):''}
    </div>
    ${rows.map(r=>balanceRow(r,d.locations.indexOf(r))).join('')||'<div class="muted">本次抽查暂无可展示的目录。</div>'}
    ${recycling?.matched||recycling?.partial?bin:''}
    <small class="balance-foot">${d.caches?.[0]?.state==='grown'?'':esc(d.summary)} 目录按分配量计算，盘符余量也受其他程序影响。</small>
  </div>`;
}
function paintBalance(){
  const el=$('#balance');
  if(!el)return;
  const {data:d,job,error}=balance;
  if(!d&&job){el.innerHTML=loading('正在读取本机磁盘余量');return}
  const drives=d?.drives??[],extra=d&&d.scope!=='drives';
  const volumes=drives.map(v=>{
    const used=v.total_bytes?Math.min(100,Math.max(0,100*(1-v.free_bytes/v.total_bytes))):0;
    const tone=v.free_change_bytes<0?'warning':v.free_change_bytes>0?'positive':'muted';
    const title=`${v.drive} 盘共 ${size(v.total_bytes)}，回收站 ${num(v.recycle?.items)} 项 · ${size(v.recycle?.logical_bytes)}，${balanceChange(v.recycle_change_bytes)}`;
    return `<div class="balance-drive" title="${esc(title)}"><div class="balance-values"><b>${v.drive} 盘</b><strong>${size(v.free_bytes)}</strong><small>可用</small></div>
        <div class="balance-bar ${used>90?'low':''}" aria-hidden="true"><i style="width:${used.toFixed(1)}%"></i></div>
        <small class="${tone}">${v.state==='replaced'?'卷已更换':v.state==='first_seen'?'首次记录':balanceChange(v.free_change_bytes)}</small>
      </div>`;
  }).join('');
  const primary=drives.find(v=>v.system)||drives[0];
  const bin=primary?`<button class="balance-trash" data-do="balanceBin" title="打开系统回收站，仅查看">
    <span>${icon('trash',15)}${primary.drive} 盘回收站 ${icon('external',12)}</span>
    <strong>${size(primary.recycle?.logical_bytes)}</strong>
    <small>${primary.recycle_change_bytes==null?num(primary.recycle?.items)+' 项 · 仍占原盘':balanceChange(primary.recycle_change_bytes)}</small>
  </button>`:'';
  const interval=d?.previous_at_ms?`对比 ${balanceStamp(d.previous_at_ms)}`:
      d?.saved?'本次已记录，下次可对比':'暂无上次记录';
  const details=extra&&!balance.folded?balanceDetails(d):'';
  const issue=d?.warnings.map(key=>({
    history_unavailable:'上次记录不可读，原记录已保留',history_write_failed:'本次记录未保存',concurrent_update:'记录已更新，请重试',
    volume_changed:'同盘符卷已更换',scope_limit:'达到时间或条目上限',recycle_partial:'回收站明细不全',
    recycle_unavailable:'回收站汇总不可用',identity_changed:'目录身份变化',location_partial:'部分位置未量完',
    temp_unavailable:'临时目录无法核对',listing_unavailable:'未能列出全部位置',location_unavailable:'部分位置不可访问',
    cache_limit:'部分缓存超出记录范围，可选择具体目录复测',growth_unavailable:'今日账单无法核验，已保留原记录',growth_write_failed:'今日账单未保存，请稍后复测'
  })[key]||'部分读数不可用').join(' · ');
  const main=extra?action('remeasure','复测','refresh','primary'):action('discoverSpace','查找增长','find','primary');
  const secondary=extra?
    (d.scope==='folder'?action('discoverSpace','查找增长','find','plain'):'')+
      action('balanceCompact',balance.folded?'查看明细':'收起明细',balance.folded?'down':'up','plain'):
    btn('remeasure','复测磁盘余量','refresh','plain');
  el.innerHTML=`<div class="balance-head"><div class="balance-caption">${icon('disk',17)}<b>磁盘变化</b>
      ${d?`<small>${balanceTime(d.observed_at_ms)} · ${interval}</small>`:''}
    </div>
    <div class="balance-actions">${job?`<span class="inline"><i class="spinner"></i>正在检查</span>${action('balanceStop','停止','close','plain')}`:
    secondary+action('balanceFolder','选择目录','folder','plain')+main}</div>
    </div>
    ${d?`<div class="balance-drives">${volumes}${bin}</div>`:''}
    ${issue?`<p class="warning mini">${esc(issue)}</p>`:''}
    ${error?`<p role="alert" class="warning">${esc(error)}${d?'，上方为上次读数':''}</p>`:''}
    ${growthPanel(d?.today)}
    ${details}`;
  repaintVisibleRows();
}
Object.assign(actions,{
  discoverSpace(){return measureBalance('discover')},
  remeasure(){return measureBalance(balance.mode,balance.root)},
  balanceMore(){balance.more=!balance.more;paintBalance()},
  balanceCaches(){balance.cacheMore=!balance.cacheMore;paintBalance()},
  dailyDetails(){balance.daily=!balance.daily;paintBalance()},
  locateGrowth(key){
    if(!balance.job&&balance.data?.today?.locations.some(r=>r.key===key))return request('reveal_cache',{key});
  },
  async inspectCopies(area){
    if(balance.job||!balance.data?.today?.copies.some(c=>c.area===area))return;
    const epoch=ui.epoch;
    if(balance.mode!=='discover')await measureBalance('discover');
    if(epoch!==ui.epoch||balance.job||balance.mode!=='discover'||balance.error)return;
    balance.focusArea=area;balance.folded=false;balance.daily=false;
    paintBalance();$('.daily-focus')?.scrollIntoView({block:'nearest'});
  },
  showAllLocations(){balance.focusArea='';paintBalance()},
  revealMeasuredCache(key){
    if(!balance.job&&balance.data?.caches?.some(c=>c.key===key))return request('reveal_cache',{key});
  },
  balanceCompact(){balance.folded=!balance.folded;paintBalance()},
  balanceBin(){return request('open_bin')},
  balanceStop(){if(balance.job)return request('cancel',balance.job.id)},
  async balanceFolder(){
    const epoch=ui.epoch;
    const path=await request('pick');
    if(path&&ui.epoch===epoch)return measureBalance('folder',path);
  },
  balanceOpen(i){
    const row=balance.data?.locations[Number(i)];
    if(row?.root&&!balance.job)openPage('disk',row.root);
  },
});
