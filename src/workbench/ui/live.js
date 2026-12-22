'use strict';
const live = {
  data:null, timer:0, busy:false, paused:false, grouped:"tree",
  exact:null,query:'', filter:'all', order:'bytes', ascending:false,
  open:new Set(), samples:[], paths:new Map(), times:[]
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
  // Every reading in a sample has the same timestamp. Keep one rolling
  // clock, with each series aligned to its suffix. A process joining the
  // list or changing identity starts at the last slot, never with zeros.
  const times=live.times;
  if(times.length&&(now<times.at(-1)||now-times.at(-1)>=6500)){
    times.length=0;
    live.paths.clear();
    live.samples.length=0;
  }
  while(times.length>=32||(times.length&&times[0]<=now-60000))times.shift();
  times.push(now);
  const byId=new Map(data.rows.map(r=>[r.pid,r]));
  const next=new Map();
  for(const r of data.rows){
    const seen=r.parent?new Set([r.pid]):null;
    let parent=r;
    while(parent.parent&&seen.size<20){
      const p=byId.get(parent.parent);
      if(!p||!p.started||!parent.started||p.started>parent.started||seen.has(p.pid))break;
      parent=p;seen.add(p.pid);
    }
    r.tree=parent.pid;r.rootKey='tree:'+keyOf(parent);r.selfKey='pid:'+keyOf(r);
    r.rootLabel=labelOf(parent);r.family=parent.group;
    for(const key of [r.selfKey,r.rootKey,appKey(r)]){
      let s=next.get(key);
      if(!s){
        s={ids:r.selfKey,points:null,total:r.bytes,unknown:!r.started};
        next.set(key,s);
      }else{
        if(!Array.isArray(s.ids))s.ids=[s.ids];
        s.ids.push(r.selfKey);
        s.total+=r.bytes;
        if(!r.started)s.unknown=true;
      }
    }
  }
  for(const [key,s] of next){
    if(Array.isArray(s.ids))s.ids=s.ids.sort().join();
    const previous=live.paths.get(key);
    const points=s.points=!s.unknown&&previous?.ids===s.ids?previous.points:[];
    while(points.length>=times.length)points.shift();
    points.push(s.total);
  }
  live.paths=next;
  for(const key of live.open)if(!next.has(key))live.open.delete(key);
}
function paintWave(box,key){
  const series=live.paths.get(key);
  const data=series?.points;
  if(!data||data.length<2){
    if(!box.querySelector('i'))box.innerHTML='<i></i>';
    box.removeAttribute('title');
    box.classList.remove('warning');
    return;
  }
  let line=box.querySelector('polyline');
  if(!line){
    box.innerHTML='<svg viewBox="0 0 100 24" aria-hidden="true"><polyline fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round"/></svg>';
    line=box.querySelector('polyline');
  }
  let min=Infinity,max=0;
  for(const value of data){min=Math.min(min,value);max=Math.max(max,value)}
  const times=live.times,start=times.length-data.length,at=times.at(-1);
  const range=Math.max(max-min,max*.035,262144);
  let points='';
  for(let i=0;i<data.length;i++){
    const t=times[start+i],v=data[i];
    if(points)points+=' ';
    points+=`${(98-96*(at-t)/60000).toFixed(2)},${(18-14*(v-min)/range).toFixed(1)}`;
  }
  if(line.getAttribute('points')!==points)line.setAttribute('points',points);
  const change=data.at(-1)-data[0],span=Math.round((at-times[start])/1000);
  let growing=span>=16&&change>=8*1048576&&data.length>=5;
  for(let i=data.length-4;growing&&i<data.length;i++)growing=data[i]>data[i-1];
  box.classList.toggle('warning',growing);
  const title=`${span} 秒内 ${diff(change)} · ${size(min)} 至 ${size(max)}`;
  if(title!==box.title)box.title=title;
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
const liveCards=[
  ['系统内存','memory','used','accent'],
  ['系统 CPU','cpu','cpu','violet'],
  ['开发与浏览器','layers','sum','blue']
];
function liveText(node,text){
  if(node.textContent!==text)node.textContent=text;
}
function liveSummary(data){
  const panel=$('#metrics');
  if(!panel.querySelector('.stat')){
    panel.innerHTML=liveCards.map(([label,sym,key])=>`<div class="stat" title="${key==='sum'?'所列进程驻留内存相加，共享页可能重复':'本机实时采样'}">
      <div class="label">${icon(sym)}${label}</div>
      <strong><span></span> <small></small></strong><small></small>
      <div class="spark"></div></div>`).join('');
  }
  const notes=[
    `共 ${size(data.total)}　${pct(data.total>0?data.used/data.total*100:null)}`,
    data.cpu==null?'等待下次采样':data.cores?`${data.cores} 个逻辑核心`:'本机总体使用率',
    `${num(data.count)} 个进程${data.skipped?' · 跳过 '+num(data.skipped)+' 个':''}`
  ];
  liveCards.forEach(([, ,key,color],i)=>{
    const [,strong,note,graph]=panel.children[i].children;
    const [value,unit='']=key==='cpu'?(Number.isFinite(data.cpu)?[data.cpu.toFixed(1),'%']:['—']):size(data[key]).split(' ');
    liveText(strong.firstElementChild,value);
    liveText(strong.lastElementChild,unit);
    liveText(note,notes[i]);
    paintSpark(graph,live.samples.map(d=>d[key]),color,key);
  });
}
// Bind nodes to one visible list, never to a process history. Only visible
// rows and a short scroll buffer own DOM. Search and sort use every reading.
function makeProcessNode(r,child,many){
  const node=document.createElement('div');
  node.className='proc line'+(child?' sub':many?' expandable':'');
  if(many){
    node.setAttribute('role','button');
    node.tabIndex=0;
    node.dataset.do='expand';
    node.dataset.id=r.key;
  }
  const name=child?`<span class="ellipsis" title="${esc(r.name)}">${esc(r.name)}</span><span>PID ${r.pid}</span>`:
    `<div class="pname">${appBadge(r)}<b class="ellipsis" title="${esc(r.name)}">${esc(r.name)}</b>
      ${many?'<span class="pill"></span>'+icon('right',13):`<small>${r.batch[0].pid}</small>`}
      </div><span class="muted ellipsis">${esc(groups[r.group])}</span>`;
  node.innerHTML=name+'<span class="wave"><i></i></span>'+
    '<span class="mem"><span class="bar"><span></span></span><span></span></span>'+
    '<span></span><span class="change" title="与上次采样相比"></span>';
  return node;
}
function updateProcessNode(node,r,max,many){
  const [label,,wave,mem,cpu,delta]=node.children;
  if(many){
    const open=live.open.has(r.key);
    if(node.getAttribute('aria-expanded')!==String(open)){
      node.setAttribute('aria-expanded',open);
      label.lastElementChild.firstElementChild.setAttribute('d',icons[open?'down':'right']);
    }
    const pill=label.children[2];
    liveText(pill,String(r.batch.length));
    const title=r.key.startsWith('tree:')?'根 PID '+r.root:'展开查看各进程';
    if(pill.title!==title)pill.title=title;
  }
  paintWave(wave,r.key||r.selfKey);
  const width=(100*r.bytes/max).toFixed(1)+'%';
  if(node.share!==width){
    mem.firstElementChild.firstElementChild.style.width=width;
    node.share=width;
  }
  liveText(mem.lastElementChild,size(r.bytes));
  liveText(cpu,pct(r.cpu));
  const n=r.delta;
  if(node.change!==n||!delta.firstChild){
    const direction=n>0?'up':n<0?'down':'';
    if(direction!==node.direction){
      delta.className='change '+(n>0?'warning':n<0?'positive':'muted');
      delta.innerHTML=direction?icon('arrow'+direction,12):'';
      delta.append(document.createTextNode(''));
      node.direction=direction;
    }
    delta.lastChild.nodeValue=n==null?'—':n===0?'不变':size(Math.abs(n));
    node.change=n;
  }
}
// Row height and sub-row height are fixed in CSS. Accumulate both to
// preserve the scrollbar when groups open or when the window is resized.
function paintProcessList(holder,force=false){
  const state=holder.view;
  if(!state)return;
  const {rows,max}=state;
  const body=$('#body');
  let start=0,end=rows.length;
  if(state.windowed){
    const style=getComputedStyle(holder);
    const height=parseFloat(style.getPropertyValue('--proc-height'));
    const child=parseFloat(style.getPropertyValue('--proc-child-height'));
    if(!state.tops||state.height!==height||state.child!==child){
      state.height=height;state.child=child;
      const tops=[0];
      for(const item of rows)tops.push(tops[tops.length-1]+(item.child?child:height));
      state.tops=tops;
      force=true;
    }
    const top=body.getBoundingClientRect().top-holder.getBoundingClientRect().top;
    const margin=8*height;
    const bottom=top+body.clientHeight+margin;
    while(start<rows.length-1&&state.tops[start+1]<top-margin)start++;
    end=start+1;
    while(end<rows.length&&state.tops[end]<bottom)end++;
  }
  if(!force&&start===state.start&&end===state.end)return;
  state.start=start;state.end=end;
  const current=holder.pool||new Map();
  const keep=new Map();
  const focused=holder.contains(document.activeElement)?document.activeElement:null;
  let cursor=holder.firstChild;
  function place(key,node){
    if(cursor!==node)holder.insertBefore(node,cursor);
    cursor=node.nextSibling;
    keep.set(key,node);
  }
  function space(key,pixels){
    if(!pixels)return;
    const node=current.get(key)||document.createElement('div');
    node.setAttribute('aria-hidden','true');
    node.style.height=pixels+'px';
    place(key,node);
  }
  if(start)space('before',state.tops[start]);
  for(let i=start;i<end;i++){
    const {row:r,child}=rows[i],many=!child&&r.batch.length>1;
    const key=child?'child:'+r.selfKey:many?'group:'+r.key:'single:'+r.batch[0].selfKey;
    let node=current.get(key);
    if(!node||node.label!==r.name||node.family!==r.group){
      node=makeProcessNode(r,child,many);
      node.label=r.name;node.family=r.group;
    }
    updateProcessNode(node,r,max,many);
    place(key,node);
  }
  if(end<rows.length)space('after',state.tops[rows.length]-state.tops[end]);
  while(cursor){
    const next=cursor.nextSibling;
    cursor.remove();
    cursor=next;
  }
  holder.pool=keep;
  if(focused?.isConnected&&document.activeElement!==focused)focused.focus({preventScroll:true});
}
function clearProcessList(holder,content){
  holder.view=null;holder.pool=null;
  holder.innerHTML=content;
}
function liveRows(){
  if(ui.page!=='live'||!live.data)return;
  const items=groupRows(live.data);
  const count=items.reduce((n,r)=>n+r.batch.length,0);
  liveText($('#proc-count'),`${num(count)} 个进程${count===live.data.rows.length&&live.data.count>count?' · 仅显示前 2,048 个':''}`);
  $$('#live-cols button').forEach(b=>{
    const marker=b.dataset.id===live.order?(live.ascending?'arrowup':'arrowdown'):'';
    if(b.marker===marker)return;
    b.marker=marker;
    b.innerHTML=esc(b.dataset.name)+(marker?icon(marker,14):'');
  });
  const holder=$('#live-list');
  if(!items.length){
    const filtered=live.query||live.filter!=='all';
    clearProcessList(holder,empty('search','没有匹配的进程',filtered?'换个名称、PID 或分类试试。':'此页只列出已识别的开发工具和浏览器。',filtered?action('resetLive','显示全部'):launchBtn()));
    return;
  }
  const rows=[];
  let max=1;
  for(const row of items){
    max=Math.max(max,row.bytes);
    rows.push({row,child:false});
    if(row.batch.length>1&&live.open.has(row.key)){
      for(const member of row.batch)rows.push({row:member,child:true});
    }
  }
  holder.view={rows,max,windowed:rows.length>64};
  paintProcessList(holder,true);
}
let liveFrame=0;
function repaintVisibleRows(){
  if(liveFrame||ui.page!=='live'||!$('#live-list')?.view?.windowed)return;
  liveFrame=requestAnimationFrame(()=>{
    liveFrame=0;
    const holder=$('#live-list');
    if(holder)paintProcessList(holder);
  });
}
$('#body').addEventListener('scroll',repaintVisibleRows,{passive:true});
window.addEventListener('resize',repaintVisibleRows);
function liveStatus(){
  const status=$('#live-status');
  if(!status)return;
  const paused=live.paused;
  status.innerHTML=`<span class="dot"></span>${paused?'进程已暂停':'进程每 2 秒更新'}`;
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
    if(liveActive()&&ui.epoch===epoch)clearProcessList($('#live-list'),empty('alert','读取失败',err.message,action('retryLive','重新读取','refresh')));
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
    $('#body').innerHTML=`${boot.platform==='windows'?'<section class="panel" id="balance" aria-label="磁盘变化"></section>':''}
      <section id="metrics" class="panel metrics">${loading('正在读取本机用量')}</section>
      ${welcomeTip()}
      <div class="toolbar" id="live-tools"></div>
      <section class="panel processes"><div class="proc cols" id="live-cols">
      <span>进程名称</span><span>分类</span><span title="只比较同一组实例，成员变化时重新采样">近 60 秒</span>
      ${[['bytes','驻留内存'],['cpu','CPU'],['delta','内存变化']].map(([key,label])=>`<button data-do="order" data-id="${key}" data-name="${label}">${label}</button>`).join('')}
      </div><div id="live-list">${loading('正在读取进程')}</div></section>
      <div class="split live-foot"><span id="proc-count"></span><span>内存变化取相邻两次采样</span></div>`;
    liveStatus();liveToolbar();
    enterBalance();
    if(live.data){liveSummary(live.data);liveRows()}
    tick();
  },
  leave(){
    leaveBalance();
    clearTimeout(live.timer);cancelAnimationFrame(liveFrame);liveFrame=0;
    live.samples=[];live.paths.clear();live.times=[];live.data=null;live.paused=false;
    const holder=$('#live-list');
    if(holder){holder.view=null;holder.pool=null}
  },
  resume(){
    if(balance.dirty&&balance.mode==='drives')measureBalance('drives');
    tick();
  }
};
Object.assign(actions,{
  retryLive:tick,
  pause(){live.paused=!live.paused;title(live.paused?'paused':'live');liveStatus();tick()},
  resetLive(){live.exact=null;live.filter='all';live.query='';liveToolbar();liveRows()},
  liveFilter(id){if(live.exact){live.query='';live.exact=null}live.filter=id;liveToolbar();liveRows()},
  order(id){live.ascending=live.order===id&&!live.ascending;live.order=id;liveRows()},
  expand(id){if(live.open.has(id))live.open.delete(id);else live.open.add(id);liveRows()},
});
