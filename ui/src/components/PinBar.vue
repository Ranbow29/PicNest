<script setup>
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

const pinId = ref(null)
const flipX = ref(false)
const grayscale = ref(false)
const throughHotkey = ref('Alt+Shift+P')

let unlistenState = null

function dispatch(cmd) {
  invoke('pin_dispatch_cmd', { pinId: pinId.value, cmd }).catch(() => {})
}

function onSelfHover(hovered) {
  invoke('pin_bar_self_hover', { hovered: !!hovered }).catch(() => {})
}

function applyCompanionState(p) {
  if (!p) return
  if (typeof p.pinId === 'number') pinId.value = p.pinId
  if (typeof p.flipX === 'boolean') flipX.value = p.flipX
  if (typeof p.grayscale === 'boolean') grayscale.value = p.grayscale
  if (p.throughHotkey) throughHotkey.value = String(p.throughHotkey)
}

onMounted(() => {
  listen('picnest:pinbar-state', (ev) => {
    applyCompanionState(ev?.payload)
  })
    .then((fn) => {
      unlistenState = fn
    })
    .catch(() => {})
  invoke('pin_companion_get_state')
    .then((res) => {
      if (res?.ok) applyCompanionState(res)
    })
    .catch(() => {})
})

onBeforeUnmount(() => {
  if (typeof unlistenState === 'function') unlistenState()
})
</script>

<template>
  <div
    class="pinbar-root"
    @pointerenter="onSelfHover(true)"
    @pointerleave="onSelfHover(false)"
    @contextmenu.prevent
  >
    <button class="pb-btn" :class="{ on: flipX }" title="水平镜像 (H)" @click="dispatch('flip')">⇄</button>
    <button class="pb-btn" :class="{ on: grayscale }" title="灰度观察 (G)" @click="dispatch('grayscale')">◐</button>
    <button class="pb-btn txt" :title="`鼠标穿透描图 (T · 按 ${throughHotkey} 解除)`" @click="dispatch('through')">穿透</button>
    <button class="pb-btn" title="降低透明度 (Alt+滚轮)" @click="dispatch('opacity_down')">−</button>
    <button class="pb-btn" title="提高透明度 (Alt+滚轮)" @click="dispatch('opacity_up')">+</button>
    <i class="pb-sep" />
    <button class="pb-btn txt" title="复制 (Ctrl+C)" @click="dispatch('copy')">复制</button>
    <button class="pb-btn txt gold" title="入库 PicNest (Ctrl+Enter)" @click="dispatch('save_to_picnest')">入库</button>
    <button class="pb-btn close" title="关闭贴图 (Esc / 双击)" @click="dispatch('close')">✕</button>
  </div>
</template>

<style scoped>
.pinbar-root {
  position: fixed;
  inset: 0;
  width: 100vw;
  height: 100vh;
  overflow: hidden;
  box-sizing: border-box;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 2px;
  padding: 0 5px;
  background: #14161b;
  border: 1px solid rgba(255, 255, 255, 0.15);
  user-select: none;
  touch-action: none;
  font-family: 'Segoe UI', 'Microsoft YaHei', sans-serif;
}
.pb-sep {
  width: 1px;
  height: 13px;
  background: rgba(255, 255, 255, 0.16);
  margin: 0 2px;
}
.pb-btn {
  height: 21px;
  min-width: 21px;
  padding: 0 4px;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: #dbe2ee;
  font-size: 12px;
  cursor: pointer;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  white-space: nowrap;
  transition: background 0.12s, color 0.12s;
}
.pb-btn.txt {
  font-size: 11px;
  padding: 0 6px;
}
.pb-btn:hover {
  background: rgba(255, 255, 255, 0.16);
  color: #fff;
}
.pb-btn.on {
  background: rgba(79, 163, 255, 0.28);
  color: #7cc0ff;
}
.pb-btn.gold {
  color: #eec887;
}
.pb-btn.close:hover {
  background: #e5484d;
  color: #fff;
}
</style>
