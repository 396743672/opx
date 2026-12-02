export interface Availability {
  state: 'available' | 'unavailable' | 'stale' | string
  reason?: string | null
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
