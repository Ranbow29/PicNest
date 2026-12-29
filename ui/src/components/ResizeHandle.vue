<script setup>
// 拖拽调宽手柄：侧栏/详情通用（支持鼠标与数位笔 Pointer 事件）
const props = defineProps({ store: { type: String, required: true }, invert: { type: Boolean, default: false } })
import { onBeforeUnmount } from 'vue'
import { useLibrary } from '../stores/library'
const lib = useLibrary()

let startX = 0, startW = 0
let activePointerId = -1
let captureEl = null

function onDown(e) {
  if (e.button === 2 || (e.pointerType === 'mouse' && e.button !== 0)) return
  startX = e.clientX
  startW = props.store === 'sidebar' ? lib.sidebarWidth : lib.inspectorWidth
  activePointerId = typeof e.pointerId === 'number' ? e.pointerId : -1
  captureEl = e.currentTarget || null
  if (captureEl && activePointerId >= 0) {
    try { captureEl.setPointerCapture?.(activePointerId) } catch {}
  }
  window.addEventListener('pointermove', onMove)
  window.addEventListener('pointerup', onUp)
  window.addEventListener('pointercancel', onUp)
  document.documentElement.dataset.resizing = '1'
  lib.panelResizing = true
  document.body.style.cursor = 'col-resize'
  document.body.style.userSelect = 'none'
}
function onMove(e) {
  if (activePointerId >= 0 && typeof e.pointerId === 'number' && e.pointerId !== activePointerId) return
  const delta = e.clientX - startX
  const w = props.invert ? startW - delta : startW + delta
  ;(props.store === 'sidebar' ? lib.setSidebarWidth : lib.setInspectorWidth)(w, false)
}
function onUp(e) {
  if (e && activePointerId >= 0 && typeof e.pointerId === 'number' && e.pointerId !== activePointerId) return
  const wasActive = document.documentElement.dataset.resizing === '1'
  try {
    if (captureEl && activePointerId >= 0 && captureEl.hasPointerCapture?.(activePointerId)) {
      captureEl.releasePointerCapture(activePointerId)
    }
  } catch {}
  captureEl = null
  activePointerId = -1
  window.removeEventListener('pointermove', onMove)
  window.removeEventListener('pointerup', onUp)
  window.removeEventListener('pointercancel', onUp)
  delete document.documentElement.dataset.resizing
  lib.panelResizing = false
  if (wasActive) {
    if (props.store === 'sidebar') lib.setSidebarWidth(lib.sidebarWidth, true)
    else lib.setInspectorWidth(lib.inspectorWidth, true)
  }
  document.body.style.cursor = ''
  document.body.style.userSelect = ''
}
onBeforeUnmount(() => onUp())
</script>

<template>
  <div class="resize-handle" @pointerdown.prevent="onDown" />
</template>

<style scoped>
.resize-handle {
  width: 6px; flex: none; cursor: col-resize;
  touch-action: none;
  background: transparent; opacity: 0;
  transition: opacity 0.18s, background 0.18s;
}
.resize-handle:hover, .resize-handle:active {
  opacity: 1; background: var(--accent-weak);
  box-shadow: inset 1px 0 0 var(--accent);
}
.resize-handle:hover, .resize-handle:active { background: var(--accent-weak); }
</style>
