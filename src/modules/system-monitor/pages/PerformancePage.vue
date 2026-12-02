<template>
<section class="performance-page animate-fade-in">
<header class="page-heading"><div><div class="live-label"><i></i>{{ $t('liveNow') }}</div><h1>{{ $t('performance') }}</h1><p>{{ info?.hostname || '—' }} · {{ $t('lastSample') }} {{ sampleAge }}</p></div><span class="device-count">{{ $t('devices') }} · {{ devices.length }}</span></header>
<div v-if="info" class="performance-grid">
<aside class="panel"><div class="panel-heading"><div><h2>{{ $t('devices') }}</h2><p>{{ devices.length }} {{ $t('deviceDetails') }}</p></div></div><div v-if="devices.length" class="device-list"><button v-for="d in devices" :key="d.id" class="device-row" :class="{active:selectedId===d.id}" @click="selectedId=d.id"><Icon :icon="d.icon" class="device-icon" :style="{color:d.color}"/><span class="device-copy"><b>{{ d.name }}</b><small>{{ d.caption }}</small></span><span class="device-spark"><b>{{ d.value }}<span v-if="d.unit"> {{ d.unit }}</span></b><svg viewBox="0 0 72 22" preserveAspectRatio="none"><polyline v-if="spark(d.values,d.max)" :points="spark(d.values,d.max)" :stroke="d.color"/></svg></span></button></div><div v-else class="empty">{{ $t('noDeviceData') }}</div></aside>
<div class="main-column">
<main class="panel detail"><div class="panel-heading"><div class="detail-title"><span class="detail-icon" :style="{color:selected?.color}"><Icon :icon="selected?.icon||'mdi:chart-line'"/></span><div><h2>{{ selected?.name||$t('deviceDetails') }}</h2><p>{{ selected?.caption }}</p></div></div><div class="detail-value">{{ selected?.value }}<small v-if="selected?.unit">{{ selected.unit }}</small></div></div><div v-if="selected" class="detail-content"><div class="chart-label"><span>{{ selected.chartLabel }}</span><b>{{ selected.value }}<span v-if="selected.unit"> {{ selected.unit }}</span></b></div><div class="chart" @mousemove="onChartMove" @mouseleave="onChartLeave"><svg viewBox="0 0 600 160" preserveAspectRatio="none" role="img"><g class="grid"><line v-for="y in [20,60,100,140]" :key="y" x1="0" :y1="y" x2="600" :y2="y"/></g><line v-if="hover" class="crosshair" :x1="hover.x" y1="0" :x2="hover.x" y2="160"/><path v-if="area" :d="area" :fill="selected.color" opacity=".09"/><path v-if="primary" :d="primary" fill="none" :stroke="selected.color" stroke-width="2.4" vector-effect="non-scaling-stroke"/><path v-if="secondary" :d="secondary" fill="none" :stroke="selected.secondaryColor" stroke-width="2" stroke-dasharray="5 4" vector-effect="non-scaling-stroke"/></svg><template v-if="hover"><div v-for="dot in hover.dots" :key="dot.label" class="chart-dot" :style="{ left: dot.left, top: dot.top, background: dot.color }"></div><div class="chart-tip" :style="hover.tipStyle"><div class="chart-tip-head">{{ hover.ageLabel }}</div><div v-for="dot in hover.dots" :key="dot.label" class="chart-tip-row"><i :style="{ background: dot.color }"></i><span>{{ dot.label }}</span><b>{{ dot.value }}</b></div></div></template><div v-if="!primary" class="chart-empty">{{ selected.unavailable||$t('noTelemetry') }}</div></div><div class="chart-axis"><span>{{ windowLabel }}</span><span>{{ $t('liveNow') }}</span></div><div v-if="selected.secondaryLabel" class="legend"><span><i :style="{background:selected.color}"/>{{ selected.primaryLabel }}</span><span><i :style="{background:selected.secondaryColor}"/>{{ selected.secondaryLabel }}</span></div><div class="stats"><div v-for="s in selected.stats" :key="s.label"><span>{{ s.label }}</span><b>{{ s.value }}</b></div></div></div></main>
<aside class="panel machine"><div class="panel-heading"><div><h2>{{ $t('machineConfiguration') }}</h2><p>{{ info.hostname }}</p></div><Icon icon="mdi:desktop-tower-monitor"/></div>
<section class="machine-section"><h3><Icon icon="mdi:cpu-64-bit"/>{{ $t('processor') }}</h3><p>{{ info.cpu_model||$t('unavailable') }}</p><small>{{ info.cpu_count }} {{ $t('coresAndThreads') }} <span v-if="info.cpu_frequency_mhz">· {{ (info.cpu_frequency_mhz/1000).toFixed(2) }} GHz</span></small></section>
<section class="machine-section"><h3><Icon icon="mdi:memory"/>{{ $t('memory') }}</h3><p>{{ formatBytes(info.memory_total) }}</p><small>{{ formatBytes(info.memory_used) }} · {{ info.memory_usage.toFixed(1) }}%</small></section>
<section class="machine-section"><h3><Icon icon="mdi:harddisk"/>{{ $t('storageDevices') }} <em>{{ info.disks.length }}</em></h3><div v-for="d in info.disks" :key="d.id" class="machine-item"><div><b>{{ d.mount_point||d.name }}</b><small>{{ d.name||d.file_system||$t('diskUsage') }}</small></div><span>{{ formatBytes(d.total) }}</span></div></section>
<section class="machine-section"><h3><Icon icon="mdi:lan"/>{{ $t('networkAdapters') }} <em>{{ info.network.interfaces.length }}</em></h3><div v-for="n in info.network.interfaces" :key="n.id" class="machine-item"><div><b>{{ n.name }}</b><small>{{ $t('networkTraffic') }}</small></div><Icon icon="mdi:check-circle-outline" class="available"/></div></section>
<section class="machine-section"><h3><Icon icon="mdi:expansion-card"/>GPU <em>{{ visibleGpus.length }}</em></h3><template v-if="visibleGpus.length"><div v-for="g in visibleGpus" :key="g.id" class="machine-item"><div><b>{{ g.name }}</b><small>{{ g.memory_total?formatBytes(g.memory_total):g.availability.reason||$t('unavailable') }}</small></div><span>{{ g.utilization_percent===null?'—':g.utilization_percent.toFixed(0)+'%' }}</span></div></template><small v-else>{{ info.gpu_availability.reason||$t('gpuTelemetryUnavailable') }}</small></section></aside>
</div>
</div><div v-else class="panel empty">{{ $t('loading') }}</div>
</section>
</template>
<script setup lang="ts">
import {computed,onMounted,onUnmounted,ref,watch} from 'vue'
import {Icon} from '@iconify/vue'
import {useI18n} from 'vue-i18n'
import {useSystemStore} from '@/stores/system'
import {formatBytes,formatRate} from '@/utils/format'
import {visibleGpuAdapters} from '@/models/system'
const {t}=useI18n(),store=useSystemStore(),info=computed(()=>store.systemInfo),history=computed(()=>store.liveHistory.slice(-600)),selectedId=ref('cpu'),clock=ref(Date.now()),visibleGpus=computed(()=>visibleGpuAdapters(info.value?.gpus??[]))
let timer:number|null=null
const sampleAge=computed(()=>store.lastUpdated?Math.max(0,Math.floor((clock.value-store.lastUpdated)/1000))+'s':'—')
const windowLabel=computed(()=>{let h=history.value;return h.length>1?Math.max(0,Math.round((h[h.length-1]!.sampled_at-h[0]!.sampled_at)/1000))+'s':'0s'})
const color={cpu:'#20a8de',memory:'#8a63ed',disk:'#dc9220',network:'#18a367',gpu:'#e54c82'}
type Device={id:string;type:string;name:string;caption:string;icon:string;color:string;secondaryColor:string;value:string;unit:string;values:(number|null)[];max:number;chartLabel:string;primaryLabel:string;secondaryLabel?:string;unavailable?:string;stats:{label:string;value:string}[]}
function net(id:string){let rx:(number|null)[]=[],tx:(number|null)[]=[],h=history.value;for(let i=0;i<h.length;i++){if(!i){rx.push(null);tx.push(null);continue}let a=h[i-1]!,b=h[i]!,x=a.network.interfaces.find(n=>n.id===id),y=b.network.interfaces.find(n=>n.id===id),dt=b.sampled_at-a.sampled_at;if(!x||!y||dt<=0){rx.push(null);tx.push(null)}else{rx.push(Math.max(0,y.bytes_recv-x.bytes_recv)*1000/dt);tx.push(Math.max(0,y.bytes_sent-x.bytes_sent)*1000/dt)}}return{rx,tx}}
const devices=computed<Device[]>(()=>{let s=info.value;if(!s)return[];let h=history.value;let cpu:Device={id:'cpu',type:'cpu',name:t('processor'),caption:s.cpu_model,icon:'mdi:cpu-64-bit',color:color.cpu,secondaryColor:'#83cce9',value:s.cpu_usage.toFixed(0),unit:'%',values:h.map(x=>x.cpu_usage),max:100,chartLabel:t('utilization'),primaryLabel:t('utilization'),stats:[{label:t('coresAndThreads'),value:String(s.cpu_count)},{label:t('processor'),value:s.cpu_frequency_mhz?(s.cpu_frequency_mhz/1000).toFixed(2)+' GHz':t('unavailable')}]};let mem:Device={id:'memory',type:'memory',name:t('memory'),caption:formatBytes(s.memory_used)+' / '+formatBytes(s.memory_total),icon:'mdi:memory',color:color.memory,secondaryColor:'#b8a4ef',value:s.memory_usage.toFixed(0),unit:'%',values:h.map(x=>x.memory_usage),max:100,chartLabel:t('utilization'),primaryLabel:t('utilization'),stats:[{label:t('usedCapacity'),value:formatBytes(s.memory_used)},{label:t('totalCapacity'),value:formatBytes(s.memory_total)}]};let disks=s.disks.map(d=>({id:d.id,type:'disk',name:d.mount_point||d.name,caption:d.name||d.file_system||t('diskUsage'),icon:'mdi:harddisk',color:color.disk,secondaryColor:'#efc478',value:d.usage.toFixed(0),unit:'%',values:h.map(x=>x.disks.find(y=>y.id===d.id)?.usage??null),max:100,chartLabel:t('usedCapacity'),primaryLabel:t('usedCapacity'),unavailable:d.availability.reason||t('noTelemetry'),stats:[{label:t('usedCapacity'),value:formatBytes(d.used)},{label:t('totalCapacity'),value:formatBytes(d.total)},{label:t('fileSystem'),value:d.file_system||'—'}]} as Device));let nets=s.network.interfaces.map(n=>{let r=store.networkRates[n.id]||{recv:0,sent:0},rates=net(n.id);return{id:n.id,type:'network',name:n.name,caption:t('received')+' '+formatRate(r.recv)+' · '+t('sent')+' '+formatRate(r.sent),icon:'mdi:lan',color:color.network,secondaryColor:'#77cfa4',value:formatRate(r.recv),unit:'',values:rates.rx,max:Math.max(1024,...rates.rx.filter((x):x is number=>x!==null)),chartLabel:t('networkTraffic'),primaryLabel:t('received'),secondaryLabel:t('sent'),unavailable:n.availability.reason,stats:[{label:t('received'),value:formatRate(r.recv)},{label:t('sent'),value:formatRate(r.sent)},{label:t('networkAdapters'),value:n.name}]} as Device});let gpus=visibleGpus.value.map(g=>({id:'gpu:'+g.id,type:'gpu',name:g.name,caption:g.memory_total?t('gpuMemory')+' '+formatBytes(g.memory_used||0)+' / '+formatBytes(g.memory_total):g.availability.reason||'GPU',icon:'mdi:expansion-card',color:color.gpu,secondaryColor:'#efa3bd',value:g.utilization_percent===null?'—':g.utilization_percent.toFixed(0),unit:'%',values:h.map(x=>x.gpus.find(y=>y.id===g.id)?.utilization_percent??null),max:100,chartLabel:t('utilization'),primaryLabel:t('utilization'),unavailable:g.availability.reason||s.gpu_availability.reason||t('noTelemetry'),stats:[{label:t('utilization'),value:g.utilization_percent===null?t('unavailable'):g.utilization_percent.toFixed(1)+'%'},{label:t('gpuMemory'),value:g.memory_total?formatBytes(g.memory_used||0)+' / '+formatBytes(g.memory_total):t('unavailable')},{label:t('temperature'),value:g.temperature_celsius===null?t('unavailable'):g.temperature_celsius.toFixed(0)+' °C'}]} as Device));return[cpu,mem,...disks,...nets,...gpus]})
const selected=computed(()=>devices.value.find(d=>d.id===selectedId.value)||devices.value[0])
function values(d:Device,second=false){return d.type==='network'?net(d.id)[second?'tx':'rx']:d.values}
function line(v:(number|null)[],max:number,width=600,bottom=150){let dx=width/Math.max(1,v.length-1),out='',open=false;v.forEach((n,i)=>{if(n===null||!Number.isFinite(n)){open=false;return}out+=(open?' L':' M')+' '+(i*dx).toFixed(1)+' '+(bottom-Math.min(max,Math.max(0,n))/max*(bottom-10)).toFixed(1);open=true});return out.trim()}
function spark(v:(number|null)[],max:number){let dx=100/Math.max(1,v.length-1);return v.map((n,i)=>n===null?'':(i*dx).toFixed(1)+','+(25-Math.min(max,Math.max(0,n))/max*22).toFixed(1)).filter(Boolean).join(' ')}
const chartMax=computed(()=>{let d=selected.value;if(!d)return 100;if(d.type!=='network')return 100;return Math.max(1024,...values(d).filter((x):x is number=>x!==null),...values(d,true).filter((x):x is number=>x!==null))})
const primary=computed(()=>selected.value?line(values(selected.value),chartMax.value):'')
const secondary=computed(()=>selected.value?.secondaryLabel?line(values(selected.value,true),chartMax.value):'')
const area=computed(()=>{let d=selected.value,v=d?values(d):[];if(!d||d.type==='network'||v.length<2||!primary.value)return '';let valid=v.map((n,i)=>n===null?null:i).filter((n):n is number=>n!==null);if(valid.length<2)return '';let dx=600/Math.max(1,v.length-1),a=valid[0]!,b=valid[valid.length-1]!;return primary.value+' L '+(b*dx).toFixed(1)+' 155 L '+(a*dx).toFixed(1)+' 155 Z'})
const hoverIndex=ref<number|null>(null)
function chartY(n:number,max:number,bottom=150){return bottom-Math.min(max,Math.max(0,n))/max*(bottom-10)}
function valid(n:number|null|undefined):n is number{return n!==null&&n!==undefined&&Number.isFinite(n)}
function sampleText(d:Device,n:number){return d.type==='network'?formatRate(n):d.unit==='%'?n.toFixed(1)+'%':n.toFixed(1)+(d.unit?' '+d.unit:'')}
const hover=computed(()=>{
  const i=hoverIndex.value,d=selected.value
  if(i===null||!d||!history.value.length)return null
  const idx=Math.max(0,Math.min(history.value.length-1,i)),max=chartMax.value
  const primaryValues=values(d),secondaryValues=d.secondaryLabel?values(d,true):[]
  const x=(idx/Math.max(1,history.value.length-1))*600,left=(x/6).toFixed(2)+'%'
  const dots:{label:string;color:string;value:string;left:string;top:string}[]=[]
  const primaryValue=primaryValues[idx],secondaryValue=secondaryValues[idx]
  if(valid(primaryValue))dots.push({label:d.primaryLabel,color:d.color,value:sampleText(d,primaryValue),left,top:(chartY(primaryValue,max)/160*100).toFixed(2)+'%'})
  if(d.secondaryLabel&&valid(secondaryValue))dots.push({label:d.secondaryLabel,color:d.secondaryColor,value:sampleText(d,secondaryValue),left,top:(chartY(secondaryValue,max)/160*100).toFixed(2)+'%'})
  if(!dots.length)return null
  const sampledAt=history.value[idx]?.sampled_at??clock.value
  const age=Math.max(0,Math.round((clock.value-sampledAt)/1000)),flip=x>300
  return{x,dots,ageLabel:age===0?t('latestSample'):t('secondsAgo',{n:age}),tipStyle:flip?{right:`calc(${100-x/6}% + 12px)`}:{left:`calc(${x/6}% + 12px)`}}
})
function onChartMove(e:MouseEvent){
  const el=e.currentTarget as HTMLElement|null
  if(!el)return
  const rect=el.getBoundingClientRect(),n=history.value.length,d=selected.value
  if(!rect.width||!n||!d)return
  // The SVG maps its 600-unit viewBox linearly onto the element's own width;
  // devicePixelRatio never enters this conversion.
  const x=(e.clientX-rect.left)/rect.width*600,target=Math.round(x/600*(n-1))
  const primary=values(d),secondary=d.secondaryLabel?values(d,true):[]
  const known=(i:number)=>valid(primary[i])||(d.secondaryLabel&&valid(secondary[i]))
  if(known(target)){hoverIndex.value=target;return}
  // Snap to the nearest sample that actually has data; skip unknown points.
  for(let step=1;step<n;step++){
    const before=target-step,after=target+step
    if(before>=0&&known(before)){hoverIndex.value=before;return}
    if(after<n&&known(after)){hoverIndex.value=after;return}
  }
  hoverIndex.value=null
}
function onChartLeave(){hoverIndex.value=null}
watch(selectedId,()=>{hoverIndex.value=null})
onMounted(()=>{store.startPolling();timer=window.setInterval(()=>clock.value=Date.now(),1000)})
onUnmounted(()=>{if(timer!==null)window.clearInterval(timer)})
</script>
<style scoped>
.performance-page { min-width: 0; }
.page-heading { display: flex; align-items: end; justify-content: space-between; gap: 12px; padding-bottom: 16px; }
.live-label { display: flex; align-items: center; gap: 8px; color: var(--color-primary); font-size: 12px; font-weight: 700; letter-spacing: 0.12em; }
.live-label i, .live-indicator { width: 8px; height: 8px; border-radius: 50%; background: #18a367; box-shadow: 0 0 0 3px color-mix(in srgb, #18a367 15%, transparent); }
.page-heading h1 { margin-top: 5px; font-size: 24px; font-weight: 600; }
.page-heading p, .device-count { margin-top: 4px; color: var(--color-muted-foreground); font-size: 13px; }
.performance-grid { display: grid; grid-template-columns: minmax(0, 1fr); gap: 12px; align-items: start; }
.main-column { display: flex; min-width: 0; flex-direction: column; gap: 12px; }
.panel { min-width: 0; overflow: hidden; border: 1px solid var(--color-border); border-radius: 10px; background: var(--color-card); }
.panel-heading { display: flex; min-height: 68px; align-items: center; justify-content: space-between; gap: 12px; padding: 12px 14px; border-bottom: 1px solid var(--color-border); }
.panel-heading h2 { font-size: 16px; font-weight: 600; }
.panel-heading p { margin-top: 4px; color: var(--color-muted-foreground); font-size: 12px; }
.device-list { max-height: min(640px, calc(100vh - 245px)); overflow: auto; padding: 6px; }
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
.chart { position: relative; height: clamp(180px, 25vh, 260px); margin-top: 9px; border: 1px solid var(--color-border); border-radius: 6px; background: color-mix(in srgb, var(--color-muted) 20%, var(--color-card)); }
.chart svg { width: 100%; height: 100%; }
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
.stats { display: grid; grid-template-columns: repeat(auto-fit, minmax(100px, 1fr)); gap: 10px; margin-top: 14px; padding-top: 12px; border-top: 1px solid var(--color-border); }
.stats span { display: block; color: var(--color-muted-foreground); font-size: 12px; }
.stats b { display: block; margin-top: 4px; overflow-wrap: anywhere; font-size: 14px; font-weight: 500; }
.machine { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); }
.machine > .panel-heading { grid-column: 1 / -1; }
.machine-icon { color: var(--color-muted-foreground); }
.machine-section { padding: 12px 14px; border-bottom: 1px solid var(--color-border); }
.machine-section:last-child { border: 0; }
.machine-section h3 { display: flex; align-items: center; gap: 6px; margin-bottom: 6px; font-size: 13px; font-weight: 600; }
.machine-section h3 svg { color: var(--color-primary); font-size: 16px; }
.machine-section > p { font-size: 13px; overflow-wrap: anywhere; }
.machine-section > small { display: block; margin-top: 4px; color: var(--color-muted-foreground); font-size: 12px; overflow-wrap: anywhere; }
.machine-section em { margin-left: auto; border-radius: 10px; padding: 1px 6px; background: var(--color-muted); font-size: 12px; font-style: normal; }
.machine-item { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding-top: 7px; }
.machine-item > div { min-width: 0; }
.machine-item b, .machine-item small { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.machine-item b { font-size: 12px; font-weight: 500; }
.machine-item small { margin-top: 3px; color: var(--color-muted-foreground); font-size: 12px; }
.machine-item > span { flex: none; font-size: 12px; }
.available { color: #18a367; }
.empty { display: grid; min-height: 110px; place-items: center; padding: 20px; color: var(--color-muted-foreground); font-size: 13px; text-align: center; }
@media (min-width: 1180px) {
  .performance-grid { grid-template-columns: minmax(240px, 280px) minmax(0, 1fr); }
}
@media (max-width: 1179px) {
  .device-list { max-height: 320px; }
}
@media (max-width: 760px) {
  .machine { grid-template-columns: minmax(0, 1fr); }
  .machine > .panel-heading { grid-column: auto; }
  .device-list { max-height: 320px; }
  .detail { min-height: 0; }
}
@media (prefers-reduced-motion: reduce) {
  .device-row { transition: none; }
}
</style>
