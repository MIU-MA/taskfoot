'use strict';
// Dismissing the hint is a local WebView preference. The guide always stays
// available via F1, even if the WebView doesn't allow local storage.
let tipHidden=false;
try{tipHidden=!boot.check&&localStorage.getItem('hideWelcome')==='1'}catch{}
function welcomeTip(){
  if(tipHidden)return '';
  return `<div class="welcome" id="welcome">
    ${icon('star',17)}<b>第一次用？</b><span>从这里了解内存和磁盘占用。</span>
    <div class="inline">
      ${boot.platform==='windows'?action('tryExample','预览 10 秒示例','play','tight'):''}
      ${action('about','使用指南','right','tight plain')}
      ${btn('dismissWelcome','不再显示这条提示','close','plain tight')}
    </div></div>`;
}

// A guide can open a view or a preview, never a command, scan or file action.
const guideTopics={
  live:{
    name:'看总览',title:boot.platform==='windows'?'空间去哪了？谁在占内存？':'谁在占用内存？',
    steps:boot.platform==='windows'?['用本版「启动追踪」或接入新版 Codex、Orca 钩子。关掉工作台也可以记录任务开始和结束时的磁盘读数。','看「今日账单」的前三条建议。点「查看依据」对比时间和大小，点「定位」核对目录。任务期间的变化也可能来自别的程序。','没有任务记录时，点「查找增长」记下起点，安装或构建后点「复测」。下方可以搜索进程，查看近 60 秒的内存曲线。']:['在「实时总览」搜索程序名，例如 Codex。','点开一组进程，看每个进程用了多少内存。','观察近 60 秒的曲线。短暂上涨很常见，持续上涨才值得跟进。'],
    target:'去搜索进程',symbol:'search'
  },
  disk:{
    name:'找大文件',title:'空间都用在了哪里？',
    steps:['在「磁盘空间」选择文件夹，或把文件夹拖进窗口。','在 Windows 上点「复核清单」，检查具体依赖的重装线索和占用进程。','普通文件先预览再回收。符合条件的 Node 依赖可以先隔离，在「隔离与恢复」放回原处。'],
    target:'打开磁盘空间',symbol:'disk'
  },
  history:{
    name:'追踪程序',title:'一次运行留下了什么？',
    steps:[boot.platform==='windows'?'选好工作目录，展开「存储防护」。可把临时文件放到其他盘，也可设置低于多少 GiB 就不启动。':'点「启动追踪」，填写工作目录、程序和参数。','填入程序和参数，或预览内存示例。点「开始追踪」后看账单里的曲线和收尾建议。','从「任务账单」选「程序」找回曲线。Codex 和 Orca 自动登记的会话只记录目录。'],
    target:'启动追踪',symbol:'plus'
  },
  vault:{
    name:'恢复缓存',title:'担心清错，怎么放回去？',
    steps:['从「磁盘空间」的复核清单检查 Node 依赖，或查找已追踪任务的 Vite、Prisma 缓存。','确认后才会移到同一卷的隔离区。这时仍占空间。','需要时点「原地恢复」。原位置已有新文件会停止。已经移到回收站的隔离项请先从系统还原。'],
    target:'打开隔离与恢复',symbol:'vault'
  }
};
function guideArt(topic){
  const plots={
    live:'<path d="M4 45H132M4 28H132M4 11H132" opacity=".14"/><path d="M5 39L19 34L27 38L38 20L50 26L66 17L77 22L87 10L98 17L110 13L122 18L131 9"/><circle cx="131" cy="9" r="3" fill="currentColor"/>',
    disk:'<g fill="currentColor" stroke="none"><rect x="10" y="4" width="62" height="46" rx="5" opacity=".76"/><rect x="76" y="4" width="50" height="21" rx="4" opacity=".42"/><rect x="76" y="29" width="30" height="21" rx="4" opacity=".28"/><rect x="110" y="29" width="16" height="21" rx="4" opacity=".18"/></g>',
    history:'<path d="M5 45H132M5 27H132M5 9H132" opacity=".14"/><path d="M6 42H32V26H53V10H86V42H130"/><path d="M105 4V50" stroke-dasharray="3 4" opacity=".55"/>',
    vault:'<path d="M14 14H51V23H14ZM17 24V43H48V24M28 30H37M78 21H58L65 14M58 21L65 28M87 15H99L103 20H122V43H87Z"/><path d="M87 26H122" opacity=".55"/>'
  };
  return `<svg viewBox="0 0 136 54" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round">${plots[topic]}</svg>`;
}
function openGuide(topic){
  const win=boot.platform==='windows';
  const topics=Object.keys(guideTopics).filter(id=>win||id!=='vault');
  if(!topics.includes(topic))topic='live';
  const current=guideTopics[topic];
  const preview=win&&(topic==='live'||topic==='history');
  const onPage=topic===ui.page&&tourSteps().some(([selector])=>$(selector)?.getClientRects().length);
  const d=modal('使用指南',`<div class="tabs guide-tabs" aria-label="选择想做的事">
    ${topics.map(id=>`<button type="button" data-do="guideTopic" data-id="${id}" aria-pressed="${id===topic}">${icon(id,16)}${guideTopics[id].name}</button>`).join('')}
    </div>
    <section id="guide-topic" aria-live="polite" data-topic="${topic}">
      <div class="guide-art"><h3>${current.title}</h3>${guideArt(topic)}</div>
      <ol>${current.steps.map(text=>`<li>${text}</li>`).join('')}</ol>
      <div class="modal-actions">
        ${onPage?action('guideGo','带我看本页','find',preview?'guided':'primary','tour'):''}
        ${!onPage||preview?action('guideGo',current.target,current.symbol,preview?'':'primary',topic):''}
        ${preview?action('guideGo','预览 10 秒示例','play','primary','example'):''}
      </div>
    </section>
    <details class="guide-keys"><summary>快捷键与版本信息</summary>
      <p>Ctrl + K 快速查找　·　Ctrl + 1–4 切换页面　·　Ctrl + F 搜索</p>
      <p>磁盘页按 Ctrl + O 选目录，Ctrl + H 隐藏根路径。文件名和弹窗仍可见。</p>
      <p>TaskFoot v${esc(boot.version)} · ${esc(boot.platform)} · 记录保存在本机</p>
    </details>
    ${boot.softwareTest?'<p class="notice">软件绘制测试版 · 已请求关闭本窗口的硬件加速，CPU 用量和流畅度可能变化。</p>':''}
    ${ui.graphicsFailed?'<p class="notice">图形进程曾意外退出。最小化时将保留页面，任务不会重跑。若持续闪屏，可关闭窗口，用 --lite 启动备用界面。</p>':''}`,'guide');
  $('[aria-pressed=true]',d).focus({preventScroll:true});
}
Object.assign(actions,{
  dismissWelcome(){
    tipHidden=true;
    if(!boot.check){try{localStorage.setItem('hideWelcome','1')}catch{}}
    $('#welcome')?.remove();
    $('#about').focus({preventScroll:true});
  },
  guideTopic:openGuide,
  guideGo(id){
    if(!dialog.open||!$('#guide-topic',dialog))return;
    dialog.close();
    if(id==='tour')return startTour();
    if(id==='example')return actions.tryExample();
    if(id==='history')return actions.launch();
    if(!['live','disk','vault'].includes(id))return;
    actions.nav(id);
    if(id==='live')$('#live-search')?.focus();
    if(id==='disk')$('#body [data-do=folder]')?.focus();
    if(id==='vault')$('#cache-finder')?.focus();
  }
});

// A short tour follows the controls currently on screen. Only selectors and
// captions are retained. No clicks are forwarded to the highlighted target.
function tourSteps(){
  switch(ui.page){
    case 'live':return [
      ['#balance .balance-actions','找出哪里变大了','点「查找增长」或选择目录，等安装或构建结束后点「复测」。看到缓存增长时，点「定位」直接找到它。'],
      ['#balance .balance-trash','核对回收站','移入回收站仍会占用原盘。点这里打开系统回收站，检查原位置和删除时间。'],
      ['#live-tools .tabs','缩小范围','只关心 Codex 或 Orca？选「AI 助手」就能先看这一类。'],
      ['#live-tools .search','找一个程序','输入程序名或进程编号。清空搜索框就能回到当前分类。'],
      ['#live-cols [data-id=bytes]','看谁占得多','点「驻留内存」排序，再点进程组展开。看近 60 秒的变化，留意内存有没有回落。']
    ];
    case 'disk':return [
      ['.dropzone [data-do=folder]','从一个文件夹开始','选择你想检查的文件夹，也可以把它拖进窗口。扫描只会读取文件信息。'],
      ['.places [data-id=temp]','先找临时文件','点这里盘点临时目录。扫描后先看复核建议，或切换到「最大文件」。'],
      ['#head [data-do=stopScan]','随时停止','停止本次扫描不会删除文件。'],
      ['#review-entry','扫描后先点这里','按具体目录检查依赖、占用和保留原因。确认前不会移动任何文件。'],
      ['#crumbs','回到上一级','点路径里的目录名返回。双击列表里的文件夹可继续查看下级。'],
      ['#body [data-do=viewMode][data-id=large]','只看大文件','按大小列出最多 50 个可定位的文件。点放大镜找原件，先确认用途。'],
      ['#head [data-do=chooseDisk]','换个位置','想查其他目录时，从这里选择新的扫描起点。']
    ];
    case 'history':return [
      ['#receipt-body .empty [data-do=tryExample],.intro [data-do=tryExample]','看第一条曲线','先预览示例，再点「开始追踪」。约 10 秒后就能看到内存上涨又回落。'],
      ['#book-filter .tabs','先选记录类型','「程序」只看主动追踪的命令。「需关注」包括中断、未结束和有增长迹象的记录。'],
      ['.session-folders #measure-action button','看会话留下的文件','点这里重新读取登记的两个目录。「未记录」表示当时没拿到大小，不代表目录为空。'],
      ['.receipt-sum .values','先看三个数','看程序用了多少内存、留下了多少临时文件，以及最后一次检查时还有几个进程。'],
      ['#pids','读一条内存曲线','点进程名只看这个进程。鼠标沿曲线移动，对照同一时刻的内存和磁盘读数。'],
      ['#day-input','按天查找','换到任务开始的日期，点一行打开详情。'],
      ['#head [data-do=launch]','记录下一次运行','选择要追踪的程序。确认开始后才会执行。']
    ];
    case 'vault':return [
      ['.vault-item [data-do=restore]','把缓存放回去','项目运行不正常时，核对原位置后再恢复。如果有同名新文件，恢复会停止。'],
      ['.vault-item [data-do=discard]','确认不用再回收','这一步会移入系统回收站。此后需从回收站还原，空间也可能仍被占用。'],
      ['#cache-finder','先查已有的任务','只在最近的任务记录里找缓存。找到后点「检查缓存」，再决定是否隔离。'],
      ['.cache-matches [data-do=inspectCache]','先做只读检查','打开对应账单，重新核对文件和占用状态。检查通过后还要你确认才会移动。'],
      ['.none-found [data-do=launch]','还没有符合条件的缓存','用「启动追踪」运行会生成 Vite 或 Prisma 缓存的程序。内存示例只演示内存变化。'],
      ['.vault-links [data-id=disk]','从磁盘空间开始','选择临时文件夹，点「复核清单」，可以检查 Node 依赖。']
    ];
    default:return [];
  }
}
function startTour(){
  const steps=tourSteps().filter(([selector])=>$(selector)?.getClientRects().length);
  if(!steps.length)return toast('页面正在更新，请稍后再试。');
  const page=ui.epoch;
  const walk=document.createElement('dialog');
  walk.id='walk';
  walk.setAttribute('aria-labelledby','walk-title');
  walk.setAttribute('aria-describedby','walk-text');
  const positions=$$('#body,#receipt-body').map(node=>[node,node.scrollTop]);
  let index=0;
  function position(){
    if(!walk.open)return;
    const el=$(steps[index][0]);
    if(page!==ui.epoch||!el?.getClientRects().length){walk.close();return}
    el.scrollIntoView({block:'nearest',inline:'nearest',behavior:'instant'});
    const r=el.getBoundingClientRect(),card=$('.walk-card',walk);
    const clamp=(n,limit)=>Math.max(12,Math.min(n,limit-12));
    Object.assign($('.walk-ring',walk).style,{
      left:r.left-5+'px',top:r.top-5+'px',width:r.width+10+'px',height:r.height+10+'px'
    });
    const below=r.bottom+16+card.offsetHeight<=innerHeight-12;
    card.style.left=clamp(r.left+(r.width-card.offsetWidth)/2,innerWidth-card.offsetWidth)+'px';
    card.style.top=clamp(below?r.bottom+16:r.top-card.offsetHeight-16,innerHeight-card.offsetHeight)+'px';
  }
  function draw(){
    const [,title,text]=steps[index];
    walk.innerHTML=`<div class="walk-ring"></div><div class="walk-card panel">
      <div class="split"><small>${names[ui.page]}　${index+1} / ${steps.length}</small>
        <button class="btn square plain tight" aria-label="结束引导" data-end>${icon('close',16)}</button></div>
      <h3 id="walk-title">${title}</h3><p id="walk-text" class="prose">${text}</p>
      <div class="modal-actions">${index?'<button class="btn plain tight" data-prev>上一步</button>':''}
        <button class="btn primary tight" data-next>${index+1===steps.length?'知道了':'下一步'}</button></div></div>`;
    position();
    $('[data-next]',walk).focus({preventScroll:true});
  }
  const observer=new ResizeObserver(position);
  walk.onclick=e=>{
    if(e.target.closest('[data-next]')&&index+1<steps.length){index++;draw()}
    else if(e.target.closest('[data-prev]')&&index>0){index--;draw()}
    else if(e.target===walk||e.target.closest('[data-next],[data-end]'))walk.close();
  };
  walk.onclose=()=>{
    observer.disconnect();
    walk.remove();
    for(const [node,top] of positions)if(node.isConnected&&page===ui.epoch)node.scrollTop=top;
  };
  document.body.append(walk);
  walk.showModal();
  draw();
  // A native modal keeps the controls underneath inert, even on touch.
  observer.observe(walk);
}
