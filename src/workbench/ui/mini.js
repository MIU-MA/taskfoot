'use strict';
const trayState={on:false,busy:false,timer:null,sequence:0,readings:0,update:false};
const trayButton=$('#tray-toggle');
function showTray(enabled){
  trayState.on=enabled;
  trayButton.setAttribute('aria-checked',String(enabled));
  trayButton.title=enabled?'已启用 · 单击托盘图标看概况，右键返回工作台。关闭窗口即退出。':'仅本次窗口生效，点击托盘图标可查看概况';
}
if(boot.platform==='windows'){
  trayButton.hidden=false;
  trayButton.innerHTML=`${icon('grid',15)}<span>最小化到托盘</span><i></i>`;
  showTray(false);
}
function miniContent(data){
  const used=data.total?Math.min(100,data.used/data.total*100):0;
  const hottest=data.rows.slice(0,3).map(r=>`<div class="mini-process">
    <span class="ellipsis">${esc(labelOf(r))}</span><small>PID ${r.pid}</small><b>${size(r.bytes)}</b></div>`).join('');
  $('#mini-body').innerHTML=`<div class="mini-stats">
    <div><small>系统内存 · ${pct(used,0)}</small>
      <strong>${metric(data.used)}</strong><i><b style="width:${used}%"></b></i></div>
    <div><small>系统 CPU</small>
      <strong>${data.cpu==null?'采样中':pct(data.cpu)}</strong><i><b style="width:${data.cpu||0}%"></b></i></div>
  </div>
  <div class="split mini-sub"><span>开发与浏览器</span><small>驻留内存</small></div>
  ${hottest||'<small>未发现匹配的进程</small>'}`;
}
const canPollMini=()=>ui.compact&&!ui.suspended&&!document.hidden;
async function miniTick(){
  clearTimeout(trayState.timer);
  if(!canPollMini()||trayState.busy)return;
  const seq=trayState.sequence;
  trayState.busy=true;
  try{
    const data=await request('mini_sample');
    if(!data||seq!==trayState.sequence||!canPollMini())return;
    trayState.readings++;
    miniContent(data);
  }catch(e){
    if(seq===trayState.sequence&&canPollMini())$('#mini-body').textContent=e.message;
  }finally{
    trayState.busy=false;
    if(canPollMini())trayState.timer=setTimeout(miniTick,seq===trayState.sequence?2000:0);
  }
}
function compactMode(small,enabled){
  showTray(enabled);
  if(small&&document.querySelector('dialog[open]')){
    request('expand').catch(fail);
    return;
  }
  if(ui.compact===small)return;
  trayState.sequence++;
  clearTimeout(live.timer);clearTimeout(historyPage.timer);clearTimeout(trayState.timer);
  ui.compact=small;
  document.body.classList.toggle('compact',small);
  const box=$('#mini');
  box.hidden=!small;
  if(small){
    title('mini');
    box.innerHTML=`<div class="split mini-top"><span class="inline"><i class="positive dot"></i>设备概况</span>${btn('tuck','收回托盘','down','tight plain')}</div>
      <div id="mini-body"><small>正在读取本机用量…</small></div>
      ${action('expandTray','返回工作台','external','tight')}`;
    $('[data-do=expandTray]').focus();
  }else{
    box.replaceChildren();
    const mode=ui.page==='live'&&live.paused?'paused':
      ui.page==='disk'?(disk.job?'scanning':$('#crumbs')?'results':'disk'):
      ui.page==='history'&&historyPage.mode==='activity'?'activity':
      ui.page==='history'&&historyPage.details&&activeRow(historyPage.details.row)?'running':ui.page;
    title(mode);
    trayButton.focus({preventScroll:true});
  }
}
function resumeView(){
  if(document.hidden||ui.suspended)return;
  if(ui.compact)miniTick();
  else if(trayState.update&&ui.page==='history'){
    trayState.update=false;
    actions.refreshHistory();
  }else views[ui.page]?.resume?.();
}
Object.assign(actions,{
  async toggleTray(){
    trayButton.disabled=true;
    try{
      showTray(await request('tray',!trayState.on));
      toast(trayState.on?'最小化后点托盘图标查看概况，右键返回工作台。关窗即退出。':'已改回最小化到任务栏');
    }finally{trayButton.disabled=false}
  },
  expandTray(){return request('expand')},
  tuck(){return request('tuck')},
});
