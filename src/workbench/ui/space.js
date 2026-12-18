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
  return `<div class="health"><button data-do="health" class="btn plain tight">${icon('layers')}开发产物${entries.length?' · '+entries.length:''}</button>
    ${entries.sort((a,b)=>b[1].logical-a[1].logical).slice(0,3).map(([k,item])=>`<button data-do="eco" data-id="${k}" class="${disk.eco===k?'active':''}">${esc(ecosystems[k])} <b>${size(item[disk.unit])}</b></button>`).join('')}
    ${disk.eco?btn('eco','取消筛选','close','plain tight'):''}
    <div class="grades">${[...Object.keys(meanings)].map((n,i)=>`<span title="${meanings[n]}"><i class="traffic t-${n}"></i>${['可重建','需确认','保留'][i]}</span>`).join('')}</div></div>`;
}
function showHealth(){
  const entries=Object.entries(disk.view.ecosystems||{});
  const rows=entries.map(([k,item])=>{
    const old=k==='worktrees'&&item.modified&&Date.now()-Date.parse(item.modified)>30*86400000;
    const detail=old?'已超过 30 天未改动，请用 Git 核对是否仍需保留。':'最新修改 '+age(item.modified);
    return `<button class="health-row" data-do="eco" data-id="${k}">
     <span><b>${esc(ecosystems[k])} · ${size(item[disk.unit])}</b><small>${num(item.files)} 个文件 · ${esc(detail)}</small>
     ${item.protected?`<small>含 ${size(item.protected)} 受保护文件</small>`:''}</span>${icon('right')}</button>`;
  }).join('');
  modal('开发产物体检',`${rows||'<p class="prose">在本次扫描范围内没有识别出常见开发产物。</p>'}
     <p class="hint">按路径特征归类，嵌套目录按最外层统计。点击查看所在位置。工作树可能还包含本地修改和未推送提交，始终保留。</p>
     <div class="modal-actions">${action('close','关闭')}</div>`);
}
async function holders(key){
  const r=getRow(key);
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
  const r=getRow(key);
  if(!r||!r.block)return;
  const rows=Object.entries(r.reasons||{}).map(([why,bytes])=>[protections[why]||'需要保留的文件',bytes]);
  const notes=Object.keys(r.warnings||{}).length>0;
  const extra=Object.keys(r.ecosystems||{}).map(k=>ecosystems[k]).filter(Boolean).join('、');
  modal('为什么要保留？',`<section class="rationale">
    <h3 class="selectable">${esc(r.name)}</h3>
    <p class="prose">${esc(r.block)}</p>
    ${rows.length?`<div class="facts">${rows.map(([why,amount])=>`<div class="split"><span>${esc(why)}</span><b>${size(amount)}</b></div>`).join('')}</div>`:''}
    ${extra?`<p class="prose">识别到${esc(extra)}。仅凭目录名，无法确认其中的内容都可重新生成。</p>`:''}
    ${notes?'<p class="notice">扫描遇到变化或未能读取的内容，完整大小无法确认。</p>':''}
    <div class="split muted"><span>已看到 ${num(r.count)} 个文件</span><span>文件大小 ${size(r.logical)}</span></div>
    <div class="modal-actions">${action('close','关闭')}${action('probe','检查占用','live','',key)}${action('reveal','定位原件','find','primary',key)}</div>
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
