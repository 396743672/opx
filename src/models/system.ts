export interface Availability {
  state: 'available' | 'unavailable' | 'stale' | string
  reason?: string | null
}

/** 折线图所需的最小时间序列点：整机快照与单进程采样共用同一形状 */
export interface ChartPoint {
  sampled_at: number
  cpu_usage: number
  memory_usage: number
}

export interface CpuSpec {
  temperature_celsius?: number | null
  base_frequency_mhz?: number | null
  socket?: string | null
  physical_cores?: number | null
  virtualization?: boolean | null
  l1_cache_kb?: number | null
  l2_cache_kb?: number | null
  l3_cache_kb?: number | null
  processes?: number | null
  threads?: number | null
  handles?: number | null
  power_watts?: number | null
}

export interface MemorySpec {
  available?: number | null
  committed_used?: number | null
  committed_total?: number | null
  speed_mts?: number | null
  slots_used?: number | null
  slots_total?: number | null
  form_factor?: string | null
  memory_type?: string | null
  hardware_reserved?: number | null
  cached?: number | null
  paged_pool?: number | null
  non_paged_pool?: number | null
}

/** 硬件规格：按平台可能大面积缺省，缺省即“不可用”，不要当 0 处理。 */
export interface SystemSpecs {
  cpu?: CpuSpec
  memory?: MemorySpec
}

export interface SystemInfo {
  /** Unix epoch milliseconds for the actual OS sample. */
  sampled_at: number
  cpu_usage: number
  memory_used: number
  memory_total: number
  memory_usage: number
  cpu_model: string
  cpu_count: number
  cpu_frequency_mhz: number | null
  disks: DiskInfo[]
  network: NetworkInfo
  gpus: GpuInfo[]
  gpu_availability: Availability
  availability: Availability
  os_name: string
  os_version: string
  hostname: string
  boot_time: number
  specs?: SystemSpecs
}

export interface DiskInfo {
  id: string
  name: string
  mount_point: string
  file_system: string
  total: number
  used: number
  usage: number
  availability: Availability
  read_bytes_per_sec: number | null
  write_bytes_per_sec: number | null
  io_availability: Availability
}

export interface NetworkInfo {
  bytes_sent: number
  bytes_recv: number
  interfaces: NetworkInterfaceInfo[]
  availability: Availability
}

export interface NetworkInterfaceInfo {
  id: string
  name: string
  bytes_sent: number
  bytes_recv: number
  link_speed_bps?: number | null
  ipv4?: string[]
  ipv6?: string[]
  mac_address?: string | null
  connection_type?: string | null
  availability: Availability
}

export interface GpuInfo {
  id: string
  name: string
  utilization_percent: number | null
  memory_used: number | null
  memory_total: number | null
  temperature_celsius: number | null
  power_watts: number | null
  driver_version: string | null
  dedicated_memory_used?: number | null
  dedicated_memory_total?: number | null
  shared_memory_used?: number | null
  shared_memory_total?: number | null
  driver_date?: string | null
  directx_version?: string | null
  power_source?: string | null
  engine_count?: number | null
  availability: Availability
}

/** Hide a same-name adapter only when it has no telemetry and another adapter does. */
export function visibleGpuAdapters(gpus: GpuInfo[]): GpuInfo[] {
  const hasTelemetry = (gpu: GpuInfo) =>
    gpu.utilization_percent != null ||
    gpu.memory_used != null ||
    gpu.temperature_celsius != null ||
    gpu.power_watts != null
  const namesWithTelemetry = new Set(
    gpus.filter(hasTelemetry).map((gpu) => gpu.name.trim().toLowerCase()),
  )

  return gpus.filter(
    (gpu) => hasTelemetry(gpu) || !namesWithTelemetry.has(gpu.name.trim().toLowerCase()),
  )
}
