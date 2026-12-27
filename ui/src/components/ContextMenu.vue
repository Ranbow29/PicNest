<script setup>
import { computed, ref, watch, nextTick } from 'vue'
import { useLibrary } from '../stores/library'
import { api } from '../api'
import { isTextPath, isVideoPath } from '../lib/fileKinds'

const lib = useLibrary()
const menu = computed(() => lib.contextMenu)
const menuEl = ref(null)
const menuW = ref(230)
const menuH = ref(360)

/* 视口边界动态钳制定位：根据菜单实际尺寸自适应翻转，绝不超出窗体边界遮挡按钮 */
const pos = computed(() => {
  const x = menu.value.x ?? 0
  const y = menu.value.y ?? 0
  const w = menuW.value || 230
  const h = menuH.value || 360
  const winW = window.innerWidth || 800
  const winH = window.innerHeight || 600

  let left = x
  if (left + w > winW - 12) {
    left = Math.max(12, left - w)
  }
  left = Math.max(12, Math.min(left, winW - w - 12))

  let top = y
  if (top + h > winH - 12) {
    top = Math.max(12, y - h)
  }
  top = Math.max(12, Math.min(top, winH - h - 12))

  return {
    left: left + 'px',
    top: top + 'px',
  }
})

watch(() => menu.value.open, async (open) => {
  if (open) {
    await nextTick()
    if (menuEl.value) {
      menuW.value = menuEl.value.offsetWidth || 230
      menuH.value = menuEl.value.offsetHeight || 360
    }
  }
})

/* 图片所在文件夹（库根散图 rel=''）；查重与设封面共用 */
function imageRelInfo() {
  const p = menu.value.image?.file_path || ''
  const root = lib.activeRoot || lib.roots.find((r) => p.toLowerCase().startsWith(String(r.path || '').toLowerCase()))
  let rel = ''
  if (root?.path) {
    const rp = String(root.path).replace(/\//g, '\\').replace(/\\+$/, '')
    const pp = String(p).replace(/\//g, '\\')
    if (pp.toLowerCase().startsWith(rp.toLowerCase() + '\\')) {
      rel = pp.slice(rp.length + 1).split('\\').slice(0, -1).join('/')
    }
  }
  return { root, rel }
}
/* 图片右键查重：扫图片所在文件夹（库根散图=全库），入口不再只藏在文件夹菜单里 */
function dupForImage() {
  const { root, rel } = imageRelInfo()
  lib.openDupFinder(root?.id ?? lib.activeRootId, rel)
}
function setAsFolderCover() {
  const im = menu.value.image
  if (im) lib.setFolderCover(im.file_path, im.thumbnail_path)
}

const items = computed(() => {
  if (!menu.value.image) return []
  const nSel = lib.selectedPaths.length
  const relInfo = imageRelInfo()
  const folderHasCover = !!relInfo.rel && !!lib.dirMemory[relInfo.rel]?.cover
  if (lib.view === 'trash') {
    return [
      { key: 'restore', label: nSel > 1 ? `还原到原文件夹（${nSel} 张）` : '还原到原文件夹', run: () => lib.restoreSelectedFromTrash() },
      { key: 'reveal', label: '在文件管理器打开', run: () => lib.reveal(menu.value.image.file_path) },
      { sep: true },
      { key: 'purge', label: nSel > 1 ? `彻底删除（${nSel} 张，丢回收站）` : '彻底删除（丢回收站）', danger: true, run: () => lib.purgeSelectedFromTrash() },
    ]
  }
  return [
    { key: 'reveal', label: '在文件管理器打开', run: () => lib.reveal(menu.value.image.file_path) },
    {
      key: 'brief',
      label: (lib.brief.open ? '✓ ' : '') + '简报模式',
      run: () => (lib.brief.open ? lib.closeBrief() : lib.openBrief(menu.value.image.file_path)),
    },
    ...(!isTextPath(menu.value.image.file_path) && !isVideoPath(menu.value.image.file_path) ? [{
      key: 'pinDesktop',
      label: '📌 置顶贴图到桌面',
      run: async () => {
        const p = menu.value.image?.file_path
        if (!p) return
        try {
          const r = await api.pinFromFile(p)
          if (r?.ok) lib.showNote?.('已置顶贴图到桌面（Alt+滚轮调透明 / T 穿透描图）')
          else if (r?.error) lib.showNote?.(r.error)
        } catch {}
      },
    }] : []),
    { key: 'gray', label: (lib.grayscaleMode ? '✓ ' : '') + '黑白预览', run: () => lib.toggleGrayscale() },
    { key: 'copy', label: '复制', run: () => {
      const path = menu.value.image.file_path
      const paths = (lib.selectedPaths.length > 1 && lib.selectedPaths.includes(path))
        ? lib.selectedPaths.slice()
        : [path]
      lib.copyFiles(paths)
    } },
    ...(lib.clipboard?.kind && lib.currentDirRel ? [{
      key: 'paste', label: '粘贴到当前文件夹',
      run: () => lib.paste({ rootId: lib.activeRootId, rel: lib.currentDirRel }),
    }] : []),
    { key: 'copypath', label: '复制文件路径', run: async () => { try { await navigator.clipboard.writeText(menu.value.image.file_path) } catch {} } },
    ...(relInfo.rel ? [{
      key: 'cover',
      label: (folderHasCover ? '✓ ' : '') + '设为文件夹封面',
      run: () => (folderHasCover ? lib.clearFolderCover(relInfo.rel) : setAsFolderCover()),
    }] : []),
    { key: 'visualSearch', label: nSel > 1 ? `以图找图（${nSel} 张排队，Shift+S）` : '以图找图（Shift+S）', run: () => lib.openVisualSearchForSelected() },
    { key: 'dupes', label: '查找重复…', run: dupForImage },
    { key: 'uncat', label: nSel > 1 ? `移入未分类（${nSel} 张）` : '移入未分类', run: () => {
      const path = menu.value.image.file_path
      const paths = (lib.selectedPaths.length > 1 && lib.selectedPaths.includes(path))
        ? lib.selectedPaths.slice()
        : [path]
      lib.moveToUncategorized(paths)
    } },
    { sep: true },
    { key: 'del', label: nSel > 1 ? `丢到回收站（${nSel} 张）` : '丢到回收站', danger: true, run: () => lib.delSelected() },
  ]
})

function run(item) {
  item.run?.()
  if (!item.sep) lib.closeContextMenu()
}
function onLeave() { lib.closeContextMenu() }
</script>

<template>
  <Teleport to="body">
    <div v-if="menu.open" class="menu-layer" @click="onLeave" @contextmenu.prevent="onLeave">
      <div ref="menuEl" class="menu glass-card" :style="pos">
        <button
          v-for="(it, i) in items" :key="i"
          class="mi" :class="{ danger: it.danger, sep: it.sep }"
          @click.stop="it.sep ? null : run(it)"
        >
          <span v-if="it.sep" class="sep-line" />
          <template v-else>{{ it.label }}</template>
        </button>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.menu-layer { position: fixed; inset: 0; z-index: 900; }
.glass-card {
  position: fixed; min-width: 200px; padding: 5px;
  background: var(--panel-strong); backdrop-filter: blur(var(--blur));
  border: 1px solid var(--border); border-radius: 12px; box-shadow: var(--shadow);
  animation: pop .14s ease;
  max-height: calc(100vh - 20px); overflow-y: auto; scrollbar-width: none;
}
.glass-card::-webkit-scrollbar { display: none; }
@keyframes pop { from { transform: scale(.96); opacity: 0; } to { transform: none; opacity: 1; } }
.mi {
  display: block; width: 100%; border: none; background: transparent;
  padding: 8px 12px; border-radius: 8px; text-align: left;
  color: var(--text); font-size: 12.5px; cursor: pointer;
  transition: background .12s;
}
.mi:hover { background: var(--accent-weak); }
.mi.danger { color: #d24b4b; }
.mi.danger:hover { background: rgba(210, 75, 75, 0.12); }
.sep-line { display: block; height: 1px; margin: 4px 2px; background: var(--border); }
</style>
