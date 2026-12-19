'use strict';

// A launcher, not a command parser. Entries close over a fixed action and
// validated data already provided by the native backend. Never eval a query.
const finder=$('#palette');
// Keep the close callback outside the per-search scope.
finder.onclose=()=>{if(!finder.open)finder.replaceChildren()};
const shortcutLabel=boot.platform==='macos'?'⌘ K':'Ctrl K';
$('#find-any').innerHTML=`${icon('search',16)}<span>快速查找</span><kbd>${shortcutLabel}</kbd>`;
function matchCost(query,text){
  if(!query)return 0;
  const direct=text.indexOf(query);
  if(direct!==-1)return Math.min(30,direct);
  let cost=0;
  for(const token of query.split(/\s+/)){
    let pos=-1;
    for(const c of token){
      pos=text.indexOf(c,pos+1);
      if(pos<0)return Infinity;
    }
    cost+=40+pos+1-token.length;
  }
  return cost;
}
function chooseProcess(r){
  live.query=r.started?String(r.pid):r.name;live.filter='all';live.exact=r.started?keyOf(r):null;
  if(ui.page==='live'){liveToolbar();liveRows()}
  else openPage('live');
}
async function choosePlace(k){
  const epoch=ui.epoch;
  let path;
  if(k==='folder'||k==='profile')path=await request('pick',k);
  else path=(disk.places||await request('places'))[k];
  if(epoch!==ui.epoch)return;
  if(path)openPage('disk',path);
  else if(k!=='folder'&&k!=='profile')toast('找不到这个位置，请手动选择',true);
}
function showMatch(row,large){
  const v=disk.view;
  if(disk.job||!v)return;
  const list=large?v.large?.[disk.unit]:v.rows;
  if(!list?.some(r=>r.key===row.key)){toast('位置已变化，请重新查找',true);return}
  disk.mode=large?'large':'list';disk.map=false;disk.eco='';
  disk.q=row.name.toLowerCase();
  if(ui.page==='disk')diskRender();else openPage('disk');
}
function launchEntries(rows,processes){
  const entries=[];
  const add=(group,label,symbol,extra,detail,run)=>entries.push({
    group,label,symbol,detail,run,text:`${label} ${extra}`.toLowerCase()
  });
  const quick='快捷操作';
  add(quick,'启动追踪','plus','run watch 运行 命令','填写命令',()=>actions.launch());
  add(quick,'选择文件夹','folder','open 目录 磁盘 扫描','只读盘点',()=>choosePlace('folder'));
  if(boot.platform==='windows'){
    add(quick,'Git 工作树体检','branch','git worktree branch 分支 漂移 清理 体检',
      disk.view&&(disk.view.is_git||disk.view.ecosystems?.worktrees)?'检查当前扫描目录':'选择本地仓库',()=>actions.worktreesSmart());
  }
  add(quick,'任务时间轴','history','history timeline 按日 账单','最近任务',()=>openPage('history',{mode:'activity'}));
  for(const [place,[label,sym,english]] of Object.entries(shortcuts)){
    add(quick,place==='profile'?'从个人文件夹选择':'扫描'+label,sym,english+' 磁盘',english,()=>choosePlace(place));
  }
  for(const [key,label] of Object.entries(names)){
    add(quick,label,key,key+' '+({live:'进程 CPU 内存 memory',disk:'占用 文件 space',history:'账单 记录',vault:'恢复 缓存'}[key]),
      '打开页面',()=>openPage(key,key==='history'?{mode:'detail'}:undefined));
  }
  for(const [key,label] of Object.entries(themeNames)){
    add(quick,`${label}主题`,key==='dark'?'moon':key==='light'?'sun':'auto',key+' 颜色 外观 theme',key===ui.theme?'当前外观':'切换外观',()=>setTheme(key));
  }
  if(boot.platform==='windows')add(quick,'预览内存示例','play','demo 体验 示例 入门','约 10 秒',()=>actions.tryExample());
  add(quick,'使用指南','info','help 帮助 入门','F1',()=>actions.about());
  for(const row of rows){
    add('任务账单',row.label,'history',`${row.run_id} ${shortSource(row)} ${statusRow(row)}`,
      `${shortSource(row)} · ${dateText(row.started_at)}`,()=>openPage('history',{run:row.run_id}));
  }
  if(disk.view&&!disk.job){
    const visible=[...disk.view.rows,...(disk.view.large?.[disk.unit]||[])];
    const unique=new Set();
    for(const [i,r] of visible.entries()){
      if(unique.has(r.name))continue;
      unique.add(r.name);
      const large=i>=disk.view.rows.length;
      add('扫描结果',r.name,r.dir?'folder':'disk',r.dir?'文件夹 目录 folder':'文件 file',
        '上次结果 · '+size(r[disk.unit]),()=>showMatch(r,large));
    }
  }
  for(const r of processes){
    add('进程',labelOf(r),'live',`${r.name} ${groups[r.group]} ${r.pid}`,`PID ${r.pid} · ${size(r.bytes)}`,()=>chooseProcess(r));
  }
  return entries;
}
actions.palette=()=>{
  if(document.querySelector('dialog[open]'))return;
  finder.innerHTML=`<div class="find-field">${icon('search',21)}
    <input id="find-all" type="text" autocomplete="off" spellcheck="false" maxlength="120" role="combobox" aria-label="查找进程、任务、扫描结果和操作" aria-expanded="true" aria-controls="find-list" placeholder="查找进程、任务、扫描结果和操作">
    <button id="find-close" aria-label="关闭查找"><kbd>Esc</kbd></button></div>
    <div id="find-list" role="listbox" aria-label="匹配的结果"></div>
    <div class="find-foot"><small id="find-note"></small><small>↑ ↓ 选择　↵ 打开</small></div>`;
  const input=$('#find-all'),list=$('#find-list'),status=$('#find-note');
  const current=()=>finder.open&&input.isConnected;
  let rows=[],processes=live.data?.rows||[],items=[],selected=0,typing=false,asked=false,loading=false;
  let failed='';
  let entries=launchEntries(rows,processes);
  function move(index){
    if(!items.length)return;
    list.children[selected]?.setAttribute('aria-selected','false');
    selected=(index+items.length)%items.length;
    const target=list.children[selected];
    target?.setAttribute('aria-selected','true');
    if(target){
      input.setAttribute('aria-activedescendant',target.id);
      target.scrollIntoView({block:'nearest'});
    }
  }
  function draw(keep=false){
    if(!current())return;
    const q=input.value.trim().toLowerCase(),old=keep&&items[selected];
    const set=entries.map(e=>({e,cost:q?matchCost(q,e.text):0})).filter(v=>Number.isFinite(v.cost));
    if(q)set.sort((a,b)=>a.cost-b.cost);
    items=set.slice(0,80).map(v=>v.e);
    if(!items.length){
      list.innerHTML=`<div class="empty"><h3>${loading?'正在查找':'没有找到匹配项'}</h3><small>只能查找当前扫描结果和最近可读的任务。</small></div>`;
      input.removeAttribute('aria-activedescendant');
    }else{
      list.innerHTML=items.map((e,i)=>`<div role="option" id="opt-${i}" data-option="${i}" aria-selected="false" title="${esc(e.label)}">
        ${icon(e.symbol,17)}<span class="ellipsis">${esc(e.label)}</span><small class="ellipsis">${esc(e.detail)}</small><small>${e.group}</small>
      </div>`).join('');
      const restore=old?items.findIndex(e=>e.group===old.group&&e.text===old.text):-1;
      selected=0;
      if(restore<0)list.scrollTop=0;
      move(Math.max(0,restore));
    }
    status.textContent=failed||(!q?'只在本机查找':set.length>80?'只显示前 80 条':`${items.length} 项匹配`);
  }
  function choose(index){
    const item=items[index];
    if(!current()||!item)return;
    finder.close();
    Promise.resolve().then(item.run).catch(fail);
  }
  async function localMatches(){
    if(asked||!input.value.trim())return;
    asked=true;loading=true;
    const read=async(op,save)=>{
      try{const v=await request(op);if(current()&&v)save(v)}
      catch{failed=op==='history'?'账单暂时无法读取':'进程暂时无法读取'}
    };
    await Promise.all([
      read('history',v=>rows=v.rows),
      ui.page==='live'?null:read('peek',v=>processes=v.rows)
    ]);
    if(current()){
      loading=false;
      entries=launchEntries(rows,processes);
      draw(true);
    }
  }
  input.oninput=()=>{localMatches();draw()};
  input.oncompositionstart=()=>typing=true;
  input.oncompositionend=()=>typing=false;
  input.onkeydown=e=>{
    if(e.isComposing||typing)return;
    if(e.key==='ArrowDown'||e.key==='ArrowUp'){
      e.preventDefault();move(selected+(e.key==='ArrowDown'?1:-1));
    }
    if(e.key==='Enter'){e.preventDefault();if(!e.repeat)choose(selected)}
    if((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==='k'){e.preventDefault();finder.close()}
  };
  list.onclick=e=>{
    const row=e.target.closest('[data-option]');
    if(row)choose(+row.dataset.option);
  };
  $('#find-close').onclick=()=>finder.close();
  finder.showModal();
  input.focus();
  draw();
};
