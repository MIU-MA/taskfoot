'use strict';

// Times on the left use local civil days. A command's elapsed time belongs
// to the root alone. Subsequent samples have their own extension on the axis.
const activity={day:null,fit:true};
const two=n=>String(n).padStart(2,'0');
function localDay(value,shift=0){
  const d=new Date(value);
  return new Date(d.getFullYear(),d.getMonth(),d.getDate()+shift).getTime();
}
function calendarDate(value){
  const d=new Date(value);
  return [d.getFullYear(),two(d.getMonth()+1),two(d.getDate())].join('-');
}
function clockAt(value,seconds=false){
  const d=new Date(value);
  return `${two(d.getHours())}:${two(d.getMinutes())}${seconds?':'+two(d.getSeconds()):''}`;
}
function activitySlot(r,series){
  const start=Date.parse(r.started_at);
  if(!Number.isFinite(start))return null;
  const valid=n=>Number.isSafeInteger(n)&&n>=0&&start+n<=8640000000000000;
  const known=valid(r.elapsed_ms);
  const rootEnd=start+(known?r.elapsed_ms:0);
  const points=series?.[r.run_id]||[];
  const offset=points.at(-1)?.[0];
  const end=Math.max(rootEnd,valid(offset)?start+offset:start);
  return {r,start,rootEnd,end,points,known};
}
function visibleSlots(slots,day,until){
  return slots.filter(s=>s.start<until&&(s.end>day||s.start===day))
    .sort((a,b)=>a.start-b.start||a.end-b.end);
}
function timeRange(slots,day,until,fit){
  if(!slots.length||!fit)return [day,until];
  const first=Math.max(day,Math.min(...slots.map(t=>t.start)));
  const last=Math.min(until,Math.max(...slots.map(t=>t.end)));
  const padding=Math.max(5000,(last-first)*.09);
  const span=Math.min(until-day,Math.max(60000,last-first+padding*2));
  const lo=Math.max(day,Math.min(until-span,(first+last-span)/2));
  return [lo,lo+span];
}
// Use the actual sample spacing, break the line at missing values and gaps.
// Each strip has its own vertical scale. Only the paired plots use a cursor.
function strip(points,index){
  const values=points.map(p=>p[index]).filter(Number.isFinite);
  if(!values.length)return '';
  const high=Math.max(...values),low=Math.min(...values),end=Math.max(1,points.at(-1)[0]);
  let d='',more=false,marker='';
  for(const p of points){
    if(!Number.isFinite(p[index])){more=false;continue}
    const x=(2+68*p[0]/end).toFixed(2);
    const y=high===low?12:(21-18*(p[index]-low)/(high-low)).toFixed(2);
    if(!more||p[3])marker+=`<circle cx="${x}" cy="${y}" r="1.6"/>`;
    d+=`${more&&!p[3]?'L':'M'}${x} ${y}`;
    more=true;
  }
  return `<svg class="strip" viewBox="0 0 72 24" preserveAspectRatio="none" aria-hidden="true">${marker}<path d="${d}"/></svg>`;
}
function activityItem(item,range,until){
  const {r,start,rootEnd,end,known,points}=item;
  const [lo,hi]=range;
  const x=t=>Math.min(100,Math.max(0,(t-lo)*100/(hi-lo)));
  const warn=warningRow(r),on=activeRow(r);
  const memory=points.map(p=>p[1]).filter(Number.isFinite);
  const peak=memory.length?Math.max(...memory):null;
  const labels=(historyPage.report?.patterns?.[r.run_id]||[]).map(t=>trends[t]).filter(Boolean);
  const trend=labels.length>1?'多种走势':labels[0];
  const dirs=[r.temp,r.work].filter(Boolean);
  const bytes=points.length?points.at(-1)[2]:r.resources?.logical_bytes??(dirs.length&&dirs.every(d=>d.complete&&Number.isFinite(d.logical_bytes))?dirs.reduce((n,d)=>n+d.logical_bytes,0):null);
  const solid=x(rootEnd)-x(start),tail=x(end)-x(rootEnd);
  const tag=r.source==='command'?'命令':shortSource(r);
  const time=clockAt(start,true);
  const when=known?`${time} · ${duration(r.elapsed_ms)}`:`${time} · 时长未知`;
  const hint=[r.label,tag,calendarDate(start),when,statusRow(r),end>rootEnd?`末次采样 ${clockAt(end,true)}`:'',end>=until?'跨日':''].filter(Boolean).join('　');
  const paint=warn?'amber':r.source==='codex'?'violet':r.source==='orca'?'blue':'accent';
  return `<button class="act-row" data-do="activityDetail" data-id="${esc(r.run_id)}" style="--ink:var(--${paint})" title="${esc(hint)}">
    <span class="act-name"><b class="ellipsis">${esc(r.label)}</b>
      <small class="ellipsis">${start<activity.day?'跨日开始':time} · ${tag} · <span class="${warn?'warning':on?'positive':''}">${esc(statusRow(r))}</span></small>
    </span>
    <span class="act-axis">
      ${tail>0?`<i class="act-tail" style="left:${x(rootEnd)}%;width:${tail}%"></i>`:''}
      ${rootEnd>lo&&start<hi&&solid>0?`<i class="act-bar" style="left:${x(start)}%;width:${solid}%"></i>`:''}
      ${start>=lo&&solid<.7?`<i class="act-point" style="left:${x(start)}%"></i>`:''}
      <small style="${x(start)>68?'right:'+(100-x(start)):'left:'+x(start)}%">${known?duration(r.elapsed_ms):'登记'}</small>
    </span>
    <span class="act-amount">${strip(points,1)}<span>${size(peak)}
      ${trend?`<small title="按进程观察 · ${esc(labels.join('、'))}">${esc(trend)}</small>`:''}</span></span>
    <span class="act-amount disk">${strip(points,2)}<span>${size(bytes)}</span>${icon('right',14)}</span>
  </button>`;
}
function drawActivity(){
  if(!$('#day-list'))return;
  const h=historyPage;
  const slots=filters().map(r=>activitySlot(r,h.report?.series)).filter(Boolean);
  const day=activity.day,until=localDay(day,1);
  const items=visibleSlots(slots,day,until);
  const range=timeRange(items,day,until,activity.fit),[lo,hi]=range;
  const ticks=Array.from({length:5},(_,i)=>lo+(hi-lo)*i/4);
  $('#day-input').value=calendarDate(day);
  $('#day-zoom').innerHTML=tabs('activityZoom',{fit:'聚焦',full:'全天'},activity.fit?'fit':'full');
  $('#day-count').textContent=`${items.length} 条 · ${items.filter(i=>warningRow(i.r)).length} 条需关注`;
  const prev=slots.filter(s=>s.end<day||s.end===day&&s.start<day).map(s=>localDay(s.end===day?s.end-1:s.end));
  const next=slots.filter(s=>s.start>=until).map(s=>localDay(s.start));
  const shortcuts=(prev.length?action('activityJump','上次有记录','left','tight',Math.max(...prev)):'')+
    (next.length?action('activityJump','下次有记录','right','tight',Math.min(...next)):'');
  $('#day-list').innerHTML=items.length?`<div class="act-row act-label">
    <span>任务</span><span class="act-times">${ticks.map(t=>`<span>${t===until?'24:00':clockAt(t,hi-lo<240000)}</span>`).join('')}</span>
    <span title="可用采样点中的最高值">${boot.platform==='windows'?'私有内存峰值':'根进程驻留峰值'}</span><span>末次文件大小</span></div>
    ${items.map(s=>activityItem(s,range,until)).join('')}`:
    empty('history','这一天没有匹配的任务','换一天，或试试其他筛选条件。',`<div class="inline">${shortcuts||action('resetActivity','重置筛选','refresh')}</div>`);
  $('#day-status').textContent=[h.report.truncated?'仅展示最近可读的 '+num(h.list.length)+' 条':'本机时间',
    h.report.invalid?num(h.report.invalid)+' 条无法读取':'','浅色段为后续采样，圆点表示短任务或仅登记。曲线独立缩放。'+
    (boot.platform==='windows'?'内存峰值取采样合计，走势按进程判断。':'未采样显示横线。')].filter(Boolean).join(' · ');
}
async function loadActivity(refresh=false){
  const h=historyPage,epoch=ui.epoch;
  if(h.refreshing)return;
  h.refreshing=true;
  try{
    const report=await request('history',{activity:true,seen:refresh&&$('#day-list')?h.report?.revision:null});
    if(epoch!==ui.epoch||!report)return;
    h.report=report;h.list=report.rows;
    const first=Date.parse(h.list.find(r=>r.run_id===h.run)?.started_at||h.list[0]?.started_at);
    if(!Number.isFinite(activity.day))activity.day=localDay(Number.isFinite(first)?first:Date.now());
    if(!$('#day-list')){
      $('#body').innerHTML=`<section class="day-view">
        <div class="split day-tools"><div class="inline"><div id="day-filters"></div>${search('find-day','搜索任务名称或编号',h.query)}</div>
        <span id="day-count" class="muted mini"></span></div>
        <div class="panel day-panel">
        <div class="split day-controls"><div class="inline">
          ${btn('yesterday','前一天','left','plain tight')}<input type="date" aria-label="查看日期" id="day-input">
          ${btn('tomorrow','后一天','right','plain tight')}${action('today','今天','','tight')}</div>
          <div id="day-zoom" title="聚焦会自动缩放到可见任务的时间范围"></div></div>
        <div id="day-list"></div>
        <p id="day-status" class="mini muted"></p></div>
      </section>`;
      $('#day-input').onchange=e=>{
        const d=new Date(e.target.value+'T00:00:00').getTime();
        if(Number.isFinite(d))activity.day=d;
        drawActivity();
      };
      $('#find-day').oninput=e=>{h.query=e.target.value.trim().toLowerCase();drawActivity()};
      actions.dayFilter(h.filter);
    }else drawActivity();
    if(!ui.compact)title('activity');
  }catch(e){
    if(epoch===ui.epoch)$('#body').innerHTML=empty('alert','无法读取时间轴',e.message,action('refreshHistory','重试','refresh'));
  }finally{
    if(epoch===ui.epoch)h.refreshing=false;
  }
}
Object.assign(actions,{
  historyMode(mode){
    const h=historyPage;
    if(h.mode===mode)return;
    openPage('history',{mode,run:h.run,bill:h.bill,keep:true});
  },
  activityDetail(id){openPage('history',{run:id,keep:true})},
  yesterday(){activity.day=localDay(activity.day,-1);drawActivity()},
  tomorrow(){activity.day=localDay(activity.day,1);drawActivity()},
  today(){activity.day=localDay(Date.now());drawActivity()},
  activityZoom(key){activity.fit=key==='fit';drawActivity()},
  activityJump(value){activity.day=+value;drawActivity()},
  resetActivity(){historyPage.query='';$('#find-day').value='';actions.dayFilter('all')},
  dayFilter(key){
    historyPage.filter=key;
    $('#day-filters').innerHTML=tabs('dayFilter',{all:'全部',abnormal:'异常',command:'命令'},key);
    drawActivity();
  },
});
