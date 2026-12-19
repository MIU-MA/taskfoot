'use strict';
// The UI receives per-scan opaque keys and read-only facts. Only native
// checks can issue a single-use ticket; no path in this sheet is actionable.
const productNames={node:'Node 依赖',rust:'Rust 构建',python:'Python 环境'};
const regularChoices=v=>v.rows.filter(r=>!r.block&&r.grade!=='red'&&r.logical>0)
  .sort((a,b)=>b.logical-a.logical);
function reviewBanner(v){
  const products=v.products.items,possible=products.filter(r=>!r.block),files=regularChoices(v);
  const first=possible[0]||files[0];
  const title=possible.length?`先检查 ${possible.length} 处 Node 依赖`:
    files.length?`有 ${files.length} 项文件或目录可复核`:
    products.length?'这些开发目录建议保留':'没有找到可直接处理的项目';
  const subtitle=possible.length?`最大一处文件大小 ${size(first.bytes)} · 核对占用和重装条件`:
    files.length?`最大一项文件大小 ${size(first.logical)} · 确认用途后再选`:
    products.length?'查看每处的保留原因和占用进程':'查看大项的保留原因，或进入子目录继续找';
  return `<div class="review-banner">
    <div class="inline"><span class="review-glyph">${icon(first?'list':'lock',18)}</span>
     <div><strong>${title}</strong><small>${subtitle}</small></div></div>
    <button id="review-entry" class="btn ${first?'primary':''}" data-do="reviewList">复核清单 ${icon('next',15)}</button>
  </div>`;
}
function regularHint(r){
  if(r.archive>0)return '归档可能是唯一成果，先确认有无备份';
  if(r.grade==='green')return 'Python 字节码 · 已核对对应源码';
  return r.dir?'只含临时文件或日志':'临时文件或日志 · 先确认用途';
}
function productHint(row){
  const files=[row.manifest,...row.locks].filter(Boolean).join(' + ');
  return files||'未找到同级清单和锁文件';
}
function reviewLine(label,amount,note,tools,extra=''){
  return `<div class="review-row">
    <div class="review-label"><b class="selectable">${esc(label)}</b><small>${esc(note)}</small>${extra}</div>
    <b class="review-size">${size(amount)}</b><div class="inline">${tools}</div>
  </div>`;
}
function reviewProductLine(row){
  return reviewLine(row.path,row.bytes,`${productNames[row.kind]} · ${productHint(row)}${row.modified?' · '+age(row.modified)+'修改':''}`,
    action('inspectProduct',row.block?'查占用':'检查','live',row.block?'tight':'subtle tight',row.key)+btn('reveal','定位这个目录','find','plain tight',row.key),
    row.block?`<small class="warning">${esc(row.block)}</small>`:'');
}
function reviewRegularLine(r){
  const checked=markedKey(r);
  return reviewLine(r.name,r.logical,regularHint(r),
    btn('checkRegular','检查占用进程','live','plain tight',r.key)+
    action('pickRegular',checked?'已选':'选入',checked?'check':'plus',checked?'subtle tight':'tight',r.key));
}
function showReviewList(){
  const v=disk.view;
  if(!v?.products||ui.page!=='disk'||disk.job)return;
  const choices=regularChoices(v), candidates=v.products.items.filter(r=>!r.block);
  const kept=v.products.items.filter(r=>r.block);
  const large=v.rows.filter(r=>r.block).sort((a,b)=>b.logical-a.logical).slice(0,5);
  const reasons=large.map(r=>reviewLine(r.name,r.logical,r.block,action('explainItem','看原因','lock','plain tight',r.key))).join('');
  const partial=!v.complete||v.products.truncated;
  const header=`<p class="review-intro">${partial?'只列已看到的项目。':''}按文件大小排序，检查不会移动文件。只对你信任的项目检查本地 Git 状态。</p>`;
  const body=`<div class="review-content">
   ${candidates.length?`<h3>先查依赖 <span>${candidates.length} 处</span></h3>${candidates.map(reviewProductLine).join('')}`:''}
   ${choices.length?`<h3>可选入回收清单 <span>${choices.length} 项</span></h3>${choices.map(reviewRegularLine).join('')}`:''}
   ${kept.length?`<details ${!candidates.length?'open':''}><summary>建议保留的开发目录 · ${kept.length}</summary>${kept.map(reviewProductLine).join('')}</details>`:''}
   ${reasons?`<details ${!choices.length&&!v.products.items.length?'open':''}><summary>大项为什么不能整目录回收？</summary>${reasons}</details>`:''}
   ${!choices.length&&!v.products.items.length&&!reasons?'<p class="hint">这里没有可复核的文件。可以换个文件夹，或检查扫描范围。</p>':''}
   ${v.products.truncated?'<p class="notice">开发目录清单已截断，最多显示 64 处。进入具体项目可继续核对。</p>':''}
  </div>`;
  const end=`<div class="modal-actions">${action('close','返回扫描结果')}${disk.basket.length?action('previewBasket',`预览回收清单 · ${disk.basket.length}`,'next','primary'):''}</div>`;
  modal('复核清单',header+body+end,'review-sheet');
}
function forgetScan(){
  // Never display a previous total as a new measurement after a move.
  stopMap();disk.view=null;disk.receipt=null;disk.trail=[];disk.error=null;
}
function assessmentView(r,key){
  const product=disk.view.products.items.find(row=>row.key===key);
  const h=r.holders;
  const state=h.busy?`${num(h.busy)} 个文件正在使用`:h.exact?'这次未发现占用冲突':'未能完整核对';
  const apps=h.apps.map(a=>`<div class="split holder"><b>${esc(a.name)}</b><code>PID ${esc(String(a.pid))}</code></div>`).join('');
  const where=disk.hidden?r.name:r.path;
  return `<section id="inspection" class="review-check">
    <div class="review-focal"><div><h3 class="selectable">${esc(where)}</h3><small>这个目录中已看到 ${num(r.count)} 个非共享文件</small></div><b>${size(r.bytes)}</b></div>
    <div class="review-facts">
      <div><b>重装线索</b><span>${esc(productHint(product))}</span></div>
      ${r.git?`<div><b>本地改动</b><span>${esc(r.git)}</span></div>`:''}
      <div><b>占用检查</b><span>已查 ${num(h.checked)} 个文件 · ${esc(state)}</span></div>
    </div>
    ${apps||h.busy? `<div class="review-holders">${apps||'系统没有返回可确认的进程名。'}</div>`:''}
    ${h.files.length?`<details><summary>查看冲突文件 · ${h.files.length}</summary>${h.files.map(f=>`<p class="selectable">${esc(f)}</p>`).join('')}</details>`:''}
    ${r.block?`<p class="notice">${esc(r.block)}</p>`:
      '<p class="hint">只移动这份 node_modules，项目和源码留在原处。隔离后仍占空间，可到「隔离与恢复」放回。没有联网验证依赖能否下载，也无法识别包内所有手改内容。</p>'}
   </section>`;
}
Object.assign(actions,{
  reviewList(){
    const dialog=$('#modal');
    if(dialog.dataset.ticket){delete dialog.dataset.ticket;request('dismiss').catch(()=>{})}
    showReviewList();
  },
  async pickRegular(key,button){
    const row=disk.view?.rows.find(r=>r.key===key);
    if(!row||row.block||button.disabled)return;
    const marked=markedKey(row),pane=button.closest('.review-content'),scroll=pane.scrollTop;
    button.disabled=true;
    try {
      disk.basket=await request(marked?'unmark':'mark',{key:marked||key});
      paintBasket();
      if(!button.isConnected||!dialog.open)return;
      showReviewList();
      $('.review-content').scrollTop=scroll;
      $(`[data-do="pickRegular"][data-id="${key}"]`)?.focus({preventScroll:true});
    }finally{button.disabled=false}
  },
  checkRegular(key){return actions.probe(key)},
  inspectProduct(key){
    return reviewAction({kind:'isolate',key},()=>{forgetScan();openPage('vault')});
  }
});
