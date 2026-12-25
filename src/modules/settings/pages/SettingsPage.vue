<template>
  <div class="animate-fade-in max-w-2xl">
    <PageHeader
      icon="mdi:cog"
      :title="$t('settings')"
      :subtitle="$t('appearance')"
    />

    <!-- needs_refill 完成横幅宿主：SettingsPage 根、CategoryTabs 之上，比 v-if 挂载的 BackupSyncTab 活得久 -->
    <FullmachineRefillBanner @navigate="onFullmachineNavigate" />

    <!-- Tab 分区：切换只改 v-show，字段与保存逻辑不变 -->
    <div class="mb-4">
      <CategoryTabs v-model="activeTab" :tabs="settingsTabs" />
    </div>

    <div class="rounded-xl border border-border bg-card shadow-card overflow-hidden">
      <!-- ===== 通用 ===== -->
      <div v-show="activeTab === 'general'" data-settings-tab="general">
        <!-- 外观 -->
        <div class="px-5 pt-4 pb-1">
          <h3 class="text-sm font-semibold tracking-tight">{{ $t('appearance') }}</h3>
        </div>
        <div class="px-5 pb-1 divide-y divide-border">
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('themeLabel') }}</span>
            <select
              v-model="themeValue"
              class="h-8 px-2 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary cursor-pointer"
            >
              <option value="auto">{{ $t('auto') }}</option>
              <option value="light">{{ $t('light') }}</option>
              <option value="warm">{{ $t('warm') }}</option>
              <option value="dark">{{ $t('dark') }}</option>
            </select>
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('languageLabel') }}</span>
            <select
              v-model="languageValue"
              class="h-8 px-2 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary cursor-pointer"
            >
              <option value="zh-CN">中文</option>
              <option value="en-US">English</option>
            </select>
          </div>
        </div>

        <!-- 关闭行为 -->
        <div class="px-5 pt-4 pb-1">
          <h3 class="text-sm font-semibold tracking-tight">{{ $t('closeWindowAction') }}</h3>
        </div>
        <div class="px-5 pb-1 divide-y divide-border">
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('closeBehavior') }}</span>
            <select
              v-model="closeActionValue"
              class="h-8 px-2 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary cursor-pointer"
            >
              <option value="CloseToTray">{{ $t('closeToTray') }}</option>
              <option value="Exit">{{ $t('exitProgram') }}</option>
            </select>
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('askOnClose') }}</span>
            <SwitchBtn v-model="askOnCloseValue" />
          </div>
        </div>

        <!-- 开机自启 -->
        <div class="px-5 pt-4 pb-1">
          <h3 class="text-sm font-semibold tracking-tight">{{ $t('autoStartOnBoot') }}</h3>
        </div>
        <div class="px-5 pb-1 divide-y divide-border">
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('autoStartOnBootDesc') }}</span>
            <SwitchBtn v-model="autostartValue" @update:modelValue="onToggleAutostart" />
          </div>
        </div>

        <!-- 下载代理 -->
        <div class="px-5 pt-4 pb-1">
          <h3 class="text-sm font-semibold tracking-tight">{{ $t('proxySettings') }}</h3>
        </div>
        <div class="px-5 pb-4 divide-y divide-border">
          <div class="flex items-start justify-between gap-4 py-3">
            <div class="flex flex-col gap-0.5">
              <span class="text-sm">{{ $t('githubProxy') }}</span>
              <span class="text-xs text-muted-foreground">{{ $t('githubProxyMultiHint') }}</span>
            </div>
            <div class="flex gap-2 items-start">
              <textarea
                v-model="githubProxyValue"
                rows="2"
                class="px-2 py-1 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono resize-y"
                :placeholder="$t('proxyDefaultHint')"
              />
              <button
                class="btn text-xs h-7 px-2"
                @click="githubProxyValue = 'https://ghfast.top'"
                :title="$t('resetDefault')"
              >↺</button>
            </div>
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('globalProxy') }}</span>
            <input
              v-model="proxyValue"
              class="h-8 px-2 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono"
              :placeholder="$t('proxyEmptyDirect')"
            />
          </div>
        </div>

        <!-- 应用更新 -->
        <div class="px-5 pt-4 pb-1">
          <h3 class="text-sm font-semibold tracking-tight">{{ $t('updateSection') }}</h3>
        </div>
        <div class="px-5 pb-4 divide-y divide-border">
          <div class="flex items-center justify-between gap-4 py-3">
            <div>
              <span class="text-sm">{{ $t('autoCheckUpdate') }}</span>
              <div class="text-xs text-muted-foreground">{{ $t('autoCheckUpdateDesc') }}</div>
            </div>
            <SwitchBtn v-model="autoCheckUpdateValue" />
          </div>
          <div class="py-3">
            <span class="text-xs text-muted-foreground">{{ $t('updateCheckInAbout') }}</span>
          </div>
        </div>
      </div>

      <!-- ===== 监控与告警 ===== -->
      <div v-show="activeTab === 'monitor'" data-settings-tab="monitor">
        <div class="px-5 pt-4 pb-1">
          <h3 class="text-sm font-semibold tracking-tight">{{ $t('monitorPerformance') }}</h3>
          <p class="mt-1 max-w-2xl text-xs leading-relaxed text-muted-foreground">
            {{ $t('monitorFpsHint') }} {{ $t('monitorAlertHint') }}
          </p>
        </div>
        <div class="px-5 pb-4 divide-y divide-border">
          <label for="monitor-collect-interval" class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('monitorCollectInterval') }}</span>
            <select id="monitor-collect-interval" v-model.number="monitorCollectIntervalValue" class="h-8 max-w-36 px-2 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary focus-visible:ring-2 focus-visible:ring-ring/40 cursor-pointer">
              <option :value="250">{{ $t('monitorInterval250ms') }}</option>
              <option :value="500">{{ $t('monitorInterval500ms') }}</option>
              <option :value="1000">{{ $t('monitorInterval1s') }}</option>
              <option :value="2000">{{ $t('monitorInterval2s') }}</option>
              <option :value="5000">{{ $t('monitorInterval5s') }}</option>
            </select>
          </label>
          <label for="monitor-animation-mode" class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('monitorAnimationMode') }}</span>
            <select id="monitor-animation-mode" v-model="monitorAnimationModeValue" class="h-8 max-w-40 px-2 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary focus-visible:ring-2 focus-visible:ring-ring/40 cursor-pointer">
              <option value="smooth">{{ $t('monitorAnimationSmooth') }}</option>
              <option value="balanced">{{ $t('monitorAnimationBalanced') }}</option>
              <option value="power_saver">{{ $t('monitorAnimationPowerSaver') }}</option>
              <option value="off">{{ $t('monitorAnimationOff') }}</option>
            </select>
          </label>
          <label for="monitor-chart-fps" class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('monitorChartFps') }}</span>
            <select id="monitor-chart-fps" v-model="monitorChartFpsValue" class="h-8 max-w-40 px-2 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary focus-visible:ring-2 focus-visible:ring-ring/40 cursor-pointer">
              <option value="15">{{ $t('monitorFps15') }}</option>
              <option value="30">{{ $t('monitorFps30') }}</option>
              <option value="60">{{ $t('monitorFps60') }}</option>
              <option value="display">{{ $t('monitorFpsDisplay') }}</option>
            </select>
          </label>
          <label for="monitor-history-window" class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('monitorHistoryWindow') }}</span>
            <select id="monitor-history-window" v-model.number="monitorHistoryWindowValue" class="h-8 max-w-40 px-2 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary focus-visible:ring-2 focus-visible:ring-ring/40 cursor-pointer">
              <option :value="60">{{ $t('monitorWindow60s') }}</option>
              <option :value="300">{{ $t('monitorWindow5m') }}</option>
              <option :value="900">{{ $t('monitorWindow15m') }}</option>
              <option :value="3600">{{ $t('monitorWindow1h') }}</option>
            </select>
          </label>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('monitorReduceWhenHidden') }}</span>
            <SwitchBtn v-model="monitorReduceWhenHiddenValue" :aria-label="$t('monitorReduceWhenHidden')" />
          </div>
          <label for="monitor-background-interval" class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('monitorBackgroundInterval') }}</span>
            <select id="monitor-background-interval" v-model.number="monitorBackgroundIntervalValue" :disabled="!monitorReduceWhenHiddenValue" class="h-8 max-w-40 px-2 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary focus-visible:ring-2 focus-visible:ring-ring/40 enabled:cursor-pointer disabled:opacity-50">
              <option :value="1000">{{ $t('monitorInterval1s') }}</option>
              <option :value="2000">{{ $t('monitorInterval2s') }}</option>
              <option :value="5000">{{ $t('monitorInterval5s') }}</option>
              <option :value="10000">{{ $t('monitorInterval10s') }}</option>
              <option :value="30000">{{ $t('monitorInterval30s') }}</option>
            </select>
          </label>
        </div>

        <!-- 告警阈值 -->
        <div class="px-5 pt-4 pb-1">
          <h3 class="text-sm font-semibold tracking-tight">{{ $t('alertThresholds') }}</h3>
        </div>
        <div class="px-5 pb-4 divide-y divide-border">
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('alertSystemCpu') }}</span>
            <IntegerSettingInput
              v-model="integerInputs.alert_system_cpu"
              field="alert_system_cpu"
              :label="$t('alertSystemCpu')"
            />
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('alertSystemMem') }}</span>
            <IntegerSettingInput
              v-model="integerInputs.alert_system_mem"
              field="alert_system_mem"
              :label="$t('alertSystemMem')"
            />
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('alertProcessCpu') }}</span>
            <IntegerSettingInput
              v-model="integerInputs.alert_process_cpu"
              field="alert_process_cpu"
              :label="$t('alertProcessCpu')"
            />
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('alertProcessMem') }}</span>
            <IntegerSettingInput
              v-model="integerInputs.alert_process_mem"
              field="alert_process_mem"
              :label="$t('alertProcessMem')"
            />
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('snapshotKeep') }}</span>
            <IntegerSettingInput
              v-model="integerInputs.snapshot_keep"
              field="snapshot_keep"
              :label="$t('snapshotKeep')"
            />
          </div>
        </div>

        <!-- 告警通知 -->
        <div class="px-5 pt-4 pb-1">
          <h3 class="text-sm font-semibold tracking-tight">{{ $t('alertNotify') }}</h3>
        </div>
        <div class="px-5 pb-4 divide-y divide-border">
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('webhookUrl') }}</span>
            <input
              v-model="webhookUrlValue"
              class="h-8 px-2 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono"
              :placeholder="$t('webhookUrlPlaceholder')"
            />
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('webhookFormat') }}</span>
            <select
              v-model="webhookFormatValue"
              class="h-8 px-2 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary cursor-pointer"
            >
              <option value="json">{{ $t('webhookFormatJson') }}</option>
              <option value="dingtalk">{{ $t('webhookFormatDingtalk') }}</option>
              <option value="wecom">{{ $t('webhookFormatWecom') }}</option>
              <option value="feishu">{{ $t('webhookFormatFeishu') }}</option>
            </select>
          </div>
          <div v-if="webhookFormatValue === 'dingtalk'" class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('dingtalkSecret') }}</span>
            <input
              v-model="webhookSecretValue"
              type="password"
              class="h-8 px-2 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono"
            />
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('smtpEnabled') }}</span>
            <SwitchBtn v-model="smtpEnabledValue" />
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('smtpHost') }}</span>
            <input
              v-model="smtpHostValue"
              class="h-8 px-2 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono"
              placeholder="smtp.qq.com"
            />
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('smtpPort') }}</span>
            <IntegerSettingInput
              v-model="integerInputs.smtp_port"
              field="smtp_port"
              :label="$t('smtpPort')"
            />
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('smtpUser') }}</span>
            <input
              v-model="smtpUserValue"
              class="h-8 px-2 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono"
            />
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('smtpPass') }}</span>
            <input
              v-model="smtpPassValue"
              type="password"
              class="h-8 px-2 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono"
            />
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('smtpTo') }}</span>
            <input
              v-model="smtpToValue"
              class="h-8 px-2 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono"
              placeholder="a@x.com, b@y.com"
            />
          </div>
          <div v-if="smtpEnabledValue" class="flex items-start justify-between gap-4 py-3">
            <span class="text-xs text-warning max-w-72">{{ $t('smtpPassWarning') }}</span>
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('sendTestNotify') }}</span>
            <div class="flex flex-col gap-1 items-end min-w-0">
              <button class="btn text-xs h-7 px-2" :disabled="notifyTesting || (smtpEnabledValue && !validInteger('smtp_port', integerInputs.smtp_port))" @click="testNotify">
                {{ notifyTesting ? $t('testNotifySending') : $t('sendTestNotify') }}
              </button>
              <span
                v-if="notifyTestResult"
                class="text-xs max-w-72 text-right"
                :class="notifyTestOk ? 'text-success' : 'text-destructive'"
                style="overflow-wrap: anywhere; word-break: break-word"
              >{{ notifyTestResult }}</span>
            </div>
          </div>
        </div>
      </div>

      <!-- ===== 域名与 DNS ===== -->
      <div v-show="activeTab === 'dns'" data-settings-tab="dns">
        <!-- 证书签发 -->
        <div class="px-5 pt-4 pb-1">
          <h3 class="text-sm font-semibold tracking-tight">{{ $t('certSection') }}</h3>
        </div>
        <div class="px-5 pb-4 border-b border-border">
          <div class="flex items-center justify-between gap-4 py-3">
            <div>
              <span class="text-sm" :class="{ 'text-warning': acmeStagingValue }">{{ $t('acmeStaging') }}</span>
              <div class="text-xs" :class="acmeStagingValue ? 'text-warning' : 'text-muted-foreground'">
                {{ acmeStagingValue ? $t('acmeStagingOn') : $t('acmeStagingDesc') }}
              </div>
            </div>
            <SwitchBtn v-model="acmeStagingValue" />
          </div>
        </div>

        <!-- DDNS 动态域名 -->
        <div class="px-5 pt-4 pb-1">
          <h3 class="text-sm font-semibold tracking-tight">{{ $t('ddnsSection') }}</h3>
        </div>
        <div class="px-5 pb-4 divide-y divide-border">
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('ddnsEnabled') }}</span>
            <SwitchBtn v-model="ddnsEnabledValue" />
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('ddnsProvider') }}</span>
            <select v-model="ddnsProviderValue" class="h-8 px-2 w-56 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary cursor-pointer">
              <option value="cloudflare">Cloudflare</option>
              <option value="aliyun">阿里云</option>
              <option value="dnspod">DNSPod</option>
              <option value="huawei">华为云</option>
            </select>
          </div>
          <div v-if="ddnsProviderValue === 'cloudflare'" class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('ddnsCloudflareToken') }}</span>
            <input v-model="ddnsCloudflareTokenValue" type="password"
              class="h-8 px-2 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono" />
          </div>
          <template v-else-if="ddnsProviderValue === 'aliyun'">
            <div class="flex items-center justify-between gap-4 py-3">
              <span class="text-sm">{{ $t('ddnsAliyunKey') }}</span>
              <input v-model="ddnsAliyunKeyValue" class="h-8 px-2 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono" />
            </div>
            <div class="flex items-center justify-between gap-4 py-3">
              <span class="text-sm">{{ $t('ddnsAliyunSecret') }}</span>
              <input v-model="ddnsAliyunSecretValue" type="password"
                class="h-8 px-2 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono" />
            </div>
          </template>
          <template v-else-if="ddnsProviderValue === 'dnspod'">
            <div class="flex items-center justify-between gap-4 py-3">
              <span class="text-sm">{{ $t('ddnsDnspodId') }}</span>
              <input v-model="ddnsDnspodIdValue" class="h-8 px-2 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono" />
            </div>
            <div class="flex items-center justify-between gap-4 py-3">
              <span class="text-sm">{{ $t('ddnsDnspodKey') }}</span>
              <input v-model="ddnsDnspodKeyValue" type="password"
                class="h-8 px-2 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono" />
            </div>
          </template>
          <template v-else>
            <div class="flex items-center justify-between gap-4 py-3">
              <span class="text-sm">{{ $t('ddnsHuaweiKey') }}</span>
              <input v-model="ddnsHuaweiKeyValue" class="h-8 px-2 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono" />
            </div>
            <div class="flex items-center justify-between gap-4 py-3">
              <span class="text-sm">{{ $t('ddnsHuaweiSecret') }}</span>
              <input v-model="ddnsHuaweiSecretValue" type="password"
                class="h-8 px-2 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono" />
            </div>
          </template>
          <div class="flex items-start justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('ddnsDomains') }}</span>
            <textarea v-model="ddnsDomainsText" rows="4"
              :placeholder="$t('ddnsDomainsPlaceholder')"
              class="px-2 py-1.5 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono" />
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">
              {{ $t('ddnsIpv6') }}
              <span class="block text-xs text-muted-foreground">{{ $t('ddnsIpv6Hint') }}</span>
            </span>
            <SwitchBtn v-model="ddnsIpv6Value" />
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('syncDdnsNow') }}</span>
            <div class="flex flex-col gap-1 items-end min-w-0">
              <button class="btn text-xs h-7 px-2" :disabled="ddnsSyncing" @click="syncDdns">
                {{ ddnsSyncing ? $t('ddnsSyncing') : $t('syncDdnsNow') }}
              </button>
              <span v-if="ddnsSyncResult" class="text-xs max-w-72 text-right"
                :class="ddnsSyncOk ? 'text-success' : 'text-destructive'"
                style="overflow-wrap: anywhere; word-break: break-word">{{ ddnsSyncResult }}</span>
            </div>
          </div>
        </div>
      </div>

      <!-- ===== 安全 ===== -->
      <div v-show="activeTab === 'security'" data-settings-tab="security">
        <div class="px-5 pt-4 pb-1">
          <h3 class="text-sm font-semibold tracking-tight">{{ $t('lockScreen') }}</h3>
        </div>
        <div class="px-5 pb-4 divide-y divide-border">
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('lockStatus') }}</span>
            <span class="text-sm" :class="lockStore.hasPassword ? 'text-success' : 'text-muted-foreground'">
              {{ lockStore.hasPassword ? $t('lockOn') : $t('lockOff') }}
            </span>
          </div>
          <!-- 未设锁：设置密码即开启 -->
          <div v-if="!lockStore.hasPassword" class="py-3 flex flex-col gap-3">
            <span class="text-xs text-muted-foreground">{{ $t('lockSetPasswordHint') }}</span>
            <input
              v-model="lockPasswordInput"
              type="password"
              :placeholder="$t('lockNewPassword')"
              class="h-8 px-2 w-72 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono"
            />
            <div class="flex items-center gap-2">
              <button class="btn text-xs h-7 px-2" :disabled="lockSetting || !lockPasswordInput" @click="enableLock">
                {{ lockSetting ? $t('loading') : $t('lockSetPassword') }}
              </button>
              <span v-if="lockSetError" class="text-xs text-destructive">{{ lockSetError }}</span>
            </div>
          </div>
          <!-- 已设锁：提示 + 立即锁定 + 清空（关闭） -->
          <div v-else class="py-3 flex flex-col gap-3">
            <span class="text-xs text-muted-foreground">{{ $t('lockIdleHint', { n: lockStore.IDLE_MINUTES }) }}</span>
            <div class="flex items-center gap-2 flex-wrap">
              <button class="btn text-xs h-7 px-2" :disabled="!lockStore.unlocked" @click="lockStore.lock()">
                {{ $t('lockLockNow') }}
              </button>
              <button v-if="!lockClearConfirming" class="btn text-xs h-7 px-2" @click="lockClearConfirming = true">
                {{ $t('lockClearPassword') }}
              </button>
              <template v-else>
                <span class="text-xs text-warning">{{ $t('lockClearConfirm') }}</span>
                <button class="btn text-xs h-7 px-2" :disabled="lockClearing" @click="disableLock">
                  {{ $t('lockClearConfirmYes') }}
                </button>
                <button class="btn text-xs h-7 px-2" @click="lockClearConfirming = false">
                  {{ $t('lockCancel') }}
                </button>
              </template>
            </div>
          </div>
        </div>

        <!-- Web 管理入口（批次 4.5：server 生命周期由后端 supervisor 热生效，
             本组补 token 查看/重置 + 打开浏览器 + LAN 强提示 + 启动失败横幅） -->
        <div class="px-5 pt-4 pb-1">
          <h3 class="text-sm font-semibold tracking-tight">{{ $t('webGroup') }}</h3>
        </div>
        <div
          v-if="webServerErrorMsg"
          class="mx-5 mt-2 rounded-lg border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive flex items-start gap-2"
        >
          <Icon icon="mdi:alert-circle-outline" class="text-base flex-shrink-0" />
          <span>{{ $t('webServerError', { msg: webServerErrorMsg }) }}</span>
        </div>
        <div class="px-5 pb-4 divide-y divide-border">
          <div class="flex items-center justify-between gap-4 py-3">
            <div class="flex flex-col gap-1">
              <span class="text-sm">{{ $t('webEnabled') }}</span>
              <div class="text-xs text-muted-foreground">{{ $t('webEnabledHint') }}</div>
            </div>
            <SwitchBtn v-model="webEnabledValue" />
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <span class="text-sm">{{ $t('webPort') }}</span>
            <IntegerSettingInput
              v-model="integerInputs.web_port"
              field="web_port"
              :label="$t('webPort')"
              @update:model-value="webPortTouched = true"
            />
          </div>
          <div class="flex items-center justify-between gap-4 py-3">
            <div class="flex flex-col gap-1">
              <span class="text-sm">{{ $t('webLanAccess') }}</span>
              <div class="text-xs text-muted-foreground">{{ $t('webLanAccessHint') }}</div>
            </div>
            <SwitchBtn v-model="webLanAccessValue" />
          </div>
          <!-- LAN 强提示（D6/风险对策：HTTP 明文，同网段可嗅探 token） -->
          <div v-if="webLanAccessValue" class="flex items-start gap-2 py-3 text-xs text-destructive">
            <Icon icon="mdi:alert-outline" class="text-base flex-shrink-0" />
            <span>{{ $t('webLanWarning') }}</span>
          </div>
          <!-- token 查看/重置 + 打开浏览器：两端均展示（HTTP 入口受 Bearer 保护；
               重置后前端 setToken 写回新令牌，不会被踢） -->
          <div class="flex items-center justify-between gap-4 py-3">
            <div class="flex flex-col gap-1 min-w-0">
              <span class="text-sm">{{ $t('webTokenLabel') }}</span>
              <div class="text-xs text-muted-foreground font-mono break-all">{{ webToken || '—' }}</div>
              <span v-if="isLegacyWebToken" class="text-xs text-muted-foreground">
                {{ $t('webLegacyTokenHint') }}
              </span>
            </div>
            <div class="flex items-center gap-2 flex-shrink-0">
              <button
                class="btn text-xs h-7 px-2"
                :disabled="!webToken || !webEnabledValue"
                :title="$t('webOpenBrowserDisabledHint')"
                @click="openWebUi"
              >
                <Icon icon="mdi:open-in-new" />
                {{ $t('webOpenBrowser') }}
              </button>
              <template v-if="!webResetConfirming">
                <button class="btn text-xs h-7 px-2" @click="webResetConfirming = true">
                  {{ $t('webResetToken') }}
                </button>
              </template>
              <template v-else>
                <button class="btn text-xs h-7 px-2" :disabled="webResetting" @click="resetWebToken">
                  {{ webResetting ? $t('webResetting') : $t('webResetTokenOk') }}
                </button>
                <button class="btn text-xs h-7 px-2" @click="webResetConfirming = false">
                  {{ $t('lockCancel') }}
                </button>
              </template>
            </div>
          </div>
          <!-- 扫码访问（批次 4.6）：手机相机扫码直达（#token= 自动登录）。
               二维码内容为默认路由出口 IP 的 LAN URL（get_web_access_urls）；
               无出口 IP（离线/单机）时隐藏 -->
          <div v-if="webQrDataUrl" class="flex items-center justify-between gap-4 py-3">
            <div class="flex flex-col gap-1.5 min-w-0">
              <span class="text-sm">{{ $t('webScanTitle') }}</span>
              <div class="text-xs text-muted-foreground break-all font-mono">{{ webLanUrl }}</div>
              <button class="btn text-xs h-7 px-2 self-start" @click="copyWebUrl">
                <Icon icon="mdi:content-copy" />
                {{ $t('webCopyAddress') }}
              </button>
            </div>
            <img
              :src="webQrDataUrl"
              :alt="$t('webScanTitle')"
              class="w-[110px] h-[110px] rounded-lg border border-border flex-shrink-0"
            />
          </div>
        </div>

        <!-- 对外访问地址：服务 bind 的全局默认值（MySQL/Redis 等 127.0.0.1 → 本机 IP） -->
        <div class="px-5 pt-4 pb-1">
          <h3 class="text-sm font-semibold tracking-tight">{{ $t('serviceBindGroup') }}</h3>
        </div>
        <div class="px-5 pb-4 divide-y divide-border">
          <div class="flex flex-col gap-2 py-3">
            <div class="flex flex-col gap-1">
              <span class="text-sm">{{ $t('serviceBindLabel') }}</span>
              <div class="text-xs text-muted-foreground">{{ $t('serviceBindHint') }}</div>
              <div v-if="localAddresses.length" class="text-xs text-muted-foreground font-mono break-all">
                {{ $t('serviceBindDetected') }}{{ localAddresses.map((a) => a.address).join('、') }}
              </div>
            </div>
            <div class="flex items-center gap-2">
              <select
                v-model="serviceBindValue"
                class="h-8 px-2 text-sm rounded-md bg-muted border border-border outline-none focus:border-primary font-mono"
              >
                <option value="">{{ $t('serviceBindAuto', { address: serviceBindEffective || '—' }) }}</option>
                <option
                  v-for="a in localAddresses.filter((x) => !x.loopback)"
                  :key="a.address"
                  :value="a.address"
                >
                  {{ a.address }} · {{ a.interface }}
                </option>
                <option value="0.0.0.0">0.0.0.0</option>
                <option value="127.0.0.1">127.0.0.1</option>
                <!-- 已配置但当前未探测到（网卡换了/DHCP 变了）：保留可见，避免静默改值 -->
                <option
                  v-if="serviceBindValue && !localAddresses.some((a) => a.address === serviceBindValue) && !['0.0.0.0','127.0.0.1'].includes(serviceBindValue)"
                  :value="serviceBindValue"
                >
                  {{ serviceBindValue }}
                </option>
              </select>
              <button class="btn text-xs h-8 px-2" :title="$t('serviceBindRefresh')" @click="loadLocalAddresses">
                <Icon icon="mdi:refresh" />
              </button>
            </div>
          </div>
        </div>
      </div>

      <!-- ===== 备份目的地（独立数据归属：目的地配置只在此 tab 可写，软件备份/整机备份只读引用） ===== -->
      <BackupDestinationsTab v-show="activeTab === 'backupDestinations'" />
      <!-- ===== 软件备份（原「备份同步」改名；只管从远端恢复，即时动作无保存栏） ===== -->
      <BackupSyncTab ref="bsTabRef" v-show="activeTab === 'backupSync'" />
      <!-- ===== 整机快照与灾难还原（独立 tab：整机命令不进 settings/watch） ===== -->
      <!-- v-show 而非 v-if：切到别的设置 tab 时不卸载，进度/结果与事件订阅保留 -->
      <FullmachineTab ref="fmTabRef" v-show="activeTab === 'fullmachine'" />
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, reactive, computed, watch, onMounted, onActivated, onUnmounted, nextTick, provide } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useI18n } from 'vue-i18n'
import { Icon } from '@iconify/vue'
import QRCode from 'qrcode'
import { openUrl } from '@tauri-apps/plugin-opener'
import { invoke } from '@/utils/ipc'
import { listen, isDesktop, getTransport, type UnlistenFn } from '@/utils/transport'
import { toast } from '@/composables/useToast'
import { useSettingsStore } from '@/stores/settings'
import { useLockStore } from '@/stores/lock'
import { CloseWindowAction, type ThemeMode, type Language, type MonitorAnimationMode, type MonitorChartFps } from '@/models/settings'
import PageHeader from '@/components/PageHeader.vue'
import SwitchBtn from '@/components/SwitchBtn.vue'
import CategoryTabs, { type CategoryTab } from '@/modules/software-manager/components/CategoryTabs.vue'
import IntegerSettingInput from '../components/IntegerSettingInput.vue'
import BackupSyncTab from '../components/BackupSyncTab.vue'
import BackupDestinationsTab from '../components/BackupDestinationsTab.vue'
import { onDataRefresh } from '@/composables/useDataRefresh'
import FullmachineTab from '../components/FullmachineTab.vue'
import FullmachineRefillBanner from '../components/FullmachineRefillBanner.vue'
import { validInteger, validIntegerChanges, webPortFor, type IntegerInputs } from '../integerSettings'

defineOptions({ name: 'SettingsPage' })

const { t } = useI18n()
const settingsStore = useSettingsStore()
const lockStore = useLockStore()
const route = useRoute()
const router = useRouter()

// Tab 分区：选中状态存 URL query —— 刷新保持、可从别处直达；非法值回落首 Tab
// 第 5 位 = 备份目的地（备份组之首：先配目的地，再配软件备份 / 整机备份）
const TAB_KEYS = ['general', 'monitor', 'dns', 'security', 'backupDestinations', 'backupSync', 'fullmachine'] as const
const activeTab = ref<string>(
  TAB_KEYS.includes(route.query.tab as (typeof TAB_KEYS)[number])
    ? (route.query.tab as string)
    : 'general'
)
/** 备份类 tab 常驻挂载：切到它们时重读后端数据，避免保存后仍显示旧空态。 */
const fmTabRef = ref<InstanceType<typeof FullmachineTab> | null>(null)
const bsTabRef = ref<InstanceType<typeof BackupSyncTab> | null>(null)
function refreshBackupTabData(tab: string) {
  if (tab === 'fullmachine') {
    void fmTabRef.value?.refresh()
    void fmTabRef.value?.refreshDestinations()
  }
  if (tab === 'backupSync') void bsTabRef.value?.refreshDestinations()
}

// KeepAlive 返回时 setup 不会重跑；显式深链优先，普通返回保留原 tab 和任务进度。
watch(() => [route.path, route.query.tab] as const, ([path, tab]) => {
  if (path !== '/settings' || tab == null) return
  activeTab.value = TAB_KEYS.includes(tab as (typeof TAB_KEYS)[number]) ? String(tab) : 'general'
})

watch(activeTab, (tab) => {
  if (route.path !== '/settings') return
  if (route.query.tab !== tab) void router.replace({ query: { ...route.query, tab } })
  refreshBackupTabData(tab)
})

/** 同页切 tab（供子 tab 的「去备份目的地添加」引导注入，避免只改 URL 不驱动 activeTab）。 */
function setSettingsTab(key: string) {
  activeTab.value = key
  const reduce = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches
  window.scrollTo({ top: 0, behavior: reduce ? 'auto' : 'smooth' })
}
provide('settingsSetTab', setSettingsTab)

/** 设置页被 KeepAlive 缓存：从其他主菜单回来时显式刷新，子 tab 的激活钩子不保证触发。 */
onActivated(() => { refreshBackupTabData(activeTab.value) })

/** 完成横幅「去填写」：跳到真实 tab（monitor / dns），横幅保留可见，便于边填边看。 */
function onFullmachineNavigate(tab: string) {
  activeTab.value = tab
  const reduce = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches
  window.scrollTo({ top: 0, behavior: reduce ? 'auto' : 'smooth' })
  // 焦点移到目标 tab 的首个可填字段，键盘用户可接着填写（02-ui-design §5.1）
  void nextTick(() => {
    const pane = document.querySelector(`[data-settings-tab="${tab}"]`)
    const field = pane?.querySelector<HTMLElement>('input:not([type="hidden"]), select, textarea')
    field?.focus()
  })
}

const settingsTabs = computed<CategoryTab[]>(() => [
  { key: 'general', label: t('settingsTabGeneral'), icon: 'mdi:tune' },
  { key: 'monitor', label: t('settingsTabMonitor'), icon: 'mdi:bell-outline' },
  { key: 'dns', label: t('settingsTabDdns'), icon: 'mdi:dns-outline' },
  { key: 'security', label: t('settingsTabSecurity'), icon: 'mdi:shield-lock-outline' },
  { key: 'backupDestinations', label: t('backupDestinations'), icon: 'mdi:folder-network-outline' },
  { key: 'backupSync', label: t('backupSyncTab'), icon: 'mdi:cloud-upload-outline' },
  { key: 'fullmachine', label: t('fullmachineTab'), icon: 'mdi:backup-restore' },
])

const themeValue = ref<ThemeMode>('auto')
const languageValue = ref<Language>('zh-CN')
const closeActionValue = ref<CloseWindowAction>(CloseWindowAction.CloseToTray)
const askOnCloseValue = ref(true)
const githubProxyValue = ref('')
const proxyValue = ref('')
const autoCheckUpdateValue = ref(false)
const autostartValue = ref(false)
const acmeStagingValue = ref(false)
const integerInputs = reactive<IntegerInputs>({
  alert_system_cpu: 90,
  alert_system_mem: 90,
  alert_process_cpu: 90,
  alert_process_mem: 90,
  snapshot_keep: 5,
  smtp_port: 465,
  web_port: 17580,
})
const monitorCollectIntervalValue = ref(1000)
const monitorAnimationModeValue = ref<MonitorAnimationMode>('balanced')
const monitorChartFpsValue = ref<MonitorChartFps>('60')
const monitorHistoryWindowValue = ref(60)
const monitorBackgroundIntervalValue = ref(5000)
const monitorReduceWhenHiddenValue = ref(true)
const webhookUrlValue = ref('')
const webhookFormatValue = ref('json')
const webhookSecretValue = ref('')
const smtpEnabledValue = ref(false)
const smtpHostValue = ref('')
const smtpUserValue = ref('')
const smtpPassValue = ref('')
const smtpToValue = ref('')
const notifyTesting = ref(false)
const notifyTestResult = ref('')
const notifyTestOk = ref(false)
const ddnsEnabledValue = ref(false)
const ddnsProviderValue = ref('cloudflare')
const ddnsCloudflareTokenValue = ref('')
const ddnsAliyunKeyValue = ref('')
const ddnsAliyunSecretValue = ref('')
const ddnsDnspodIdValue = ref('')
const ddnsDnspodKeyValue = ref('')
const ddnsHuaweiKeyValue = ref('')
const ddnsHuaweiSecretValue = ref('')
const ddnsDomainsText = ref('')
const ddnsIpv6Value = ref(false)
const ddnsSyncing = ref(false)
const ddnsSyncResult = ref('')
const ddnsSyncOk = ref(false)
// Web 管理入口（批次 4.2：仅存储字段；批次 4.5：token/打开浏览器/错误横幅）
const webEnabledValue = ref(false)
const webLanAccessValue = ref(false)
// 用户手动改过端口 → 保存时清除 web_port_auto（端口从此视为显式配置，
// 被占时后端 D6 报错而非继续降级。安装引导设计 §4 契约）
const webPortTouched = ref(false)
// 对外访问地址（服务 bind 的全局默认值；'' = 自动取本机首选地址）
const serviceBindValue = ref('')
const serviceBindEffective = ref('')
const localAddresses = ref<
  { address: string; interface: string; loopback: boolean; ipv6: boolean }[]
>([])
const webToken = ref('')
const isLegacyWebToken = computed(() => /^[0-9a-fA-F]{64}$/.test(webToken.value))
const webServerErrorMsg = ref('')
const webResetConfirming = ref(false)
const webResetting = ref(false)
// 扫码访问（批次 4.6）
const webLanUrl = ref('')
const webQrDataUrl = ref('')
let unlistenServerError: UnlistenFn | null = null

/** 探测本机地址候选（多网卡机器上让用户自己指定对外地址） */
async function loadLocalAddresses() {
  try {
    const res = await invoke<{
      addresses: { address: string; interface: string; loopback: boolean; ipv6: boolean }[]
      effective: string
    }>('list_local_addresses')
    localAddresses.value = res.addresses ?? []
    serviceBindEffective.value = res.effective ?? ''
  } catch (e) {
    console.error('list local addresses failed:', e)
  }
}

async function openWebUi() {
  // 服务未启用时端口无人监听，打开必然是「拒绝连接」；开关刚切、400ms 防抖未落盘时也拦住
  if (!webToken.value || !webEnabledValue.value) return
  try {
    // 以输入框里的有效端口为准：保存有 400ms 防抖，刚改完端口立刻点「打开」时
    // settingsStore 里还是旧端口，会打开一个已经不再监听的 URL。
    const port = webPortFor(integerInputs.web_port, settingsStore.settings?.web_port)
    // fragment 传 token：不随请求上送、不入访问日志（设计 D3 / ADR §3.4）。
    // router 兼容形态 `#/?token=`：裸 `#token=` 会被 hash 路由当路径改写销毁
    // 桌面端仅在明确开启 LAN 访问时使用当前网卡地址；否则服务只监听 loopback。
    let desktopBase = `http://127.0.0.1:${port}/`
    if (isDesktop && webLanAccessValue.value) {
      const urls = await invoke<string[]>('get_web_access_urls')
      desktopBase = urls.find((url) => !url.includes('//127.0.0.1')) ?? desktopBase
    }
    const target = new URL(isDesktop ? desktopBase : '/', window.location.origin)
    target.hash = `/?${new URLSearchParams({ token: webToken.value }).toString()}`
    if (isDesktop) {
      await openUrl(target.toString())
    } else {
      window.open(target.toString(), '_blank', 'noopener')
    }
  } catch (e) {
    console.error('open web UI failed:', e)
    toast(t('webOpenBrowserFailed'), 'err')
  }
}

async function resetWebToken() {
  webResetting.value = true
  try {
    const next = await invoke<string>('reset_web_token')
    // 重置会重启 web server。Web 模式若继续用旧 token 发请求，重启窗口期的
    // 401 处理器会清掉刚写入的新 token 并弹 TokenGate（重置反而把自己踢出）。
    // 复用 TokenGate 的成熟模式：写回新 token 后整页重载，干净重跑启动流程。
    // 桌面模式 setToken 是空实现、reload 后重新读 IPC token，同样正确。
    getTransport().setToken(next)
    if (!isDesktop) {
      window.location.reload()
      return
    }
    // 桌面模式：IPC token 已从文件读新值，仅刷新展示与扫码 URL
    webToken.value = next
    await loadAccessUrls()
    webResetConfirming.value = false
    toast(t('webResetDone'), 'ok')
  } catch (e) {
    toast(typeof e === 'string' ? e : String((e as Error)?.message ?? e), 'err')
  } finally {
    webResetting.value = false
  }
}

/** 扫码地址一键复制：优先 async clipboard，非安全上下文回退 execCommand */
async function copyWebUrl() {
  const text = webLanUrl.value
  let done = false
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text)
      done = true
    }
  } catch {
    /* 非安全上下文无 clipboard，走兜底 */
  }
  if (!done) {
    const ta = document.createElement('textarea')
    ta.value = text
    ta.style.position = 'fixed'
    ta.style.opacity = '0'
    document.body.appendChild(ta)
    ta.select()
    done = document.execCommand('copy')
    document.body.removeChild(ta)
  }
  toast(done ? t('webCopyDone') : t('webPasteFailed'), done ? 'ok' : 'err')
}

/** 取访问 URL 列表并渲染 LAN 二维码（#token= 自动登录；两端均可用） */
async function loadAccessUrls() {
  try {
    const urls = await invoke<string[]>('get_web_access_urls')
    const lan = urls.find((u) => !u.includes('//127.0.0.1'))
    if (lan) {
      webLanUrl.value = lan
      webQrDataUrl.value = await QRCode.toDataURL(lan, { width: 220, margin: 1 })
    }
  } catch {
    // 令牌读取失败 / Web 模式 409：扫码区保持隐藏
  }
}

onMounted(async () => {
  try {
    autostartValue.value = await invoke<boolean>('get_autostart')
  } catch {
    autostartValue.value = false
  }
  await refreshAccess()
  // 端口冲突等启动失败 → 后端 emit web-server-error，横幅显示（D6 明确报错）
  unlistenServerError = await listen<string>('web-server-error', (e) => {
    webServerErrorMsg.value = e.payload ?? ''
  })
  await loadLocalAddresses()
})

async function refreshAccess() {
  // token / 扫码 URL 两端都加载：HTTP 入口已放行（受 Bearer 保护），
  // Web 页展示的 token 就是当前会话持有的那一个，不扩大权限面。
  try {
    webToken.value = await invoke<string>('get_web_token')
  } catch {
    webToken.value = ''
  }
  await loadAccessUrls()
}

onDataRefresh(refreshAccess)

onUnmounted(() => {
  unlistenServerError?.()
  unlistenServerError = null
})

async function onToggleAutostart(v: boolean) {
  try {
    await invoke('set_autostart', { enabled: v })
  } catch (e) {
    console.error('set autostart failed:', e)
    autostartValue.value = !v
  }
}

// 锁屏：设置 / 清空密码（锁即开关）
const lockPasswordInput = ref('')
const lockSetting = ref(false)
const lockSetError = ref('')
const lockClearConfirming = ref(false)
const lockClearing = ref(false)

async function enableLock() {
  if (!lockPasswordInput.value) return
  lockSetting.value = true
  lockSetError.value = ''
  try {
    await lockStore.setPassword(lockPasswordInput.value)
    lockPasswordInput.value = ''
  } catch (e) {
    lockSetError.value =
      typeof e === 'string' ? e : e instanceof Error ? e.message : String(e)
  } finally {
    lockSetting.value = false
  }
}

async function disableLock() {
  lockClearing.value = true
  try {
    await lockStore.clearPassword()
    lockClearConfirming.value = false
  } finally {
    lockClearing.value = false
  }
}


let saveTimer: ReturnType<typeof setTimeout> | undefined
let hydrating = false
watch(() => settingsStore.restoring, () => clearTimeout(saveTimer), { flush: 'sync' })
onUnmounted(() => clearTimeout(saveTimer))
watch(
  () => settingsStore.settings,
  (s) => {
    clearTimeout(saveTimer)
    if (s) {
      hydrating = true
      themeValue.value = (s.theme as ThemeMode) || 'auto'
      languageValue.value = (s.language as Language) || 'zh-CN'
      closeActionValue.value = s.close_window_action
      askOnCloseValue.value = s.ask_on_close
      githubProxyValue.value = s.github_proxy_url || ''
      proxyValue.value = s.proxy_url || ''
      autoCheckUpdateValue.value = s.auto_check_update
      acmeStagingValue.value = s.acme_use_staging
      Object.assign(integerInputs, validIntegerChanges(s))
      webPortTouched.value = false
      monitorCollectIntervalValue.value = s.monitor_collect_interval_ms ?? 1000
      monitorAnimationModeValue.value = s.monitor_animation_mode ?? 'balanced'
      monitorChartFpsValue.value = s.monitor_chart_fps ?? '60'
      monitorHistoryWindowValue.value = s.monitor_history_window_secs ?? 60
      monitorBackgroundIntervalValue.value = s.monitor_background_interval_ms ?? 5000
      monitorReduceWhenHiddenValue.value = s.monitor_reduce_when_hidden ?? true
      webhookUrlValue.value = s.alert_webhook_url || ''
      webhookFormatValue.value = s.alert_webhook_format || 'json'
      webhookSecretValue.value = s.alert_webhook_secret || ''
      smtpEnabledValue.value = s.smtp_enabled
      smtpHostValue.value = s.smtp_host || ''
      smtpUserValue.value = s.smtp_user || ''
      smtpPassValue.value = s.smtp_pass || ''
      smtpToValue.value = s.smtp_to || ''
      ddnsEnabledValue.value = s.ddns_enabled
      ddnsProviderValue.value = s.ddns_provider || 'cloudflare'
      ddnsCloudflareTokenValue.value = s.ddns_cloudflare_token || ''
      ddnsAliyunKeyValue.value = s.ddns_aliyun_access_key_id || ''
      ddnsAliyunSecretValue.value = s.ddns_aliyun_access_key_secret || ''
      ddnsDnspodIdValue.value = s.ddns_dnspod_secret_id || ''
      ddnsDnspodKeyValue.value = s.ddns_dnspod_secret_key || ''
      ddnsHuaweiKeyValue.value = s.ddns_huawei_access_key || ''
      ddnsHuaweiSecretValue.value = s.ddns_huawei_secret_key || ''
      ddnsDomainsText.value = (s.ddns_domains || []).join('\n')
      ddnsIpv6Value.value = s.ddns_enable_ipv6
      webEnabledValue.value = s.web_enabled ?? false
      webLanAccessValue.value = s.web_lan_access ?? false
      serviceBindValue.value = s.service_bind_address ?? ''
      void nextTick(() => { hydrating = false })
    }
  },
  { immediate: true, flush: 'sync' }
)

watch(languageValue, (lang) => {
  if (!hydrating) void settingsStore.setLanguage(lang)
})

watch(themeValue, (mode) => {
  if (!hydrating) void settingsStore.setTheme(mode)
})

watch(
  [closeActionValue, askOnCloseValue, githubProxyValue, proxyValue, autoCheckUpdateValue, acmeStagingValue, integerInputs, monitorCollectIntervalValue, monitorAnimationModeValue, monitorChartFpsValue, monitorHistoryWindowValue, monitorBackgroundIntervalValue, monitorReduceWhenHiddenValue, webhookUrlValue, webhookFormatValue, webhookSecretValue, smtpEnabledValue, smtpHostValue, smtpUserValue, smtpPassValue, smtpToValue, ddnsEnabledValue, ddnsProviderValue, ddnsCloudflareTokenValue, ddnsAliyunKeyValue, ddnsAliyunSecretValue, ddnsDnspodIdValue, ddnsDnspodKeyValue, ddnsHuaweiKeyValue, ddnsHuaweiSecretValue, ddnsDomainsText, ddnsIpv6Value, webEnabledValue, webLanAccessValue, serviceBindValue],
  () => {
    if (hydrating || settingsStore.restoring) return
    clearTimeout(saveTimer)
    saveTimer = setTimeout(save, 400)
  }
)

async function save() {
  if (!settingsStore.settings || settingsStore.restoring) return
  settingsStore.settings.close_window_action = closeActionValue.value
  settingsStore.settings.ask_on_close = askOnCloseValue.value
  settingsStore.settings.github_proxy_url = githubProxyValue.value
  settingsStore.settings.proxy_url = proxyValue.value
  settingsStore.settings.auto_check_update = autoCheckUpdateValue.value
  settingsStore.settings.acme_use_staging = acmeStagingValue.value
  const changes = validIntegerChanges(integerInputs)
  Object.assign(settingsStore.settings, changes)
  if (webPortTouched.value && changes.web_port !== undefined) settingsStore.settings.web_port_auto = false
  settingsStore.settings.monitor_collect_interval_ms = monitorCollectIntervalValue.value
  settingsStore.settings.monitor_animation_mode = monitorAnimationModeValue.value
  settingsStore.settings.monitor_chart_fps = monitorChartFpsValue.value
  settingsStore.settings.monitor_history_window_secs = monitorHistoryWindowValue.value
  settingsStore.settings.monitor_background_interval_ms = monitorBackgroundIntervalValue.value
  settingsStore.settings.monitor_reduce_when_hidden = monitorReduceWhenHiddenValue.value
  settingsStore.settings.alert_webhook_url = webhookUrlValue.value
  settingsStore.settings.alert_webhook_format = webhookFormatValue.value
  settingsStore.settings.alert_webhook_secret = webhookSecretValue.value
  settingsStore.settings.smtp_enabled = smtpEnabledValue.value
  settingsStore.settings.smtp_host = smtpHostValue.value
  settingsStore.settings.smtp_user = smtpUserValue.value
  settingsStore.settings.smtp_pass = smtpPassValue.value
  settingsStore.settings.smtp_to = smtpToValue.value
  settingsStore.settings.ddns_enabled = ddnsEnabledValue.value
  settingsStore.settings.ddns_provider = ddnsProviderValue.value
  settingsStore.settings.ddns_cloudflare_token = ddnsCloudflareTokenValue.value
  settingsStore.settings.ddns_aliyun_access_key_id = ddnsAliyunKeyValue.value
  settingsStore.settings.ddns_aliyun_access_key_secret = ddnsAliyunSecretValue.value
  settingsStore.settings.ddns_dnspod_secret_id = ddnsDnspodIdValue.value
  settingsStore.settings.ddns_dnspod_secret_key = ddnsDnspodKeyValue.value
  settingsStore.settings.ddns_huawei_access_key = ddnsHuaweiKeyValue.value
  settingsStore.settings.ddns_huawei_secret_key = ddnsHuaweiSecretValue.value
  settingsStore.settings.ddns_domains = ddnsDomainsText.value.split('\n')
    .map((x) => x.trim()).filter(Boolean)
  settingsStore.settings.ddns_enable_ipv6 = ddnsIpv6Value.value
  settingsStore.settings.web_enabled = webEnabledValue.value
  settingsStore.settings.web_lan_access = webLanAccessValue.value
  settingsStore.settings.service_bind_address = serviceBindValue.value
  await settingsStore.saveSettings()
}

async function testNotify() {
  if (smtpEnabledValue.value && !validInteger('smtp_port', integerInputs.smtp_port)) return
  if (!webhookUrlValue.value.trim() && !smtpEnabledValue.value) {
    notifyTestOk.value = false
    notifyTestResult.value = t('testNotifyNoChannel')
    return
  }
  notifyTesting.value = true
  notifyTestResult.value = t('testNotifySending')
  try {
    await save() // 先持久化当前输入，后端读的是 settings.json
    await invoke('test_alert_webhook')
    notifyTestOk.value = true
    notifyTestResult.value = t('testNotifyOk')
  } catch (e) {
    notifyTestOk.value = false
    notifyTestResult.value = String(e)
  } finally {
    notifyTesting.value = false
  }
}

async function syncDdns() {
  ddnsSyncing.value = true
  ddnsSyncResult.value = t('ddnsSyncing')
  try {
    await save() // 先持久化当前输入，后端读的是 settings.json
    ddnsSyncResult.value = await invoke<string>('sync_ddns_now')
    ddnsSyncOk.value = true
  } catch (e) {
    ddnsSyncOk.value = false
    ddnsSyncResult.value = String(e)
  } finally {
    ddnsSyncing.value = false
  }
}
</script>
