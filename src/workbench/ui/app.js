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
$('#about').innerHTML=`${icon('info',15)}使用指南<span>v${esc(boot.version)}</span>`;
$('#about').title='使用指南 · F1';
setTheme(boot.theme);
if(boot.platform==='windows'&&boot.tray)request('tray').then(showTray).catch(fail);

// Only the initial, unchanged overview has no user state to restore. A
// round trip to another page can leave navigation, selections or drafts.
function canReleaseOverview(){
  return ui.page==='live'&&ui.epoch===1&&!boot.entry&&!ui.compact&&!trayState.on&&!ui.graphicsFailed&&
    !ui.running.size&&!disk.job&&!disk.view&&!disk.basket.length&&!balance.job&&!balance.daily&&balance.mode==='drives'&&
    !!live.data&&!live.paused&&!live.exact&&!live.query&&!live.open.size&&
    live.grouped==='tree'&&live.order==='bytes'&&!live.ascending&&live.filter==='all'&&
    $('#live-search')?.value===''&&$('#group-mode')?.value==='tree'&&
    $('#body').scrollTop===0&&document.getSelection()?.isCollapsed===true&&
    !document.querySelector('dialog[open],#toast.visible')&&
    [...pending.values()].every(p=>p.op==='sample');
}
window.taskfootEvent = msg=>{
  if(msg.event){
    if(msg.event==='graphics_failed'){
      // The runtime tries to recover. Never replay a request, navigate,
      // replace a pending warning, or interrupt a confirmation dialog.
      if(ui.graphicsFailed)return;
      ui.graphicsFailed=true;
      $('#about').title='图形进程曾意外退出，查看说明';
      if(!ui.compact&&!ui.suspended&&!document.querySelector('dialog[open],#toast.visible')){
        toast('图形进程意外退出。按 F1 查看处理建议。',true);
      }
      return;
    }
    if(msg.event==='compact'){
      compactMode(msg.value,msg.enabled);
      if(!msg.enabled)toast('托盘暂不可用，已回到工作台',true);
      return;
    }
    if(msg.event==='light_home')actions.liteHome().catch(fail);
    if(msg.event==='refresh'&&!ui.compact&&!document.querySelector('dialog[open]'))actions.refresh();
    if(msg.event==='suspend'){
      ui.suspended=msg.value;
      if(ui.suspended){
        clearTimeout(trayState.timer);clearTimeout(historyPage.timer);clearTimeout(live.timer);
        if(typeof msg.offer==='string'){
          // One-way reply. Never keep a pending promise in a suspended view.
          const data={token:msg.offer,empty:canReleaseOverview(),theme:ui.theme};
          window.ipc.postMessage(JSON.stringify({op:'standby',id:0,data}));
        }
      }else resumeView();
    }
    if(msg.event==='drop'&&!ui.compact&&!document.querySelector('dialog[open]')&&typeof msg.value==='string')openPage('disk',msg.value);
    if(msg.event==='finished'){
      ui.running.delete(msg.value.run);
      balanceAfterTask();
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
  if(e.key==='F6'&&boot.legacyHome){e.preventDefault();if(!e.repeat)actions.liteHome().catch(fail);return}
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
// This form never persists HTML input automatically. The backend validates
// both directory identities on save, and again in the actual launch process.
function guardForm(form){
  const panel=$('#guard-panel',form),cwd=form.elements.cwd;
  const label=$('#guard-label',form),status=$('#guard-status',form);
  const field=$('#guard-storage',form),minimum=$('#guard-min',form),reuse=$('#guard-reuse',form);
  const save=$('#guard-save',form),off=$('#guard-off',form),reset=$('#guard-reset',form);
  let revision=0,saved=null,dirty=false,fetching=false;
  const error=(text='')=>{
    const box=$('.dialog-error',form);
    box.textContent=text;box.hidden=!text;
  };
  const mark=()=>{
    dirty=true;error();
    label.textContent='设置待保存';
    status.textContent='保存后，对这个工作目录后续的任务生效。';
    status.className='mini muted';
    save.disabled=false;reset.hidden=false;
  };
  const show=(v)=>{
    saved=v;dirty=false;
    field.value=v?.storage||'';
    minimum.value=v?.enabled?String(v.min_free_gib):'5';
    reuse.checked=!!v?.reuse_cargo;
    save.disabled=v?.enabled!==false;reset.hidden=true;
    off.hidden=v?.enabled===false;
    const low=v?.allowed===false;
    label.textContent=!v?'无法核对':low?'空间不足':v.enabled?
      v.drive+' 盘 · '+(v.min_free_gib?'启动需 '+v.min_free_gib+' GiB':'已启用')+(v.reuse_cargo?' · 复用 Cargo':''):'换个盘 · 设启动门槛';
    status.textContent=v?.enabled===false?'尚未启用，保存后生效。':v?.summary||'请检查目录或重新选择存储位置。';
    status.className=low||!v?'notice':'mini muted';
  };
  const load=async()=>{
    const id=++revision,path=cwd.value;
    fetching=true;error();
    label.textContent='正在核对…';
    $('#guard-fields',form).disabled=true;
    try{
      const v=await request('guard_status',{cwd:path});
      if(id===revision&&path===cwd.value)show(v);
    }catch(e){
      if(id===revision&&path===cwd.value){show(null);status.textContent=e.message}
    }finally{
      if(id===revision){fetching=false;$('#guard-fields',form).disabled=false}
    }
  };
  const change=async(op)=>{
    if(dialog.dataset.busy||form.dataset.loading||fetching)return;
    const data={cwd:cwd.value};
    if(op==='guard_save'){
      if(!/^\d{1,7}$/.test(minimum.value)||Number(minimum.value)>1048576)return error('启动门槛请填 0 到 1048576 之间的整数。');
      if(reuse.checked&&!field.value)return error('请先为这个项目选择存储文件夹，再启用 Cargo 复用。');
      if(!field.value&&!Number(minimum.value))return error('请选择其他位置或设置启动门槛。不需要时可关闭防护。');
      Object.assign(data,{minimum:Number(minimum.value),storage:field.value||null,reuse:reuse.checked});
    }
    dialog.dataset.busy='1';cwd.readOnly=true;error();
    $('#guard-fields',form).disabled=true;
    try{
      const v=await request(op,data);
      if(!form.isConnected)return;
      show(v);
      if(v.allowed){
        panel.open=false;
        form.elements.command.focus();
      }
    }catch(e){error(e.message)}
    finally{delete dialog.dataset.busy;cwd.readOnly=false;$('#guard-fields',form).disabled=false}
  };
  cwd.addEventListener('input',()=>{
    revision++;fetching=true;dirty=false;label.textContent='请确认工作目录';
    $('#guard-fields',form).disabled=true;
  });
  cwd.addEventListener('change',load);
  $('#guard-pick',form).onclick=async()=>{
    const id=revision;
    try{
      const path=await request('pick');
      if(id===revision&&path&&form.isConnected){field.value=path;mark()}
    }catch(e){error(e.message)}
  };
  $('#guard-default',form).onclick=()=>{field.value='';reuse.checked=false;mark()};
  minimum.oninput=reuse.onchange=mark;
  save.onclick=()=>change('guard_save');
  off.onclick=()=>change('guard_off');
  reset.onclick=()=>{show(saved);error()};
  load();
  return ()=>{
    if(!dirty)return true;
    if(examplePlans.has(form))actions.showExampleDetails();
    panel.open=true;error('存储设置尚未保存。请先保存或撤销这次改动。');
    return false;
  };
}

const dialog=$('#modal');
const examplePlans=new WeakMap();
let switchingHome=false;
dialog.addEventListener('cancel',e=>{if(dialog.dataset.busy)e.preventDefault()});
dialog.addEventListener('close',()=>finishModal(dialog));
Object.assign(actions,{
  refresh(){if(ui.page==='disk'){if($('#crumbs')&&!disk.job)actions.rescan()}else if(ui.page==='history')actions.refreshHistory();else if(ui.page==='vault')actions.refreshVault();else {tick();actions.remeasure()}},
  nav(name){if(name!==ui.page)openPage(name)},
  theme:setTheme,
  async liteHome(){
    if(!boot.legacyHome||switchingHome||ui.compact||ui.suspended||document.querySelector('dialog[open]'))return;
    if(disk.job)return toast('正在盘点，完成或停止后再回首页');
    if(disk.basket.length)return toast('请先处理或清空磁盘页的已选清单。清空只会取消勾选。');
    switchingHome=true;
    try{await request('home',ui.theme)}
    finally{switchingHome=false}
  },
  close(){if(!dialog.dataset.busy)dialog.close()},
  about(){if(!document.querySelector('dialog[open]'))openGuide(ui.page)},
  async tryExample(){
    if(boot.platform!=='windows'||document.querySelector('dialog[open]'))return;
    actions.launch();
    return actions.fillExample();
  },
  launch(){
    const root=boot.cwd||'';
    const windows=boot.platform==='windows';
    modal('追踪一次任务',`<form class="form" id="launch-form" autocomplete="off">
      <section class="form" id="launch-editor">
      ${windows?`<div class="inline">${action('fillExample','预览内存示例','play','tight')}<span class="hint">约 10 秒，无需填写命令</span></div>`:''}
      <label class="field">工作目录<span class="inline"><input name="cwd" required spellcheck="false" value="${esc(root)}">${action('browseCwd','选文件夹','folder')}</span></label>
      <label class="field">要运行的程序和参数<span class="inline"><input name="command" required autofocus spellcheck="false" maxlength="12000" class="mono" placeholder="${windows?'例如 node.exe demo.js':'例如 python3 demo.py'}">${windows?action('browseProgram','选程序','folder'):''}</span></label>
      <div class="form-row"><label class="field">任务名<input name="label" placeholder="选填，方便以后查找" maxlength="80"></label>
      <label class="field">${boot.platform==='windows'?'退出后观察':'结束后等待'}<select name="watch">${[2,5,10,30,60,120,300,600].map(n=>`<option value="${n}" ${n===10?'selected':''}>${n>=60?n/60+' 分钟':n+' 秒'}</option>`).join('')}</select></label></div>
      ${windows?`<details id="guard-panel">
        <summary>存储防护 <span id="guard-label">正在核对…</span></summary>
        <fieldset id="guard-fields">
          <div class="field"><label for="guard-storage">临时文件和工作文件的位置</label>
            <div class="inline"><input readonly id="guard-storage" placeholder="默认位置 · 本机应用数据"><button class="btn tight" type="button" id="guard-pick">选文件夹</button><button type="button" class="btn plain tight" id="guard-default">用默认</button></div>
          </div>
          <div class="inline"><label for="guard-min">可用空间低于</label><input id="guard-min" inputmode="numeric" maxlength="7" value="5"><span>GiB 时不启动</span></div>
          <label class="ack"><input type="checkbox" id="guard-reuse">同一可信项目复用 Cargo 构建目录</label>
          <p class="mini muted">选择项目外的私人文件夹。仅影响遵循环境变量的程序，启动后不限制写入，不自动删除。</p>
          <p id="guard-status" role="status"></p>
          <div class="inline"><button type="button" id="guard-off" class="btn plain tight" hidden>关闭防护</button><button type="button" id="guard-reset" class="btn tight" hidden>撤销更改</button><button type="button" id="guard-save" class="btn tight" disabled>仅为此目录保存</button></div>
        </fieldset>
      </details>`:''}
      <p class="hint">仅运行你信任且无需交互的程序。脚本要写明解释器，路径含空格时加双引号。关窗后程序仍会运行。</p>
      </section>
      ${windows?`<section id="example-plan" tabindex="-1" hidden>
        <div class="plan-card">
          <div class="split"><strong>内置内存示例</strong><span>约 10 秒</span></div>
          <svg viewBox="0 0 372 90" role="img" aria-label="预期变化，分两次各申请 8 MiB，随后释放">
            <path d="M4 68H95V45H186V22H277V68H368" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linejoin="round" stroke-linecap="round"/>
            <g text-anchor="middle" fill="currentColor" font-size="12"><text x="140" y="36">+8 MiB</text><text x="231" y="14">+16 MiB</text></g>
            <g text-anchor="middle" fill="var(--muted)" font-size="12"><text x="46" y="87">开始</text><text x="182" y="87">分两次申请</text><text x="323" y="87">释放内存</text></g>
          </svg>
        </div>
        <p class="prose">这是示例的分配计划。点「开始追踪」运行 TaskFoot 自带的程序，结束后看账单里的实测曲线。</p>
        <p class="hint">示例不会写入测试文件。追踪器会保留本地账单和空的任务目录。</p>
        <div class="split">${action('showExampleDetails','查看命令与设置','','plain')}${action('customLaunch','换成自己的程序','','plain')}</div>
      </section>`:''}
      <p class="notice dialog-error" hidden></p>
      <div class="modal-actions">${action('close','取消')}<button class="btn primary" type="submit">${icon('play',15)}开始追踪</button></div>
    </form>`);
    const form=$('#launch-form');
    const ready=windows?guardForm(form):()=>true;
    const example=$('[data-do=fillExample]',form);
    if(example)form.elements.command.oninput=()=>{example.disabled=!!form.elements.command.value.trim()};
    form.onsubmit=async e=>{
      e.preventDefault();
      if(dialog.dataset.busy||form.dataset.loading||!ready())return;
      const data=Object.fromEntries(new FormData(form)),plan=examplePlans.get(form);
      if(plan&&Object.entries(plan.approved).some(([key,value])=>data[key]!==value)){
        actions.showExampleDetails();
        const error=$('.dialog-error',form);
        error.textContent='设置已变化，请先核对程序和参数。';
        error.hidden=false;
        return;
      }
      data.watch=Number(data.watch);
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
  async browseProgram(){
    const field=$('#launch-form input[name=command]');
    if(!field)return;
    const program=await request('pick_program');
    if(program&&field.isConnected){
      field.value=program+' ';
      field.dispatchEvent(new Event('input'));
      field.focus();field.setSelectionRange(field.value.length,field.value.length);
    }
  },
  async fillExample(){
    const form=$('#launch-form');
    if(!form||form.elements.command.value.trim()||dialog.dataset.busy||form.dataset.loading)return;
    const submit=$('[type=submit]',form);
    form.dataset.loading='1';
    submit.disabled=true;
    let demo;
    try{demo=await request('example')}
    catch(err){
      if(dialog.open&&form.isConnected){
        const error=$('.dialog-error',form);
        error.textContent=err.message;
        error.hidden=false;
      }
      return;
    }finally{delete form.dataset.loading;submit.disabled=false}
    if(!dialog.open||!form.isConnected||!demo||form.elements.command.value.trim())return;
    const before=Object.fromEntries(new FormData(form));
    form.elements.command.value=demo;
    form.elements.command.dispatchEvent(new Event('input'));
    if(!form.elements.label.value)form.elements.label.value='内存体验';
    form.elements.watch.value='2';
    if(!form.reportValidity())return;
    $('.dialog-error',form).hidden=true;
    examplePlans.set(form,{before,approved:Object.fromEntries(new FormData(form))});
    $('#launch-editor',form).hidden=true;
    const preview=$('#example-plan',form);
    preview.hidden=false;
    preview.focus();
  },
  showExampleDetails(){
    const form=$('#launch-form');
    if(!form||!examplePlans.has(form)||dialog.dataset.busy)return;
    examplePlans.delete(form);
    $('#example-plan',form).hidden=true;
    $('#launch-editor',form).hidden=false;
    form.elements.command.focus();
  },
  customLaunch(){
    const form=$('#launch-form'),plan=examplePlans.get(form);
    if(!plan||dialog.dataset.busy)return;
    for(const [name,value] of Object.entries(plan.before))form.elements[name].value=value;
    form.elements.command.dispatchEvent(new Event('input'));
    actions.showExampleDetails();
  },
  async browseCwd(){
    if(dialog.dataset.busy)return;
    const field=$('#launch-form input[name=cwd]'),path=await request('pick');
    if(path&&field?.isConnected&&!dialog.dataset.busy){
      field.value=path;field.dispatchEvent(new Event('change'));
    }
  },
});
async function reviewAction(data,onDone) {
  const kind=data.kind.replace(/_project$/,'');
  const product=kind==='isolate';
  const [heading,verb,warning]={
    isolate:['依赖检查','暂时隔离',''],
    recycle:['移入系统回收站？','移入回收站','先确认文件不再需要。移入后可从系统回收站还原，磁盘可用空间不一定立即增加。'],
    hold:['暂时隔离缓存？','移入隔离区','缓存会在同一卷中保留。需要时可从“隔离与恢复”放回原目录。'],
    restore:['恢复到原来的位置？','原地恢复','会重新核对原目录和缓存，不会覆盖原位置的新文件。'],
    discard:['将隔离项移入回收站？','移入回收站','此后不能直接在这里原地恢复。需要时请先从系统回收站还原到隔离区。磁盘可用空间不一定立即增加。']
  }[kind];
  const d=modal('正在检查',loading('核对文件身份、保护规则和占用情况…')+action('close','取消检查',null,'plain'));
  const task=request('prepare',data);
  const active=trackModal(d,task);
  const prep=await task.catch(err=>{
    if(active())modal('暂时不能处理',`<p class="notice">${esc(err.message)}</p><div class="modal-actions">${action('close','知道了')}</div>`);
  });
  if(!active()||!prep)return;
  const {review:r,ticket}=prep;
  const bin=['recycle','discard'].includes(kind);
  const previous=product?action('reviewList','返回清单','back','plain'):action('close','取消');
  const info=product?assessmentView(r,data.key):`<div class="form"><div><h3 class="selectable">${esc(r.name)}</h3><p class="muted">${size(r.bytes)}${r.count?' · '+num(r.count)+' 个文件':''}</p></div>
    <div class="hint selectable">${r.origin&&r.path!==r.origin?'隔离位置　':''}${esc(r.path)}
      ${r.origin&&r.path!==r.origin?`<p>原位置　${esc(r.origin)}</p>`:''}</div>
    <div class="${bin?'notice':'prose'}">${r.archive?'归档可能是唯一成果。':''}${kind==='restore'&&data.recovery?'只放回原项目，不会覆盖新安装的依赖。':warning}</div></div>`;
  if(!ticket||r.block){
    modal('暂时保留',info+`<div class="modal-actions">${previous}${action('reveal','定位原件','find','',data.key)}</div>`,'review-sheet');
    return;
  }
  const consent=product?'我已确认项目不再使用这份依赖、包内没有手动改动，并且可以重新安装':'我已核对名称和位置，确认'+verb;
  modal(heading,info+`<label class="ack"><input type="checkbox" id="ack">${consent}</label>
    <div class="modal-actions">${previous}<button type="button" id="approve" class="btn ${bin?'danger':'primary'}" disabled>${verb}</button></div>`,product?'review-sheet':'');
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
      toast(kind==='hold'||product?'已隔离，可在隔离区恢复':kind==='restore'?'已放回原位置':'已移入系统回收站');
      onDone();
    }catch(e){
      modal('操作未完成',`<p class="notice">${esc(e.message)}</p><div class="modal-actions">${action('close','关闭')}</div>`);
    }finally{delete d.dataset.busy}
  };
}
openPage(boot.page,boot.path||{run:boot.run,bill:boot.bill,mode:boot.mode});
if(boot.entry==='launch')actions.launch();
if(boot.entry==='palette')actions.palette();
