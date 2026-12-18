# OPX — Local Dev Environment Management Desktop Tool

> `README.md` (this file, English) and `README_zh.md` (中文) are the canonical usage documents. When adding or changing a feature, **both must be updated together**.

OPX is a Windows desktop application for managing infrastructure software and services in a local development environment. It provides installation, startup, shutdown, configuration management, and log viewing for middleware such as MySQL, PostgreSQL, MongoDB, Redis, Nginx, MinIO, Kafka, Elasticsearch, InfluxDB, and Nacos; full-lifecycle management for Java Spring Boot and Node.js applications; static website hosting; and service-group (Stack) orchestration.

## Feature Overview

| Module | Capability | Status |
|--------|-----------|:------:|
| **Software Repository** | Browse by category, online/offline install, version selection, mirror switching, batch install, upgrade detection with one-click upgrade / rollback | ✅ |
| **Software Management** | Start / stop / restart, config editing (form / source), health check, startup settings, backup / restore, log viewing (archive continuation / search / export), uninstall | ✅ |
| **Backup Remote Transfer** | Send snapshot zips to local directories, SFTP, FTPS, WebDAV or Baidu Netdisk destinations (manual or automatic), resumable chunked upload with SHA-256 verification, OS credential store (with local encrypted fallback), remote retention, year/month/day + software path layout | ✅ |
| **Application Management (Spring Boot)** | App registration, JVM tuning (recommended params), environment variables (global / group / app three-level), leveled logs (debug/info/warn/error + archive), log-detection startup, local IP pinning | ✅ |
| **Node App Management** | JS/TS service registration (entry file + args + env + auto-start order), Node.js runtime selection, one-click start/stop, log tail | ✅ |
| **Service Group (Stack)** | Orchestration / member management, one-click start/stop of the whole group, startup report, member port / log quick links | ✅ |
| **Website Management** | Site CRUD, nginx config form / source editing, static file upload, enable / disable, ACME certificate automation | ✅ |
| **Certificate Automation (ACME)** | Let's Encrypt DNS-01 issuance, auto-renewal, multi-DNS provider, staging switch | ✅ |
| **Dynamic DNS (DDNS)** | Cloudflare / Aliyun / DNSPod(Tencent) / Huawei, multi-source public IP detection, 5-min scheduler + manual sync | ✅ |
| **DNS Accounts** | Centralized DNS provider credential management, per-site binding, migration from legacy config, reference protection | ✅ |
| **Audit Log** | Visualized operation records with result state, CSV export, 7-day retention | ✅ |
| **System Monitoring & Alerting** | CPU/memory/disk/network usage, persisted history, threshold alerts, webhook/SMTP notification channels | ✅ |
| **Crash Self-Heal (Watchdog)** | Auto-restart on unexpected exit (3-retry cap), no false restart on manual stop | ✅ |
| **System Monitor** | CPU/memory/disk/network usage, real-time trend charts (Chart.js), system info | ✅ |
| **Lock Screen** | OS-credential-store backed UI lock (Argon2id verifier, key never persisted); on/off switch — locks only when set; idle 5-min auto-lock + manual lock; clear to disable | ✅ |
| **Custom Software** | Custom start command, config file path, health-check rule | ✅ |

## System Architecture

The backend is a Cargo workspace with two crates: **`opx`** (the Tauri shell — Tauri command layer, system integration and lifecycle orchestration) and **`opx-core`** (platform-agnostic business logic — all services, data models and utilities, zero Tauri dependency, independently buildable via `cargo check -p opx-core`).

```
┌─────────────────────────────────────────────┐
│            Frontend (Vue 3 + TypeScript)      │
│  Dashboard │ Software │ NodeApps │ Stack     │
│  Websites  │ SpringBoot │ Audit │ Monitor    │
├─────────────────────────────────────────────┤
│              Tauri IPC (invoke)              │
├─────────────────────────────────────────────┤
│         opx  (Tauri shell, src-tauri/)       │
│  ├─ commands/       — Tauri command layer    │
│  ├─ event_sink.rs   — EventSink impl         │
│  └─ services/       — shell-side orchestration
│  │   (stack_manager / watchdog / system_monitor /
│  │    startup_bootstrap / autostart / lock_screen …)
├─────────────────────────────────────────────┤
│      opx-core  (crates/opx-core/, no Tauri)  │
│  ├─ services/       — business logic         │
│  │  ├─ software_manager/  — software lifecycle│
│  │  ├─ springboot_manager/ — SpringBoot mgmt │
│  │  ├─ node_app_manager/   — Node app mgmt   │
│  │  ├─ website_manager/   — website mgmt     │
│  │  ├─ dns_account/       — DNS credential   │
│  │  ├─ acme/              — cert automation  │
│  │  └─ ddns/              — dynamic DNS      │
│  ├─ models/         — data models            │
│  ├─ utils/          — utilities              │
│  └─ event.rs        — EventSink trait        │
├─────────────────────────────────────────────┤
│          Local Storage (JSON files)          │
│  apps.json │ node-apps.json │ installed.json │
│  stacks*.json │ settings │ dns-accounts.json │
└─────────────────────────────────────────────┘
```

## Supported Software

Listed by category (the repository page shows tabs per category):

| Category | Software | Version Mgmt | Config Edit |
|----------|----------|:------------:|:-----------:|
| Database | MySQL, PostgreSQL, MongoDB | ✅ online | ✅ form + source |
| Cache | Redis | ✅ online | ✅ form + source |
| Web Server | Nginx | ✅ built-in | ✅ form + source |
| Object Storage | MinIO, RustFS | ✅ online | ✅ form + source |
| Runtime | JDK, JRE, Node.js | ✅ online | ❌ |
| Registry | Nacos | ✅ online | ✅ form + source |
| Message Queue | Kafka (KRaft mode) | ✅ online | ✅ form + source |
| Search | Elasticsearch | ✅ online | ✅ form + source |
| Time Series | InfluxDB, InfluxDB 3 | ✅ online | ✅ form + source |
| Custom | User-uploaded | ✅ user upload | ✅ custom |

The repository supports batch install, upgrade detection, and one-click upgrade (replace flow: stop old → backup → install new → migrate data → merge records), with one-click rollback after upgrade.

## Tech Stack

- **Frontend**: Vue 3 + TypeScript + Vite + Pinia + Chart.js + Tailwind CSS
- **Backend**: Rust + Tauri v2 + reqwest + tokio + serde + sysinfo
- **Storage**: Local JSON file storage (`installed.json`, `settings.json`, …)
- **Logging**: `tracing` + `tracing-appender` (daily rotation, 7-day retention; operation audit log records all key actions)
- **Proxy**: GitHub acceleration proxy (`ghfast.top`) + global HTTP proxy
- **Themes**: Three themes (light / dark / warm) + custom window title bar

## Quick Start

```bash
# Install dependencies
npm install

# Run in development mode (hot reload)
npm run tauri:dev

# Production build
npm run tauri:build
```

## Feature Details

### Software Management
- Built-in software repository with online version lists, mirror switching, and batch install.
- Upgrade detection and one-click upgrade (replace flow: stop old → backup `.bak` → install new → migrate data → merge records), with one-click rollback afterward.
- Backup / restore: data snapshot backup, historical snapshot restore, one-click reset; upgrade backups are zip archives.
- Start / stop / restart, with first-run initialization (e.g. MySQL `--initialize-insecure`).
- Config editing (form mode + source mode); changes take effect and reload automatically after saving.
- Health check (TCP port probe / HTTP status code / process liveness).
- Log viewer: live refresh, auto-scroll, keyword / regex / level filters, time-range filter, seamless archive continuation (auto-cross file/gzip), merged archive export, download, global cross-software log search.
- Runtime-only software (JDK / JRE / Node.js) offers uninstall only.

### Backup Remote Transfer
- Sends each software instance's local snapshot zip (`<data dir>/backups/<installed_id>/<timestamp>.zip`) to remote destinations. The local backup flow is untouched — transfer only reads what it produces.
- **Destination types**: local / mounted directory, SFTP, FTPS, WebDAV, Baidu Netdisk. SMB and other cloud-drive APIs are reserved in the model but not implemented yet (shown as "coming soon").
- **FTPS**: explicit TLS (default, port 21) and implicit TLS (port 990). Plain FTP is rejected — there is no way to turn TLS off. The same *accept invalid certificates* opt-in applies.
- **Baidu Netdisk**: requires an app from the Baidu Netdisk Open Platform (AppKey / SecretKey). In the wizard enter the app name — files are stored under `/apps/<app name>/` (personal developer apps can only write there). Authorization uses the device-code flow: click *Authorize*, open the verification URL shown, enter the user code (or scan the QR code); access/refresh tokens are then refreshed automatically and stored in the OS credential store together with AppKey/SecretKey. Uploads use Baidu's precreate → 4 MiB block upload → create flow (rapid-upload / 秒传 supported); a failed attempt restarts the file upload from scratch.
- **Configuration**: Settings → **Backup Sync** tab (desktop only). Unlike the other settings tabs, this tab does **not** auto-save — changes take effect after clicking *Save*. Per destination: name, type and address (host / port / username for SFTP, URL for WebDAV), credentials, applicable instances (all, or selected), auto-upload toggle, and remote retention count (default 5).
- **Credentials**: stored in the OS credential store (Windows Credential Manager, Linux Secret Service). When the OS store is unavailable, credentials fall back to AES-256-GCM encrypted local files — the UI shows a warning banner and requires explicit acknowledgement; this protects against config files being copied elsewhere, but not against other processes running as the same user. Secrets never appear in logs or in the frontend.
- **Manual upload**: Software Management → Backup / Restore dialog → snapshot row **Upload to…** → pick destinations → the job is queued and visible in the **Transfer History** tab (active jobs can be cancelled, failed jobs retried, history paginated). Snapshots already uploaded to a destination are marked and skipped on repeat selection.
- **Automatic upload**: when a destination has *Auto upload after backup* enabled, every snapshot produced by the scheduled or manual backup is enqueued for the destinations covering that instance. Duplicate uploads are skipped by the `(snapshot_id, destination)` idempotency key.
- **Remote directory layout** (per destination, *Path organization*):
  - *Default (legacy)*: `<source_key>/<installed_id>/` — unchanged from earlier configs.
  - *By year/month/day + software*: `{yyyy}/{MM}/{dd}/{name_version}/` — e.g. `2026/12/17/PostgreSQL-16.2/`. The date is the snapshot's **creation time** (re-uploads and retries never drift); software name and version come from the installed instance (readable, spaces folded to `-`).
  - *Custom*: any template built from 8 variables — `{source_key}`, `{installed_id}`, `{name}`, `{version}`, `{name_version}`, `{yyyy}`, `{MM}`, `{dd}`. The template only decides the directory; the file name is always `<snapshot_id>.zip`.
- **Reliability**: 8 MiB chunked resumable upload with atomic state writes, SHA-256 verification with a `.sha256` sidecar, bounded retry with backoff, `.part → .zip` atomic rename, and remote rolling retention (old uploads beyond the keep count are cleaned up after a successful upload; local snapshots are never touched).
- **Gray-release switch**: `destinations.json` under `<data dir>/backup_transfer/` carries a top-level `backup_transfer_enabled` flag (default `false`). While it is `false`, automatic uploads are skipped and manual upload returns a "not enabled" error. The flag is read at startup: edit the file while opx is closed, set it to `true`, then start opx again (editing it while running is overwritten by the in-memory config).

### Website Management
- Static and reverse-proxy site management based on nginx.
- Form-based route editing (static directory and proxy modes).
- Source mode directly edits the `.conf` file.
- Enable / disable a site triggers nginx reload.

### Certificate Automation (ACME, DNS-01)
- One-click Let's Encrypt issuance: the site dialog adds a "certificate source" selector (self-signed / Let's Encrypt) using DNS-01 validation; saving the site completes issuance, with a popup showing ACME stage progress (10/35/65/90/100%).
- Auto-renewal: checked hourly; renewed automatically when expiry is within 30 days (result is recorded by actual outcome, not blindly marked success).
- Multi-DNS providers (Cloudflare in v1; trait is extensible); issuance and renewal read credentials from the DNS account bound to the site.
- Staging switch (in Settings → Domain tab) for debugging without hitting production rate limits; results are clearly marked as untrusted.
- Certificates are stored at relative paths (`sites-data/certs/<domain>.{crt,key}`) so they survive nginx reinstall.

### Dynamic DNS (DDNS)
- Four providers: Cloudflare, Aliyun, DNSPod (Tencent Cloud), Huawei Cloud. Provider selection and credentials are fully decoupled from website certificates.
- Multi-source public IP detection: IPv4 / IPv6 family-specific endpoints, tried in sequence, aggregating all failure reasons.
- 5-minute scheduler + a "Sync now" button in Settings; `sync_once` is serialized to avoid duplicate records from concurrent scheduler/manual sync.

### DNS Account Management
- New "DNS Accounts" page: centrally manage each provider's credentials (name / provider / credentials / zone cache / test time), with a "Test connectivity" action that really fetches the zone list.
- Site binding: SSL config becomes a dropdown selecting a DNS account; different sites may use different providers; the site domain can be auto-filled from the account's cached zones.
- Legacy migration: on startup, detects the old global Cloudflare Token, auto-creates a "Default Cloudflare" account and binds ACME-enabled sites (idempotent).
- Reference protection: deleting an account referenced by a site is blocked with the site name shown.

### Application Management (Spring Boot)
- Spring Boot JAR app registration and full-lifecycle management.
- Recommended JVM params (G1 tuning auto-computed from Xmx).
- Three-level environment variable override (global → group → app).
- UTF-8 charset option, global / group env var configuration.
- Log-detection startup (every 5s checks the console log for the "Started " marker instead of a fixed timeout).
- Leveled log viewing: debug/info/warn/error multi-source tabs, with `logs/<date>/<type>.date.seq.log.gz` archive history, keyword / regex / level / error-only filters, live + auto-scroll, time-range filter.
- **Local IP pinning**: a "Local IP" field lets you pin the advertised IP. When left blank, OPX auto-detects the real NIC IP and excludes virtual adapters (VMware / VirtualBox / Hyper-V / Docker / VPN) — fixing the common case where Nacos / Spring Boot wrongly pick a virtual adapter IP (e.g. `192.168.200.1`).

### Node App Management
- Register JS / TS services: entry file + start args + env vars + auto-start order.
- Select an installed Node.js runtime as the engine (or auto-select).
- One-click start/stop, run status, log tail.
- Auto-start checked apps in order on launch.
- Running apps are locked from edit/delete, with busy-state debounce.

### Service Group (Stack)
- Orchestration / member management; one-click start / stop of the whole group.
- Startup report: the last startup shows total group time and each member's start time / result (running / failed with reason), persisted.
- Member cards offer one-click "open port in browser" and a log-view quick link.
- Unified startup orchestration: dependencies are started only after they are ready (`wait_dependency_ready`); software-level dependency topology visualization and a process/port map (netstat-collected listening ports + conflict diagnosis).

### System Monitoring & Alerting
- Metrics history persistence: a 30s resident sampler (whole machine + running software / Spring Boot) writes to disk with a configurable retention (1–90 days, default 7). Trend charts read the persisted series.
- Alert rules: four thresholds (default 90, configurable); trigger / recovery records an audit entry + a global toast. (Fixed: alerts used to only work when the monitor page was open.)
- Alert notification channels: webhook (json / DingTalk sign / WeCom / Feishu formats) + SMTP email; Settings provides a real "Test" send.
- Monitor Center page (`/monitor`): KPI×3 + process resource list + search; shares `useRunningSoftware()` with the dashboard.
- Process resource monitoring: static `System` cache across calls for CPU%; corrected fork-type services (e.g. mysqld child process accumulation); disk sampling uses an independent instance for 30s-average CPU.

### Crash Self-Heal (Watchdog)
- Software / Spring Boot / Node entities auto-restart 2s after an unexpected exit; gives up after 3 consecutive failures (Error + toast + audit).
- Failure counter: +1 on observed unexpected exit, cleared on healthy.
- Manual stop is no longer wrongly restarted; an externally-killed process with auto-restart off is uniformly set to "Error + prompt", with status listening promoted to a global `App.vue` registration so events aren't lost on page switch.

### Custom Title Bar
- Native window decoration disabled, custom title bar.
- Drag, double-click maximize/restore, minimize/maximize/close buttons.
- Style updates automatically with theme switching.

### Nacos Cluster Mode
- A single node can join an external cluster (multi-line `ip:port` in `cluster_nodes`; OPX writes `conf/cluster.conf`; cluster mode strictly requires `storage=mysql`).
- The Nacos console link differs by version (3.x omits `/nacos`); the DB field reflects `storage` live.

### Settings Tabs
- Five tabs: General / Monitor & Alert / Domain & DNS / Security / Backup Sync. The selected tab is recorded in the URL (`?tab=`, preserved on refresh and deep-link; illegal values fall back to General).
- **Start on Boot**: opt-in from Settings — OPX launches automatically at **user login**. User-level on all three platforms (no administrator rights needed): Windows writes `HKCU\...\Run`; macOS writes a LaunchAgent (`~/Library/LaunchAgents/com.opx.app.plist`); Linux writes an XDG autostart entry (`~/.config/autostart/opx.desktop`).

### Lock Screen
- On/off switch: setting a password enables the lock; clearing it disables it — an empty lock never auto-locks.
- Backend stores only an Argon2id verifier in the OS credential store (Windows Credential Manager / macOS Keychain / Linux Secret Service). On macOS/Linux this goes through the `keyring` crate; on Windows it uses `windows-sys` directly with `CRED_PERSIST_LOCAL_MACHINE` (keyring's default `CRED_PERSIST_ENTERPRISE` is unreadable by a fresh process on non-domain machines, so it cannot re-verify after a restart). The derived key is computed at unlock time and **never written to disk**; nothing is stored in the app's plaintext `config_dir`.
- Locks only when a password is set: idle (default 5 min) auto-lock and a manual lock button (header) take effect only with a lock; an empty lock never locks.
- UI-only scope: locking guards the frontend; managed processes keep running. Forgetting the password = clear the entry and re-set, with no data loss.
- Migration note: the verifier lives in the OS store, not in app data, so moving the app to another machine leaves the lock off (re-set there); copied data on a different machine is usable without the password (acceptable for a UI lock).
- Config panels link to official docs.
- The site dialog uses a fixed header with only the form area scrolling.

### Ports & Firewall
- **One page for every externally reachable port**: opx's own web console, managed software, JAR apps, websites and manually added ports are merged into a single list, each showing *Allowed* / *Blocked* with a one-click toggle.
- **opx only maintains port rules — it never starts or stops your firewall.** No `ufw enable`, no `systemctl start firewalld`: whether the firewall runs is your call, opx only guarantees the ports that need to be open actually are. Rules are written to the persistent layer, so they take effect whenever the firewall is later enabled.
- **The backend is picked automatically by what is actually in effect, not by what is installed.** ufw active → ufw; firewalld running → firewalld; only when neither is active does opx fall back to "installed" (ufw first) and finally to raw nftables. This order matters: on Debian it is common to have `ufw` installed but `inactive`, where writing ufw rules does nothing while the UI would claim the port is open. An installed-but-inactive backend is labelled "not running" with a note that rules take effect once you start it.
- **Supported backends: ufw (Debian/Ubuntu), firewalld (RHEL/Fedora/SUSE/openEuler), nftables (the only one shipped on Debian 13+) and Windows Firewall.** opx only takes over nftables when the ruleset is empty or contains no `drop`/`reject` rules — in that case it creates a dedicated `inet opx` table (`policy accept`, accept-only rules) which is purely additive and safe to delete. Once any blocking rule exists it falls back to manual instructions and **never touches raw iptables rules or injects into someone else's chain** — a badly placed rule can "look" allowed while still being dropped, or take SSH down and lock you out. nftables rules are not written to `/etc/nftables.conf`; opx rebuilds them on every start.
- **Allowed on install**: installing software on Linux immediately allows the ports its provider declares, then the start path re-checks against the real config (covers ports you changed). Starting a JAR and saving/enabling a website allow their ports too. Failures are logged only and never fail the install or the start.
- **The page answers "is the firewall actually in effect" up front**: besides the backend type it reports whether rules really filter traffic — `filtering` (only allowed ports are reachable), `not filtering` (installed but stopped, or only opx's bookkeeping table), `system filtering` (blocking rules not created by opx). This matters: on Debian 13 the default ruleset is empty and opx's table is `policy accept`, so every port is already reachable and the switches only record intent. A prominent banner says so instead of letting you think the toggles are broken.
- **Listen addresses come from real sockets**: opx reads `/proc/net/tcp` + `/proc/net/tcp6` (or `netstat` on Windows) rather than guessing from config files, falling back to config/provider defaults only when the service is not running, and labelling the two cases differently ("listening on …" vs "configured as …"). This is the actual cause of "firewall allows it but I still can't connect" — including MySQL, whose `bind-address=127.0.0.1` lives in `my.cnf` and is invisible in the app config.
- **The second gate is one click away**: a `127.0.0.1`-only row offers *Change to 0.0.0.0*, which now **also writes the software's config file** (e.g. MySQL `my.cnf`, with an automatic backup) and asks you to restart it. Software whose listen address is hardcoded (opx cannot change it) only gets an explanatory hint instead of a button that does nothing. MySQL's bind address is now also editable in the config editor.
- **The external access address lives in system settings**: *Settings → External Access → default listen address* lists every NIC address (Docker / VPN / dual-NIC are all visible) so you choose which one to expose; newly installed services use it as their bind default instead of a hardcoded `127.0.0.1`. With *Auto*, the pick is ranked by "is the address reachable → is the adapter real": **wired Ethernet before Wi-Fi, real adapters before virtual ones** (VMware / VirtualBox / Hyper-V / WSL / Docker / VPN tunnels are demoted), IPv4 before IPv6, and `169.254.*` self-assigned addresses yield to a usable one — so multi-NIC machines no longer default to an unreachable VMnet / vEthernet address. MySQL's `bind-address` and Redis's `bind` are also editable in their config editors (free-text plus one-click local address chips and a reachability hint: local only / all interfaces / a specific NIC).
- **Binding to a specific NIC no longer looks like a failed start**: health checks and graceful stops now follow the real listen address (falling back to `127.0.0.1` only for `0.0.0.0`/`::`). Previously MySQL/Redis bound to `192.168.200.128` were reported as "start failed" because the probe went to loopback while the process was already serving.
- **The application-layer gate is handled too**: when MySQL only has `root@localhost`, remote clients get `1130 Host ... is not allowed` — the config dialog explains it and offers *Allow remote root login* (creates/updates `root@'%'` inside the instance using the saved init password; still an explicit click). Redis `protected-mode` only cares about whether the default user has a password, regardless of bind: with no password and an external bind it must be off (written that way at install, and switchable in the config dialog), otherwise every external client gets `DENIED … protected mode`.
- **Source builds are visible**: Redis / nginx / PostgreSQL compile on *nix; the progress popup now shows *Compiling* with an indeterminate bar instead of parking at "Extracting 99%" as if it had hung.
- **Source-restricted port rules**: **every port** in the list (managed software / JAR apps / sites / opx itself / manually added) can be restricted via the row's *source restriction* button — fill in source IPs / networks (CIDR, multiple allowed); only those sources can reach the port (shown as chips), and saving overwrites the port's rule set as a whole. The *Add port* dialog supports the same field. The allow toggle works per group (revoking removes the any-source rule and all per-source rules together). Supported on all four backends: ufw, firewalld (rich rules), nftables (concatenated sets), and Windows (remoteip).
- **opx's own port is allowed by the package**: `postinst` in the deb/rpm opens 17580/tcp automatically (override with `OPX_WEB_PORT`), and the setup wizard shows the real allow state of the chosen port.
- Risky database ports (3306/5432/6379/27017 …) are flagged; manually added ports support TCP/UDP and can be removed together with their rule.
- **On multi-NIC machines, source IPs must match the actual route**: source restrictions match the address the client *arrives from*. If the management machine has both Ethernet `192.168.0.7` and a VMware adapter `192.168.200.1`, reaching `192.168.200.128` goes through the VMware adapter — the source must be `192.168.200.1`; using the Ethernet address is silently dropped regardless of the "allowed" indicator.
- **MySQL config no longer emits a startup warning**: generated `my.cnf` sets `sql_mode` with `STRICT_TRANS_TABLES` plus the three deprecated modes (`NO_ZERO_DATE` / `NO_ZERO_IN_DATE` / `ERROR_FOR_DIVISION_BY_ZERO`). MySQL 8.0+ requires these to be enabled together with (or absent alongside) strict mode; strict alone prints MY-010915 at every start. MySQL 9.x still accepts the combined form. Existing instances can add the three modes to their config and restart to silence it.

### Headless Mode & Linux Service
- `opx --headless` runs without a window — the browser is the only entry (Web management UI, default port 17580). Ideal for servers without a desktop.
- Registering a Spring Boot app also works from the browser: in headless/Web mode the file picker becomes an upload control that transfers the JAR to `<data dir>/data/uploads/` on the server (200 MB cap), so no shell access is needed to stage a path.
- The same applies to the other two upload flows: a site's static bundle (`Upload` source in a website location) and a Node app entry file accept browser uploads in Web mode. The site zip is staged under `<nginx>/sites-data/.pending/` and unpacked on save; the Node entry lands in `<data dir>/data/uploads/node/` and is copied into `node-apps/<name>/` on save — identical behavior to the desktop path.
- Deployed artifacts get normalized permissions so a later replacement or a non-root web server worker can still read them: uploaded JARs / Node entries are readable and overwritable (0644, read-only bit cleared on Windows), and unpacked site bundles are forced to directory 0755 / file 0644 (nginx workers usually run as another user — 0600 would surface as HTTP 403).
- First run on a fresh install enables the web entry and LAN access by default and forces a one-time setup page (language / port / LAN toggle with a plaintext-HTTP warning). The full URL with token is printed to the console (`journalctl -u opx` under systemd).
- Port-conflict self-healing: if the default port (17580) or an auto-picked port is taken, the service retries the next port up to 17599 and persists the resolved one; an explicitly configured port reports an error instead of drifting.
- Linux packages (deb / rpm) ship a systemd unit with maintainer scripts (`systemctl enable --now opx`). Data lives in `/var/lib/opx` through the `OPX_APP_ROOT` environment override — set it anywhere to relocate the whole portable layout (settings.json / apps / config / logs). When the binary is launched directly from a system prefix (e.g. `/usr/bin/opx`) without `OPX_APP_ROOT`, per-user data falls back to `$XDG_DATA_HOME/opx` (default `~/.local/share/opx`) instead of the unwritable binary directory.
- On display-less machines the service runs under Xvfb automatically (the Tauri event loop needs an X server): the packages depend on `xvfb` and ship a service wrapper that picks the real display when present.
- The Chinese UI relies on a system CJK font: the packages recommend one (`fonts-noto-cjk` on Debian/Ubuntu, `google-noto-sans-cjk-fonts` on Fedora/openSUSE), installed by default with `apt`/`dnf`. On a minimal system (a bare server, a fresh WSL image) with no CJK font installed, Chinese renders as tofu boxes — a **missing-glyph** issue, not an encoding one; install the font manually to fix it.

## Themes

Three theme modes, cycled by clicking the theme icon in the top bar:

- **Light** — neutral gray base + sapphire accent
- **Dark** — neutral warm-gray base + amber accent
- **Warm** — warm white paper base + amber accent

Theme preference is saved in Settings and supports following the system (`auto`).

## Download Proxy

Settings supports two proxy modes:

1. **GitHub acceleration proxy** — prefixes download URLs with a proxy (default `https://ghfast.top`).
2. **Global HTTP proxy** — all download requests go through the specified proxy (VPN-class preferred; direct for GitHub).

Proxy changes take effect immediately, no restart needed.

## Build & Package

OPX is packaged with Tauri v2. `package.json` defines the `tauri` script; `tauri.conf.json` sets `build.beforeBuildCommand = "npm run build"`, which runs the frontend build (vue-tsc type-check + vite build) before packaging. `bundle.targets = "all"` lets each platform produce its native bundles (Windows: NSIS + MSI; Linux: deb + rpm + AppImage; macOS: dmg).

### Cross-platform release (CI)

Merges to `master` trigger the **Release** workflow (`.github/workflows/release.yml`), a three-platform matrix build:

| Platform | Runner | Artifacts |
|---|---|---|
| Windows | `windows-latest` | `opx_<v>_x64-setup.exe` (NSIS), `opx_<v>_x64_en-US.msi` (WiX), `opx_<v>_x64-portable.zip` |
| Linux | `ubuntu-latest` | `opx_<v>_amd64.deb`, `opx_<v>_x86_64.rpm`, `opx_<v>_amd64.AppImage` |
| macOS | `macos-latest` | `opx_<v>_universal.dmg` (Intel + Apple Silicon, unsigned — right-click to open on first launch) |

All artifacts are published to [GitHub Releases](https://github.com/396743672/opx/releases). The workflow reads the version from `tauri.conf.json` and **skips if tag `v<version>` already exists** — to cut a new release, bump the version first. The publish job also merges a multi-platform `latest.json` (updater manifest) plus a `ghfast.top` mirror variant.

> **Portable builds and auto-update**: the portable zip contains a `portable.mode` marker, which makes opx treat the copy as "portable" and **block in-app updates** — the Tauri updater can only deliver NSIS/MSI installers, so a portable `opx.exe` is never replaced in place; instead a second copy gets installed under `%LOCALAPPDATA%\opx` without your data. To upgrade a portable build: download the new `opx_<v>_x64-portable.zip` and **overwrite `opx.exe` directly** — `apps/`, `config/`, `data/` and other data folders are kept as-is. Installed (NSIS/MSI) builds are unaffected and keep one-click updates from the About page.

### Prerequisites (Windows)
- **Rust toolchain**: install via `rustup` (https://rustup.rs/); `cargo --version` available.
- **Visual Studio Build Tools**: "Desktop development with C++" workload (MSVC + Windows SDK). First build compiles all Rust deps and is slow.
- **WebView2 Runtime**: preinstalled on Windows 11; required on Windows 10 (the installer bootstraps it).
- **Node.js + npm**: `npm install` for frontend deps.

### Build commands

```bash
npm install                 # install frontend deps

npm run tauri:build         # full release: frontend build + Rust release compile + MSI + NSIS installer + portable exe
npm run tauri:build:nsis    # NSIS .exe only (skip MSI, no WiX) — recommended in CN
npm run tauri:build:msi     # MSI only (requires WiX)
npm run tauri:build:debug   # debug build, fast verification

npm run tauri:dev           # dev mode, hot reload, no packaging
npm run build               # frontend only (vue-tsc + vite → dist/)
npm run tauri:info          # environment info
```

> **Important**: the portable exe (`target/release/opx.exe`) produced by `tauri build` has frontend assets **embedded** and runs standalone. Do **not** use `cargo build --release` to produce the portable exe — it skips Tauri's asset-embedding step and yields a blank page.

### Artifacts (local build)
Under `src-tauri/target/release/bundle/` (Windows shown; Linux/macOS produce deb/rpm/AppImage/dmg in their platform-specific subdirectories):
- `msi/opx_<v>_x64_en-US.msi` — MSI installer (enterprise / GPO-friendly)
- `nsis/opx_<v>_x64-setup.exe` — NSIS installer (recommended for end users)
- `src-tauri/target/release/opx.exe` — portable exe (requires WebView2 on the target machine)

MSI/NSIS installers embed the WebView2 Bootstrapper; the portable exe does not.

### Versioning
The package version comes from `tauri.conf.json`'s `version` field (currently `0.5.12`). On a new release, keep `tauri.conf.json`, `package.json`, and `Cargo.toml` versions in sync — the CI release only fires when the bumped version has no existing `v<version>` tag.

## Contributing

This is a personal local dev-environment management tool. Issues and PRs are welcome.

## License

MIT
