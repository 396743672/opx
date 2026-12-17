import { ref } from 'vue'

/**
 * 启动遮罩是否仍在显示。
 *
 * MainLayout 用 v-show 挂载：遮罩期间页面与图表已经存在，若 rAF 时钟照常排帧就是空转。
 * 由 App.vue 在设置加载完成后置 false；useScrollClock 据此暂停/恢复排帧。
 * 做成模块级单例是为了避免把布尔值一路透传到每个 LiveMetricChart 实例。
 */
export const appBooting = ref(true)
