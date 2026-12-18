'use strict';
const live = {
  data:null, timer:0, busy:false, paused:false, grouped:"tree",
  exact:null,query:'', filter:'all', order:'bytes', ascending:false,
  open:new Set(), samples:[], paths:new Map()
};
const groups={ai:'AI 助手',node:'Node.js',rust:'Rust',python:'Python',editor:'编辑器',web:'浏览器',tools:'开发工具'};
const family={ai:'ai',node:'dev',rust:'dev',python:'dev',editor:'dev',web:'web',tools:'dev'};
const liveActive = () => ui.page==='live'&&!ui.compact&&!ui.suspended&&!live.paused&&!document.hidden;
const keyOf = row => `${row.pid}_${row.started}`;
const labelOf = row => row.name.replace(/\.exe$/i,'');
const appKey = row => labelOf(row).toLowerCase().replace(/ helper( \(.+\))?$/,'');
// A parent is a clue only when both instances are present and time
// ordered. Do not infer workspace names or read process command lines.
function trackWaves(data,now=performance.now()){
  const byId=new Map(data.rows.map(r=>[r.pid,r]));
  const next=new Map(),members=new Map(),totals=new Map();
  for(const r of data.rows){
    const seen=new Set([r.pid]);
    let parent=r;
    while(parent.parent&&seen.size<20){
      const p=byId.get(parent.parent);
      if(!p||!p.started||!parent.started||p.started>parent.started||seen.has(p.pid))break;
      parent=p;seen.add(p.pid);
    }
    r.tree=parent.pid;r.rootKey='tree:'+keyOf(parent);r.selfKey='pid:'+keyOf(r);
    r.rootLabel=labelOf(parent);r.family=parent.group;
    for(const key of [r.selfKey,r.rootKey,appKey(r)]){
      totals.set(key,(totals.get(key)||0)+r.bytes);
      if(!members.has(key))members.set(key,[]);
      members.get(key).push(r.selfKey);
    }
  }
  for(const [key,value] of totals){
    const ids=members.get(key).sort().join();
    const previous=live.paths.get(key);
    const points=previous?.ids===ids&&now-previous.at<6500?previous.points.filter(p=>p[0]>now-60000):[];
    points.push([now,value]);
    next.set(key,{points:points.slice(-32),ids,at:now});
  }
  live.paths=next;
  for(const key of live.open)if(!next.has(key))live.open.delete(key);
}
function memoryWave(key){
  const data=live.paths.get(key)?.points||[];
  if(data.length<2)return '<span class="wave"><i></i></span>';
  const values=data.map(p=>p[1]);
  const min=Math.min(...values),max=Math.max(...values);
  const range=Math.max(max-min,max*.035,262144);
  const points=data.map(([t,v])=>`${(98-96*(data.at(-1)[0]-t)/60000).toFixed(2)},${(18-14*(v-min)/range).toFixed(1)}`).join(' ');
  const change=values.at(-1)-values[0],span=Math.round((data.at(-1)[0]-data[0][0])/1000);
  const growing=span>=16&&change>=8*1048576&&values.slice(-5).every((n,i,a)=>!i||n>a[i-1]);
  return `<span class="wave ${growing?'warning':''}" title="${span} 秒内 ${diff(change)} · ${size(min)} 至 ${size(max)}">
    <svg viewBox="0 0 100 24" aria-hidden="true"><polyline points="${points}" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round"/></svg>
  </span>`;
}
function groupRows(data) {
  const query=live.query.toLowerCase().trim(), batches=new Map();
  for(const r of data.rows){
    if(live.filter!=='all'&&family[r.group]!==live.filter)continue;
    if(live.exact&&live.exact!==keyOf(r))continue;
    if(query&&!`${r.name} ${groups[r.group]} ${r.pid}`.toLowerCase().includes(query))continue;
    const tree=live.grouped==='tree'&&!query&&live.filter==='all';
    const key=tree?r.rootKey:(live.grouped==='app'||(live.grouped==='tree'&&live.filter!=='all'))&&(!query||!/^\d+$/.test(query))?appKey(r):r.selfKey;
    if(!batches.has(key)) batches.set(key,{key,batch:[],name:tree?r.rootLabel:live.grouped==='app'?labelOf(r).replace(/ Helper( \(.+\))?$/i,''):labelOf(r),group:tree?r.family:r.group,bytes:0,delta:0,cpu:0,root:tree?r.tree:r.pid});
    const group=batches.get(key);
    group.batch.push(r);
    group.bytes+=r.bytes;
    if(live.paths.get(key)?.points.length<2)group.delta=null;
    for(const metric of ['delta','cpu']) group[metric]=group[metric]==null||r[metric]==null?null:group[metric]+r[metric];
  }
  const cmp=(a,b)=>{
    const [x,y]=[a[live.order],b[live.order]];
    if(x==null||y==null)return Number(x==null)-Number(y==null);
    return (live.ascending?1:-1)*(x-y)||b.bytes-a.bytes;
  };
  for (const row of batches.values())row.batch.sort(cmp);
  return [...batches.values()].sort(cmp);
}
function appBadge(r){
  const name=r.name.toLowerCase(),kind=r.group;
  const symbol={ai:'star',node:'local',python:'code',rust:'cpu',editor:'code',web:'globe',tools:'terminal'}[kind];
  const marks={
    codex:'M4 5h16a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2zm3 4 3 3-3 3m6 0h4',
    claude:'M12 2v20M2 12h20M5 5l14 14M5 19 19 5M8 3l8 18M3 8l18 8M3 16l18-8M8 21l8-18',
    orca:'M2 14c8-4 12-12 20-5-3 0-2 8-10 10 1-2 0-4-2-5L5 17z',
    node:'M12 2 3 7v10l9 5 9-5V7zM8 15V9l8 6V9',
    rustc:'M6 12a6 6 0 1 1 12 0 6 6 0 1 1-12 0M12 3v2m0 14v2M3 12h2m14 0h2M6 6l1 1m10 10 1 1M6 18l1-1M17 7l1-1',
  };
  const k=Object.hasOwn(marks,name)?name:kind;
  return `<span class="appbadge ${k}">${Object.hasOwn(marks,name)?`<svg class="icon" width="18" height="18" viewBox="0 0 24 24"><path d="${marks[name]}"/></svg>`:icon(symbol,18)}</span>`;
}
function liveSummary(data){
  const cards=[
    {label:'系统内存',value:metric(data.used),foot:`共 ${size(data.total)}　${pct(data.total>0?data.used/data.total*100:null)}`,sym:'memory',key:'used',color:'accent'},
    {label:'系统 CPU',value:Number.isFinite(data.cpu)?`${data.cpu.toFixed(1)} <small>%</small>`:'—',foot:data.cpu==null?'等待下次采样':data.cores?`${data.cores} 个逻辑核心`:"本机总体使用率",sym:'cpu',key:'cpu',color:'violet'},
    {label:'开发与浏览器',value:metric(data.sum),foot:`${num(data.count)} 个进程${data.skipped?' · 跳过 '+num(data.skipped)+' 个':''}`,sym:'layers',key:'sum',color:'blue'}
  ];
  $('#metrics').innerHTML=cards.map(c=>`<div class="stat" title="${c.key==='sum'?'所列进程驻留内存相加，共享页可能重复':'本机实时采样'}">
    <div class="label">${icon(c.sym)}${c.label}</div>
    <strong>${c.value}</strong><small>${c.foot}</small>
    <div class="spark">${spark(live.samples.map(d=>d[c.key]),c.color,c.key)}</div>
  </div>`).join('');
}
function liveRows(){
  if(ui.page!=='live'||!live.data)return;
  const items=groupRows(live.data);
  const count=items.reduce((n,r)=>n+r.batch.length,0);
  const max=Math.max(1,...items.map(r=>r.bytes));
  const cell = r => {
    const delta=r.delta, arrow=delta==null||delta===0?'':icon(delta>0?'arrowup':'arrowdown',12);
    return `${memoryWave(r.key||r.selfKey)}<span class="mem"><span class="bar"><span style="width:${100*r.bytes/max}%"></span></span>${size(r.bytes)}</span>
      <span>${pct(r.cpu)}</span>
      <span class="change ${delta>0?'warning':delta<0?'positive':'muted'}" title="与上次采样相比">${arrow}${delta==null?'—':delta===0?'不变':size(Math.abs(delta))}</span>`;
  };
  $('#proc-count').textContent=`${num(count)} 个进程${count===live.data.rows.length&&live.data.count>count?' · 仅显示前 2,048 个':''}`;
  $$('#live-cols button').forEach(b=>b.innerHTML=esc(b.dataset.name)+(b.dataset.id===live.order?icon(live.ascending?'arrowup':'arrowdown',14):''));
  const holder=$('#live-list');
  const prev=document.activeElement?.dataset?.id;
  const focused=holder.contains(document.activeElement);
  holder.innerHTML=items.map(row=>{
    const many=row.batch.length>1,open=many&&live.open.has(row.key);
    const process=row.batch[0];
    const attr=many?`role="button" tabindex="0" aria-expanded="${open}" data-do="expand" data-id="${esc(row.key)}"`:'';
    return `<div class="proc line ${many?'expandable':''}" ${attr}>
      <div class="pname">${appBadge(row)}<b class="ellipsis" title="${esc(row.name)}">${esc(row.name)}</b>
        ${many?`<span class="pill" title="${row.key.startsWith('tree:')?'根 PID '+row.root:'展开查看各进程'}">${row.batch.length}</span>${icon(open?'down':'right',13)}`:`<small>${process.pid}</small>`}
      </div><span class="muted ellipsis">${esc(groups[row.group])}</span>${cell(row)}</div>
      ${open?row.batch.map(r=>`<div class="proc line sub"><span class="ellipsis" title="${esc(r.name)}">${esc(r.name)}</span><span>PID ${r.pid}</span>${cell(r)}</div>`).join(''):''}`;
  }).join('')||empty('search','没有匹配的进程',live.query||live.filter!=='all'?'换个名称、PID 或分类试试。':'此页只列出已识别的开发工具和浏览器。',live.query||live.filter!=='all'?action('resetLive','显示全部'):launchBtn());
  if(focused)$$('[data-id]',holder).find(el=>el.dataset.id===prev)?.focus({preventScroll:true});
}
function liveStatus(){
  const status=$('#live-status');
  if(!status)return;
  const paused=live.paused;
  status.innerHTML=`<span class="dot"></span>${paused?'已暂停':'每 2 秒更新'}`;
  status.className=paused?'label':'label positive';
  $('#pause-slot').innerHTML=btn('pause',paused?'恢复采样':'暂停采样',paused?'play':'pause','plain');
}
async function tick(){
  clearTimeout(live.timer);
  if(!liveActive()||live.busy)return;
  const epoch=ui.epoch;
  live.busy=true;
  try{
    const data=await request('sample');
    if(!data||!liveActive()||ui.epoch!==epoch)return;
    trackWaves(data);
    live.data=data;
    live.samples.push({cpu:data.cpu,used:data.used,sum:data.sum});
    if(live.samples.length>32)live.samples.shift();
    liveSummary(data);
    liveRows();
  }catch(err){
    if(ui.page==='live')$('#live-list').innerHTML=empty('alert','读取失败',err.message,action('retryLive','重新读取','refresh'));
  }finally{
    live.busy=false;
    if(liveActive())live.timer=setTimeout(tick,ui.epoch===epoch?2000:0);
  }
}
function liveToolbar(){
  $('#live-tools').innerHTML=`${tabs('liveFilter',{all:'全部',ai:'AI 助手',dev:'开发工具',web:'浏览器'},live.filter)}
    <div class="inline">${search('live-search','搜索进程或 PID',live.query)}
    <select class="control" id="group-mode" aria-label="进程分组方式" title="进程树按可见父子关系合并，筛选时只列出匹配项">
      ${Object.entries({tree:'进程树',app:'按应用',flat:'独立进程'}).map(([k,v])=>`<option value="${k}" ${k===live.grouped?'selected':''}>${v}</option>`).join('')}
    </select></div>`;
  $('#group-mode').onchange=e=>{live.grouped=e.target.value;liveRows()};
  $('#live-search').oninput=e=>{live.exact=null;live.query=e.target.value;liveRows()};
}
views.live={
  enter(){
    heading('实时总览','<span id="live-status"></span>',`<span id="pause-slot"></span>${launchBtn()}`);
    $('#body').innerHTML=`<section id="metrics" class="panel metrics">${loading('正在读取本机用量')}</section>
      <div class="toolbar" id="live-tools"></div>
      <section class="panel processes"><div class="proc cols" id="live-cols">
      <span>进程名称</span><span>分类</span><span title="只比较同一组实例，成员变化时重新采样">近 60 秒</span>
      ${[['bytes','驻留内存'],['cpu','CPU'],['delta','内存变化']].map(([key,label])=>`<button data-do="order" data-id="${key}" data-name="${label}">${label}</button>`).join('')}
      </div><div id="live-list">${loading('正在读取进程')}</div></section>
      <div class="split live-foot"><span id="proc-count"></span><span>内存变化取相邻两次采样</span></div>`;
    liveStatus();liveToolbar();
    if(live.data){liveSummary(live.data);liveRows()}
    tick();
  },
  leave(){clearTimeout(live.timer);live.samples=[];live.paths.clear();live.data=null;live.paused=false},
  resume:tick
};
Object.assign(actions,{
  retryLive:tick,
  pause(){live.paused=!live.paused;title(live.paused?'paused':'live');liveStatus();tick()},
  resetLive(){live.exact=null;live.filter='all';live.query='';liveToolbar();liveRows()},
  liveFilter(id){if(live.exact){live.query='';live.exact=null}live.filter=id;liveToolbar();liveRows()},
  order(id){live.ascending=live.order===id&&!live.ascending;live.order=id;liveRows()},
  expand(id){if(live.open.has(id))live.open.delete(id);else live.open.add(id);liveRows()},
});
