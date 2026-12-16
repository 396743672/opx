<template>
<section class="performance-page animate-fade-in">
<div v-if="info" class="performance-grid">
<aside class="panel"><div class="panel-heading"><div><h2>{{ $t('devices') }}</h2><p>{{ devices.length }} {{ $t('deviceDetails') }}</p></div></div><div v-if="devices.length" class="device-list"><button v-for="d in deviceRows" :key="d.id" class="device-row" :class="{active:selectedId===d.id}" @click="selectedId=d.id"><Icon :icon="d.icon" class="device-icon" :style="{color:d.color}"/><span class="device-copy"><b>{{ d.name }}</b><small>{{ d.caption }}</small></span><span class="device-spark"><b>{{ d.value }}<span v-if="d.unit"> {{ d.unit }}</span></b><svg viewBox="0 0 72 22" preserveAspectRatio="none"><polyline v-if="d.spark" :points="d.spark" :stroke="d.color"/></svg></span></button></div><div v-else class="empty">{{ $t('noDeviceData') }}</div></aside>
<div class="main-column">
<main class="panel detail"><div class="panel-heading"><div class="detail-title"><span class="detail-icon" :style="{color:selected?.color}"><Icon :icon="selected?.icon||'mdi:chart-line'"/></span><div><h2>{{ selected?.name||$t('deviceDetails') }}</h2><p>{{ selected?.caption }}</p></div></div><div class="detail-value">{{ selected?.value }}<small v-if="selected?.unit">{{ selected.unit }}</small></div></div><div v-if="selected" class="detail-content"><div class="chart-label"><span>{{ selected.chartLabel }}</span><b>{{ selected.value }}<span v-if="selected.unit"> {{ selected.unit }}</span></b></div><div ref="chartEl" class="chart" @mousemove="onChartMove" @mouseleave="onChartLeave"><svg v-if="chartWidth > 0" class="chart-static" :viewBox="`0 0 ${chartWidth} 160`" preserveAspectRatio="none" role="img" :aria-label="selected?.chartLabel || $t('utilization')"><g class="grid"><line v-for="y in [20,60,100,140]" :key="y" x1="0" :y1="y" :x2="chartWidth" :y2="y"/></g><line v-if="hover" class="crosshair" :x1="hover.x" y1="0" :x2="hover.x" y2="160"/></svg><div v-if="curveWidth > 0" class="chart-scroll" :style="{ width: `${curveWidth}px`, transform: `translate3d(${offsetX.toFixed(2)}px, 0, 0)` }"><svg class="chart-curves" :width="curveWidth" height="160" :viewBox="`0 0 ${curveWidth} 160`" preserveAspectRatio="none" aria-hidden="true"><path v-if="area" :d="area" :fill="selected.color" opacity=".09"/><path v-if="primary" :d="primary" fill="none" :stroke="selected.color" stroke-width="2.4" vector-effect="non-scaling-stroke"/><path v-if="secondary" :d="secondary" fill="none" :stroke="selected.secondaryColor" stroke-width="2" stroke-dasharray="5 4" vector-effect="non-scaling-stroke"/></svg></div><template v-if="hover"><div v-for="dot in hover.dots" :key="dot.label" class="chart-dot" :style="{ left: dot.left, top: dot.top, background: dot.color }"></div><div class="chart-tip" :style="hover.tipStyle"><div class="chart-tip-head">{{ hover.ageLabel }}</div><div v-for="dot in hover.dots" :key="dot.label" class="chart-tip-row"><i :style="{ background: dot.color }"></i><span>{{ dot.label }}</span><b>{{ dot.value }}</b></div></div></template><div v-if="!primary" class="chart-empty">{{ selected.unavailable||$t('noTelemetry') }}</div></div><div class="chart-axis"><span>{{ windowLabel }}</span><span>{{ $t('liveNow') }}</span></div><div v-if="selected.secondaryLabel" class="legend"><span><i :style="{background:selected.color}"/>{{ selected.primaryLabel }}</span><span><i :style="{background:selected.secondaryColor}"/>{{ selected.secondaryLabel }}</span></div><div v-if="selected.segments" class="mem-stack"><div class="mem-bar"><span v-for="seg in selected.segments" :key="seg.label" :style="{width:seg.ratio.toFixed(2)+'%',background:seg.color}"></span></div><div class="mem-legend"><span v-for="seg in selected.segments" :key="seg.label"><i :style="{background:seg.color}"></i>{{ seg.label }} <b>{{ seg.value }}</b></span></div></div><div class="spec"><div v-for="s in selected.stats" :key="s.label" class="spec-cell" :title="s.hint||''"><span>{{ s.label }}</span><b :class="{'is-missing':!!s.hint}">{{ s.value }}</b></div></div></div></main>
</div>
</div><div v-else class="panel empty">{{ $t('loading') }}</div>
</section>
</template>
<script setup lang="ts">
import {computed,onMounted,onUnmounted,ref,watch} from 'vue'
import {Icon} from '@iconify/vue'
import {useI18n} from 'vue-i18n'
import {useSystemStore} from '@/stores/system'
import {useScrollClock} from '@/composables/useScrollClock'
import {compactChartPoints,maxValue,sampleIndexAt,visibleSamples} from '@/utils/liveChart'
import {formatBytes,formatRate,formatUptime} from '@/utils/format'
import {visibleGpuAdapters,type SystemInfo,type DiskInfo,type NetworkInterfaceInfo,type GpuInfo} from '@/models/system'
const {t}=useI18n(),store=useSystemStore(),info=computed(()=>store.systemInfo),history=computed(()=>Array.isArray(store.liveHistory)?store.liveHistory:[]),selectedId=ref('cpu'),clock=ref(Date.now()),visibleGpus=computed(()=>visibleGpuAdapters(info.value?.gpus??[]))
let timer:number|null=null
// 标题区不再显示「最近采样 Ns」：实时状态由下方曲线与「实时」标签表达
const windowLabel=computed(()=>t(windowLabelKey.value))

const {end:clockEnd,intervalSetting,spanMs,windowLabel:windowLabelKey,accept}=useScrollClock()
const chartEl=ref<HTMLElement|null>(null),chartWidth=ref(600),chartHeight=ref(160),pxPerMs=computed(()=>chartWidth.value/spanMs.value)
// The curve SVG uses a fixed viewBox height of 160 but stretches to the CSS
// box height, so viewBox-space y has to be scaled before it can be used as a
// CSS pixel offset for the HTML dots.
const yScale=computed(()=>chartHeight.value/160)
let chartObserver:ResizeObserver|null=null
// The raster always covers the visible window plus the lag; only the wrapper
// is translated on each frame, so the path string survives sample arrival.
const visibleHistory=computed(()=>visibleSamples(history.value,spanMs.value,intervalSetting.value))
const geometryStart=computed(()=>visibleHistory.value[0]?.sampled_at??0)
const curveWidth=computed(()=>{const h=visibleHistory.value;if(!Array.isArray(h)||!h.length)return 0;return Math.max(chartWidth.value,(h[h.length-1]!.sampled_at-geometryStart.value+intervalSetting.value)*pxPerMs.value)})
const offsetX=computed(()=>{if(!visibleHistory.value.length||clockEnd.value<=0)return 0;return -(clockEnd.value-spanMs.value-geometryStart.value)*pxPerMs.value})
watch(history,h=>{if(!Array.isArray(h))return;const last=h[h.length-1];if(last)accept(last.sampled_at)})
const color={cpu:'#20a8de',memory:'#8a63ed',disk:'#dc9220',network:'#18a367',gpu:'#e54c82'}
type Spec={label:string;value:string;hint?:string}
type Device={id:string;type:string;name:string;caption:string;icon:string;color:string;secondaryColor:string;value:string;unit:string;values:(number|null)[];secondaryValues?:(number|null)[];max:number;chartLabel:string;primaryLabel:string;secondaryLabel?:string;unavailable?:string;stats:Spec[];segments?:{label:string;value:string;color:string;ratio:number}[]}
function net(id:string){let rx:(number|null)[]=[],tx:(number|null)[]=[],h=Array.isArray(visibleHistory.value)?visibleHistory.value:[];for(let i=0;i<h.length;i++){if(!i){rx.push(null);tx.push(null);continue}let a=h[i-1]!,b=h[i]!,x=a.network.interfaces.find(n=>n.id===id),y=b.network.interfaces.find(n=>n.id===id),dt=b.sampled_at-a.sampled_at;if(!x||!y||dt<=0){rx.push(null);tx.push(null)}else{rx.push(Math.max(0,y.bytes_recv-x.bytes_recv)*1000/dt);tx.push(Math.max(0,y.bytes_sent-x.bytes_sent)*1000/dt)}}return{rx,tx}}
const devices=computed<Device[]>(()=>{let s=info.value;if(!s)return[];let h=Array.isArray(visibleHistory.value)?visibleHistory.value:[];let cpu:Device={id:'cpu',type:'cpu',name:t('processor'),caption:s.cpu_model,icon:'mdi:cpu-64-bit',color:color.cpu,secondaryColor:'#83cce9',value:s.cpu_usage.toFixed(0),unit:'%',values:h.map(x=>x.cpu_usage),max:100,chartLabel:t('utilization'),primaryLabel:t('utilization'),stats:cpuSpec(s)};let mem:Device={id:'memory',type:'memory',name:t('memory'),caption:formatBytes(s.memory_used)+' / '+formatBytes(s.memory_total),icon:'mdi:memory',color:color.memory,secondaryColor:'#b8a4ef',value:s.memory_usage.toFixed(0),unit:'%',values:h.map(x=>x.memory_usage),max:100,chartLabel:t('utilization'),primaryLabel:t('utilization'),stats:memSpec(s),segments:memSegments(s)};let disks=s.disks.map(d=>({id:d.id,type:'disk',name:d.mount_point||d.name,caption:d.name||d.file_system||t('diskUsage'),icon:'mdi:harddisk',color:color.disk,secondaryColor:'#efc478',value:d.usage.toFixed(0),unit:'%',values:h.map(x=>x.disks.find(y=>y.id===d.id)?.usage??null),max:100,chartLabel:t('usedCapacity'),primaryLabel:t('usedCapacity'),unavailable:d.availability.reason||t('noTelemetry'),stats:diskSpec(d)} as Device));let nets=s.network.interfaces.map(n=>{let r=store.networkRates[n.id]||{recv:0,sent:0},rates=net(n.id);return{id:n.id,type:'network',name:n.name,caption:t('received')+' '+formatRate(r.recv)+' · '+t('sent')+' '+formatRate(r.sent),icon:'mdi:lan',color:color.network,secondaryColor:'#77cfa4',value:formatRate(r.recv),unit:'',values:rates.rx,secondaryValues:rates.tx,max:maxValue(rates.rx,1024),chartLabel:t('networkTraffic'),primaryLabel:t('received'),secondaryLabel:t('sent'),unavailable:n.availability.reason,stats:netSpec(n,r)} as Device});let gpus=visibleGpus.value.map(g=>({id:'gpu:'+g.id,type:'gpu',name:g.name,caption:g.memory_total?t('gpuMemory')+' '+formatBytes(g.memory_used||0)+' / '+formatBytes(g.memory_total):g.availability.reason||'GPU',icon:'mdi:expansion-card',color:color.gpu,secondaryColor:'#efa3bd',value:g.utilization_percent===null?'—':g.utilization_percent.toFixed(0),unit:'%',values:h.map(x=>x.gpus.find(y=>y.id===g.id)?.utilization_percent??null),max:100,chartLabel:t('utilization'),primaryLabel:t('utilization'),unavailable:g.availability.reason||s.gpu_availability.reason||t('noTelemetry'),stats:gpuSpec(g)} as Device));return[cpu,mem,...disks,...nets,...gpus]})
// Spark paths only change on a new sample, never on the animation clock.
const deviceRows=computed(()=>devices.value.map(d=>({...d,spark:spark(d.values,d.max)})))
// Argus 的规格清单：有数据填真值，没采集的保留格子并标注原因（悬停可见），
// 这样换机器或后端补齐字段时布局不会跳变。
function spec(label:string,value:string,hint?:string):Spec{return hint?{label,value,hint}:{label,value}}
function missing(label:string,hint:string):Spec{return{label,value:t('unavailable'),hint}}
function uptimeText(boot:number):string{return boot?formatUptime(Math.floor(Date.now()/1000)-boot):t('unavailable')}
function numText(value:number|null|undefined,suffix=''):string|null{return value==null?null:value.toFixed(0)+suffix}
function ghz(val:number|null|undefined):string|null{return val==null?null:(val/1000).toFixed(2)+' GHz'}
function cacheText(kb:number|null|undefined):string|null{
  if(kb==null||kb<=0)return null
  return kb>=1024?(kb/1024).toFixed(1)+' MB':kb.toFixed(0)+' KB'
}
function pairText(used:number|null|undefined,total:number|null|undefined):string|null{
  if(used==null&&total==null)return null
  if(used!=null&&total!=null)return formatBytes(used)+' / '+formatBytes(total)
  return formatBytes((used??total) as number)
}
/** 有值就给真值，没值就保留格子并注明原因 */
function optional(label:string,value:string|null,hint:string):Spec{return value?spec(label,value):missing(label,hint)}
function cpuSpec(s:SystemInfo):Spec[]{
  const nc=t('notCollected'),ad=t('temperatureUnavailableHint'),c=s.specs?.cpu
  return[
    spec(t('utilization'),s.cpu_usage.toFixed(0)+'%'),
    optional(t('currentSpeed'),ghz(s.cpu_frequency_mhz),nc),
    optional(t('temperature'),c?.temperature_celsius==null?null:c.temperature_celsius.toFixed(0)+' °C',ad),
    optional(t('baseSpeed'),ghz(c?.base_frequency_mhz),nc),
    optional(t('powerDraw'),c?.power_watts==null?null:c.power_watts.toFixed(0)+' W',nc),
    optional(t('processes'),numText(c?.processes),nc),
    optional(t('threads'),numText(c?.threads),nc),
    optional(t('slots'),c?.socket??null,nc),
    optional(t('handles'),c?.handles==null?null:c.handles.toLocaleString(),nc),
    spec(t('uptime'),uptimeText(s.boot_time)),
    optional(t('physicalCores'),numText(c?.physical_cores),nc),
    spec(t('coresAndThreads'),String(s.cpu_count)),
    optional(t('virtualization'),c?.virtualization==null?null:(c.virtualization?t('enabled'):t('disabled')),nc),
    optional(t('cacheL1'),cacheText(c?.l1_cache_kb),nc),
    optional(t('cacheL2'),cacheText(c?.l2_cache_kb),nc),
    optional(t('cacheL3'),cacheText(c?.l3_cache_kb),nc),
  ]
}
function memSpec(s:SystemInfo):Spec[]{
  const nc=t('notCollected'),m=s.specs?.memory
  const slots=m?.slots_used==null?null:(m.slots_total?`${m.slots_used} / ${m.slots_total}`:String(m.slots_used))
  const committed=m?.committed_used==null?null:(m.committed_total?`${formatBytes(m.committed_used)} / ${formatBytes(m.committed_total)}`:formatBytes(m.committed_used))
  return[
    spec(t('inUse'),formatBytes(s.memory_used)),
    optional(t('available'),m?.available==null?null:formatBytes(m.available),nc),
    optional(t('committed'),committed,nc),
    optional(t('memSpeed'),m?.speed_mts==null?null:m.speed_mts+' MT/s',nc),
    optional(t('slotsUsed'),slots,nc),
    optional(t('formFactor'),m?.form_factor&&m.form_factor!=='Unknown'?m.form_factor:null,nc),
    optional(t('memType'),m?.memory_type&&m.memory_type!=='Unknown'?m.memory_type:null,nc),
    optional(t('hardwareReserved'),m?.hardware_reserved==null?null:formatBytes(m.hardware_reserved),nc),
    optional(t('cached'),m?.cached==null?null:formatBytes(m.cached),nc),
    optional(t('pagedPool'),m?.paged_pool==null?null:formatBytes(m.paged_pool),nc),
    optional(t('nonPagedPool'),m?.non_paged_pool==null?null:formatBytes(m.non_paged_pool),nc),
  ]
}
function memSegments(s:SystemInfo){
  const total=Math.max(1,s.memory_total),used=Math.max(0,Math.min(total,s.memory_used)),free=Math.max(0,total-used)
  return[
    {label:t('inUse'),value:formatBytes(used),color:'var(--color-chart-2)',ratio:(used/total)*100},
    {label:t('available'),value:formatBytes(free),color:'color-mix(in oklch, var(--color-chart-2) 18%, var(--color-card))',ratio:(free/total)*100},
  ]
}
function diskSpec(d:DiskInfo):Spec[]{
  return[
    spec(t('usedCapacity'),formatBytes(d.used)),
    spec(t('totalCapacity'),formatBytes(d.total)),
    spec(t('fileSystem'),d.file_system||'—'),
    d.read_bytes_per_sec==null?missing(t('readRate'),t('noTelemetry')):spec(t('readRate'),formatRate(d.read_bytes_per_sec)),
    d.write_bytes_per_sec==null?missing(t('writeRate'),t('noTelemetry')):spec(t('writeRate'),formatRate(d.write_bytes_per_sec)),
  ]
}
function netSpec(n:NetworkInterfaceInfo,r:{recv:number;sent:number}):Spec[]{
  return[
    spec(t('received'),formatRate(r.recv)),
    spec(t('sent'),formatRate(r.sent)),
    spec(t('totalRecv'),formatBytes(n.bytes_recv)),
    spec(t('totalSent'),formatBytes(n.bytes_sent)),
  ]
}
function gpuSpec(g:GpuInfo):Spec[]{
  const nc=t('notCollected')
  return[
    g.utilization_percent==null?missing(t('utilization'),g.availability?.reason||nc):spec(t('utilization'),g.utilization_percent.toFixed(0)+'%'),
    optional(t('dedicatedGpuMemory'),pairText(g.dedicated_memory_used,g.dedicated_memory_total??g.memory_total),nc),
    optional(t('sharedGpuMemory'),pairText(g.shared_memory_used,g.shared_memory_total),nc),
    optional(t('powerDraw'),g.power_watts==null?null:g.power_watts.toFixed(2)+' W',nc),
    optional(t('powerSource'),g.power_source??null,nc),
    optional(t('engines'),g.engine_count==null?null:String(g.engine_count),nc),
    optional(t('driverVersion'),g.driver_version??null,nc),
    optional(t('driverDate'),g.driver_date??null,nc),
    optional(t('directxVersion'),g.directx_version??null,nc),
  ]
}
const selected=computed(()=>devices.value.find(d=>d.id===selectedId.value)||devices.value[0])
function values(d:Device,second=false){return second ? d.secondaryValues ?? [] : d.values}
type ChartPoint={x:number;y:number}
const clampChartY=(y:number)=>Math.max(0,Math.min(160,y))
// Fritsch–Carlson tangents: rounded peaks that never overshoot a sample, so
// the GPU/CPU trace has the same rounded Bezier look as Argus.
function smoothSegment(raw:ChartPoint[]):string{
  const points=compactChartPoints(raw)
  if(!points.length)return ''
  if(points.length===1)return `M ${points[0]!.x.toFixed(1)} ${points[0]!.y.toFixed(1)}`
  const spans:number[]=[],slopes:number[]=[]
  for(let i=0;i<points.length-1;i++){const dx=Math.max(1e-6,points[i+1]!.x-points[i]!.x);spans.push(dx);slopes.push((points[i+1]!.y-points[i]!.y)/dx)}
  const tangent=new Array<number>(points.length).fill(0)
  tangent[0]=slopes[0]!;tangent[points.length-1]=slopes[slopes.length-1]!
  for(let i=1;i<points.length-1;i++){const l=slopes[i-1]!,r=slopes[i]!;if(l*r>0){const a=2*spans[i]!+spans[i-1]!,b=spans[i]!+2*spans[i-1]!;tangent[i]=(a+b)/(a/l+b/r)}}
  let out=`M ${points[0]!.x.toFixed(1)} ${points[0]!.y.toFixed(1)}`
  for(let i=0;i<points.length-1;i++){const a=points[i]!,b=points[i+1]!,third=(b.x-a.x)/3;out+=' C '+(a.x+third).toFixed(1)+' '+clampChartY(a.y+tangent[i]!*third).toFixed(1)+' '+(b.x-third).toFixed(1)+' '+clampChartY(b.y-tangent[i+1]!*third).toFixed(1)+' '+b.x.toFixed(1)+' '+b.y.toFixed(1)}
  return out
}
// M-6：长窗口（1h/250ms ≈14,401 点）先按像素列压到 ≤2*width+2 再交给平滑，短窗口（默认 60 点）原样走旧路。
function line(v:(number|null)[],max:number,bottom=150){let out='',segment:ChartPoint[]=[];const start=geometryStart.value,k=pxPerMs.value,t=visibleHistory.value;const flush=()=>{if(!segment.length)return;const raw=segment.length>2*chartWidth.value?compactChartPoints(segment):segment;out+=smoothSegment(raw);segment=[]};v.forEach((n,i)=>{if(!valid(n)){flush();return}const x=((t[i]?.sampled_at??start)-start)*k;segment.push({x,y:clampChartY(chartY(n,max,bottom))})});flush();return out.trim()}
function spark(v:(number|null)[],max:number){
  const dx=72/Math.max(1,v.length-1),points:ChartPoint[]=[]
  v.forEach((n,i)=>{if(n!==null)points.push({x:i*dx,y:21-Math.min(max,Math.max(0,n))/max*20})})
  return compactChartPoints(points).map(p=>p.x.toFixed(1)+','+p.y.toFixed(1)).join(' ')
}
const chartMax=computed(()=>{let d=selected.value;if(!d)return 100;if(d.type!=='network')return 100;return Math.max(1024,maxValue(values(d)),maxValue(values(d,true)))})
const primary=computed(()=>selected.value?line(values(selected.value),chartMax.value):'')
const secondary=computed(()=>selected.value?.secondaryLabel?line(values(selected.value,true),chartMax.value):'')
const area=computed(()=>{let d=selected.value,v=d&&Array.isArray(values(d))?values(d):[];if(!d||d.type==='network'||v.length<2||!primary.value)return '';let valid=v.map((n,i)=>n===null?null:i).filter((n):n is number=>n!==null);if(valid.length<2)return '';let start=geometryStart.value,k=pxPerMs.value,t=visibleHistory.value,a=((t[valid[0]!]?.sampled_at??start)-start)*k,b=((t[valid[valid.length-1]!]?.sampled_at??start)-start)*k;return primary.value+' L '+b.toFixed(1)+' 155 L '+a.toFixed(1)+' 155 Z'})
// Only the pointer is remembered: the sample under it is re-resolved against
// the moving clock on every frame, so the crosshair, dots and readout ride the
// curve instead of drifting away from it.
const pointerX=ref<number|null>(null)
function chartY(n:number,max:number,bottom=150){return bottom-Math.min(max,Math.max(0,n))/max*(bottom-10)}
function valid(n:number|null|undefined):n is number{return n!==null&&n!==undefined&&Number.isFinite(n)}
function sampleText(d:Device,n:number){return d.type==='network'?formatRate(n):d.unit==='%'?n.toFixed(1)+'%':n.toFixed(1)+(d.unit?' '+d.unit:'')}
/** 在 at 时刻线性插值读数；两端点任一无效时退回最近的有效样本 */
function valueAt(ts:(number|null)[],at:number):number|null{
  const h=visibleHistory.value
  if(!Array.isArray(h)||!h.length)return null
  const lo=sampleIndexAt(h,at)
  if(lo<0)return null
  const a=lo>=0&&valid(ts[lo])?(ts[lo] as number):null
  const b=lo+1<h.length&&valid(ts[lo+1])?(ts[lo+1] as number):null
  if(a!=null&&b!=null){
    const t0=h[lo]!.sampled_at,t1=h[lo+1]!.sampled_at
    const ratio=t1>t0?Math.max(0,Math.min(1,(at-t0)/(t1-t0))):0
    return a+(b-a)*ratio
  }
  if(a!=null)return a
  if(b!=null)return b
  let best:number|null=null,gap=Infinity
  for(let i=0;i<h.length;i++){
    if(!valid(ts[i]))continue
    const d=Math.abs(h[i]!.sampled_at-at)
    if(d<gap){gap=d;best=ts[i] as number}
  }
  return best
}
// 十字线与圆点都锁在指针 x 上：曲线在动、指针不动时只有读数变化，
// 点位不会在采样之间来回跳（之前“焦点乱飞”就是吸附到采样点造成的）。
const hover=computed(()=>{
  const x=pointerX.value,d=selected.value
  if(x===null||!d||!Array.isArray(visibleHistory.value)||!visibleHistory.value.length)return null
  const clampX=(v:number)=>Math.max(0,Math.min(chartWidth.value,v))
  const pointer=clampX(x)
  const at=clockEnd.value-spanMs.value+pointer/pxPerMs.value
  const max=chartMax.value
  const dots:{label:string;color:string;value:string;left:string;top:string}[]=[]
  const primaryValue=valueAt(values(d),at)
  if(primaryValue!=null)dots.push({label:d.primaryLabel,color:d.color,value:sampleText(d,primaryValue),left:`${pointer.toFixed(2)}px`,top:`${(chartY(primaryValue,max)*yScale.value).toFixed(2)}px`})
  if(d.secondaryLabel){
    const secondaryValue=valueAt(values(d,true),at)
    if(secondaryValue!=null)dots.push({label:d.secondaryLabel,color:d.secondaryColor,value:sampleText(d,secondaryValue),left:`${pointer.toFixed(2)}px`,top:`${(chartY(secondaryValue,max)*yScale.value).toFixed(2)}px`})
  }
  if(!dots.length)return null
  const age=Math.max(0,Math.round((clock.value-at)/1000)),flip=pointer>chartWidth.value/2
  return{x:pointer,dots,ageLabel:age===0?t('latestSample'):t('secondsAgo',{n:age}),tipStyle:flip?{right:`calc(${(chartWidth.value-pointer).toFixed(2)}px + 12px)`}:{left:`calc(${pointer.toFixed(2)}px + 12px)`}}
})
function onChartMove(e:MouseEvent){
  const el=e.currentTarget as HTMLElement|null
  if(!el)return
  const rect=el.getBoundingClientRect()
  if(!rect.width)return
  pointerX.value=Math.max(0,Math.min(rect.width,e.clientX-rect.left))
}
function onChartLeave(){pointerX.value=null}
watch(selectedId,()=>{pointerX.value=null})
// 🚨 图表在 v-if="info" 里面，挂载时还不存在：onMounted 里取 chartEl 会拿到 null，
// 于是 chartWidth 永远停在初始的 600。曲线被画在 600 宽的 SVG 里、容器却有 800+ 宽，
// 右边就空一截（看着像被截断）；十字线走 viewBox 缩放、圆点走 CSS 像素，两者也就错位
// （悬停“焦点乱飞”）。改为监听模板 ref，元素出现时再挂 ResizeObserver。
function bindChartObserver(element:HTMLElement|null){
  chartObserver?.disconnect()
  chartObserver=null
  if(!element)return
  chartWidth.value=Math.max(1,element.clientWidth)
  chartHeight.value=Math.max(1,element.clientHeight)
  chartObserver=new ResizeObserver(entries=>{
    const entry=entries[0]
    if(entry){chartWidth.value=Math.max(1,entry.contentRect.width);chartHeight.value=Math.max(1,entry.contentRect.height)}
  })
  chartObserver.observe(element)
}
watch(chartEl,bindChartObserver,{flush:'post'})

onMounted(()=>{
  store.startPolling();timer=window.setInterval(()=>clock.value=Date.now(),1000)
  bindChartObserver(chartEl.value)
  const h=Array.isArray(history.value)?history.value:[]
  const last=h[h.length-1]
  if(last)accept(last.sampled_at)
})
onUnmounted(()=>{if(timer!==null)window.clearInterval(timer);chartObserver?.disconnect();chartObserver=null})
</script>
<style scoped>
.performance-page { min-width: 0; }
.performance-grid { display: grid; grid-template-columns: minmax(0, 1fr); gap: 12px; align-items: start; }
.main-column { display: flex; min-width: 0; flex-direction: column; gap: 12px; }
.panel { min-width: 0; overflow: hidden; border: 1px solid var(--color-border); border-radius: 10px; background: var(--color-card); }
.panel-heading { display: flex; min-height: 68px; align-items: center; justify-content: space-between; gap: 12px; padding: 12px 14px; border-bottom: 1px solid var(--color-border); }
.panel-heading h2 { font-size: 16px; font-weight: 600; }
.panel-heading p { margin-top: 4px; color: var(--color-muted-foreground); font-size: 12px; }
.device-list { max-height: min(720px, calc(100vh - 185px)); overflow: auto; padding: 6px; }
.device-row { position: relative; display: flex; width: 100%; min-height: 54px; align-items: center; gap: 10px; border-radius: 7px; padding: 9px 8px; text-align: left; }
.device-row:hover { background: var(--color-muted); }
.device-row.active { background: color-mix(in srgb, var(--color-primary) 9%, var(--color-card)); }
.device-row.active::before { position: absolute; inset: 7px auto 7px 0; width: 2px; background: var(--color-primary); content: ''; }
.device-icon { flex: none; font-size: 19px; }
.device-copy { min-width: 0; flex: 1; }
.device-copy b, .device-copy small { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.device-copy b, .device-spark b { font-size: 13px; font-weight: 500; }
.device-copy small { margin-top: 3px; color: var(--color-muted-foreground); font-size: 12px; }
.device-spark { width: 86px; flex: none; text-align: right; }
.device-spark svg { display: block; width: 78px; height: 20px; margin-left: auto; }
.device-spark polyline { stroke-width: 1.3; }
.device-spark polyline, .chart-line { fill: none; vector-effect: non-scaling-stroke; }
.detail { min-height: 440px; }
.detail-title { display: flex; min-width: 0; align-items: center; gap: 10px; }
.detail-title h2, .detail-title p { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.detail-title p { max-width: 360px; }
.detail-icon { display: grid; width: 38px; height: 38px; flex: none; place-items: center; border-radius: 8px; background: color-mix(in srgb, currentColor 12%, transparent); font-size: 20px; }
.detail-value { flex: none; font-size: 24px; font-variant-numeric: tabular-nums; }
.detail-value small { margin-left: 3px; color: var(--color-muted-foreground); font-size: 13px; }
.detail-content { padding: 16px; }
.chart-label { display: flex; justify-content: space-between; color: var(--color-muted-foreground); font-size: 13px; }
.chart-label b { color: var(--color-foreground); font-weight: 500; }
.chart { position: relative; overflow: hidden; height: clamp(180px, 25vh, 260px); margin-top: 9px; border: 1px solid var(--color-border); border-radius: 6px; background: color-mix(in srgb, var(--color-muted) 20%, var(--color-card)); }
.chart-static { position: absolute; inset: 0; width: 100%; height: 100%; }
.chart-scroll { position: absolute; inset-block: 0; left: 0; will-change: transform; }
.chart-curves { display: block; height: 100%; }
.grid line { stroke: var(--color-border); stroke-width: 1; vector-effect: non-scaling-stroke; }
.crosshair { stroke: color-mix(in srgb, var(--color-foreground) 30%, transparent); stroke-width: 1; vector-effect: non-scaling-stroke; pointer-events: none; }
.chart-dot { position: absolute; width: 9px; height: 9px; border: 2px solid var(--color-card); border-radius: 50%; box-shadow: 0 0 0 1px color-mix(in srgb, var(--color-foreground) 15%, transparent); transform: translate(-50%, -50%); pointer-events: none; }
.chart-tip { position: absolute; top: 8px; z-index: 2; min-width: 148px; padding: 7px 9px; border: 1px solid var(--color-border); border-radius: 7px; background: var(--color-card); box-shadow: 0 4px 12px color-mix(in srgb, var(--color-foreground) 8%, transparent); pointer-events: none; }
.chart-tip-head { margin-bottom: 5px; color: var(--color-muted-foreground); font-size: 11px; }
.chart-tip-row { display: flex; align-items: center; gap: 6px; margin-top: 4px; font-size: 12px; }
.chart-tip-row i { width: 10px; height: 2px; flex: none; }
.chart-tip-row span { color: var(--color-muted-foreground); }
.chart-tip-row b { margin-left: auto; padding-left: 8px; font-variant-numeric: tabular-nums; font-weight: 600; }
.chart-empty { position: absolute; inset: 0; display: grid; place-items: center; padding: 20px; color: var(--color-muted-foreground); font-size: 13px; text-align: center; }
.chart-axis { display: flex; justify-content: space-between; color: var(--color-muted-foreground); font-size: 12px; }
.legend { display: flex; gap: 16px; margin-top: 8px; color: var(--color-muted-foreground); font-size: 12px; }
.legend span { display: flex; align-items: center; gap: 5px; }
.legend i { width: 14px; height: 2px; }
/* 规格网格：对齐 Argus —— 标签在上、数值在下，宽屏 4 列、窄屏 2 列 */
.spec { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 14px 18px; margin-top: 14px; padding-top: 14px; border-top: 1px solid var(--color-border); }
.spec-cell { min-width: 0; }
.spec-cell span { display: block; color: var(--color-muted-foreground); font-size: 12px; }
.spec-cell b { display: block; margin-top: 3px; overflow-wrap: anywhere; font-size: 15px; font-weight: 500; }
.spec-cell b.is-missing { color: var(--color-muted-foreground); font-weight: 400; }
@media (max-width: 1179px) { .spec { grid-template-columns: repeat(2, minmax(0, 1fr)); } }
/* 内存构成条 + 图例 */
.mem-stack { margin-top: 14px; }
.mem-bar { display: flex; height: 14px; overflow: hidden; border-radius: 4px; background: var(--color-muted); }
.mem-stack .mem-bar { margin-bottom: 8px; }
.mem-bar span { height: 100%; }
.mem-legend { display: flex; flex-wrap: wrap; gap: 6px 16px; color: var(--color-muted-foreground); font-size: 12px; }
.mem-legend i { display: inline-block; width: 9px; height: 9px; margin-right: 5px; border-radius: 2px; }
.mem-legend b { margin-left: 4px; color: var(--color-foreground); font-weight: 500; }
.available { color: #18a367; }
.empty { display: grid; min-height: 110px; place-items: center; padding: 20px; color: var(--color-muted-foreground); font-size: 13px; text-align: center; }
@media (min-width: 1180px) {
  .performance-grid { grid-template-columns: minmax(240px, 280px) minmax(0, 1fr); }
}
@media (max-width: 1179px) {
  .device-list { max-height: 320px; }
}
@media (max-width: 760px) {
  .device-list { max-height: 320px; }
  .detail { min-height: 0; }
}
@media (prefers-reduced-motion: reduce) {
  .device-row { transition: none; }
}
</style>
