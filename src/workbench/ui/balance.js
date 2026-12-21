'use strict';
// One observation at a time. The two-second process clock never starts a disk walk.
const balance={data:null,mode:'drives',root:null,job:null,more:false,folded:false,error:''};
const balanceTime=t=>new Date(t).toLocaleTimeString('zh-CN',{hour12:false,hour:'2-digit',minute:'2-digit',second:'2-digit'});
const balanceStamp=t=>new Date(t).toLocaleString('zh-CN',{month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit',second:'2-digit',hour12:false});
const balanceChange=value=>value==null?'暂无对比':value===0?'无变化':(value>0?'增加 ':'减少 ')+size(Math.abs(value));
function enterBalance(){
  if(!$('#balance'))return;
  if(balance.data)paintBalance();
  else measureBalance('drives');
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
    balance.folded=false;
  }catch(error){
    if(balance.job===job&&epoch===ui.epoch)balance.error=error.message||'未能读取空间';
  }finally{
    if(balance.job===job){
      balance.job=null;
      if(ui.epoch===epoch)paintBalance();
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
function balanceDetails(d){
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
    <div class="balance-line"><b>${heading}</b><small>${note}${extra}</small>
      ${d.locations.length>Math.min(visible.length,3)?action('balanceMore',balance.more?'收起':'全部 '+d.locations.length+' 项',balance.more?'up':'down','plain tight'):''}
    </div>
    ${rows.map(r=>balanceRow(r,d.locations.indexOf(r))).join('')||'<div class="muted">本次抽查暂无可展示的目录。</div>'}
    ${recycling?.matched||recycling?.partial?bin:''}
    <small class="balance-foot">${esc(d.summary)} 目录按分配量计算，盘符余量也受其他程序影响。</small>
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
    temp_unavailable:'临时目录无法核对',listing_unavailable:'未能列出全部位置',location_unavailable:'部分位置不可访问'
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
    ${details}`;
  repaintVisibleRows();
}
Object.assign(actions,{
  discoverSpace(){return measureBalance('discover')},
  remeasure(){return measureBalance(balance.mode,balance.root)},
  balanceMore(){balance.more=!balance.more;paintBalance()},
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
