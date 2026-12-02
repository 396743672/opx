export interface ProcessSample {
  pid: number
  cpu_usage: number
  mem_bytes: number
}


export interface SystemProcessInfo {
  pid: number
  name: string
  parent_pid: number | null
  cpu_usage: number
  mem_bytes: number
  status: string
  executable: string | null
  start_time: number | null
  availability: import('@/models/system').Availability
}
