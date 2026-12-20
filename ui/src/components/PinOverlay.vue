<script setup>
import { computed, onBeforeUnmount, onMounted, reactive, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

const info = reactive({
  id: 0,
  width: 200,
  height: 200,
  scaleFactor: 1,
  pngUrl: '',
})

const opacity = ref(1)
const flipX = ref(false)
const grayscale = ref(false)
const clickThrough = ref(false)
const throughHotkey = ref('Alt+Shift+P')
const isDragging = ref(false)
const hudText = ref('')

let hudTimer = 0
let readySent = false
let unlistenThrough = null
let unlistenThroughHotkey = null
let unlistenDragState = null
let unlistenViewState = null

let dragPointerId = -1
let dragCaptureEl = null
let dragTracksLbutton = false
let dragIsPen = false
let dragStartMs = 0
let dragSeq = 0
let lastPointerDownMs = 0
let lastScreenX = 0
let lastScreenY = 0
let penAnchorClientX = 0
let penAnchorClientY = 0
let penDeltaInFlight = false
let penMoveDoneTs = 0
let penUseEventTs = false
let penTsOffset = 0
let dragCursorActive = false
let didMoveDuringDrag = false
let lastDragMovedAt = 0
let dragBeginPromise = null

let zoomInFlight = false
let pendingZoomFactor = 1
let zoomAnchorRx = 0.5
let zoomAnchorRy = 0.5

function flashHud(msg, ms = 1300) {
  if (!msg) return
  hudText.value = msg
  if (hudTimer) clearTimeout(hudTimer)
  hudTimer = setTimeout(() => {
    hudText.value = ''
  }, ms)
}

function applyThroughUiState(enabled) {
  const next = !!enabled
  if (clickThrough.value === next) return
  clickThrough.value = next
  if (next) {
    flashHud(`鼠标穿透已开 · 按 ${throughHotkey.value} 切换 / 托盘可解除`, 2400)
  } else {
    flashHud('已解除鼠标穿透 ✓', 1400)
  }
}

async function markReady() {
  if (readySent) return
  readySent = true
  try {
    await invoke('pin_ready')
  } catch {}
}

const imgStyle = computed(() => ({
  transform: flipX.value ? 'scaleX(-1)' : 'none',
  filter: grayscale.value ? 'grayscale(1)' : 'none',
}))

function dispatchPinCmd(cmd) {
  invoke('pin_dispatch_cmd', { pinId: info.id || null, cmd }).catch(() => {})
}

async function flushZoom() {
  if (zoomInFlight) return
  zoomInFlight = true
  try {
    while (Math.abs(pendingZoomFactor - 1) > 1e-4) {
      const f = pendingZoomFactor
      pendingZoomFactor = 1
      const res = await invoke('pin_zoom_by', {
        factor: f,
        anchorRx: zoomAnchorRx,
        anchorRy: zoomAnchorRy,
      })
      if (res?.percent) {
        flashHud(`${res.percent}%`)
      }
    }
  } catch {} finally {
    zoomInFlight = false
    if (Math.abs(pendingZoomFactor - 1) > 1e-4) {
      flushZoom()
    }
  }
}

function queueZoomBy(factor, rx, ry) {
  pendingZoomFactor *= factor
  zoomAnchorRx = Math.max(0, Math.min(1, Number.isFinite(rx) ? rx : 0.5))
  zoomAnchorRy = Math.max(0, Math.min(1, Number.isFinite(ry) ? ry : 0.5))
  flushZoom()
}

async function applyOpacity(nextAlpha) {
  opacity.value = Math.max(0.2, Math.min(1.0, Number(nextAlpha.toFixed(2))))
  try {
    await invoke('pin_set_opacity', { alpha: opacity.value })
  } catch {}
  flashHud(`透明度 ${Math.round(opacity.value * 100)}%`)
}

function closePin() {
  dispatchPinCmd('close')
}

function detachDragListeners() {
  window.removeEventListener('pointermove', onWindowPointerMove)
  window.removeEventListener('pointerup', onWindowPointerUp)
  window.removeEventListener('mouseup', onWindowPointerUp)
  window.removeEventListener('pointercancel', onWindowPointerCancel)
  window.removeEventListener('blur', onWindowBlur)
  penDeltaInFlight = false
  penMoveDoneTs = 0
  dragCursorActive = false
}

async function sendPenAnchorDelta(dx, dy, mySeq) {
  if (penDeltaInFlight) return
  penDeltaInFlight = true
  try {
    const res = await invoke('pin_drag_delta', { dx, dy }).catch(() => null)
    penMoveDoneTs = performance.now()
    if (mySeq === dragSeq && res?.cursorActive) {
      dragCursorActive = true
    }
  } finally {
    penDeltaInFlight = false
  }
}

async function finishDrag(reason = 'unknown') {
  if (!isDragging.value && !dragBeginPromise) return
  if (didMoveDuringDrag) lastDragMovedAt = Date.now()
  isDragging.value = false
  dragTracksLbutton = false
  dragSeq += 1
  const capEl = dragCaptureEl
  const capPid = dragPointerId
  detachDragListeners()
  dragCaptureEl = null
  dragPointerId = -1
  dragIsPen = false
  didMoveDuringDrag = false
  try {
    if (capEl && capPid >= 0 && capEl.hasPointerCapture?.(capPid)) {
      capEl.releasePointerCapture(capPid)
    }
  } catch {}
  const pendingBegin = dragBeginPromise
  dragBeginPromise = null
  if (pendingBegin) {
    try {
      const res = await pendingBegin
      if (res && !res.dragging) return
    } catch {}
  }
  try {
    await invoke('pin_drag_end', { reason })
  } catch {}
}

function onWindowPointerMove(e) {
  if (!isDragging.value) return
  if (typeof e?.pointerId === 'number' && dragPointerId >= 0 && e.pointerId !== dragPointerId) return
  if (dragIsPen && !dragTracksLbutton && Date.now() - dragStartMs >= 60) {
    if (e.buttons === 0 && (typeof e.pressure !== 'number' || e.pressure === 0)) {
      finishDrag('hover_release')
      return
    }
  }
  if (dragIsPen) {
    const cx = Number(e?.clientX)
    const cy = Number(e?.clientY)
    if (Number.isFinite(cx) && Number.isFinite(cy)) {
      const errX = cx - penAnchorClientX
      const errY = cy - penAnchorClientY
      if (Math.abs(errX) >= 2 || Math.abs(errY) >= 2) {
        didMoveDuringDrag = true
      }
      const penContact = e.buttons !== 0 || (typeof e.pressure === 'number' && e.pressure > 0)
      const evNow = penUseEventTs && Number.isFinite(Number(e?.timeStamp)) && Number(e.timeStamp) > 0
        ? Number(e.timeStamp) + penTsOffset
        : performance.now()
      if (!dragCursorActive && penContact && !penDeltaInFlight && evNow > penMoveDoneTs) {
        const dpr = Math.max(1, window.devicePixelRatio || 1)
        const dx = Math.round(errX * dpr)
        const dy = Math.round(errY * dpr)
        if (dx !== 0 || dy !== 0) {
          sendPenAnchorDelta(dx, dy, dragSeq)
        }
      }
    }
    return
  }
  const sx = Number(e?.screenX)
  const sy = Number(e?.screenY)
  if (Number.isFinite(sx) && Number.isFinite(sy)) {
    if (sx !== lastScreenX || sy !== lastScreenY) {
      lastScreenX = sx
      lastScreenY = sy
      didMoveDuringDrag = true
    }
  }
}

function onWindowPointerUp(e) {
  if (!isDragging.value) return
  if (typeof e?.pointerId === 'number' && dragPointerId >= 0 && e.pointerId !== dragPointerId) return
  finishDrag(e?.type || 'pointerup')
}

function onWindowPointerCancel(e) {
  if (!isDragging.value) return
  if (typeof e?.pointerId === 'number' && dragPointerId >= 0 && e.pointerId !== dragPointerId) return
  finishDrag('pointercancel')
}

function onWindowBlur() {
  if (isDragging.value && dragIsPen) {
    finishDrag('blur')
  }
}

function startDrag(e, fromMouseFallback = false) {
  if (fromMouseFallback && Date.now() - lastPointerDownMs < 120) return
  if (!fromMouseFallback) lastPointerDownMs = Date.now()
  if (e.button === 2 || e.button === 5) return
  if (fromMouseFallback && e.button !== 0) return
  if (!fromMouseFallback && e.pointerType === 'mouse' && e.button !== 0) return
  e.preventDefault()
  if (isDragging.value) {
    finishDrag('restart_prev')
    return
  }
  const isPen = !fromMouseFallback && (e.pointerType === 'pen' || e.pointerType === 'touch')
  const dragAll = !!e.shiftKey
  dragSeq += 1
  const mySeq = dragSeq
  isDragging.value = true
  dragTracksLbutton = false
  dragIsPen = isPen
  dragCursorActive = false
  penDeltaInFlight = false
  penMoveDoneTs = 0
  dragStartMs = Date.now()
  didMoveDuringDrag = false
  lastScreenX = Number.isFinite(Number(e.screenX)) ? Number(e.screenX) : 0
  lastScreenY = Number.isFinite(Number(e.screenY)) ? Number(e.screenY) : 0
  penAnchorClientX = Number.isFinite(Number(e.clientX)) ? Number(e.clientX) : 0
  penAnchorClientY = Number.isFinite(Number(e.clientY)) ? Number(e.clientY) : 0
  const rawTs = Number(e?.timeStamp)
  const nowTs = performance.now()
  penUseEventTs = Number.isFinite(rawTs) && rawTs > 0 && Math.abs(nowTs - rawTs) < 500
  penTsOffset = penUseEventTs ? nowTs - rawTs : 0
  dragPointerId = !fromMouseFallback && typeof e.pointerId === 'number' ? e.pointerId : -1
  dragCaptureEl = !fromMouseFallback ? e.currentTarget || null : null
  if (dragCaptureEl && dragPointerId >= 0) {
    try {
      dragCaptureEl.setPointerCapture?.(dragPointerId)
    } catch {}
  }
  window.addEventListener('pointermove', onWindowPointerMove, { passive: true })
  window.addEventListener('pointerup', onWindowPointerUp)
  window.addEventListener('mouseup', onWindowPointerUp)
  window.addEventListener('pointercancel', onWindowPointerCancel)
  window.addEventListener('blur', onWindowBlur)
  const p = invoke('pin_drag_begin', { isPen, dragAll })
    .then((res) => {
      if (mySeq !== dragSeq) return res
      if (!res?.ok || !res.dragging) {
        isDragging.value = false
        dragTracksLbutton = false
        dragIsPen = false
        detachDragListeners()
        dragCaptureEl = null
        dragPointerId = -1
      } else {
        isDragging.value = true
        dragTracksLbutton = !!res.tracksLbutton
        if (Number(res.groupCount) > 1) {
          flashHud(`联动拖动全部 ${res.groupCount} 张贴图`, 1200)
        }
      }
      return res
    })
    .catch(() => {
      if (mySeq === dragSeq) {
        isDragging.value = false
        dragTracksLbutton = false
        dragIsPen = false
        detachDragListeners()
        dragCaptureEl = null
        dragPointerId = -1
      }
      return null
    })
  dragBeginPromise = p
}

function onPointerDown(e) {
  if (e.button === 2) return
  if (clickThrough.value) return
  startDrag(e, false)
}

function onMouseDownFallback(e) {
  if (e.button === 2 || clickThrough.value) return
  if (e.button !== 0 || Date.now() - lastPointerDownMs < 120 || isDragging.value) return
  startDrag(e, true)
}

function onRootPointerEnter() {
  if (clickThrough.value || isDragging.value) return
  invoke('pin_bar_hover', { active: true }).catch(() => {})
}

function onRootPointerLeave() {
  invoke('pin_bar_hover', { active: false }).catch(() => {})
}

function onDoubleClick() {
  if (didMoveDuringDrag || Date.now() - lastDragMovedAt < 350) return
  closePin()
}

function onContextMenu(e) {
  e.preventDefault()
  if (isDragging.value) {
    finishDrag('contextmenu')
    return
  }
  if (clickThrough.value) return
  invoke('pin_menu_open', {
    clientX: Number(e?.clientX) || 0,
    clientY: Number(e?.clientY) || 0,
  }).catch(() => {})
}

function onWheel(e) {
  if (e.altKey) {
    const step = e.deltaY < 0 ? 0.07 : -0.07
    applyOpacity(opacity.value + step)
    return
  }
  const factor = e.deltaY < 0 ? 1.07 : 1 / 1.07
  const rx = isDragging.value ? 0.5 : e.clientX / Math.max(1, window.innerWidth || 1)
  const ry = isDragging.value ? 0.5 : e.clientY / Math.max(1, window.innerHeight || 1)
  queueZoomBy(factor, rx, ry)
}

function onKeyDown(e) {
  if (e.key === 'Escape') {
    e.preventDefault()
    if (isDragging.value) {
      finishDrag('escape')
      return
    }
    closePin()
    return
  }
  if (!e.ctrlKey && !e.metaKey && !e.altKey) {
    const k = String(e.key || '').toLowerCase()
    if (k === 'h') {
      e.preventDefault()
      dispatchPinCmd('flip')
      return
    }
    if (k === 'g') {
      e.preventDefault()
      dispatchPinCmd('grayscale')
      return
    }
    if (k === 't') {
      e.preventDefault()
      dispatchPinCmd('through')
      return
    }
    if (k === '0' || k === '1') {
      e.preventDefault()
      dispatchPinCmd('reset')
      return
    }
  }
  if ((e.ctrlKey || e.metaKey) && !e.altKey) {
    const lk = String(e.key || '').toLowerCase()
    if (lk === 'c') {
      e.preventDefault()
      dispatchPinCmd('copy')
      return
    }
    if (lk === 's') {
      e.preventDefault()
      dispatchPinCmd('save_as')
      return
    }
    if (e.key === 'Enter') {
      e.preventDefault()
      dispatchPinCmd('save_to_picnest')
    }
  }
}

onMounted(async () => {
  window.addEventListener('keydown', onKeyDown)
  listen('picnest:pin-through', (ev) => {
    if (ev?.payload?.fromSelf) return
    applyThroughUiState(!!ev?.payload?.enabled)
  }).then((fn) => {
    unlistenThrough = fn
  }).catch(() => {})
  listen('picnest:through-hotkey-changed', (ev) => {
    const hk = String(ev?.payload?.hotkey || '').trim()
    if (hk) throughHotkey.value = hk
  }).then((fn) => {
    unlistenThroughHotkey = fn
  }).catch(() => {})
  listen('picnest:pin-drag-state', (ev) => {
    const dragging = !!ev?.payload?.dragging
    if (dragging) {
      if (isDragging.value) {
        dragTracksLbutton = !!ev?.payload?.tracksLbutton
      }
      return
    }
    isDragging.value = false
    dragTracksLbutton = false
    detachDragListeners()
    dragPointerId = -1
    dragCaptureEl = null
    dragIsPen = false
    didMoveDuringDrag = false
  }).then((fn) => {
    unlistenDragState = fn
  }).catch(() => {})
  listen('picnest:pin-view-state', (ev) => {
    const p = ev?.payload || {}
    if (typeof p.flipX === 'boolean') flipX.value = p.flipX
    if (typeof p.grayscale === 'boolean') grayscale.value = p.grayscale
    if (Number.isFinite(Number(p.opacity))) opacity.value = Number(p.opacity)
    if (typeof p.clickThrough === 'boolean') applyThroughUiState(p.clickThrough)
    if (p.hud) flashHud(String(p.hud))
  }).then((fn) => {
    unlistenViewState = fn
  }).catch(() => {})
  try {
    const res = await invoke('pin_get_info')
    if (!res?.ok || !res.pngUrl) {
      closePin()
      return
    }
    info.id = Number(res.id || 0)
    info.width = Math.max(40, Number(res.width || 200))
    info.height = Math.max(40, Number(res.height || 200))
    info.scaleFactor = Number(res.scaleFactor || 1)
    info.pngUrl = String(res.pngUrl)
    flipX.value = !!res.flipX
    grayscale.value = !!res.grayscale
    if (res.throughHotkey) throughHotkey.value = String(res.throughHotkey)
    if (Number.isFinite(Number(res.opacity))) opacity.value = Number(res.opacity)
    if (res.clickThrough) applyThroughUiState(true)
  } catch {
    closePin()
  }
})

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeyDown)
  detachDragListeners()
  if (typeof unlistenThrough === 'function') unlistenThrough()
  if (typeof unlistenThroughHotkey === 'function') unlistenThroughHotkey()
  if (typeof unlistenDragState === 'function') unlistenDragState()
  if (typeof unlistenViewState === 'function') unlistenViewState()
  if (hudTimer) clearTimeout(hudTimer)
})
</script>

<template>
  <div
    class="pin-root"
    :class="{ 'is-through': clickThrough }"
    @pointerdown="onPointerDown"
    @mousedown="onMouseDownFallback"
    @pointerenter="onRootPointerEnter"
    @pointerleave="onRootPointerLeave"
    @dragstart.prevent
    @dblclick.stop="onDoubleClick"
    @wheel.prevent="onWheel"
    @contextmenu="onContextMenu"
  >
    <img
      v-if="info.pngUrl"
      :src="info.pngUrl"
      class="pin-img"
      :style="imgStyle"
      draggable="false"
      alt=""
      @load="markReady"
      @error="closePin"
    />

    <div v-if="hudText" class="pin-hud">{{ hudText }}</div>
  </div>
</template>

<style scoped>
.pin-root {
  position: fixed;
  inset: 0;
  overflow: hidden;
  background: #14161a;
  user-select: none;
  touch-action: none;
  -webkit-user-drag: none;
  cursor: grab;
  box-shadow: inset 0 0 0 1.5px rgba(79, 163, 255, 0.55);
  font-family: 'Segoe UI', 'Microsoft YaHei', sans-serif;
}
.pin-root.is-through {
  box-shadow: inset 0 0 0 1.5px rgba(255, 203, 71, 0.58);
}
.pin-root:active {
  cursor: grabbing;
}
.pin-img {
  width: 100%;
  height: 100%;
  display: block;
  object-fit: fill;
  pointer-events: none;
  transition: transform 0.12s ease, filter 0.12s ease;
}
.pin-hud {
  position: fixed;
  left: 50%;
  bottom: 10px;
  transform: translateX(-50%);
  z-index: 6;
  padding: 3px 10px;
  border-radius: 999px;
  background: rgba(16, 18, 22, 0.88);
  border: 1px solid rgba(255, 255, 255, 0.14);
  color: #f0f4fa;
  font-size: 11px;
  white-space: nowrap;
  pointer-events: none;
}
</style>
