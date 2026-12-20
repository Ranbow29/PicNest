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

function closeMenu() {
  invoke('pin_menu_close').catch(() => {})
}

function onKeyDown(e) {
  if (e.key === 'Escape') {
    e.preventDefault()
    closeMenu()
  }
}

function applyCompanionState(p) {
  if (!p) return
  if (typeof p.pinId === 'number') pinId.value = p.pinId
  if (typeof p.flipX === 'boolean') flipX.value = p.flipX
  if (typeof p.grayscale === 'boolean') grayscale.value = p.grayscale
  if (p.throughHotkey) throughHotkey.value = String(p.throughHotkey)
}

onMounted(() => {
  window.addEventListener('keydown', onKeyDown)
  listen('picnest:pinmenu-state', (ev) => {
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
  window.removeEventListener('keydown', onKeyDown)
  if (typeof unlistenState === 'function') unlistenState()
})
</script>

<template>
  <div class="pinmenu-root" @contextmenu.prevent>
    <button class="pm-item" @click="dispatch('flip')">
      <span>水平镜像</span><b>{{ flipX ? '✓ H' : 'H' }}</b>
    </button>
    <button class="pm-item" @click="dispatch('grayscale')">
      <span>灰度观察</span><b>{{ grayscale ? '✓ G' : 'G' }}</b>
    </button>
    <button class="pm-item" :title="`按 ${throughHotkey} 或托盘解除`" @click="dispatch('through')">
      <span>鼠标穿透描图</span><b>T</b>
    </button>
    <button class="pm-item" @click="dispatch('reset')">
      <span>重置 100%</span><b>0</b>
    </button>
    <div class="pm-sep" />
    <button class="pm-item" @click="dispatch('copy')">
      <span>复制图片</span><b>Ctrl+C</b>
    </button>
    <button class="pm-item" @click="dispatch('save_to_picnest')">
      <span>入库 PicNest</span><b>Ctrl+↵</b>
    </button>
    <button class="pm-item" @click="dispatch('save_as')">
      <span>另存为 PNG…</span><b>Ctrl+S</b>
    </button>
    <div class="pm-sep" />
    <button class="pm-item danger" @click="dispatch('close')">
      <span>关闭此贴图</span><b>Esc</b>
    </button>
    <button class="pm-item danger" @click="dispatch('close_all')">
      <span>关闭全部贴图</span><b />
    </button>
  </div>
</template>

<style scoped>
.pinmenu-root {
  position: fixed;
  inset: 0;
  width: 100vw;
  height: 100vh;
  overflow: hidden;
  box-sizing: border-box;
  padding: 5px;
  background: #14161b;
  border: 1px solid rgba(255, 255, 255, 0.16);
  display: flex;
  flex-direction: column;
  justify-content: center;
  gap: 1px;
  user-select: none;
  font-family: 'Segoe UI', 'Microsoft YaHei', sans-serif;
}
.pm-item {
  width: 100%;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: #e4e9f2;
  font-size: 11.5px;
  line-height: 16px;
  padding: 5px 8px;
  cursor: pointer;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  text-align: left;
  white-space: nowrap;
}
.pm-item b {
  font-weight: 500;
  font-size: 10.5px;
  color: #8f98a8;
  font-family: Consolas, monospace;
}
.pm-item:hover {
  background: rgba(79, 163, 255, 0.22);
  color: #fff;
}
.pm-item.danger:hover {
  background: rgba(229, 72, 77, 0.28);
  color: #ffb4b6;
}
.pm-sep {
  height: 1px;
  background: rgba(255, 255, 255, 0.1);
  margin: 3px 4px;
}
</style>
