'use strict';
const ecosystems={node:'Node 依赖',rust:'Rust target',venv:'Python 环境',pycache:'Python 字节码',worktrees:'Git 工作树线索'};
const meanings={green:'可重建 · 已核对源码',amber:'清理前请确认',red:'受保护或无法确认'};
const modes={tree:'矩形图',sun:'旭日图',list:'列表',large:'最大文件'};
const markedKey=r=>disk.basket.find(e=>e.key===r.key||e.key===r.selected_key)?.key;
function markControl(r){
  const key=markedKey(r);
  const locked=r.block||disk.mode==='large';
  const grade=r.grade||'red';
  return `<label class="pick ${locked?'blocked':''}" title="${esc(r.block||meanings[grade])}">
    <input type="checkbox" data-mark="${r.key}" aria-label="选择 ${esc(r.name)}" ${key?'checked':''} ${locked?'disabled':''}>
    <i class="traffic t-${grade}"></i>
  </label>`;
}
function paintBasket(){
  const node=$('#basket');
  if(!node)return;
  node.hidden=disk.basket.length===0;
  const bytes=disk.basket.reduce((n,r)=>n+r.bytes,0);
  node.innerHTML=`<div class="inline">${icon('vault',18)}已选 ${disk.basket.length} 项 <span>·</span> 预计移入 ${size(bytes)}</div>
    <div class="inline">${action('clearBasket','清空选择',null,'plain tight')}${action('previewBasket','预览并回收','next','primary')}</div>`;
  for(const box of $$('[data-mark]')){
    const r=getRow(box.dataset.mark);
    if(r)box.checked=!!markedKey(r);
  }
}
document.addEventListener('change',async e=>{
  const el=e.target;
  if(!el.dataset?.mark||el.disabled)return;
  const r=getRow(el.dataset.mark);
  if(!r||r.block){el.checked=false;return}
  el.disabled=true;
  try{
    disk.basket=await request(el.checked?'mark':'unmark',{key:el.checked?r.key:markedKey(r)});
  }catch(err){fail(err)}
  finally{el.disabled=false;paintBasket()}
});
async function previewBasket(){
  const d=modal('正在复核清单',loading('重新检查文件是否变化或正在使用…'));
  const requestId=request('prepare',{kind:'batch'});
  const active=trackModal(d,requestId);
  let value;
  try{value=await requestId}
  catch(e){if(active())modal('这批项目暂时不能处理',`<p class="notice">${esc(e.message)}</p>`);return}
  if(!active())return;
  const r=value.review,n=r.approved.length;
  modal('核对回收清单',`<p class="prose">通过复核 ${n} / ${r.rows.length} 项 · 预计移入 ${size(r.bytes)}</p>
    <div class="preview-items">${r.rows.map(item=>`<div>
      <div class="split"><span class="selectable">${esc(item.path)}</span><b>${size(item.bytes)}</b></div>
      ${item.block?`<small class="warning">保留 · ${esc(item.block)}</small>`:item.archive?'<small class="warning">归档可能是唯一成果</small>':'<small class="positive">本次未发现占用冲突</small>'}
      ${btn('unmarkPreview','从清单移除','close','tight plain',item.key)}
    </div>`).join('')}</div>
    <p class="notice">只处理通过复核的项目。请确认不再需要这些内容。移入回收站后可从系统还原，可用空间不一定立即增加。</p>
    ${n?`<label class="ack"><input type="checkbox" id="ack-batch">我已逐项核对名称、位置和用途</label>`:''}
    <div class="modal-actions">${action('close',n?'取消':'关闭')}
      ${n?`<button type="button" id="submit-batch" class="btn danger" disabled>移入回收站 · ${n} 项</button>`:''}</div>`,'batch');
  d.dataset.ticket=value.ticket;
  if(!n)return;
  const ack=$('#ack-batch'),button=$('#submit-batch');
  ack.onchange=()=>button.disabled=!ack.checked;
  button.onclick=async()=>{
    if(!ack.checked||button.disabled||!active()||!button.isConnected)return;
    button.disabled=true;ack.disabled=true;button.textContent='正在逐项处理…';
    d.dataset.busy='1';delete d.dataset.ticket;
    $$('[data-do=unmarkPreview]',d).forEach(b=>b.disabled=true);
    try{
      const result=await request('confirm',{ticket:value.ticket,approved:true});
      disk.basket=result.basket;
      const problems=result.results.filter(r=>r.error);
      if(problems.length||disk.basket.length){
        modal(`已移入回收站 ${result.moved} 项`,`<p class="prose">清单仍有 ${disk.basket.length} 项，未自动重试。</p>
          <div class="preview-items">${problems.map(r=>`<div><p class="selectable">${esc(r.path)}</p><small class="warning">${esc(r.error)}</small></div>`).join('')}</div>
          <div class="modal-actions">${action('close','关闭')}</div>`);
      }else{d.close();toast(`已移入系统回收站 ${result.moved} 项`)}
      paintBasket();actions.rescan();
    }catch(e){modal('未能完成这批操作',`<p class="notice">${esc(e.message)}</p><div class="modal-actions">${action('close','关闭并核对')}</div>`)}
    finally{delete d.dataset.busy}
  };
}
function health(){
  const v=disk.view,entries=Object.entries(v.ecosystems||{});
  const showWt=boot.platform==='windows'&&(v.is_git||v.ecosystems?.worktrees);
  return `<div class="health"><button data-do="health" class="btn plain tight">${icon('layers')}开发产物${entries.length?' · '+entries.length:''}</button>
    ${showWt?`<button data-do="worktrees" class="wt-trigger" title="只读体检 Git 工作树、分支落后状态与跨工作树重复构建缓存">${icon('branch',14)}Git 工作树体检</button>`:''}
    ${entries.sort((a,b)=>b[1].logical-a[1].logical).slice(0,3).map(([k,item])=>`<button data-do="eco" data-id="${k}" class="${disk.eco===k?'active':''}">${esc(ecosystems[k])} <b>${size(item[disk.unit])}</b></button>`).join('')}
    ${disk.eco?btn('eco','取消筛选','close','plain tight'):''}
    <div class="grades">${[...Object.keys(meanings)].map((n,i)=>`<span title="${meanings[n]}"><i class="traffic t-${n}"></i>${['可重建','需确认','保留'][i]}</span>`).join('')}</div></div>`;
}
function showHealth(){
  const entries=Object.entries(disk.view.ecosystems||{});
  const showWt=boot.platform==='windows'&&(disk.view.is_git||disk.view.ecosystems?.worktrees);
  const rows=entries.map(([k,item])=>{
    const old=k==='worktrees'&&item.modified&&Date.now()-Date.parse(item.modified)>30*86400000;
    const detail=old?'已超过 30 天未改动，请用 Git 核对是否仍需保留。':'最新修改 '+age(item.modified);
    return `<button class="health-row" data-do="eco" data-id="${k}">
     <span><b>${esc(ecosystems[k])} · ${size(item[disk.unit])}</b><small>${num(item.files)} 个文件 · ${esc(detail)}</small>
     ${item.protected?`<small>含 ${size(item.protected)} 受保护文件</small>`:''}</span>${icon('right')}</button>`;
  }).join('');
  modal('开发产物体检',`${rows||'<p class="prose">在本次扫描范围内没有识别出常见开发产物。</p>'}
     <p class="hint">按路径特征归类，嵌套目录按最外层统计。点击查看所在位置。工作树可能还包含本地修改和未推送提交，始终保留。</p>
     <div class="modal-actions">${showWt?action('worktrees','Git 工作树体检','branch','subtle'):''}${action('close','关闭')}</div>`);
}
const wtState={root:null,commands:[],labels:{}};
function wtBadgeClass(grade){
  return grade==='green'?'good':grade==='amber'?'warn':grade==='base'?'base':'bad';
}
async function showWorktrees(rootOverride){
  if(boot.platform!=='windows'){toast('Git 工作树体检当前仅支持 Windows 本地工作区',true);return}
  let target=rootOverride??disk.view?.root??wtState.root;
  if(!target){
    target=await request('pick');
    if(!target)return;
  }
  wtState.root=target;
  const d=modal('Git 工作树体检',loading('正在只读检查本地工作树、分支合入状态与构建产物…'),'wt-modal');
  const task=request('worktrees',{root:target});
  const active=trackModal(d,task);
  let r;
  try{r=await task}
  catch(e){
    if(active())modal('无法完成工作树体检',`<p class="notice">${esc(e.message)}</p>
      <div class="modal-actions">${action('worktreesChoose','选择其他仓库','folder','')}${action('close','关闭')}</div>`,'wt-modal');
    return;
  }
  if(!active())return;
  wtState.commands=[];
  wtState.labels={};
  const regCmd=cmd=>{const idx=wtState.commands.length;wtState.commands.push(cmd);return idx};
  const s=r.summary||{};
  const base=r.base_ref||'未检测到基准';
  const kpis=[
    ['工作树总数',`${num(s.total_worktrees)} 个`,`总占用 ${size(s.total_allocated)}`,''],
    ['可安全回收',`${num(s.reclaimable_worktrees)} 个`,s.reclaimable_worktrees?`约 ${size(s.reclaimable_allocated)}`:'暂无待回收',s.reclaimable_worktrees?'positive':''],
    ['落后基准',`${num(s.behind_worktrees)} 个`,s.dirty_worktrees?`${num(s.dirty_worktrees)} 个有未提交改动`:'其余状态清晰',s.behind_worktrees?'warning':''],
    ['跨工作树重复缓存',size(s.duplicate_artifact_allocated),s.artifact_allocated?`构建产物共 ${size(s.artifact_allocated)}`:'未见重复产物',s.duplicate_artifact_allocated?'warning':'']
  ];
  const dupBox=r.duplicate_caches?.length?`<div class="wt-callout">
    <div class="inline">${icon('layers',15)}<b>跨工作树重复构建缓存建议</b></div>
    ${r.duplicate_caches.map(c=>`<div class="wt-dup">
      <div class="split"><b>${esc(c.label)} · ${c.worktree_count} 处共 ${size(c.total_allocated)}</b><span class="tag warn">重复约 ${size(c.duplicate_allocated)}</span></div>
      <p class="mini muted">${esc(c.advice)}</p></div>`).join('')}
  </div>`:'';
  const wtCards=(r.worktrees||[]).map(wt=>{
    if(wt.key)wtState.labels[wt.key]=wt.name;
    const cmdId=wt.cleanup_cmd?regCmd(wt.cleanup_cmd):null;
    const branchText=wt.branch?`${wt.branch} @ ${wt.head}`:`游离 HEAD @ ${wt.head}`;
    const chips=[];
    if(wt.is_current)chips.push('<span class="tag base">当前目录</span>');
    if(wt.nested_in)chips.push(`<span class="tag">嵌套于 ${esc(wt.nested_in)}</span>`);
    if(wt.behind>0)chips.push(`<span class="tag warn">落后 ${num(wt.behind)} 版</span>`);
    if(wt.ahead>0)chips.push(`<span class="tag">领先 ${num(wt.ahead)} 版</span>`);
    if(wt.upstream_gone)chips.push('<span class="tag warn">远程上游已删</span>');
    if(wt.merged_by_patch&&!wt.merged_by_ancestry)chips.push('<span class="tag good">Squash 补丁已合入</span>');
    if(wt.git?.state==='dirty')chips.push(`<span class="tag bad">暂存 ${wt.git.staged} · 修改 ${wt.git.unstaged} · 未跟踪 ${wt.git.untracked}</span>`);
    for(const [k,eco] of Object.entries(wt.ecosystems||{})){
      if(eco.allocated>0||eco.logical>0)chips.push(`<span class="tag">${esc(ecosystems[k]||k)} ${size(eco.allocated||eco.logical)}</span>`);
    }
    return `<article class="wt-card">
      <div class="split wt-card-top">
        <div class="inline wt-title"><i class="traffic t-${esc(wt.grade)}"></i><b class="ellipsis" title="${esc(wt.name)}">${esc(wt.name)}</b><code class="wt-ref ellipsis" title="${esc(branchText)}">${esc(branchText)}</code></div>
        <span class="tag ${wtBadgeClass(wt.grade)}">${esc(wt.status_label)}</span>
      </div>
      <div class="wt-chips">${chips.join('')}</div>
      <div class="split wt-foot">
        <div class="wt-meta">
          <div class="mono mini muted ellipsis selectable" title="${esc(wt.path)}">${esc(wt.path)}</div>
          <small>${wt.missing?'目录已不存在':`占用 ${size(wt.allocated_bytes)}${wt.artifact_allocated?'（构建产物 '+size(wt.artifact_allocated)+'）':''}${wt.scan_complete?'':' · 部分扫描'}`} · ${esc(wt.advice)}</small>
        </div>
        <div class="inline wt-btns">
          ${cmdId!=null?action('copyWtCmd','复制清理命令','copy','tight',cmdId):''}
          ${wt.key?btn('worktreeReveal','在文件管理器中定位','find','tight plain',wt.key):''}
          ${wt.key?action('worktreeScan','盘点','disk','tight',wt.key):''}
        </div>
      </div>
    </article>`;
  }).join('');
  const branches=r.branches||[];
  const branchSection=branches.length?`<details class="wt-branches" ${s.reclaimable_branches>0?'open':''}>
    <summary>未挂载工作树的本地分支 · ${num(branches.length)} 个${s.reclaimable_branches?`（可清理 ${num(s.reclaimable_branches)} 个）`:''}</summary>
    <div class="wt-branch-list">${branches.map(b=>{
      const cmdId=b.cleanup_cmd?regCmd(b.cleanup_cmd):null;
      return `<div class="wt-branch-row">
        <div class="inline wt-title"><i class="traffic t-${esc(b.grade)}"></i><code class="ellipsis selectable" title="${esc(b.name)}">${esc(b.name)}</code><small class="mono muted">${esc(b.head)}</small></div>
        <div class="inline wt-btns"><span class="tag ${wtBadgeClass(b.grade)}">${esc(b.status_label)}</span>
        ${cmdId!=null?action('copyWtCmd','复制命令','copy','tight plain',cmdId):''}</div>
      </div>`;
    }).join('')}</div>
  </details>`:'';
  const notesBox=r.notes?.length?`<div class="hint">${r.notes.map(n=>`<div>${esc(n)}</div>`).join('')}</div>`:'';
  modal(`Git 工作树体检 · ${r.repo_name}`,`<div class="wt-body">
    <div class="split wt-sub"><span class="mono mini muted ellipsis selectable" title="${esc(r.repo_root)}">${esc(r.repo_root)}</span><span class="tag base">基准 ${esc(base)}</span></div>
    <div class="wt-kpis">${kpis.map(([k,v,sub,cls])=>`<div class="wt-kpi"><small>${esc(k)}</small><strong class="${cls}">${esc(v)}</strong><small>${esc(sub)}</small></div>`).join('')}</div>
    ${notesBox}${dupBox}
    <div class="wt-list">${wtCards||'<p class="prose">未发现工作树条目。</p>'}</div>
    ${branchSection}
    <p class="hint">仅只读检查本地 Git 索引与元数据，不联网抓取，也不会自动删除分支或工作树。若刚在 GitHub 合并 PR，请先运行 <code>git fetch --prune</code> 后重新体检。</p>
    <div class="modal-actions">
      ${action('worktreesChoose','换一个仓库','folder','plain')}
      ${action('worktreesRefresh','重新体检','refresh','')}
      ${action('close','关闭','','primary')}
    </div>
  </div>`,'wt-modal');
}
async function holders(key){
  const r=disk.view?.rows.find(row=>row.key===key);
  if(!r)return;
  const d=modal('检查占用',loading('正在核对文件身份与占用进程…'));
  const task=request('probe',{key});
  const active=trackModal(d,task);
  try{
    const answer=await task;
    if(!active())return;
    const list=answer.apps.map(app=>`<div class="split holder"><b class="selectable">${esc(app.name)}</b><code>PID ${num(app.pid).replaceAll(',','')}</code></div>`).join('');
    const status=answer.busy>0?`发现 ${answer.busy} 个文件正在被使用`:answer.exact?'本次未发现占用冲突':'未能完整核验';
    modal('占用进程',`<h3 class="selectable">${esc(r.name)}</h3>
      <p class="prose">检查了 ${answer.checked} 个文件 · ${esc(status)}</p>
      ${list?`<div class="preview-items">${list}</div>`:''}
      ${answer.files.length?`<details class="prose"><summary>冲突文件 · ${answer.files.length} 项</summary>${answer.files.map(path=>`<p class="selectable">${esc(path)}</p>`).join('')}</details>`:''}
      <p class="${answer.exact?'hint':'notice'}">${!answer.exact?'部分进程或文件未能确认，请保留。':''}这是检查时的快照。只列出系统返回的进程，不会结束它们。</p>
      <div class="modal-actions">${action('close','关闭')}</div>`);
  }catch(e){if(active())modal('无法检查占用',`<p class="notice">${esc(e.message)}</p>`)}
}

function sunburst(map,list,w,h){
  const edge=Math.min(h-4,w*.54);
  const radius=edge/2,cx=Math.min(w*.31,edge+45),cy=h/2;
  const total=list.reduce((s,r)=>s+r.value,0);
  if(!total){map.innerHTML='<div class="loading">没有可绘制的内容</div>';return}
  const point=(a,r)=>`${cx+Math.cos(a)*r},${cy+Math.sin(a)*r}`;
  function arc(a,b,r,R){
    b=Math.min(a+Math.PI*2-.000001,b);
    const bigger=b-a>Math.PI?1:0;
    return `M${point(a,r)}L${point(a,R)}A${R},${R} 0 ${bigger},1 ${point(b,R)}L${point(b,r)}A${r},${r} 0 ${bigger},0 ${point(a,r)}Z`;
  }
  let angle=-Math.PI/2;
  const shapes=list.map(r=>{
    const from=angle;
    const to=angle+=Math.PI*2*r.value/total;
    if(to-from<.0001)return '';
    let outer=from;
    const parts=(r.slices?.[disk.unit]||[0,0,0,r.value]).map((amt,i)=>{
      if(!amt)return '';
      const start=outer;
      outer+=(to-from)*amt/r.value;
      const label=['依赖','归档','受保护','其他'][i];
      return `<path opacity="${[.95,.82,.45,.68][i]}" d="${arc(start,outer,radius*.73,radius)}"><title>${esc(r.name)} · ${label} ${size(amt)}</title></path>`;
    }).join('');
    return `<g data-key="${r.key}" class="${r.color}"><title>${esc(r.name)} · ${esc(proportion(r.value))}</title><path d="${arc(from,to,radius*.39,radius*.73)}"/>${parts}</g>`;
  }).join('');
  const back=disk.trail.length>1;
  map.innerHTML=`<svg width="100%" height="100%" class="sunplot">${shapes}
    <g class="sun-core" data-do="${back?'up':'chooseDisk'}"><circle cx="${cx}" cy="${cy}" r="${radius*.38}"></circle>
    <text x="${cx}" y="${cy+4}" text-anchor="middle">${back?'上一级':'起点'}</text></g></svg>
    <div class="sun-key"><small>内圈为位置，外圈为文件类别</small>
      ${list.slice(0,Math.max(2,Math.min(6,Math.floor((h-40)/27)))).map(r=>`<div data-key="${r.key}"><i class="swatch ${r.color}"></i><span class="ellipsis">${esc(r.name)}</span><span>${size(r.value)}</span><span>${esc(proportion(r.value))}</span></div>`).join('')}</div>`;
}
Object.assign(actions,{
  probe:holders,
  health:showHealth,
  worktrees(){showWorktrees()},
  worktreesRefresh(){showWorktrees(wtState.root)},
  async worktreesChoose(){const p=await request('pick');if(p)showWorktrees(p)},
  worktreesSmart(){
    if(disk.view&&(disk.view.is_git||disk.view.ecosystems?.worktrees))showWorktrees(disk.view.root);
    else actions.worktreesChoose();
  },
  copyWtCmd(i){
    const cmd=wtState.commands[+i];
    if(cmd)copyText(cmd,'已复制清理命令，请在终端核对后执行');
  },
  async worktreeReveal(key){
    try{await request('worktree_reveal',{key})}catch(err){fail(err)}
  },
  worktreeScan(key){
    if(dialog.open)dialog.close();
    const target={worktree:key,label:wtState.labels[key]||'Git 工作树'};
    if(ui.page==='disk')scanFolder(target);
    else openPage('disk',target);
  },
  eco(key){
    if(dialog.open)dialog.close();
    disk.eco=disk.eco===key?'':key;disk.q='';
    if(disk.mode==='large')disk.mode='list';
    diskRender();
  },
  viewMode(key){disk.mode=key;disk.map=key==='tree'||key==='sun';disk.eco='';disk.q='';disk.sort='size';disk.asc=false;diskRender()},
  previewBasket,
  async clearBasket(){disk.basket=await request('empty_basket');paintBasket()},
  async unmarkPreview(key){
    if(dialog.dataset.busy)return;
    const session=dialog.session;
    const approve=$('#submit-batch');
    if(approve)approve.disabled=true;
    disk.basket=await request('unmark',{key});paintBasket();
    if(!dialog.open||dialog.session!==session)return;
    if(!disk.basket.length){dialog.close();return}
    return previewBasket();
  },
});

function explainItem(key){
  const r=disk.view?.rows.find(row=>row.key===key);
  if(!r||!r.block)return;
  const inside=(disk.view.products?.items||[]).filter(item=>item.path===r.name||item.path.startsWith(r.name+'/'));
  const only=inside.length===1?inside[0]:null;
  const next=only?action('inspectProduct',only.block?'查子目录占用':'检查这份依赖','live','primary',only.key):
    inside.length?action('reviewList','复核清单','list','primary'):'';
  const rows=Object.entries(r.reasons||{}).map(([why,bytes])=>[protections[why]||'需要保留的文件',bytes]);
  const notes=Object.keys(r.warnings||{}).length>0;
  const extra=Object.keys(r.ecosystems||{}).map(k=>ecosystems[k]).filter(Boolean).join('、');
  modal('为什么要保留？',`<section class="rationale">
    <h3 class="selectable">${esc(r.name)}</h3>
    <p class="prose">${esc(r.block)}</p>
    ${rows.length?`<div class="facts">${rows.map(([why,amount])=>`<div class="split"><span>${esc(why)}</span><b>${size(amount)}</b></div>`).join('')}</div>`:''}
    ${extra?`<p class="prose">识别到${esc(extra)}。仅凭目录名，无法确认其中的内容都可重新生成。</p>`:''}
    ${only?`<p class="hint selectable">可单独检查 ${esc(only.path)} · ${size(only.bytes)}${only.block?'':'。只对信任的项目检查 Git 状态。'}</p>`:''}
    ${notes?'<p class="notice">扫描遇到变化或未能读取的内容，完整大小无法确认。</p>':''}
    <div class="split muted"><span>已看到 ${num(r.count)} 个文件</span><span>文件大小 ${size(r.logical)}</span></div>
    <div class="modal-actions">${action('close','关闭')}${action('probe','检查占用','live','',key)}${action('reveal','定位原件','find',next?'':'primary',key)}${next}</div>
  </section>`);
}
actions.explainItem=explainItem;

function changeLabel(amount){
  return !Number.isFinite(amount)?'无法比较':amount===0?'大小不变':`${amount>0?'减少':'增加'} ${size(Math.abs(amount))}`;
}
function showChanges(){
  const d=disk.view.difference,node=$('#changes');
  if(!node)return;
  const text=d?changeLabel(d[disk.unit]):'';
  if(node.dataset.value===text)return;
  node.dataset.value=text;
  node.innerHTML=d?`<button class="tag ${d[disk.unit]===0?'':'warn'}" title="查看与上次扫描的比较" data-do="showDifferences">${icon('history',13)}${text}</button>`:'';
}
actions.showDifferences=()=>{
  const d=disk.view?.difference;
  if(!d)return;
  modal('与上次扫描相比',`<section class="rationale">
    ${d.reason?`<p class="notice">${esc(d.reason)}</p>`:`<div class="facts">
      <div class="split">文件大小 <b>${changeLabel(d.logical)}</b></div>
      <div class="split">磁盘占用 <b>${changeLabel(d.allocated)}</b></div></div>`}
    ${d.rows.length?`<div class="preview-items">${d.rows.map(r=>`<div><b class="selectable">${esc(r.name)}</b><small>${esc(r.detail)}</small></div>`).join('')}</div>`:''}
    ${d.missing?`<span class="mini muted">上次有 ${d.missing} 项未在这次的排行中找到，它们可能还在。</span>`:''}
    <p class="prose">总量比较同一目录的两次完整读数。单项变化只列出排行内可核对的位置。目录占用减少不代表系统可用空间同样增加。</p>
  </section><div class="modal-actions">${action('close','关闭')}</div>`);
};
actions.hidePath=()=>{
  if(!$('#crumbs'))return;
  disk.hidden=!disk.hidden;
  drawCrumbs();
};
function drawCrumbs(){
  const node=$('#crumbs');
  if(!node)return;
  node.innerHTML=disk.trail.map((p,i)=>{
    const name=i?p.split(/[\\/]/).pop():disk.hidden?'已隐藏根路径':p;
    return `${i?icon('right',14):''}<button class="crumb" data-do="breadcrumb" title="${esc(disk.hidden?name:p)}" data-id="${i}"><span class="ellipsis">${esc(name)}</span></button>`;
  }).join('');
  const toggle=$('#mask-root');
  toggle.innerHTML=btn('hidePath',disk.hidden?'显示根路径 · Ctrl+H':'隐藏根路径 · Ctrl+H',disk.hidden?'showPath':'hidePath','plain tight');
  node.scrollLeft=node.scrollWidth;
}
