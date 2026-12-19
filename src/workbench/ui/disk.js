'use strict';
const disk={places:null,view:null,trail:[],job:null,sort:'size',unit:'allocated',q:'',asc:false,selected:'',map:true,hidden:false,mode:'tree',basket:[],eco:'',observer:null,error:null};
const shortcuts={
  temp:['临时文件','temp','TEMP'],
  local:['应用数据','local',boot.platform==='windows'?'LocalAppData':'应用支持目录'],
  downloads:['下载','download','Downloads'],
  profile:['个人文件夹','home','选择子目录'],
};
const protections={source:'源码',git:'Git 仓库',environment:'环境配置',outputs:'交付成果',credentials:'凭据',backup:'备份',database:'数据库',postgres_data:'数据库目录',docker_data:'数据卷',virtual_disk:'虚拟磁盘',shared_file:'共享文件',linked_file:'硬链接'};
const skipped={reparse_skipped:'链接',permission_denied:'权限不足',scan_limit:'达到扫描上限',identity_changed:'发生变化',placeholder_skipped:'云端占位',offline_skipped:'离线文件',invalid_name:'无效名称',entry_changed:'扫描时有变化',unreadable:'不可读取'};
function diskPlace(){
  title('disk');
  heading('磁盘空间','','');
  const picks=Object.entries(shortcuts).map(([k,[label,symbol,note]])=>`<button class="shortcut panel" data-do="shortcut" data-id="${k}" title="${esc(disk.places?.[k]||label)}">
    <span class="place-ico">${icon(symbol,21)}</span><span><b>${label}</b><small>${note}</small></span>${icon('right',15)}</button>`).join('');
  $('#body').innerHTML=`<section class="disk-home">
    ${disk.error?`<div class="notice">${esc(disk.error)}</div>`:''}
    <div class="dropzone"><div class="drop-art">${icon('folder',46)}</div><h2>哪个文件夹最占空间？</h2>
    <p>把文件夹拖到窗口，或选择一个位置开始扫描。</p>
    ${action('folder','选择文件夹','folder','primary')}</div>
    <div class="split"><h3>常用位置</h3><small>只读取名称和文件信息</small></div>
    <div class="places">${picks}</div>
    ${disk.view?`<div class="inline"><button class="btn" data-do="resumeDisk">${icon('back')}返回上次结果</button><span class="muted ellipsis">${esc(disk.hidden?'已隐藏根路径':disk.view.root)}</span></div>`:''}
  </section>`;
}
const scanTime=ms=>ms<1000?Math.max(1,Math.round(ms))+' 毫秒':duration(ms);
// A quick refresh shouldn't tear down the whole accessibility tree or
// allocate a compositing layer for a spinner that is never seen.
for(const name of ['click','dblclick','keydown','change']){
  document.addEventListener(name,e=>{
    if(!disk.job||!e.target.closest?.('.disk-layout,[data-do=chooseDisk]'))return;
    if(name==='keydown'&&!['Enter',' '].includes(e.key))return;
    e.preventDefault();e.stopImmediatePropagation();
  },true);
}
function stopMap(){
  disk.observer?.disconnect();
  disk.observer=null;
}
function leaveScan(){
  if(!disk.job)return;
  clearInterval(disk.job.timer);clearTimeout(disk.job.delay);
  request('cancel',disk.job.id).catch(()=>{});
  disk.job=null;
}
async function scanFolder(target,trail=[],drill=false){
  if(!target||ui.page!=='disk')return;
  leaveScan();
  const receipt=!drill&&target.run?target:null;
  const wtKey=!drill&&target.worktree?target:null;
  const refresh=!drill&&!wtKey&&(target===disk.view?.root||receipt&&disk.receipt===receipt)&&!!$('#crumbs');
  if(!refresh)stopMap();
  const path=drill?disk.view.root+(boot.platform==='windows'?'\\':'/')+target.name:wtKey?(wtKey.label||'Git 工作树'):receipt?(receipt.dir==='work'?'任务工作目录':'任务临时目录'):target;
  if(!refresh)heading('磁盘空间','',action('stopScan','停止','close'));
  title('scanning');
  if(!refresh)$('#body').innerHTML=`<section class="panel scan-wait"><i class="spinner"></i><h2>正在统计文件大小</h2><p class="selectable">${esc(disk.hidden?'已隐藏根路径':path)}</p><small id="scan-count">正在检查目录…</small></section>`;
  const task=drill?request('drill',{key:target.key}):wtKey?request('worktree_scan',{key:wtKey.worktree}):request('scan',{...(receipt||{root:target}),revision:refresh?disk.view.revision:null});
  // A slow host must not create a queue of obsolete progress requests.
  // In-place refresh keeps the previous view and has no item counter.
  let reading=false;
  const progress=async()=>{
    if(reading||task!==disk.job||!$('#scan-count'))return;
    reading=true;
    try{
      const value=await request('progress',task.id).catch(()=>null);
      if(task===disk.job&&value!=null&&$('#scan-count'))$('#scan-count').textContent=`已查看 ${num(value)} 项`;
    }finally{reading=false}
  };
  disk.job=task;
  if(refresh)task.delay=setTimeout(()=>{
    if(task!==disk.job)return;
    const button=$('[data-do=rescan]');
    if(button){button.innerHTML='<i class="spinner"></i>';button.dataset.do='stopScan';button.title='停止';}
  },320);
  if(!refresh)task.timer=setInterval(progress,430);
  disk.error=null;
  try{
    const result=await task;
    if(task!==disk.job)return;
    if(result.unchanged&&refresh){
      title('results');
      disk.view.elapsed=result.elapsed;
      if(boot.platform==='windows'){
        disk.view.difference={logical:0,allocated:disk.view.allocated==null?null:0,rows:[]};
        showChanges();
      }
      const elapsed=$('#elapsed'),next=scanTime(result.elapsed);
      if(elapsed.textContent!==next)elapsed.textContent=next;
      const button=$('[data-do=stopScan]');
      if(button){button.innerHTML=icon('refresh');button.dataset.do='rescan';button.title='重新扫描';}
      return;
    }
    disk.view=result;
    disk.basket=result.basket||[];
    disk.eco='';
    disk.trail=[...trail,result.root];
    if(!trail.length&&!refresh){disk.receipt=receipt;disk.hidden=false}
    disk.q='';disk.selected='';
    if(disk.unit==='allocated'&&result.allocated==null)disk.unit='logical';
    diskRender();
    if((drill||trail.length)&&disk.map&&!matchMedia('(prefers-reduced-motion: reduce)').matches){
      $('#map').animate?.([{transform:drill?'scale(.96)':'scale(1.02)',opacity:.6},{transform:'none',opacity:1}],{duration:180,easing:'ease-out'});
    }
  }catch(err){
    if(task!==disk.job)return;
    if(disk.view){diskRender();fail(err)}
    else{disk.error=err.message;diskPlace()}
  }finally{
    clearInterval(task.timer);clearTimeout(task.delay);
    if(task===disk.job)disk.job=null;
  }
}
const proportion = amount => {
  const total=disk.view[disk.unit];
  if(!Number.isFinite(amount)||!Number.isFinite(total)||!total)return '—';
  const ratio=amount/total*100;
  return ratio>0&&ratio<.01?'<0.01%':pct(ratio,2);
};
const palette=['green','blue','purple','gold','teal','coral','lilac','mint','slate'];
function diskRender(){
  const v=disk.view;
  if(!v){diskPlace();return}
  title('results');
  heading('磁盘空间','',btn('rescan','重新扫描','refresh','plain')+action('chooseDisk','更换位置','folder'));
  const info=v.complete?'':`<button class="tag warn" data-do="limits">${icon('alert',13)}部分结果</button>`;
  $('#body').innerHTML=`<section class="disk-layout">
    <div class="split disk-path"><div class="inline">
      ${disk.trail.length>1?btn('up','返回上一级','back','tight'):icon('folder',19)}
      <div id="crumbs"></div><span id="mask-root"></span></div>
      <div class="inline"><span id="changes"></span>${info}<small>${num(v.entries)} 项 · <span id="elapsed">${scanTime(v.elapsed)}</span></small></div></div>
    ${v.products?reviewBanner(v):''}
    <div class="panel disk-data">
      <div class="map-summary"><div class="inline"><strong id="disk-value"></strong><span id="disk-side" class="muted"></span></div>
        <div class="inline">${v.allocated!=null?tabs('unit',{allocated:'磁盘占用',logical:'文件大小'},disk.unit):'<small>文件大小</small>'}
          ${tabs('viewMode',v.large?modes:{tree:'矩形图',sun:'旭日图',list:'列表'},disk.mode)}</div></div>
      <div id="map" ${disk.map?'':'hidden'}></div>
    </div>
    ${v.ecosystems?health():''}
    <div class="toolbar disk-tool">${search('disk-search','筛选名称',disk.q)}
      <span id="disk-tip" class="ellipsis muted mini"></span>
      ${btn('diskInfo','如何阅读','info','plain tight')}</div>
    <div class="panel disk-table">
      <div class="drow cols"><span>名称</span><button data-do="dsort" data-id="size">大小</button><span>占比</span><button data-do="dsort" data-id="date">最近修改</button><span>操作</span></div>
      <div id="disk-list"></div>
    </div>
    <div id="basket" hidden></div>
  </section>`;
  $('#disk-search').oninput=e=>{disk.q=e.target.value.trim().toLowerCase();diskRows()};
  drawCrumbs();showChanges();
  stopMap();
  disk.observer=new ResizeObserver(([entry])=>{
    const {width,height}=entry.contentRect;
    if(ui.page==='disk'&&entry.target===$('#map')&&(Math.abs(width-disk.mapWidth)>.6||Math.abs(height-disk.mapHeight)>.6))paintMap()
  });
  disk.observer.observe($('#map'));
  diskRows();
}
const sourceRows=()=>disk.mode==='large'?disk.view?.large?.[disk.unit]||[]:disk.view?.rows||[];
const visibleLocations=()=>sourceRows().filter(r=>(!disk.q||r.name.toLowerCase().includes(disk.q))&&(!disk.eco||r.ecosystems?.[disk.eco]));
const getRow=id=>sourceRows().find(r=>r.key===id);
function diskTip(){
  const rows=visibleLocations();
  if(disk.mode==='large')return `最大的 ${rows.length} 个文件 · 已排除受保护项，点击放大镜定位`;
  const total=disk.view.count;
  return `${rows.length}${total>rows.length?' / '+num(total):''} 项${disk.eco?' · 含'+ecosystems[disk.eco]+' 的位置':''} · 双击文件夹进入，点击放大镜定位`;
}
function mapData(){
  const values=visibleLocations().map(r=>({...r,value:r[disk.unit]})).sort((a,b)=>b.value-a.value);
  const other=disk.view[disk.unit]-values.reduce((s,r)=>s+(r.value||0),0);
  if(other>0)values.push({name:disk.q?'其他项目':'其余项目',key:'rest',value:other});
  return values;
}
function diskRows(){
  const v=disk.view;
  const rows=visibleLocations();
  const basis=disk.unit==='allocated';
  const total=v[disk.unit];
  $('#disk-value').textContent=(v.complete?'':'已看到 ')+size(total);
  $('#disk-side').textContent=(basis?'文件大小 '+size(v.logical):v.allocated!=null?'磁盘占用 '+size(v.allocated):'分配大小未知');
  $('#disk-tip').textContent=diskTip();
  const ranked=disk.mode==='large';
  const windows=boot.platform==='windows';
  $$('.drow.cols button').forEach(el=>el.innerHTML=(el.dataset.id==='date'?'最近修改':(basis?'磁盘占用':'文件大小'))+(el.dataset.id===disk.sort?icon(disk.asc?'arrowup':'arrowdown',14):''));
  const value=r=>disk.sort==='date'?Date.parse(r.modified)||0:r[disk.unit];
  rows.sort((a,b)=>(value(a)-value(b))*(disk.asc?1:-1)||a.name.localeCompare(b.name));
  const colors=new Map(mapData().map((r,i)=>[r.key,palette[i%palette.length]]));
  $('#disk-list').innerHTML=rows.map((r,i)=>{
    const label=Object.keys(r.reasons||{}).map(s=>protections[s]||'受保护').join('、');
    const warn=r.block||label;
    return `<div class="drow line ${r.key===disk.selected?'chosen':''}" tabindex="0" role="group" data-key="${r.key}">
     <div class="dname">${ranked?'<span class="index">'+(i+1)+'</span>':windows?markControl(r):''}<span class="entry-icon ${ranked?'':colors.get(r.key)}">${icon(r.dir?'folder':'file',17)}</span>
       <span class="ellipsis" title="${esc(r.name)}">${esc(r.name)}</span>
       ${warn&&windows?btn('explainItem','保留原因 · '+(label||warn),'lock','plain tight why',r.key):''}</div>
     <span title="${num(r[disk.unit])} B">${size(r[disk.unit])}</span>
     <span class="muted">${esc(proportion(r[disk.unit]))}</span>
     <span class="muted" title="${esc(r.modified?new Date(r.modified).toLocaleString():'未知')}">${age(r.modified)}</span>
     <div class="inline">${windows&&!ranked?btn('probe','检查占用进程','live','plain tight',r.key):''}
       ${btn('reveal','在文件管理器中定位','find','plain tight',r.key)}
       ${r.dir?btn('drill','进入文件夹','right','plain tight',r.key):''}</div>
    </div>`;
  }).join('')||empty('folder',disk.q?'没有匹配的项目':'没有可显示的文件',disk.q?'调整关键词或返回上级。':v.complete?'此处没有可计量的内容。':'部分目录未能读取。');
  $('#disk-list').scrollTop=0;
  paintBasket();
  paintMap();
  for(const area of [$('#disk-list'),$('#map')]){
    area.onpointerover=e=>linkDisk(e.target.closest('[data-key]')?.dataset.key);
    area.onpointerleave=()=>linkDisk(null);
    area.onclick=e=>{
      if(e.target.closest('button,label,input,[data-do]'))return;
      const key=e.target.closest('[data-key]')?.dataset.key;
      if(!getRow(key))return;
      if(area.id==='map'&&getRow(key).dir){actions.drill(key);return}
      disk.selected=key;
      $$('[data-key]').forEach(el=>el.classList.toggle('chosen',el.dataset.key===key));
      if(area.id==='map'){
        const line=$('.drow[data-key="'+key+'"]');
        line?.scrollIntoView({block:'nearest',behavior:matchMedia('(prefers-reduced-motion: reduce)').matches?'instant':'smooth'});
      }
    };
    area.ondblclick=e=>{
      if(e.target.closest('button,label,input,[data-do]'))return;
      const key=e.target.closest('[data-key]')?.dataset.key;
      const r=getRow(key);
      if(r?.dir)actions.drill(key);else if(r)actions.reveal(key).catch(fail);
    };
    area.onkeydown=e=>{
      if(e.target.closest('button,label,input,[data-do]')||e.key!=='Enter')return;
      const key=e.target.closest('[data-key]')?.dataset.key;
      if(getRow(key)?.dir)actions.drill(key);else if(getRow(key))actions.reveal(key).catch(fail);
    };
  }
}
function linkDisk(key){
  if(disk.linked===key&&$('.linked'))return;
  disk.linked=key;
  const tip=$('#disk-tip'),r=getRow(key);
  if(tip)tip.textContent=r?r.name+' · '+size(r[disk.unit])+' · '+proportion(r[disk.unit]):diskTip();
  $$('.linked').forEach(el=>el.classList.remove('linked'));
  if(key&&key!=='rest')$$('[data-key="'+key+'"]').forEach(el=>el.classList.add('linked'));
}
function paintMap(){
  const map=$('#map');
  if(!map||!disk.map||!disk.view)return;
  const w=map.clientWidth,h=map.clientHeight;
  if(w<1||h<1)return;
  disk.mapWidth=w;disk.mapHeight=h;
  const list=mapData().map((r,i)=>({...r,color:r.key==='rest'?'other':palette[i%palette.length]}));
  if(disk.mode==='sun')return sunburst(map,list,w,h);
  const tiles=squarify(list,w,h);
  const markup=tiles.map(({item:r,x,y,w,h})=>{
    if(w<3||h<3)return '';
    const name=fitLabel(r.name,w-24),sub=`${size(r.value)} · ${proportion(r.value)}`;
    return `<g data-key="${r.key}" transform="translate(${x} ${y})" class="${r.color}${r.key===disk.selected?' chosen':''}">
      <title>${esc(r.name+' · '+sub)}</title>
      <rect x="2" y="2" width="${w-3}" height="${h-3}" rx="6"/>
      ${h>=25&&w>38?`<text x="13" y="${Math.min(24,h-7)}">${esc(name)}</text>`:''}
      ${h>48&&w>75?`<text class="tile-sub" x="13" y="42">${esc(w>160?sub:size(r.value))}</text>`:''}</g>`;
  }).join('');
  map.innerHTML=markup?`<svg width="100%" height="100%" role="img" aria-label="按大小绘制的磁盘占比色块图">${markup}</svg>`:'<div class="loading">没有可绘制的内容</div>';
}
views.disk={
  async enter(path){
    const epoch=ui.epoch;
    if(!disk.places)disk.places=await request('places').catch(()=>({}));
    if(epoch!==ui.epoch)return;
    if(typeof path==='string'||path?.run||path?.worktree)scanFolder(path);
    else if(disk.view)diskRender();
    else diskPlace();
  },
  leave(){leaveScan();stopMap()},
  paint:paintMap
};
Object.assign(actions,{
  async folder(){const p=await request('pick');if(p)scanFolder(p)},
  async shortcut(key){
    const p=key==='profile'?await request('pick','profile'):disk.places[key];
    if(p)scanFolder(p);
    else if(key!=='profile')toast('未找到常用目录，请手动选择',true);
  },
  chooseDisk(){disk.error=null;stopMap();diskPlace()},
  resumeDisk:diskRender,
  stopScan(){leaveScan();diskRender();toast('已停止扫描')},
  rescan(){if(disk.view)scanFolder(disk.trail.length===1&&disk.receipt||disk.view.root,disk.trail.slice(0,-1))},
  unit(id){disk.unit=id;diskRender()},
  dsort(id){disk.asc=id===disk.sort&&!disk.asc;disk.sort=id;diskRows()},
  drill(id){const item=getRow(id);if(item?.dir)scanFolder(item,disk.trail,true)},
  up(){if(disk.trail.length>1&&$('#crumbs'))actions.breadcrumb(disk.trail.length-2)},
  breadcrumb(i){if(+i!==disk.trail.length-1)scanFolder(+i===0&&disk.receipt||disk.trail[+i],disk.trail.slice(0,+i))},
  async reveal(id){await request('reveal',{key:id})},
  recycle(id){return reviewAction({kind:'recycle',key:id},actions.rescan)},
  diskInfo(){modal('怎么看这份结果？',`<div class="form">
    <p class="prose">色块面积和百分比都按整个扫描范围计算。筛选只改变展示，灰块包含未展示的内容。悬停可高亮对应行，点击文件夹色块可进入。旭日图内圈表示位置，外圈表示其中的依赖、归档、受保护内容和其他文件。</p>
    <p class="prose">文件大小按文件身份去重。磁盘占用使用系统报告的分配量，受稀疏文件、压缩和共享影响。最近修改采用已看到的最新文件时间。</p>
    <p class="prose">${boot.platform==='windows'?'绿色表示已找到可重建的来源，黄色需自行确认，红色不能勾选。心电图按钮可查看占用。归档可能存着唯一成果。清单按文件大小合计。最大文件榜只显示前 50 个可定位的非保护文件。':'此平台仅提供只读查看。文件位置可通过放大镜在文件管理器内打开。'}</p>
    <div class="hint">本次看到 ${size(disk.view.protected)} 受保护内容。</div>
    </div>`)},
  limits(){
    const v=disk.view;
    const list=Object.entries(v.reasons||{}).map(([k,n])=>`${skipped[k]||'未能核验'} ${num(n)} 项`).join(' · ');
    modal('扫描没有覆盖全部内容',`<p class="prose">${esc(list||'有项目无法读取、发生变化或达到扫描上限。')} 大小仅包含已看到的文件。可以进入具体子目录重新扫描。</p>`);
  }
});
