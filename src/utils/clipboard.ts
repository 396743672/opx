// 复制到剪贴板：Web 非安全上下文（http://<局域网IP>:17580）没有 navigator.clipboard，
// 回退 execCommand('copy')。两条路都失败时返回 false，调用方提示手动选择，不静默无反应。
export async function copyText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text)
      return true
    }
  } catch {
    /* 非安全上下文无 clipboard API，走兜底 */
  }
  try {
    const ta = document.createElement('textarea')
    ta.value = text
    ta.style.position = 'fixed'
    ta.style.opacity = '0'
    document.body.appendChild(ta)
    ta.select()
    const ok = document.execCommand('copy')
    document.body.removeChild(ta)
    return ok
  } catch {
    return false
  }
}
