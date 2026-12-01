# Creates a NEW isolated repair lab. Never edits an existing installation or lab.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$JavaHome,
    [string]$JarPath,
    [string]$OutputRoot = (Join-Path ([IO.Path]::GetTempPath()) ('opx-repair-lab-' + [Guid]::NewGuid().ToString('N'))),
    [ValidateRange(1024, 65535)][int]$Port = 17681
)
$ErrorActionPreference = 'Stop'
$repository = Split-Path -Parent $PSScriptRoot
$javaSource = (Resolve-Path -LiteralPath $JavaHome).Path
if (-not (Test-Path -LiteralPath (Join-Path $javaSource 'bin/java.exe') -PathType Leaf)) { throw 'JavaHome must contain a complete Windows Java runtime (bin/java.exe).' }
if ($JarPath) { $JarPath = (Resolve-Path -LiteralPath $JarPath).Path }
$root = [IO.Path]::GetFullPath($OutputRoot)
if (Test-Path -LiteralPath $root) { throw "Refusing to overwrite an existing directory: $root" }
New-Item -ItemType Directory -Path $root | Out-Null
function Write-LabFile([string]$Relative, [string]$Text) {
    $path = Join-Path $root $Relative
    [IO.Directory]::CreateDirectory((Split-Path -Parent $path)) | Out-Null
    [IO.File]::WriteAllText($path, $Text, [Text.UTF8Encoding]::new($false))
}
function Write-LabJson([string]$Relative, $Value) { Write-LabFile $Relative ($Value | ConvertTo-Json -Depth 20) }
function New-Software([string]$Id, [string]$Key, [string]$Version, [string]$Name, [string]$InstallPath, [int]$SoftwarePort, $Config) {
    return [ordered]@{
        id = $Id; key = $Key; version = $Version; name = $Name; install_path = $InstallPath
        install_time = '2026-12-01T00:00:00'; status = 'Stopped'; port = $SoftwarePort; config = $Config
        is_custom = $false; auto_start_on_app_start = $false; startup_order = 0
        source = @{ Custom = @{ archive_name = 'isolated-repair-test' } }; pid = $null
        depends_on = @(); auto_restart = $false
    }
}
# All fixtures are copies. The deliberately stale old root is never created.
$oldRoot = Join-Path $root 'not-present-old-location'
$javaDestination = Join-Path $root 'apps/jre/8-lab'
[IO.Directory]::CreateDirectory((Split-Path -Parent $javaDestination)) | Out-Null
Copy-Item -LiteralPath $javaSource -Destination $javaDestination -Recurse
$javaId = [Guid]::NewGuid().ToString()
$redisId = [Guid]::NewGuid().ToString()
$mysqlId = [Guid]::NewGuid().ToString()
$redisData = (Join-Path $root 'apps/redis/7-backup/data').Replace('\', '/')
$redisConfig = "port 0`nbind 127.0.0.1`nprotected-mode yes`nrequirepass lab-only-password`ndir `"$redisData`"`nrename-command FLUSHALL disabled`n"
# Placeholders are deliberately not executable: these entries test configuration repair only.
Write-LabFile 'apps/redis/7-backup/redis-server.exe' 'OPX REPAIR LAB ONLY - NOT AN EXECUTABLE'
Write-LabFile 'apps/redis/7-backup/backups/20261201_000000_redis.conf' $redisConfig
Write-LabFile 'apps/redis/7-backup/data/dump.rdb' 'OPX LAB DATA SENTINEL - MUST REMAIN UNCHANGED'
Write-LabFile 'apps/redis/7-orphan/redis-server.exe' 'OPX REPAIR LAB ONLY - NOT AN EXECUTABLE'
Write-LabFile 'apps/redis/7-orphan/redis.conf' "port 0`nbind 127.0.0.1`nprotected-mode yes`nrequirepass lab-orphan-password`ndir ./data`n"
Write-LabFile 'apps/mysql/8-manual/bin/mysqld.exe' 'OPX REPAIR LAB ONLY - NOT AN EXECUTABLE'
Write-LabFile 'apps/mysql/8-manual/data/mysql/keep.txt' 'OPX LAB DATABASE SENTINEL - MUST REMAIN UNCHANGED'
$software = @(
    (New-Software $javaId 'jre' '8-lab' '测试 JRE：迁移后安装路径失效' (Join-Path $oldRoot 'apps/jre/8-lab') 0 @{}),
    (New-Software $redisId 'redis' '7-backup' '测试 Redis：配置丢失，可从备份恢复（不可启动）' 'redis/7-backup' 0 @{ port = 0; requirepass = 'lab-only-password'; dir = $redisData }),
    (New-Software $mysqlId 'mysql' '8-manual' '测试 MySQL：配置丢失且有数据，需人工恢复（不可启动）' 'mysql/8-manual' 0 @{ port = 0; initialized = $true })
)
Write-LabJson 'config/installed.json' @{ software = $software }
Write-LabJson 'settings.json' @{
    theme = 'auto'; language = 'zh-CN'; sidebar_collapsed = $false; software_root = 'apps'; config_root = 'config'
    mirror_url = 'https://mirrors.aliyun.com'; auto_check_update = $false; close_window_action = 'Exit'; ask_on_close = $true
    jre_default_id = $javaId; github_proxy_url = ''; proxy_url = ''; first_run_done = $true
    web_enabled = $true; web_port = $Port; web_lan_access = $false; web_port_auto = $false; firewall_extra_ports = @()
}
$applications = @()
if ($JarPath) {
    $jarDestination = Join-Path $root 'data/springboot/repair-lab/demo.jar'
    [IO.Directory]::CreateDirectory((Split-Path -Parent $jarDestination)) | Out-Null
    Copy-Item -LiteralPath $JarPath -Destination $jarDestination
    $applications = @(@{
        id = [Guid]::NewGuid().ToString(); name = '迁移修复测试（JRE 8）'; jar_path = 'springboot/repair-lab/demo.jar'
        version = 'test'; jdk_installed_id = $javaId; jvm_opts = @('-Xms64m', '-Xmx256m')
        program_args = @('--server.address=127.0.0.1'); profile = ''; env_vars = @(); status = 'Stopped'; pid = $null
        port = 18088; log_path = 'springboot/repair-lab/app.log'; start_time = $null; last_error = $null
        dependencies = @(); auto_start = $false; startup_order = 0; auto_restart = $false; group = $null; jdk_type = 'jre'
    })
}
Write-LabJson 'data/springboot/apps.json' @{ applications = $applications; groups = @(); global_env_vars = @() }
$guarded = @(
    'apps/redis/7-backup/data/dump.rdb',
    'apps/mysql/8-manual/data/mysql/keep.txt',
    'apps/redis/7-backup/backups/20261201_000000_redis.conf',
    'data/springboot/apps.json'
)
$hashes = [ordered]@{}
foreach ($relative in $guarded) { $hashes[$relative] = (Get-FileHash -LiteralPath (Join-Path $root $relative) -Algorithm SHA256).Hash }
Write-LabJson 'lab-manifest.json' @{ root = $root; java_id = $javaId; redis_id = $redisId; mysql_id = $mysqlId; port = $Port; unchanged_sha256 = $hashes }
Write-LabFile 'README.txt' @"
这是隔离的 OPX 修复测试环境，所有软件自动启动均已关闭。
测试数据目录：$root

打开测试 Web 窗口，进入【软件管理 → 检查并修复】：
1. JRE：记录保留不存在的旧安装路径。修复后应变为 jre/8-lab，安装 ID 和 Spring Boot 关联保持不变。
2. Redis 7-backup：redis.conf 故意缺失。从 backups 恢复后应保留密码、自定义指令和 data/dump.rdb。
3. Redis 7-orphan：磁盘上有目录但没有安装记录。恢复后应显示在软件列表，不自动启动。
4. MySQL：配置缺失且存在模拟数据。应提示人工恢复，不应凭空生成 my.ini 或覆盖数据。

Redis/MySQL 程序是不可执行的占位文件，只用于测试扫描与配置恢复，请勿启动。
JRE 是完整副本；修复前可尝试启动 Spring Boot 测试应用观察旧路径错误，修复后重试。
每次执行本生成脚本都会创建新目录，不覆盖已有目录；可重复生成故障环境。
修复备份位于 config/repair-backups。lab-manifest.json 记录需保持不变的文件摘要。
"@
$escapedRepository = $repository.Replace("'", "''")
Write-LabFile 'start-lab.ps1' @"
`$ErrorActionPreference = 'Stop'
`$env:OPX_APP_ROOT = `$PSScriptRoot
`$env:OPX_WEB_DIST = '$escapedRepository/dist'
& '$escapedRepository/target/debug/opx.exe' --headless
"@
[pscustomobject]@{ Root = $root; Port = $Port; Launcher = (Join-Path $root 'start-lab.ps1'); Readme = (Join-Path $root 'README.txt') }