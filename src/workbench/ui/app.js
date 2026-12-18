'use strict';
const themePreference=matchMedia('(prefers-color-scheme: dark)');
const themeNames={light:'浅色',dark:'深色',auto:'跟随系统'};
function setTheme(name) {
  ui.theme=name;
  document.documentElement.dataset.theme=name==='auto'?(themePreference.matches?'dark':'light'):name;
  $('#themes').innerHTML=Object.entries(themeNames).map(([key,label])=>`<button data-do="theme" data-id="${key}" aria-pressed="${name===key}" title="${label}" aria-label="${label}">${icon(({light:'sun',dark:'moon',auto:'auto'})[key],16)}</button>`).join('');
  views[ui.page]?.paint?.();
}
themePreference.addEventListener('change',()=>{if(ui.theme==='auto')setTheme('auto')});
const names={live:'实时总览',disk:'磁盘空间',history:'任务账单',vault:'隔离与恢复'};
$('nav').innerHTML=Object.entries(names).map(([id,name])=>`<button data-do="nav" data-id="${id}" aria-label="${name}" title="${name}">${icon(id,19)}<span>${name}</span></button>`).join('');
$('#about').innerHTML=`${icon('info',15)}使用帮助<span>v${esc(boot.version)}</span>`;
$('#about').title='使用帮助';
setTheme(boot.theme);

window.taskfootEvent = msg=>{
  if(msg.event){
    if(msg.event==='compact'){
      compactMode(msg.value,msg.enabled);
      if(!msg.enabled)toast('托盘暂不可用，已回到工作台',true);
      return;
    }
    if(msg.event==='refresh'&&!ui.compact&&!document.querySelector('dialog[open]'))actions.refresh();
    if(msg.event==='suspend'){
      ui.suspended=msg.value;
      if(ui.suspended){
        clearTimeout(trayState.timer);clearTimeout(historyPage.timer);clearTimeout(live.timer);
      }else resumeView();
    }
    if(msg.event==='drop'&&!ui.compact&&!document.querySelector('dialog[open]')&&typeof msg.value==='string')openPage('disk',msg.value);
    if(msg.event==='finished'){
      ui.running.delete(msg.value.run);
      if(ui.page==='history'&&(ui.compact||ui.suspended)){trayState.update=true;return}
      if(ui.page==='history')views.history.finished(msg.value);
      else toast(msg.value.code===0?'追踪已结束，可在任务账单中查看':'任务返回了非零状态，请查看账单',msg.value.code!==0);
    }
    return;
  }
  const handler=pending.get(msg.id);
  if(!handler)return;
  pending.delete(msg.id);
  if(msg.error)handler.reject(new Error(msg.error));
  else handler.resolve(msg.value);
};
if(boot.platform==='windows')window.chrome?.webview?.addEventListener('message',e=>window.taskfootEvent(e.data));
document.addEventListener('visibilitychange',resumeView);
document.addEventListener('click',e=>{
  const target=e.target.closest('[data-do]');
  if(!target||target.disabled)return;
  const handler=actions[target.dataset.do];
  if(typeof handler==='function')Promise.resolve().then(()=>handler(target.dataset.id,target,e)).catch(err=>{
    const d=$('#modal');
    if(d.open){
      const box=$('.dialog-error',d)||d.appendChild(document.createElement('div'));
      box.className='notice dialog-error';box.textContent=err.message||'操作失败，请刷新后再试';
    }else fail(err);
  });
});
document.addEventListener('keydown',e=>{
  if(e.defaultPrevented)return;
  if(ui.compact){
    if(e.key==='Escape'){e.preventDefault();actions.tuck().catch(fail)}
    return;
  }
  if(e.target.matches?.('[role=button]')&&(e.key==='Enter'||e.key===' ')){e.preventDefault();e.target.click();return}
  if(document.querySelector('dialog[open]'))return;
  if((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==='k'&&!e.isComposing){
    e.preventDefault();actions.palette();return;
  }
  if(e.key==='F1'){e.preventDefault();actions.about();return}
  if(e.key==='Escape'&&disk.job){e.preventDefault();actions.stopScan();return}
  if((e.ctrlKey||e.metaKey)&&ui.page==='disk'){
    if(e.key.toLowerCase()==='h'){e.preventDefault();actions.hidePath();return}
    if(e.key.toLowerCase()==='o'&&!disk.job){e.preventDefault();actions.folder().catch(fail);return}
  }
  if(e.key==='F5'){e.preventDefault();actions.refresh();return}
  if((e.ctrlKey||e.metaKey)&&['1','2','3','4'].includes(e.key)){
    e.preventDefault();openPage(Object.keys(names)[+e.key-1]);return;
  }
  if((e.ctrlKey||e.metaKey)&&e.key==='f'){
    e.preventDefault();$('#body input[type=search]')?.focus();return;
  }
  if(!e.target.matches?.('input,textarea,select')&&e.key==='Backspace'&&ui.page==='disk'){e.preventDefault();actions.up()}
});
const dialog=$('#modal');
dialog.addEventListener('cancel',e=>{if(dialog.dataset.busy)e.preventDefault()});
dialog.addEventListener('close',()=>finishModal(dialog));
Object.assign(actions,{
  refresh(){if(ui.page==='disk'){if($('#crumbs')&&!disk.job)actions.rescan()}else if(ui.page==='history')actions.refreshHistory();else if(ui.page==='vault')actions.refreshVault();else tick()},
  nav(name){if(name!==ui.page)openPage(name)},
  theme:setTheme,
  close(){if(!dialog.dataset.busy)dialog.close()},
  about(){
    modal('开始使用 TaskFoot',`
      <div class="form">
        <p class="prose"><b>看内存</b>　总览只显示常见开发工具与浏览器。点开同名进程，查看单个进程的驻留内存与 CPU。一次上涨不能证明泄漏。</p>
        <p class="prose"><b>找大文件</b>　把文件夹拖进窗口，或从磁盘空间选择起点。点击文件夹色块进入目录，用放大镜定位原件。</p>
        <p class="prose"><b>追踪一次任务</b>　点击启动追踪，选择工作目录并输入程序。查看账单时，专用临时目录与工作区分开计量。</p>
        <p class="prose"><b>保留恢复机会</b>　${boot.platform==='windows'?'通过检查的任务缓存可以先隔离，再原地恢复。':'此平台不支持 Windows 缓存隔离。'}${boot.platform==='windows'?'受保护项可以点锁查看理由。移入回收站后，请在系统中还原。':'磁盘空间页仅供查看。'}</p>
        <div class="hint">版本 ${esc(boot.version)}　·　${esc(boot.platform)}　·　数据保存在本机<br>Ctrl + K 快速查找，Ctrl + 1–4 切换页面，Ctrl + F 搜索。磁盘页按 Ctrl + H 隐藏根路径，Ctrl + O 选择目录。分享前请检查其他名称和弹窗。</div>
      </div>`);
  },
  launch(){
    const root=boot.cwd||'';
    modal('启动并追踪命令',`<form class="form" id="launch-form" autocomplete="off">
      <label class="field">程序与参数<input name="command" required autofocus spellcheck="false" maxlength="12000" class="mono" placeholder="${boot.platform==='windows'?'例如 node.exe demo.js':'例如 python3 demo.py'}"></label>
      <label class="field">工作目录<span class="inline"><input name="cwd" required spellcheck="false" value="${esc(root)}">${btn('browseCwd','选择工作目录','folder')}</span></label>
      <div class="form-row"><label class="field">任务名<input name="label" placeholder="选填，方便以后查找" maxlength="80"></label>
      <label class="field">${boot.platform==='windows'?'退出后观察':'结束后等待'}<select name="watch">${[2,5,10,30,60,120,300,600].map(n=>`<option value="${n}" ${n===10?'selected':''}>${n>=60?n/60+' 分钟':n+' 秒'}</option>`).join('')}</select></label></div>
      <p class="hint">请使用可信的非交互程序。脚本需写明解释器，含空格的路径用双引号包住。任务在后台执行，没有终端，关闭窗口后仍会继续。</p>
      <p class="notice dialog-error" hidden></p>
      <div class="modal-actions">${action('close','取消')}<button class="btn primary" type="submit">${icon('play',15)}开始追踪</button></div>
    </form>`);
    const form=$('#launch-form');
    form.onsubmit=async e=>{
      e.preventDefault();
      if(dialog.dataset.busy)return;
      const data=Object.fromEntries(new FormData(form)); data.watch=Number(data.watch);
      const submit=$('[type=submit]',form);
      submit.disabled=true;dialog.dataset.busy='1';
      try{
        const id=await request('launch',data);
        ui.running.add(id);
        dialog.close();
        openPage('history',{run:id,starting:true});
      }catch(err){
        const p=$('.dialog-error',form);
        p.textContent=err.message;p.hidden=false;
      }finally{submit.disabled=false;delete dialog.dataset.busy}
    };
  },
  async browseCwd(){
    const path=await request('pick');
    if(path&&$('#launch-form'))$('#launch-form input[name=cwd]').value=path;
  },
});
async function reviewAction(data,onDone) {
  const [heading,verb,warning]={
    recycle:['移入系统回收站？','移入回收站','先确认文件不再需要。移入后可从系统回收站还原，磁盘可用空间不一定立即增加。'],
    hold:['暂时隔离缓存？','移入隔离区','缓存会在同一卷中保留。需要时可从“隔离与恢复”放回原目录。'],
    restore:['恢复到原来的位置？','原地恢复','会重新核对原目录和缓存，不会覆盖原位置的新文件。'],
    discard:['将隔离项移入回收站？','移入回收站','此后不能直接在这里原地恢复。需要时请先从系统回收站还原到隔离区。磁盘可用空间不一定立即增加。']
  }[data.kind];
  const d=modal('正在检查',loading('核对文件身份、保护规则和占用情况…'));
  const task=request('prepare',data);
  const active=trackModal(d,task);
  const prep=await task.catch(err=>{
    if(active())modal('暂时不能处理',`<p class="notice">${esc(err.message)}</p><div class="modal-actions">${action('close','知道了')}</div>`);
  });
  if(!active()||!prep)return;
  const {review:r,ticket}=prep;
  const bin=['recycle','discard'].includes(data.kind);
  modal(heading,`<div class="form"><div><h3 class="selectable">${esc(r.name)}</h3><p class="muted">${size(r.bytes)}${r.count?' · '+num(r.count)+' 个文件':''}</p></div>
    <div class="hint selectable">${r.origin&&r.path!==r.origin?'隔离位置　':''}${esc(r.path)}
      ${r.origin&&r.path!==r.origin?`<p>原位置　${esc(r.origin)}</p>`:''}</div>
    <div class="${bin?'notice':'prose'}">${r.archive?'归档可能是唯一成果。':''}${warning}</div></div>
    <label class="ack"><input type="checkbox" id="ack">我已核对名称和位置，确认${verb}</label>
    <div class="modal-actions">${action('close','取消')}<button type="button" id="approve" class="btn ${bin?'danger':'primary'}" disabled>${verb}</button></div>`);
  d.dataset.ticket=ticket;
  const ack=$('#ack'),approve=$('#approve');
  ack.onchange=()=>approve.disabled=!ack.checked;
  approve.onclick=async()=>{
    if(!ack.checked||approve.disabled||!active()||!approve.isConnected)return;
    approve.disabled=true;ack.disabled=true;d.dataset.busy='1';delete d.dataset.ticket;
    approve.textContent='正在复核…';
    try{
      await request('confirm',{ticket,approved:true});
      d.close();
      toast(data.kind==='hold'?'已隔离，可在隔离区恢复':data.kind==='restore'?'已放回原位置':'已移入系统回收站');
      onDone();
    }catch(e){
      modal('操作未完成',`<p class="notice">${esc(e.message)}</p><div class="modal-actions">${action('close','关闭')}</div>`);
    }finally{delete d.dataset.busy}
  };
}
openPage(boot.page,boot.path||{run:boot.run,bill:boot.bill,mode:boot.mode});
