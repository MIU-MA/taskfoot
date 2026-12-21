'use strict';
// Small shared vocabulary. Every data value crossing into markup is escaped.
const $ = (selector, node = document) => node.querySelector(selector);
const $$ = (selector, node = document) => Array.from(node.querySelectorAll(selector));
const esc = value => String(value ?? '').replace(/[&<>"']/g, c => ({
  '&':'&amp;', '<':'&lt;', '>':'&gt;', '"':'&quot;', "'":'&#39;'
})[c]);
const icons = {
  showPath:'M2 12s4-7 10-7 10 7 10 7-4 7-10 7-10-7-10-7zM15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0',
  hidePath:'M3 3l18 18M9 5.5A10 10 0 0 1 12 5c6 0 10 7 10 7s-1 2-3.5 4M6 7c-2.5 2-4 5-4 5s4 7 10 7c1.6 0 3-.4 4-1M9 10a3 3 0 0 0 4 4',
  live:'M2 12h5l3-8 4 16 3-8h5',
  disk:'M4 5h16l2 9v5H2v-5l2-9Zm-2 9h20m-16 2.5h.1m3.4 0h.1',
  history:'M3 11a9 9 0 1 1 2 7M3 4v7h6m3-4v5l3 2',
  vault:'M3 5h18v4H3zm2 4v11h14V9m-9 5h4',
  memory:'M2 6h20v11H2zM6 10v3m4-3v3m4-3v3m4-3v3M5 17v2m3-2v2m4-2v2m4-2v2m3-2v2',
  cpu:'M5 5h14v14H5zM9 9h6v6H9zm0-7v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3m14-6h3m-3 6h3',
  layers:'m2 7 10-5 10 5-10 5zm0 5 10 5 10-5M2 17l10 5 10-5',
  sun:'M17 12a5 5 0 1 1-10 0 5 5 0 0 1 10 0M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1 1m12 12 1 1M5 19l1-1M18 6l1-1',
  moon:'M21 14A9 9 0 0 1 10 3a9 9 0 1 0 11 11Z',
  auto:'M3 4h18v13H3zM8 21h8m-4-4v4',
  info:'M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0m-9 0v5m0-10v.3',
  search:'M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0m-2 5 6 6',
  plus:'M5 12h14M12 5v14', close:'m6 6 12 12M6 18 18 6', check:'m4 12 5 5L20 6',
  right:'m9 5 7 7-7 7',left:'m15 5-7 7 7 7', down:'m5 9 7 7 7-7',
  up:'M5 15l7-7 7 7',
  arrowdown:'M12 4v16m-6-6 6 6 6-6',arrowup:'M12 20V4m-6 6 6-6 6 6',
  next:'M4 12h16m-6-6 6 6-6 6', back:'M20 12H4m6-6-6 6 6 6',
  play:'M6 4v16l13-8z', pause:'M8 5v14m8-14v14',
  terminal:'m4 6 6 6-6 6m9 0h7', refresh:'M20 9a8.5 8.5 0 1 0-.3 7M20 3v6h-6',
  folder:'M2 5h8l2.5 3H22l-2 12H3zm1 6h18',
  file:'M5 3h9l5 5v13H5zM14 3v6h5M9 13h6m-6 4h4',
  find:'M12 19H3L2 5h8l2.5 3H21v3m-1 5.5a3.5 3.5 0 1 1-7 0 3.5 3.5 0 0 1 7 0M19 19l3 3',
  home:'M3 10 12 3l9 7v11h-6v-7H9v7H3z', download:'M12 3v12m-5-5 5 5 5-5m-14 6v4h18v-4',
  temp:'M19 8a8 8 0 1 0 0 8M12 7v5l4 2m4-7v1m1.5 3v1M20 15v1',
  local:'M12 3 3 8v9l9 5 9-5V8zm0 19V12l9-4m-9 4L3 8',
  trash:'M3 6h18m-15 0 1 15h10l1-15M9 6V3h6v3m-5 5v5m4-5v5',
  restore:'M3 5v7h7m-7 0 5-5a8 8 0 1 1 1 12',
  alert:'M12 3 2 21h20L12 3Zm0 6v5m0 3v.2',lock:'M5 10h14v11H5zm3 0V7a4 4 0 1 1 8 0v3m-4 4v3',
  grid:'M3 3h10v18H3zm14 0h4v7h-4zm0 11h4v7h-4z',
  list:'M4 6h16M4 12h16M4 18h16',external:'M13 4h7v7m0-7L10 14M9 6H4v14h14v-5',
  globe:'M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0M3 12h18M12 3q-8 9 0 18 8-9 0-18',
  code:'m7 7-5 5 5 5m10 0 5-5-5-5M14 4l-4 16',
  star:'M12 2c0 7-3 10-10 10 7 0 10 3 10 10 0-7 3-10 10-10-7 0-10-3-10-10z',
  copy:'M8 8h12v13H8zM4 16H3V3h12v1',
  branch:'M6 8.5v7M18 8.5c0 5.5-4 9.5-9.5 9.5M8.5 6a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0ZM8.5 18a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0ZM20.5 6a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0Z',
  clock:'M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0M12 7v5l3 2',
};
const icon = (key,size = 17) => `<svg class="icon" aria-hidden="true" width="${size}" height="${size}" viewBox="0 0 24 24"><path d="${icons[key] || icons.info}"/></svg>`;
const btn = (op,title,symbol,style='',value='',text='') => `<button type="button" class="btn ${style} ${text?'':'square'}" data-do="${op}" data-id="${esc(value)}" title="${esc(title)}" aria-label="${esc(title)}">${symbol?icon(symbol):''}${esc(text)}</button>`;
const action = (op,name,symbol,style='',value='') => btn(op,name,symbol,style,value,name);
const num = n => Number.isFinite(n) ? n.toLocaleString('zh-CN') : '—';
const pct = (v,dec=1) => Number.isFinite(v) ? `${v.toFixed(dec)}%` : '—';
function size(v,precision) {
  if (!Number.isFinite(v)) return '—';
  const level = Math.min(5,Math.max(0,Math.floor(Math.log2(Math.abs(v)||1)/10)));
  const unit = ['B','KiB','MiB','GiB','TiB','PiB'][level];
  return `${parseFloat((v / 1024**level).toFixed(precision ?? (level>=3?2:1)))} ${unit}`;
}
const diff = v => Number.isFinite(v) ? (v>0?'+':'')+size(v) : '—';
const dateText = v => {
  if(!v||isNaN(Date.parse(v))) return '时间未知';
  return new Date(v).toLocaleString('zh-CN',{month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit',hour12:false});
};
function age(v) {
  if (!v||isNaN(Date.parse(v))) return '—';
  const t=(Date.now()-Date.parse(v))/1000;
  if (t < -60) return '时间超前';
  for (const [n,unit] of [[31536000,'年'],[2592000,'个月'],[86400,'天'],[3600,'小时'],[60,'分钟']])
    if(t>=n) return `${Math.floor(t/n)} ${unit}前`;
  return '刚刚';
}
const duration = v => !Number.isFinite(v)?'—': v<60000 ? `${+(v/1000).toFixed(1)} 秒` : v%60000<1000 ? `${Math.floor(v/60000)} 分` : `${Math.floor(v/60000)} 分 ${Math.floor((v/1000)%60)} 秒`;
const metric = v => size(v).replace(/ ([^ ]+)$/,' <small>$1</small>');
const empty = (symbol,title,detail,buttons='') => `<div class="empty"><div class="empty-ico">${icon(symbol,27)}</div><h3>${esc(title)}</h3><p>${esc(detail)}</p>${buttons}</div>`;
const loading = title => `<div class="loading"><i class="spinner"></i>${esc(title)}</div>`;
const search = (name,placeholder,value='') => `<label class="search">${icon('search',16)}<input type="search" id="${name}" placeholder="${esc(placeholder)}" aria-label="${esc(placeholder)}" value="${esc(value)}" autocomplete="off" spellcheck="false"></label>`;
const tabs = (op,options,active) => `<div class="tabs">${Object.entries(options).map(([value,label])=>`<button type="button" data-do="${op}" data-id="${esc(value)}" aria-pressed="${value===active}">${esc(label)}</button>`).join('')}</div>`;
const heading = (title,left='',right='') => {
  $('#head').innerHTML=`<div class="headline"><h1>${esc(title)}</h1>${left}</div><div class="actions">${right}</div>`;
};
const launchBtn = () => action('launch','启动追踪','plus','primary');
const views=Object.create(null);
const actions=new Proxy(Object.create(null),{
  set(dict,key,fn){
    if(Object.hasOwn(dict,key))throw new Error('操作已注册 '+key);
    dict[key]=fn;
    return true;
  }
});
const ui = {page:null, compact:false, suspended:false, theme:boot.theme, running:new Set(), epoch:0};
const pending = new Map();
let requestId=0,toastHandle;
function request(op,data=null){
  const id=++requestId;
  const promise=new Promise((resolve,reject)=>{
    pending.set(id,{op,resolve,reject});
    try {
      const message=JSON.stringify({op,data,id});
      if(message.length>16384&&new TextEncoder().encode(message).length>65536)throw new Error('请求太长，请缩短路径或命令后重试');
      window.ipc.postMessage(message);
    }
    catch(e){ pending.delete(id); reject(e); }
  });
  promise.id=id;
  return promise;
}
const title = key => request('title',key).catch(()=>{});
function toast(text,bad=false){
  clearTimeout(toastHandle);
  const node=$('#toast');
  node.innerHTML=icon(bad?'alert':'check')+`<span>${esc(text)}</span>`;
  node.className=bad?'visible bad':'visible';
  toastHandle=setTimeout(()=>node.className='',bad?6200:3400);
}
const fail = err => toast(err?.message||String(err),true);
async function copyText(text,okMsg='已复制到剪贴板'){
  try{
    if(navigator.clipboard?.writeText){await navigator.clipboard.writeText(text);toast(okMsg);return}
  }catch{}
  const area=document.createElement('textarea');
  area.value=text;area.setAttribute('readonly','');
  area.style.cssText='position:fixed;left:-9999px;opacity:0';
  document.body.appendChild(area);area.select();
  const ok=document.execCommand?.('copy');
  area.remove();
  if(ok)toast(okMsg);else toast('复制失败，请手动选中命令复制',true);
}
// A native close event can be queued until after the next modal opens.
// Only the current session may display an async result or confirm its ticket.
function finishModal(d){
  if(d.open)return;
  if(d.session?.pending)request('cancel',d.session.pending).catch(()=>{});
  if(d.dataset.ticket)request('dismiss').catch(()=>{});
  delete d.dataset.ticket;
  d.session=null;
  d.replaceChildren();
}
function trackModal(d,task){
  const session=d.session;
  session.pending=task.id;
  const done=()=>{if(session.pending===task.id)session.pending=null};
  task.then(done,done);
  return ()=>d.open&&d.session===session;
}
function modal(title,body,style=''){
  const d=$('#modal');
  if(!d.open){finishModal(d);d.session={}}
  d.className=style;
  d.innerHTML=`<div class="modal-top"><h2 id="modal-title">${esc(title)}</h2>${btn('close','关闭','close','plain')}</div>${body}`;
  if(!d.open) d.showModal();
  return d;
}
function openPage(name,data){
  if(!views[name])return;
  if(ui.page) views[ui.page].leave?.();
  ui.epoch++;
  ui.page=name;
  $$('nav button').forEach(el=>el.setAttribute('aria-current',el.dataset.id===name?'page':'false'));
  $('#body').className=name;
  $('#body').scrollTop=0;
  title(name);
  views[name].enter(data);
}
