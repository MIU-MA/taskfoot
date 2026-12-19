'use strict';
function paintSpark(graph,values,color,id){
  const v=values.filter(Number.isFinite);
  const fill=`var(--${color})`,n=v.length;
  if(n<2){
    if(!graph.querySelector('circle'))graph.innerHTML=`<svg viewBox="0 0 100 40"><path stroke="${fill}" opacity=".25" stroke-width="1.6" d="M0 31H97"/><circle cx="96" cy="31" r="3" fill="${fill}"/></svg>`;
    return;
  }
  const low=Math.min(...v),span=Math.max(0.001,Math.max(...v)-low);
  const points=v.map((y,i)=>`${(2+94*i/(n-1)).toFixed(2)},${(32-24*(y-low)/span).toFixed(2)}`).join(' ');
  if(!graph.querySelector('polyline'))graph.innerHTML=`<svg viewBox="0 0 100 40" preserveAspectRatio="none" aria-hidden="true">
    <defs><linearGradient id="mini-${id}" x1="0" x2="0" y1="0" y2="1"><stop offset="0" stop-color="${fill}" stop-opacity=".20"/><stop offset="1" stop-color="${fill}" stop-opacity="0"/></linearGradient></defs>
    <polygon fill="url(#mini-${id})"/>
    <polyline fill="none" stroke="${fill}" stroke-width="1.8" vector-effect="non-scaling-stroke" stroke-linecap="round" stroke-linejoin="round"/>
  </svg>`;
  const line=graph.querySelector('polyline');
  if(line.getAttribute('points')!==points){
    line.setAttribute('points',points);
    graph.querySelector('polygon').setAttribute('points',`2,40 ${points} 96,40`);
  }
}

// Bruls, Huizing and van Wijk. Lay strips on the short edge and stop
// growing a strip when its worst aspect ratio would increase.
function squarify(items,width,height) {
  const sorted=items.filter(i=>i.value>0&&Number.isFinite(i.value)).sort((a,b)=>b.value-a.value);
  const scale=width*height/sorted.reduce((a,e)=>a+e.value,0);
  if(!Number.isFinite(scale)||scale<=0)return [];
  const out=[];
  let left=0,top=0,w=width,h=height,offset=0;
  while(offset<sorted.length&&w>1e-6&&h>1e-6){
    const edge=Math.min(w,h),first=sorted[offset].value*scale;
    let last=offset,sum=0,worst=Infinity;
    for(;last<sorted.length;last++){
      const area=sorted[last].value*scale;
      const next=sum+area;
      const ratio=Math.max((edge*edge*first)/(next*next),(next*next)/(edge*edge*area));
      if(ratio>worst)break;
      worst=ratio;sum=next;
    }
    const vertical=w>=h;
    const depth=last===sorted.length?Math.max(w,h):sum/edge;
    let along=0;
    for(let j=offset;j<last;j++){
      const length=j===last-1?edge-along:sorted[j].value*scale/depth;
      out.push({item:sorted[j],x:left+(vertical?0:along),y:top+(vertical?along:0),w:vertical?depth:length,h:vertical?length:depth});
      along+=length;
    }
    if(vertical){left+=depth;w-=depth}else{top+=depth;h-=depth}
    offset=last;
  }
  return out;
}

const measure=document.createElement('canvas').getContext('2d');
function fitLabel(label,width){
  if(!measure||width<=0)return '';
  measure.font='600 13px "Segoe UI","Microsoft YaHei UI",sans-serif';
  if(measure.measureText(label).width<=width)return label;
  const chars=Array.from(label);
  let lo=0,hi=chars.length;
  while(lo<hi){
    const n=Math.ceil((lo+hi)/2);
    if(measure.measureText(chars.slice(0,n).join('')+'…').width<=width)lo=n;else hi=n-1;
  }
  return lo>0?chars.slice(0,lo).join('')+'…':'';
}

// One clock for both series, including samples taken after the command
// returned. Missing observations create gaps, never invented zeroes.
const atTime = p => (p/1000).toFixed(p%1000?1:0)+'s';
function plotTrace(trace,member,measureDisk,workingSet){
  const individual=workingSet?'working_set_bytes':'private_bytes';
  const total=workingSet?'working_set_sum_bytes':'private_bytes';
  const plot=$('#plot');
  if(!plot||!trace?.points?.length)return;
  const points=trace.points.map(r=>({
    time:r.offset_ms+(r.after_exit?trace.root_elapsed_ms:0),
    memory:member!=null?r.memory?.processes?.find(p=>p.instance===member)?.[individual]:(boot.platform==='windows'?r.memory?.[total]:r.memory?.rss),
    disk:r.disk?.[measureDisk],gap:r.gap_before,after:r.after_exit
  }));
  const width=Math.max(280,plot.clientWidth),height=84,x0=3,x1=width-5;
  const end=Math.max(1,points.at(-1).time);
  const x=n=>x0+(x1-x0)*n/end;
  const rootExit=trace.root_elapsed_ms;
  const showExit=points.some(p=>p.after)&&rootExit<=end;
  const rootPos=x(rootExit);
  const series=(key,label,color)=>{
    const nums=points.map(p=>p[key]).filter(Number.isFinite);
    const ceiling=Math.max(1,...nums);
    const y=v=>height-5-v/ceiling*(height-14);
    let segment=[],paths='';
    function close(){
      if(!segment.length)return;
      const dots=segment.map(p=>`${x(p.time)},${y(p[key])}`).join(' ');
      if(segment.length===1){
        paths+=`<circle cx="${x(segment[0].time)}" cy="${y(segment[0][key])}" r="2.5" fill="currentColor"/>`;
      }else{
        paths+=`<polygon fill="url(#area-${key})" points="${x(segment[0].time)},${height} ${dots} ${x(segment.at(-1).time)},${height}"/>
        <polyline points="${dots}" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" stroke-linecap="round"/>`;
      }
      segment=[];
    }
    for(const p of points){
      if(p.gap||!Number.isFinite(p[key]))close();
      if(Number.isFinite(p[key]))segment.push(p);
    }
    close();
    return `<div class="series" style="--ink:var(--${color})">
      <div class="split"><span class="label"><i class="dot"></i>${esc(label)}</span><span class="reading" id="read-${key}"></span></div>
      <svg width="${width}" height="${height}" aria-hidden="true">
        <defs><linearGradient id="area-${key}" x1="0" x2="0" y1="0" y2="1"><stop offset="0" stop-color="currentColor" stop-opacity=".21"/><stop offset="1" stop-color="currentColor" stop-opacity=".01"/></linearGradient></defs>
        ${[.2,.58,.96].map(a=>`<path d="M0 ${height*a}H${width}" stroke="var(--line)" stroke-dasharray="3 4"/>`).join('')}
        ${paths||`<text fill="var(--hint)" text-anchor="middle" x="${width/2}" y="45" font-size="12">暂无完整采样</text>`}
        ${showExit?`<line x1="${rootPos}" x2="${rootPos}" y1="0" y2="${height}" stroke="var(--muted)" stroke-dasharray="4 4"/>`:''}
        <line class="cross" y1="0" y2="${height}" stroke="var(--hint)"/>
        <circle class="marker" r="4" fill="currentColor" stroke="var(--panel)" stroke-width="1.5"/>
      </svg></div>`;
  };
  plot.innerHTML=series('memory',boot.platform!=='windows'?'根进程驻留内存':workingSet?(member==null?'进程工作集合计 · 共享页可重复':'进程工作集'):member==null?'进程私有内存合计':'私有内存','accent')+
    series('disk',measureDisk==='allocated_bytes'?'磁盘分配量':'文件大小','blue')+
    `<div class="axis"><span>${showExit&&rootPos<68?'':'0s'}</span>
    ${showExit?`<span class="exit" style="left:${Math.min(Math.max(0,rootPos-38),width-96)}px">根退出 ${atTime(rootExit)}</span>`:''}
    <span>${showExit&&rootPos>width-70?'':atTime(end)}</span></div>`;
  let hot=-1;
  function select(i){
    hot=i;
    const p=points[i];
    const time=$('#trace-clock');
    if(time)time.textContent=`${p.after?'退出后 '+atTime(p.time-rootExit):atTime(p.time)}${p.gap?' · 前段缺样':''}`;
    for(const key of ['memory','disk']){
      const label=$('#read-'+key),svg=$('svg',label.parentElement.parentElement);
      label.textContent=size(p[key]);
      const cross=$('.cross',svg),marker=$('.marker',svg);
      cross.setAttribute('x1',x(p.time));cross.setAttribute('x2',x(p.time));
      cross.style.display=i===points.length-1?'none':'';
      marker.style.display=Number.isFinite(p[key])?'':'none';
      if(Number.isFinite(p[key])){
        const max=Math.max(1,...points.map(pt=>pt[key]??0));
        marker.setAttribute('cx',x(p.time));marker.setAttribute('cy',height-5-p[key]/max*(height-14));
      }
    }
  }
  select(points.length-1);
  plot.onpointermove=e=>{
    const dx=e.clientX-plot.getBoundingClientRect().left;
    let near=0;
    for(let i=1;i<points.length;i++)if(Math.abs(dx-x(points[i].time))<Math.abs(dx-x(points[near].time)))near=i;
    if(near!==hot)select(near);
  };
  plot.onpointerleave=()=>select(points.length-1);
  plot.onkeydown=e=>{
    if(['ArrowLeft','ArrowRight'].includes(e.key)){
      e.preventDefault();select(Math.max(0,Math.min(points.length-1,hot+(e.key==='ArrowRight'?1:-1))));
    }
  };
}
