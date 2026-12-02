use serde::{Deserialize, Serialize};

/// 关闭窗口时的默认行为
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum CloseWindowAction {
    /// 收起到系统托盘，进程存活
    CloseToTray,
    /// 退出程序（级联停止子服务后结束）
    Exit,
}

impl Default for CloseWindowAction {
    fn default() -> Self {
        Self::CloseToTray
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub theme: String,
    pub language: String,
    pub sidebar_collapsed: bool,
    pub software_root: String,
    pub config_root: String,
    pub mirror_url: String,
    pub auto_check_update: bool,
    pub close_window_action: CloseWindowAction,
    /// 关闭窗口时是否每次弹窗询问
    pub ask_on_close: bool,
    pub jre_default_id: Option<String>,
    /// GitHub 下载加速代理前缀。可填多个（换行/逗号/分号分隔）——
    /// 下载时按顺序尝试，某个前缀重试仍失败则轮换到下一个。空=回退内置默认（ghfast.top）
    pub github_proxy_url: String,
    /// 全局下载代理（如 http://127.0.0.1:7890），空=直连
    pub proxy_url: String,
    /// 使用 Let's Encrypt 测试环境（staging）
    #[serde(default)]
    pub acme_use_staging: bool,
    /// 告警阈值（百分比）。默认 90。
    #[serde(default = "default_ninety")]
    pub alert_system_cpu: u32,
    #[serde(default = "default_ninety")]
    pub alert_system_mem: u32,
    #[serde(default = "default_ninety")]
    pub alert_process_cpu: u32,
    #[serde(default = "default_ninety")]
    pub alert_process_mem: u32,
    /// 前台实时监控采样间隔（毫秒），允许值：250/500/1000/2000/5000。
    #[serde(default = "default_monitor_collect_interval_ms")]
    pub monitor_collect_interval_ms: u32,
    /// 实时曲线动画模式：smooth/balanced/power_saver/off。
    #[serde(default = "default_monitor_animation_mode")]
    pub monitor_animation_mode: String,
    /// 实时曲线帧率上限：15/30/60/display。
    #[serde(default = "default_monitor_chart_fps")]
    pub monitor_chart_fps: String,
    /// 实时图表可视窗口长度（秒）：60/300/900/3600。
    #[serde(default = "default_monitor_history_window_secs")]
    pub monitor_history_window_secs: u32,
    /// 页面隐藏时采样间隔（毫秒）。
    #[serde(default = "default_monitor_background_interval_ms")]
    pub monitor_background_interval_ms: u32,
    /// 页面隐藏时是否降低采样频率。
    #[serde(default = "default_monitor_reduce_when_hidden")]
    pub monitor_reduce_when_hidden: bool,
    /// 每实例快照滚动保留数量（备份）。默认 5。
    #[serde(default = "default_snapshot_keep")]
    pub snapshot_keep: u32,
    // --- 告警通知（webhook + SMTP）---
    /// 告警 webhook URL，空 = 不发送
    #[serde(default)]
    pub alert_webhook_url: String,
    /// "json" | "dingtalk" | "wecom" | "feishu"
    #[serde(default = "default_webhook_format")]
    pub alert_webhook_format: String,
    /// 钉钉加签 secret（仅 dingtalk 生效，空 = 不加签）
    #[serde(default)]
    pub alert_webhook_secret: String,
    #[serde(default)]
    pub smtp_host: String,
    #[serde(default = "default_smtp_port")]
    pub smtp_port: u16,
    #[serde(default)]
    pub smtp_user: String,
    /// SMTP 授权码（明文存储，UI 提示风险）
    #[serde(default)]
    pub smtp_pass: String,
    /// 收件人，逗号分隔多个
    #[serde(default)]
    pub smtp_to: String,
    /// SMTP 总开关：false 时即使填了配置也不发
    #[serde(default)]
    pub smtp_enabled: bool,
    // --- DDNS 动态域名（与证书的 DNS 配置零耦合）---
    #[serde(default)]
    pub ddns_enabled: bool,
    /// "cloudflare" | "aliyun" | "dnspod" | "huawei"
    #[serde(default = "default_ddns_provider")]
    pub ddns_provider: String,
    #[serde(default)]
    pub ddns_cloudflare_token: String,
    #[serde(default)]
    pub ddns_aliyun_access_key_id: String,
    #[serde(default)]
    pub ddns_aliyun_access_key_secret: String,
    #[serde(default)]
    pub ddns_dnspod_secret_id: String,
    #[serde(default)]
    pub ddns_dnspod_secret_key: String,
    #[serde(default)]
    pub ddns_huawei_access_key: String,
    #[serde(default)]
    pub ddns_huawei_secret_key: String,
    /// 每行一个完整子域名（如 home.example.com）
    #[serde(default)]
    pub ddns_domains: Vec<String>,
    /// 开启后额外同步 AAAA 记录
    #[serde(default)]
    pub ddns_enable_ipv6: bool,
    // --- Web 管理入口（批次 4.2：仅存字段；server 启停/热生效归 4.3/4.5）---
    /// 是否启用浏览器管理入口（默认关闭；开启后桌面壳 spawn axum server）
    #[serde(default)]
    pub web_enabled: bool,
    /// HTTP 服务端口（ADR §7 #2 固定默认 17580，可配置；冲突明确报错）
    #[serde(default = "default_web_port")]
    pub web_port: u16,
    /// 局域网访问开关：false 绑定 127.0.0.1（安全底线），true 绑定 0.0.0.0
    #[serde(default)]
    pub web_lan_access: bool,
    /// 端口是否为自动挑选（headless 降级扫描写入，安装引导设计 §4）。
    /// true = 非用户显式配置，后续启动若该端口再被占可继续向上扫描；
    /// false = 用户显式配置，被占时维持 D6 明确报错、绝不静默漂移。
    #[serde(default)]
    pub web_port_auto: bool,
    /// 首次运行引导状态（安装引导设计 §5）。
    /// None = 老安装/升级（字段缺席反序列化为 None，豁免引导，避免存量安装被强制引导）；
    /// Some(false) = 新装待引导；Some(true) = 已完成。
    #[serde(default)]
    pub first_run_done: Option<bool>,
    /// 端口页「手动添加」的放行端口（不属于任何被管实例，如用户自建服务的 8080）。
    /// 只记录用户意图；实际是否放行以系统防火墙查询结果为准。
    #[serde(default)]
    pub firewall_extra_ports: Vec<ManualPortRule>,
    /// 对外访问地址（本机 IP）：服务配置里 127.0.0.1 这类默认绑定的替代值。
    /// 空 / "auto" = 自动取本机首选非回环地址（见 netutils::default_service_bind）。
    /// 可选 `0.0.0.0`（所有网卡）或 `127.0.0.1`（仅本机）。
    #[serde(default)]
    pub service_bind_address: String,
}

/// 端口页手动添加的放行端口。
///
/// `proto` 用字符串而非枚举：settings.json 是对用户可见的配置文件，
/// 枚举反序列化遇到脏值会让整个设置文件读不出来（进而回落默认值，
/// 丢掉用户的全部配置）。字符串 + 使用侧校验更抗损。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ManualPortRule {
    pub port: u16,
    /// "tcp" | "udp"
    pub proto: String,
    /// 来源限定（可选）：空 = 对任意来源放行；非空 = 每个元素一条「仅该来源」
    /// 的规则（单 IP 或 CIDR）。一个端口的全部来源规则作为一组管理（开关/删除
    /// 都是整组），避免「3 条规则 3 行」把清单撑爆。
    #[serde(default)]
    pub sources: Vec<String>,
}

fn default_ninety() -> u32 {
    90
}


pub fn default_monitor_collect_interval_ms() -> u32 {
    1000
}

fn default_monitor_animation_mode() -> String {
    "balanced".to_string()
}

fn default_monitor_chart_fps() -> String {
    "60".to_string()
}

fn default_monitor_history_window_secs() -> u32 {
    60
}

fn default_monitor_background_interval_ms() -> u32 {
    5000
}

fn default_monitor_reduce_when_hidden() -> bool {
    true
}

fn default_snapshot_keep() -> u32 {
    5
}

fn default_ddns_provider() -> String {
    "cloudflare".to_string()
}

fn default_webhook_format() -> String {
    "json".to_string()
}

fn default_smtp_port() -> u16 {
    465
}

/// Web 入口默认端口（ADR §7 #2：已避开被管软件全部端口）。
/// pub 供壳层 web_server 的端口降级扫描判断「当前是否默认端口」使用。
pub fn default_web_port() -> u16 {
    17580
}

impl AppSettings {
    /// 归一化用户可编辑配置中的监控选项。
    /// 每个字段独立回退，避免单个脏值导致其它设置丢失。
    pub fn normalize_monitor_settings(&mut self) {
        if ![250, 500, 1000, 2000, 5000].contains(&self.monitor_collect_interval_ms) {
            self.monitor_collect_interval_ms = default_monitor_collect_interval_ms();
        }
        if !["smooth", "balanced", "power_saver", "off"]
            .contains(&self.monitor_animation_mode.as_str())
        {
            self.monitor_animation_mode = default_monitor_animation_mode();
        }
        if !["15", "30", "60", "display"].contains(&self.monitor_chart_fps.as_str()) {
            self.monitor_chart_fps = default_monitor_chart_fps();
        }
        if ![60, 300, 900, 3600].contains(&self.monitor_history_window_secs) {
            self.monitor_history_window_secs = default_monitor_history_window_secs();
        }
        if ![1000, 2000, 5000, 10000, 30000].contains(&self.monitor_background_interval_ms) {
            self.monitor_background_interval_ms = default_monitor_background_interval_ms();
        }
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: "auto".to_string(),
            language: "zh-CN".to_string(),
            sidebar_collapsed: false,
            software_root: "apps".to_string(),
            config_root: "config".to_string(),
            mirror_url: "https://mirrors.aliyun.com".to_string(),
            auto_check_update: true,
            close_window_action: CloseWindowAction::default(),
            ask_on_close: true,
            jre_default_id: None,
            github_proxy_url: "https://ghfast.top".to_string(),
            proxy_url: String::new(),
            acme_use_staging: false,
            alert_system_cpu: default_ninety(),
            alert_system_mem: default_ninety(),
            alert_process_cpu: default_ninety(),
            alert_process_mem: default_ninety(),
            monitor_collect_interval_ms: default_monitor_collect_interval_ms(),
            monitor_animation_mode: default_monitor_animation_mode(),
            monitor_chart_fps: default_monitor_chart_fps(),
            monitor_history_window_secs: default_monitor_history_window_secs(),
            monitor_background_interval_ms: default_monitor_background_interval_ms(),
            monitor_reduce_when_hidden: default_monitor_reduce_when_hidden(),
            snapshot_keep: default_snapshot_keep(),
            alert_webhook_url: String::new(),
            alert_webhook_format: default_webhook_format(),
            alert_webhook_secret: String::new(),
            smtp_host: String::new(),
            smtp_port: default_smtp_port(),
            smtp_user: String::new(),
            smtp_pass: String::new(),
            smtp_to: String::new(),
            smtp_enabled: false,
            ddns_enabled: false,
            ddns_provider: default_ddns_provider(),
            ddns_cloudflare_token: String::new(),
            ddns_aliyun_access_key_id: String::new(),
            ddns_aliyun_access_key_secret: String::new(),
            ddns_dnspod_secret_id: String::new(),
            ddns_dnspod_secret_key: String::new(),
            ddns_huawei_access_key: String::new(),
            ddns_huawei_secret_key: String::new(),
            ddns_domains: Vec::new(),
            ddns_enable_ipv6: false,
            web_enabled: false,
            web_port: default_web_port(),
            web_lan_access: false,
            web_port_auto: false,
            first_run_done: None,
            firewall_extra_ports: Vec::new(),
            service_bind_address: String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_deserialize_legacy_json_without_acme_fields() {
        // 真实旧 settings.json 的形状（不含新增三字段）
        let json = r#"{
            "theme":"auto","language":"zh-CN","sidebar_collapsed":false,
            "software_root":"apps","config_root":"config","mirror_url":"https://mirrors.aliyun.com",
            "auto_check_update":true,"close_window_action":"CloseToTray","ask_on_close":true,
            "jre_default_id":null,"github_proxy_url":"","proxy_url":""
        }"#;
        let s: AppSettings = serde_json::from_str(json).expect("legacy settings must load");
        assert!(!s.acme_use_staging);
    }

    #[test]
    fn alert_thresholds_default_to_90_on_legacy_json() {
        let json = r#"{
            "theme":"auto","language":"zh-CN","sidebar_collapsed":false,
            "software_root":"apps","config_root":"config","mirror_url":"https://mirrors.aliyun.com",
            "auto_check_update":true,"close_window_action":"CloseToTray","ask_on_close":true,
            "jre_default_id":null,"github_proxy_url":"","proxy_url":""
        }"#;
        let s: AppSettings = serde_json::from_str(json).expect("legacy settings must load");
        assert_eq!(s.alert_system_cpu, 90);
        assert_eq!(s.alert_system_mem, 90);
        assert_eq!(s.alert_process_cpu, 90);
        assert_eq!(s.alert_process_mem, 90);
    }

    #[test]
    fn snapshot_keep_defaults_to_5_on_legacy_json() {
        let json = r#"{
            "theme":"auto","language":"zh-CN","sidebar_collapsed":false,
            "software_root":"apps","config_root":"config","mirror_url":"",
            "auto_check_update":true,"close_window_action":"CloseToTray","ask_on_close":true,
            "jre_default_id":null,"github_proxy_url":"","proxy_url":""
        }"#;
        let s: AppSettings = serde_json::from_str(json).expect("legacy settings must load");
        assert_eq!(s.snapshot_keep, 5, "旧 settings.json 缺字段时回落默认 5");
    }

    #[test]
    fn notify_fields_default_on_legacy_json() {
        let json = r#"{
            "theme":"auto","language":"zh-CN","sidebar_collapsed":false,
            "software_root":"apps","config_root":"config","mirror_url":"",
            "auto_check_update":true,"close_window_action":"CloseToTray","ask_on_close":true,
            "jre_default_id":null,"github_proxy_url":"","proxy_url":""
        }"#;
        let s: AppSettings = serde_json::from_str(json).expect("legacy settings must load");
        assert_eq!(s.alert_webhook_url, "");
        assert_eq!(s.alert_webhook_format, "json");
        assert_eq!(s.alert_webhook_secret, "");
        assert_eq!(s.smtp_host, "");
        assert_eq!(s.smtp_port, 465);
        assert_eq!(s.smtp_user, "");
        assert_eq!(s.smtp_pass, "");
        assert_eq!(s.smtp_to, "");
        assert!(!s.smtp_enabled);
    }

    #[test]
    fn ddns_fields_default_on_legacy_json() {
        let json = r#"{
            "theme":"auto","language":"zh-CN","sidebar_collapsed":false,
            "software_root":"apps","config_root":"config","mirror_url":"",
            "auto_check_update":true,"close_window_action":"CloseToTray","ask_on_close":true,
            "jre_default_id":null,"github_proxy_url":"","proxy_url":""
        }"#;
        let s: AppSettings = serde_json::from_str(json).expect("legacy settings must load");
        assert!(!s.ddns_enabled);
        assert_eq!(s.ddns_provider, "cloudflare");
        assert!(s.ddns_cloudflare_token.is_empty());
        assert!(s.ddns_aliyun_access_key_id.is_empty());
        assert!(s.ddns_aliyun_access_key_secret.is_empty());
        assert!(s.ddns_dnspod_secret_id.is_empty());
        assert!(s.ddns_dnspod_secret_key.is_empty());
        assert!(s.ddns_huawei_access_key.is_empty());
        assert!(s.ddns_huawei_secret_key.is_empty());
        assert!(s.ddns_domains.is_empty());
        assert!(!s.ddns_enable_ipv6);
    }

    #[test]
    fn web_fields_default_on_legacy_json() {
        // 批次 4.2：旧 settings.json 不含 web_* 三字段 → 全部回落安全默认
        let json = r#"{
            "theme":"auto","language":"zh-CN","sidebar_collapsed":false,
            "software_root":"apps","config_root":"config","mirror_url":"",
            "auto_check_update":true,"close_window_action":"CloseToTray","ask_on_close":true,
            "jre_default_id":null,"github_proxy_url":"","proxy_url":""
        }"#;
        let s: AppSettings = serde_json::from_str(json).expect("legacy settings must load");
        assert!(!s.web_enabled, "web 入口默认关闭");
        assert_eq!(s.web_port, 17580, "端口默认 17580（ADR §7 #2）");
        assert!(!s.web_lan_access, "默认仅绑 127.0.0.1");
    }

    #[test]
    fn web_fields_roundtrip_through_json() {
        let mut s = AppSettings::default();
        s.web_enabled = true;
        s.web_port = 18000;
        s.web_lan_access = true;
        let json = serde_json::to_string(&s).expect("serialize settings");
        let back: AppSettings = serde_json::from_str(&json).expect("deserialize settings");
        assert!(back.web_enabled);
        assert_eq!(back.web_port, 18000);
        assert!(back.web_lan_access);
    }

    #[test]
    fn monitor_settings_default_for_legacy_json() {
        let json = r#"{
            "theme":"auto","language":"zh-CN","sidebar_collapsed":false,
            "software_root":"apps","config_root":"config","mirror_url":"",
            "auto_check_update":true,"close_window_action":"CloseToTray","ask_on_close":true,
            "jre_default_id":null,"github_proxy_url":"","proxy_url":""
        }"#;
        let settings: AppSettings = serde_json::from_str(json).expect("legacy settings must load");
        assert_eq!(settings.monitor_collect_interval_ms, 1000);
        assert_eq!(settings.monitor_animation_mode, "balanced");
        assert_eq!(settings.monitor_chart_fps, "60");
        assert_eq!(settings.monitor_history_window_secs, 60);
        assert_eq!(settings.monitor_background_interval_ms, 5000);
        assert!(settings.monitor_reduce_when_hidden);
    }

    #[test]
    fn invalid_monitor_settings_fall_back_individually() {
        let mut settings = AppSettings::default();
        settings.theme = "warm".into();
        settings.monitor_collect_interval_ms = 750;
        settings.monitor_animation_mode = "fastest".into();
        settings.monitor_chart_fps = "120".into();
        settings.monitor_history_window_secs = 120;
        settings.monitor_background_interval_ms = 900;
        settings.monitor_reduce_when_hidden = false;

        settings.normalize_monitor_settings();

        assert_eq!(settings.monitor_collect_interval_ms, 1000);
        assert_eq!(settings.monitor_animation_mode, "balanced");
        assert_eq!(settings.monitor_chart_fps, "60");
        assert_eq!(settings.monitor_history_window_secs, 60);
        assert_eq!(settings.monitor_background_interval_ms, 5000);
        assert!(!settings.monitor_reduce_when_hidden);
        assert_eq!(settings.theme, "warm");
    }

    #[test]
    fn valid_monitor_settings_are_preserved() {
        let mut settings = AppSettings::default();
        settings.monitor_collect_interval_ms = 250;
        settings.monitor_animation_mode = "smooth".into();
        settings.monitor_chart_fps = "display".into();
        settings.monitor_history_window_secs = 3600;
        settings.monitor_background_interval_ms = 30000;

        settings.normalize_monitor_settings();

        assert_eq!(settings.monitor_collect_interval_ms, 250);
        assert_eq!(settings.monitor_animation_mode, "smooth");
        assert_eq!(settings.monitor_chart_fps, "display");
        assert_eq!(settings.monitor_history_window_secs, 3600);
        assert_eq!(settings.monitor_background_interval_ms, 30000);
    }

}
