export enum CloseWindowAction {
  CloseToTray = 'CloseToTray',
  Exit = 'Exit',
}

export type ThemeMode = 'auto' | 'light' | 'dark' | 'warm'
export type Language = 'zh-CN' | 'en-US'

export type MonitorAnimationMode = 'smooth' | 'balanced' | 'power_saver' | 'off'
export type MonitorChartFps = '15' | '30' | '60' | 'display'

export interface AppSettings {
  theme: string
  language: Language
  sidebar_collapsed: boolean
  software_root: string
  config_root: string
  mirror_url: string
  auto_check_update: boolean
  close_window_action: CloseWindowAction
  ask_on_close: boolean
  jre_default_id: string | null
  github_proxy_url: string
  proxy_url: string
  acme_use_staging: boolean
  alert_system_cpu: number
  alert_system_mem: number
  alert_process_cpu: number
  alert_process_mem: number
  /** 前台实时监控采样间隔（毫秒） */
  monitor_collect_interval_ms: number
  monitor_animation_mode: MonitorAnimationMode
  monitor_chart_fps: MonitorChartFps
  monitor_history_window_secs: number
  monitor_background_interval_ms: number
  monitor_reduce_when_hidden: boolean
  /** 每实例快照滚动保留数量（备份），默认 5 */
  snapshot_keep: number
  alert_webhook_url: string
  alert_webhook_format: string
  alert_webhook_secret: string
  smtp_host: string
  smtp_port: number
  smtp_user: string
  smtp_pass: string
  smtp_to: string
  smtp_enabled: boolean
  // --- DDNS 动态域名（与证书的 DNS 配置零耦合）---
  ddns_enabled: boolean
  /** 'cloudflare' | 'aliyun' | 'dnspod' | 'huawei' */
  ddns_provider: string
  ddns_cloudflare_token: string
  ddns_aliyun_access_key_id: string
  ddns_aliyun_access_key_secret: string
  ddns_dnspod_secret_id: string
  ddns_dnspod_secret_key: string
  ddns_huawei_access_key: string
  ddns_huawei_secret_key: string
  /** 每行一个完整子域名（如 home.example.com） */
  ddns_domains: string[]
  /** 开启后额外同步 AAAA 记录 */
  ddns_enable_ipv6: boolean
  // --- Web 管理入口（批次 4.2：仅存字段；server 启停/热生效归 4.3/4.5）---
  /** 是否启用浏览器管理入口，默认关闭 */
  web_enabled: boolean
  /** HTTP 服务端口，默认 17580 */
  web_port: number
  /** 局域网访问开关：false 仅绑 127.0.0.1，true 绑 0.0.0.0 */
  web_lan_access: boolean
  /** 端口是否为后端自动挑选（headless 降级写入）；用户显式改端口时应置 false */
  web_port_auto: boolean
  /**
   * 首次运行引导状态（安装引导设计 §5）：null=存量安装豁免引导；
   * false=新装待引导（前端强制进入 /setup）；true=已完成
   */
  first_run_done: boolean | null
  /** 端口页「手动添加」的放行端口（不属于任何被管实例）；实际放行状态以系统防火墙为准 */
  firewall_extra_ports: { port: number; proto: string }[]
  /**
   * 对外访问地址（本机 IP）：服务配置里 127.0.0.1 这类默认绑定的替代值。
   * 空 / "auto" = 自动取本机首选非回环地址；可填 0.0.0.0（所有网卡）或具体网卡 IP。
   */
  service_bind_address: string
}
