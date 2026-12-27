import { ref } from 'vue'

/**
 * 全局窗口活性状态机：
 * 追踪窗口是否可见且拥有焦点（主人在 CSP / Blender / ComfyUI 创作或切后台时为 false）。
 * 同步写入 `:root[data-app-active="1"|"0"]`，让 CSS 动画、像素伴侣、悬停视频与轮播在后台瞬间归零功耗。
 */
function computeActive() {
  if (typeof document === 'undefined') return true
  if (document.visibilityState === 'hidden' || document.hidden) return false
  if (typeof document.hasFocus === 'function') {
    return document.hasFocus()
  }
  return true
}

export const appActive = ref(computeActive())

function syncActivity() {
  const next = computeActive()
  appActive.value = next
  if (typeof document !== 'undefined' && document.documentElement) {
    document.documentElement.dataset.appActive = next ? '1' : '0'
  }
}

let initialized = false
export function initAppActivity() {
  if (initialized || typeof window === 'undefined' || typeof document === 'undefined') return
  initialized = true
  syncActivity()
  window.addEventListener('focus', syncActivity)
  window.addEventListener('blur', syncActivity)
  document.addEventListener('visibilitychange', syncActivity)
}

initAppActivity()
