<script setup>
// WebGL2 零重绘低延迟 GPU 纹理舞台（支持单纹理 / 2048px 自动分块、硬件 Mipmap + 各向异性过滤、
// alpha:false + desynchronized:true 低延迟通道、旋转/翻转/黑白直进 Shader；无 WebGL2 时自动降级 GPU <img>）
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { getDecodedImage, decodeIntoPool } from '../lib/previewPreload'

const props = defineProps({
  previewSrc: { type: String, default: '' },
  fullSrc: { type: String, default: '' },
  fallbackSrc: { type: String, default: '' },
  width: { type: Number, default: 0 },
  height: { type: Number, default: 0 },
  scale: { type: Number, default: 1 },
  tx: { type: Number, default: 0 },
  ty: { type: Number, default: 0 },
  rot: { type: Number, default: 0 },
  flopX: { type: Boolean, default: false },
  grayscale: { type: Boolean, default: false },
  bgColor: { type: String, default: '' },
  useFull: { type: Boolean, default: false },
  fitMode: { type: Boolean, default: false },
})
const emit = defineEmits(['error'])

const RAW_DRAW_MIN_MS = 3.5

const VERT_SRC = `#version 300 es
precision highp float;
in vec2 a_quad;
uniform vec4 u_tileRect;
uniform vec2 u_imgSize;
uniform vec2 u_stageSize;
uniform vec2 u_translate;
uniform float u_scale;
uniform float u_rotCos;
uniform float u_rotSin;
uniform float u_flopX;
out vec2 v_uv;
void main() {
  v_uv = a_quad;
  vec2 p = u_tileRect.xy + a_quad * u_tileRect.zw - u_imgSize * 0.5;
  if (u_flopX > 0.5) p.x = -p.x;
  vec2 pr = vec2(p.x * u_rotCos - p.y * u_rotSin, p.x * u_rotSin + p.y * u_rotCos);
  vec2 sc = pr * u_scale + u_translate;
  vec2 ndc = vec2(sc.x / (u_stageSize.x * 0.5), -sc.y / (u_stageSize.y * 0.5));
  gl_Position = vec4(ndc, 0.0, 1.0);
}
`

const FRAG_SRC = `#version 300 es
precision highp float;
in vec2 v_uv;
uniform sampler2D u_tex;
uniform vec3 u_bgColor;
uniform float u_gray;
out vec4 outColor;
void main() {
  vec4 c = texture(u_tex, v_uv);
  vec3 imgRgb = c.rgb;
  if (u_gray > 0.5) {
    float luma = dot(imgRgb, vec3(0.2126, 0.7152, 0.0722));
    imgRgb = vec3(luma);
  }
  vec3 rgb = imgRgb + u_bgColor * (1.0 - c.a);
  outColor = vec4(rgb, 1.0);
}
`

const stageEl = ref(null)
const glCanvasEl = ref(null)
const fallbackImgEl = ref(null)

let gl = null
let program = null
let vao = null
let vbo = null
let locs = null
let anisoExt = null
let maxAniso = 1
let maxTexSize = 4096
let maxSingleTex = 4096
let tileSize = 2048
let webglReady = false
let glDesync = false
let unmounted = false

let ro = null
let themeObserver = null
let dprCleanup = null
let stageW = 0
let stageH = 0
let dpr = 1
let interactive = false
let rawRaf = 0
let lastGlDrawTs = 0
const bgRgb = [0.07, 0.07, 0.09]

let fallbackVisible = false
let lastFallbackSrc = ''
let lastFallbackW = 0
let lastFallbackH = 0

const view = {
  scale: props.scale || 1,
  tx: props.tx || 0,
  ty: props.ty || 0,
  rot: props.rot || 0,
  flopX: !!props.flopX,
  grayscale: !!props.grayscale,
}

function makeSlot() {
  return {
    src: '',
    seq: 0,
    abortCtrl: null,
    // Fallback HTMLImageElement (only kept in fallback mode or pooled preview)
    img: null,
    // Pending ImageBitmap waiting for interactive drag to finish before GPU upload
    pendingBitmap: null,
    pendingSeq: 0,
    pendingSrc: '',
    // Uploaded WebGL2 tile textures
    tiles: [],
    natW: 0,
    natH: 0,
    ready: false,
    failed: false,
  }
}

const slots = {
  preview: makeSlot(),
  full: makeSlot(),
  fallback: makeSlot(),
}

const perfStats = {
  lastMs: 0,
  uploadMs: 0,
  zeroRepaint: true,
  repaints: 0,
  moves: 0,
  rawMoves: 0,
  tiles: 0,
  maxTexSize: 0,
  desynchronized: false,
  renderer: '',
  mode: 'webgl2',
}

function parseColorStr(str) {
  if (!str || typeof str !== 'string') return null
  const s = str.trim()
  if (s.startsWith('#')) {
    let h = s.slice(1)
    if (h.length === 3) h = h[0] + h[0] + h[1] + h[1] + h[2] + h[2]
    if (h.length >= 6) {
      const r = parseInt(h.slice(0, 2), 16)
      const g = parseInt(h.slice(2, 4), 16)
      const b = parseInt(h.slice(4, 6), 16)
      if (Number.isFinite(r) && Number.isFinite(g) && Number.isFinite(b)) {
        return [r / 255, g / 255, b / 255, 1]
      }
    }
  }
  const m = /rgba?\(\s*([\d.]+)\s*,\s*([\d.]+)\s*,\s*([\d.]+)(?:\s*,\s*([\d.]+))?\s*\)/i.exec(s)
  if (m) {
    return [
      Math.max(0, Math.min(255, Number(m[1]))) / 255,
      Math.max(0, Math.min(255, Number(m[2]))) / 255,
      Math.max(0, Math.min(255, Number(m[3]))) / 255,
      m[4] !== undefined ? Math.max(0, Math.min(1, Number(m[4]))) : 1,
    ]
  }
  return null
}

function refreshBgColor() {
  if (props.bgColor) {
    const parsed = parseColorStr(props.bgColor)
    if (parsed) {
      bgRgb[0] = parsed[0]
      bgRgb[1] = parsed[1]
      bgRgb[2] = parsed[2]
      return
    }
  }
  try {
    const host = stageEl.value?.parentElement || stageEl.value
    const fg = host ? parseColorStr(getComputedStyle(host).backgroundColor) : null
    const base = parseColorStr(getComputedStyle(document.body).backgroundColor) || [0.08, 0.08, 0.1, 1]
    if (fg) {
      const a = fg[3]
      bgRgb[0] = fg[0] * a + base[0] * (1 - a)
      bgRgb[1] = fg[1] * a + base[1] * (1 - a)
      bgRgb[2] = fg[2] * a + base[2] * (1 - a)
      return
    }
    bgRgb[0] = base[0]
    bgRgb[1] = base[1]
    bgRgb[2] = base[2]
  } catch {}
}

function compileShader(type, src) {
  const sh = gl.createShader(type)
  if (!sh) return null
  gl.shaderSource(sh, src)
  gl.compileShader(sh)
  if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) {
    gl.deleteShader(sh)
    return null
  }
  return sh
}

function initWebGL() {
  const cv = glCanvasEl.value
  if (!cv) return false
  const baseOpts = {
    alpha: false,
    antialias: false,
    depth: false,
    stencil: false,
    preserveDrawingBuffer: false,
    powerPreference: 'high-performance',
  }
  let ctx = null
  try {
    ctx = cv.getContext('webgl2', { ...baseOpts, desynchronized: true })
  } catch {}
  if (!ctx) {
    try {
      ctx = cv.getContext('webgl2', baseOpts)
    } catch {}
  }
  if (!ctx) return false

  gl = ctx
  const vs = compileShader(gl.VERTEX_SHADER, VERT_SRC)
  const fs = compileShader(gl.FRAGMENT_SHADER, FRAG_SRC)
  if (!vs || !fs) {
    if (vs) gl.deleteShader(vs)
    if (fs) gl.deleteShader(fs)
    gl = null
    return false
  }
  const prog = gl.createProgram()
  gl.attachShader(prog, vs)
  gl.attachShader(prog, fs)
  gl.linkProgram(prog)
  gl.deleteShader(vs)
  gl.deleteShader(fs)
  if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
    gl.deleteProgram(prog)
    gl = null
    return false
  }
  program = prog

  vao = gl.createVertexArray()
  gl.bindVertexArray(vao)
  vbo = gl.createBuffer()
  gl.bindBuffer(gl.ARRAY_BUFFER, vbo)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]), gl.STATIC_DRAW)
  const aQuad = gl.getAttribLocation(program, 'a_quad')
  gl.enableVertexAttribArray(aQuad)
  gl.vertexAttribPointer(aQuad, 2, gl.FLOAT, false, 0, 0)
  gl.bindVertexArray(null)

  locs = {
    u_tileRect: gl.getUniformLocation(program, 'u_tileRect'),
    u_imgSize: gl.getUniformLocation(program, 'u_imgSize'),
    u_stageSize: gl.getUniformLocation(program, 'u_stageSize'),
    u_translate: gl.getUniformLocation(program, 'u_translate'),
    u_scale: gl.getUniformLocation(program, 'u_scale'),
    u_rotCos: gl.getUniformLocation(program, 'u_rotCos'),
    u_rotSin: gl.getUniformLocation(program, 'u_rotSin'),
    u_flopX: gl.getUniformLocation(program, 'u_flopX'),
    u_tex: gl.getUniformLocation(program, 'u_tex'),
    u_bgColor: gl.getUniformLocation(program, 'u_bgColor'),
    u_gray: gl.getUniformLocation(program, 'u_gray'),
  }

  gl.disable(gl.DEPTH_TEST)
  gl.disable(gl.BLEND)
  gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1)
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false)
  gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true)

  maxTexSize = gl.getParameter(gl.MAX_TEXTURE_SIZE) || 4096
  maxSingleTex = Math.min(maxTexSize, 8192)
  tileSize = Math.min(2048, maxTexSize)
  anisoExt = gl.getExtension('EXT_texture_filter_anisotropic')
    || gl.getExtension('WEBKIT_EXT_texture_filter_anisotropic')
    || null
  maxAniso = anisoExt
    ? Math.min(4, gl.getParameter(anisoExt.MAX_TEXTURE_MAX_ANISOTROPY_EXT) || 1)
    : 1

  const attrs = gl.getContextAttributes?.()
  glDesync = !!attrs?.desynchronized
  try {
    const dbg = gl.getExtension('WEBGL_debug_renderer_info')
    if (dbg) perfStats.renderer = String(gl.getParameter(dbg.UNMASKED_RENDERER_WEBGL) || '')
  } catch {}
  webglReady = true
  perfStats.mode = 'webgl2'
  perfStats.desynchronized = glDesync
  perfStats.maxTexSize = maxTexSize
  return true
}

function deleteSlotTextures(slot) {
  if (gl && slot.tiles.length) {
    for (const t of slot.tiles) {
      if (t.tex) {
        try { gl.deleteTexture(t.tex) } catch {}
      }
    }
  }
  slot.tiles = []
}

function closePendingBitmap(slot) {
  if (slot.pendingBitmap) {
    try { slot.pendingBitmap.close?.() } catch {}
    slot.pendingBitmap = null
    slot.pendingSeq = 0
    slot.pendingSrc = ''
  }
}

function clearSlot(kind) {
  const s = slots[kind]
  s.seq++
  s.src = ''
  if (s.abortCtrl) {
    try { s.abortCtrl.abort() } catch {}
    s.abortCtrl = null
  }
  closePendingBitmap(s)
  deleteSlotTextures(s)
  if (s.img && !s.img.__pooled) {
    s.img.onload = null
    s.img.onerror = null
    s.img.src = ''
  }
  s.img = null
  s.natW = 0
  s.natH = 0
  s.ready = false
  s.failed = false
}

function createGlTextureFromSource(source) {
  const tex = gl.createTexture()
  if (!tex) return null
  gl.bindTexture(gl.TEXTURE_2D, tex)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
  if (anisoExt && maxAniso > 1) {
    gl.texParameterf(gl.TEXTURE_2D, anisoExt.TEXTURE_MAX_ANISOTROPY_EXT, maxAniso)
  }
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source)
  gl.generateMipmap(gl.TEXTURE_2D)
  gl.bindTexture(gl.TEXTURE_2D, null)
  return tex
}

async function uploadToWebGL(kind, src, seq, source, ownsBitmap) {
  const s = slots[kind]
  if (unmounted || !webglReady || !gl || gl.isContextLost() || s.seq !== seq || s.src !== src) {
    if (ownsBitmap) { try { source.close?.() } catch {} }
    return false
  }
  const natW = source.naturalWidth || source.width || 0
  const natH = source.naturalHeight || source.height || 0
  if (!natW || !natH) {
    if (ownsBitmap) { try { source.close?.() } catch {} }
    return false
  }

  const t0 = performance.now()
  const newTiles = []
  try {
    if (natW <= maxSingleTex && natH <= maxSingleTex) {
      const tex = createGlTextureFromSource(source)
      if (!tex) throw new Error('gl.createTexture failed')
      newTiles.push({ tex, x: 0, y: 0, w: 1, h: 1 })
    } else {
      // 超大图（>8192px，如超长条漫/万像素原稿）：自动切 2048px GPU 瓦片，彻底突破单纹理上限
      let sliceCanvas = null
      let sliceCtx = null
      const useBitmapCrop = typeof createImageBitmap === 'function'
      for (let sy = 0; sy < natH; sy += tileSize) {
        const sh = Math.min(tileSize, natH - sy)
        for (let sx = 0; sx < natW; sx += tileSize) {
          if (unmounted || !webglReady || !gl || gl.isContextLost() || s.seq !== seq || s.src !== src) {
            for (const t of newTiles) { try { gl.deleteTexture(t.tex) } catch {} }
            if (ownsBitmap) { try { source.close?.() } catch {} }
            return false
          }
          const sw = Math.min(tileSize, natW - sx)
          let tex = null
          if (useBitmapCrop) {
            const tileBmp = await createImageBitmap(source, sx, sy, sw, sh, {
              premultiplyAlpha: 'premultiply',
            })
            try {
              if (unmounted || !webglReady || !gl || gl.isContextLost() || s.seq !== seq || s.src !== src) {
                for (const t of newTiles) { try { gl.deleteTexture(t.tex) } catch {} }
                if (ownsBitmap) { try { source.close?.() } catch {} }
                return false
              }
              tex = createGlTextureFromSource(tileBmp)
            } finally {
              try { tileBmp.close?.() } catch {}
            }
          } else {
            if (!sliceCanvas) {
              sliceCanvas = document.createElement('canvas')
              sliceCtx = sliceCanvas.getContext('2d')
            }
            if (sliceCanvas.width !== sw || sliceCanvas.height !== sh) {
              sliceCanvas.width = sw
              sliceCanvas.height = sh
            }
            sliceCtx.clearRect(0, 0, sw, sh)
            sliceCtx.drawImage(source, sx, sy, sw, sh, 0, 0, sw, sh)
            tex = createGlTextureFromSource(sliceCanvas)
          }
          if (!tex) throw new Error('tile texture upload failed')
          newTiles.push({
            tex,
            x: sx / natW,
            y: sy / natH,
            w: sw / natW,
            h: sh / natH,
          })
        }
      }
      if (sliceCanvas) {
        sliceCanvas.width = 0
        sliceCanvas.height = 0
      }
    }
  } catch {
    for (const t of newTiles) { try { gl?.deleteTexture(t.tex) } catch {} }
    if (ownsBitmap) { try { source.close?.() } catch {} }
    return false
  }

  if (ownsBitmap) {
    try { source.close?.() } catch {}
  }

  if (unmounted || s.seq !== seq || s.src !== src) {
    for (const t of newTiles) { try { gl?.deleteTexture(t.tex) } catch {} }
    return false
  }

  deleteSlotTextures(s)
  s.tiles = newTiles
  s.natW = natW
  s.natH = natH
  s.ready = true
  s.failed = false
  perfStats.uploadMs = +(performance.now() - t0).toFixed(2)
  renderNow(false)
  return true
}

async function decodeViaBitmapFetch(src, signal) {
  if (typeof fetch !== 'function' || typeof createImageBitmap !== 'function') return null
  if (!/^https?:\/\//i.test(src)) return null
  const resp = await fetch(src, { mode: 'cors', signal })
  if (!resp.ok) throw new Error(`HTTP ${resp.status}`)
  const blob = await resp.blob()
  if (signal?.aborted) return null
  return await createImageBitmap(blob, {
    premultiplyAlpha: 'premultiply',
    imageOrientation: 'from-image',
    colorSpaceConversion: 'default',
  })
}

function decodeViaHtmlImage(src) {
  return new Promise((resolve, reject) => {
    const im = new Image()
    if (/^https?:\/\//i.test(src)) im.crossOrigin = 'anonymous'
    im.decoding = 'async'
    im.__src = src
    im.onload = () => {
      const done = () => {
        im.onload = null
        im.onerror = null
        if (im.naturalWidth > 0) resolve(im)
        else reject(new Error('empty image'))
      }
      if (typeof im.decode === 'function') im.decode().then(done).catch(done)
      else done()
    }
    im.onerror = () => {
      im.onload = null
      im.onerror = null
      reject(new Error('image load error'))
    }
    im.src = src
  })
}

async function commitDecodedSource(kind, src, seq, source, isBitmap) {
  const s = slots[kind]
  if (unmounted || s.seq !== seq || s.src !== src) {
    if (isBitmap) { try { source.close?.() } catch {} }
    return
  }

  if (webglReady && gl && !gl.isContextLost()) {
    // 若用户正在拖拽中且已有预览纹理在屏幕上，将大图 GPU 上传推迟到松手瞬间，绝不在拖动中途插卡顿
    if (kind === 'full' && interactive && (slots.preview.ready || slots.fallback.ready)) {
      closePendingBitmap(s)
      if (isBitmap) {
        s.pendingBitmap = source
        s.pendingSeq = seq
        s.pendingSrc = src
      } else {
        s.img = source
        s.pendingBitmap = source
        s.pendingSeq = seq
        s.pendingSrc = src
      }
      return
    }
    const ok = await uploadToWebGL(kind, src, seq, source, isBitmap)
    if (ok) {
      if (!isBitmap && !source.__pooled) {
        // 纹理已进 GPU，无需保留 CPU HTMLImageElement
        try { source.src = '' } catch {}
      }
      return
    }
    // WebGL 纹理上传异常（例如极少数跨域图片），仅在该 slot 上触发错误兜底
    if (s.seq === seq && s.src === src) {
      s.ready = false
      s.failed = true
      renderNow(false)
      maybeError()
    }
    return
  }

  // Fallback GPU <img> 模式
  if (isBitmap) {
    try { source.close?.() } catch {}
    try {
      const im = await decodeViaHtmlImage(src)
      if (unmounted || s.seq !== seq || s.src !== src) {
        try { im.src = '' } catch {}
        return
      }
      s.img = im
      s.natW = im.naturalWidth
      s.natH = im.naturalHeight
      s.ready = true
      s.failed = false
      renderNow(false)
    } catch {
      if (s.seq === seq && s.src === src) {
        s.ready = false
        s.failed = true
        renderNow(false)
        maybeError()
      }
    }
    return
  }

  s.img = source
  s.natW = source.naturalWidth
  s.natH = source.naturalHeight
  s.ready = true
  s.failed = false
  renderNow(false)
}

function load(kind, src) {
  if (!src) {
    clearSlot(kind)
    renderNow(false)
    return
  }
  const s = slots[kind]
  if (s.src === src && (s.ready || !s.failed)) return

  clearSlot(kind)
  s.src = src
  const seq = s.seq

  if (kind === 'preview') {
    const pooled = getDecodedImage(src)
    if (pooled && (!/^https?:\/\//i.test(src) || pooled.crossOrigin === 'anonymous')) {
      commitDecodedSource('preview', src, seq, pooled, false)
      return
    }
    decodeIntoPool(src).then((im) => {
      if (unmounted || s.seq !== seq || s.src !== src) return
      if (im) {
        commitDecodedSource('preview', src, seq, im, false)
      } else {
        s.ready = false
        s.failed = true
        renderNow(false)
        maybeError()
      }
    })
    return
  }

  // 原图（full）优先走 fetch + createImageBitmap 后台线程解码，彻底避免 18MB+ 大图阻塞 UI 主线程
  if (kind === 'full' && webglReady) {
    const ctrl = new AbortController()
    s.abortCtrl = ctrl
    decodeViaBitmapFetch(src, ctrl.signal)
      .then((bmp) => {
        if (s.abortCtrl === ctrl) s.abortCtrl = null
        if (unmounted || s.seq !== seq || s.src !== src) {
          if (bmp) { try { bmp.close?.() } catch {} }
          return
        }
        if (bmp) {
          commitDecodedSource('full', src, seq, bmp, true)
          return
        }
        return decodeViaHtmlImage(src).then((im) => commitDecodedSource('full', src, seq, im, false))
      })
      .catch((err) => {
        if (s.abortCtrl === ctrl) s.abortCtrl = null
        if (err?.name === 'AbortError' || unmounted || s.seq !== seq || s.src !== src) return
        decodeViaHtmlImage(src)
          .then((im) => commitDecodedSource('full', src, seq, im, false))
          .catch(() => {
            if (s.seq === seq && s.src === src) {
              s.ready = false
              s.failed = true
              renderNow(false)
              maybeError()
            }
          })
      })
    return
  }

  decodeViaHtmlImage(src)
    .then((im) => commitDecodedSource(kind, src, seq, im, false))
    .catch(() => {
      if (s.seq === seq && s.src === src) {
        s.ready = false
        s.failed = true
        renderNow(false)
        maybeError()
      }
    })
}

function maybeError() {
  if (slots.preview.failed && props.fullSrc && !slots.full.src && !slots.full.failed) {
    load('full', props.fullSrc)
    return
  }
  const req = []
  if (props.previewSrc) req.push('preview')
  if (props.fallbackSrc) req.push('fallback')
  if (props.fullSrc) req.push('full')
  if (req.length && req.every((k) => slots[k].failed)) emit('error')
}

function pickActiveSlot() {
  if (props.useFull && slots.full.ready) return slots.full
  if (slots.preview.ready) return slots.preview
  if (slots.fallback.ready) return slots.fallback
  if (slots.full.ready) return slots.full
  return null
}

function computeEffScale(mw, mh) {
  let sc = view.scale || 1
  if (props.fitMode && stageW > 0 && stageH > 0 && mw > 0 && mh > 0) {
    sc *= Math.min(1, stageW / mw, stageH / mh)
  }
  return sc
}

function ensureGlBacking() {
  const cv = glCanvasEl.value
  if (!cv || !gl || stageW <= 0 || stageH <= 0) return false
  const pw = Math.max(1, Math.round(stageW * dpr))
  const ph = Math.max(1, Math.round(stageH * dpr))
  if (cv.width !== pw || cv.height !== ph) {
    cv.width = pw
    cv.height = ph
  }
  gl.viewport(0, 0, pw, ph)
  return true
}

function setFallbackVisible(show) {
  const el = fallbackImgEl.value
  if (!el || fallbackVisible === show) return
  fallbackVisible = show
  el.style.visibility = show ? 'visible' : 'hidden'
}

function renderFallback() {
  const active = pickActiveSlot()
  const im = active?.img
  if (!im || !active.natW || !active.natH) {
    setFallbackVisible(false)
    return
  }
  const mw = props.width || active.natW
  const mh = props.height || active.natH
  if (active.natW && active.natH && mw && mh) {
    if (Math.abs(active.natW / active.natH - mw / mh) > 0.08) {
      setFallbackVisible(false)
      return
    }
  }
  const effScale = computeEffScale(mw, mh)
  if (!(effScale > 0)) return
  const g = fallbackImgEl.value
  if (!g) return
  const src = active.src
  if (lastFallbackSrc !== src) {
    lastFallbackSrc = src
    g.src = src
  }
  if (lastFallbackW !== mw || lastFallbackH !== mh) {
    lastFallbackW = mw
    lastFallbackH = mh
    g.style.width = `${mw}px`
    g.style.height = `${mh}px`
    g.style.marginLeft = `${-mw / 2}px`
    g.style.marginTop = `${-mh / 2}px`
  }
  g.style.filter = view.grayscale ? 'grayscale(1)' : 'none'
  g.style.transform = `translate3d(${view.tx || 0}px, ${view.ty || 0}px, 0) scale(${effScale}) rotate(${view.rot || 0}deg)`
    + (view.flopX ? ' scaleX(-1)' : '')
  setFallbackVisible(true)
}

function renderWebGL(flushNow = false) {
  if (!gl || !program || gl.isContextLost()) return
  if (!ensureGlBacking()) return

  gl.clearColor(bgRgb[0], bgRgb[1], bgRgb[2], 1.0)
  gl.clear(gl.COLOR_BUFFER_BIT)

  const active = pickActiveSlot()
  if (!active || !active.tiles.length || !active.natW || !active.natH) {
    perfStats.tiles = 0
    if (flushNow && glDesync) gl.flush()
    return
  }

  const mw = props.width || active.natW
  const mh = props.height || active.natH
  if (active.natW && active.natH && mw && mh) {
    if (Math.abs(active.natW / active.natH - mw / mh) > 0.08) {
      if (flushNow && glDesync) gl.flush()
      return
    }
  }

  const effScale = computeEffScale(mw, mh)
  if (!(effScale > 0)) return

  const rad = ((view.rot || 0) * Math.PI) / 180
  gl.useProgram(program)
  gl.bindVertexArray(vao)
  gl.uniform2f(locs.u_imgSize, mw, mh)
  gl.uniform2f(locs.u_stageSize, stageW, stageH)
  gl.uniform2f(locs.u_translate, view.tx || 0, view.ty || 0)
  gl.uniform1f(locs.u_scale, effScale)
  gl.uniform1f(locs.u_rotCos, Math.cos(rad))
  gl.uniform1f(locs.u_rotSin, Math.sin(rad))
  gl.uniform1f(locs.u_flopX, view.flopX ? 1.0 : 0.0)
  gl.uniform3f(locs.u_bgColor, bgRgb[0], bgRgb[1], bgRgb[2])
  gl.uniform1f(locs.u_gray, view.grayscale ? 1.0 : 0.0)
  gl.activeTexture(gl.TEXTURE0)
  gl.uniform1i(locs.u_tex, 0)

  for (const tile of active.tiles) {
    gl.uniform4f(locs.u_tileRect, tile.x * mw, tile.y * mh, tile.w * mw, tile.h * mh)
    gl.bindTexture(gl.TEXTURE_2D, tile.tex)
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
  }

  gl.bindVertexArray(null)
  perfStats.tiles = active.tiles.length
  if (flushNow && glDesync) {
    gl.flush()
  }
}

function renderNow(fromRaw = false) {
  const t0 = performance.now()
  if (!stageW || !stageH) {
    const el = stageEl.value
    if (el) {
      stageW = el.clientWidth
      stageH = el.clientHeight
      dpr = window.devicePixelRatio || 1
    }
  }
  if (stageW <= 0 || stageH <= 0) return

  if (webglReady && gl && !gl.isContextLost()) {
    setFallbackVisible(false)
    renderWebGL(fromRaw)
    lastGlDrawTs = performance.now()
  } else {
    perfStats.mode = 'gpu-fallback'
    renderFallback()
  }

  perfStats.moves++
  if (fromRaw) perfStats.rawMoves++
  perfStats.lastMs = +(performance.now() - t0).toFixed(3)
}

function resize() {
  const el = stageEl.value
  if (!el) return
  dpr = window.devicePixelRatio || 1
  const w = el.clientWidth
  const h = el.clientHeight
  if (w !== stageW || h !== stageH) {
    stageW = w
    stageH = h
  }
  refreshBgColor()
  renderNow(false)
}

function drawAt(tx, ty, scale, opts) {
  view.tx = tx
  view.ty = ty
  if (Number.isFinite(scale)) view.scale = scale
  const isRaw = !!opts?.raw
  if (isRaw) {
    // 仅在全屏简报模式（fitMode，无圆角裁切）走 desynchronized 直推；
    // 非全屏嵌入容器里合并至单 VSync rAF 携带最新高频坐标，避免多次 gl.flush 造成 D3D 命令队列背压
    const now = performance.now()
    if (props.fitMode && webglReady && glDesync && now - lastGlDrawTs >= RAW_DRAW_MIN_MS) {
      if (rawRaf) { cancelAnimationFrame(rawRaf); rawRaf = 0 }
      renderNow(true)
      return
    }
    if (!rawRaf) {
      rawRaf = requestAnimationFrame(() => {
        rawRaf = 0
        renderNow(false)
      })
    }
    return
  }
  if (rawRaf) { cancelAnimationFrame(rawRaf); rawRaf = 0 }
  renderNow(false)
}

function flushPendingFullUpload() {
  const s = slots.full
  if (!s.pendingBitmap) return
  const bmp = s.pendingBitmap
  const seq = s.pendingSeq
  const src = s.pendingSrc
  const isBitmap = typeof ImageBitmap !== 'undefined' && bmp instanceof ImageBitmap
  s.pendingBitmap = null
  s.pendingSeq = 0
  s.pendingSrc = ''
  uploadToWebGL('full', src, seq, bmp, isBitmap).then((ok) => {
    if (ok && !isBitmap && !bmp.__pooled) {
      try { bmp.src = '' } catch {}
    }
  })
}

function setInteractive(active) {
  const next = !!active
  if (interactive === next) return
  interactive = next
  if (!next) {
    flushPendingFullUpload()
  }
}

function getPerfStats() {
  return { ...perfStats }
}

function onContextLost(e) {
  e.preventDefault()
  webglReady = false
  glDesync = false
  for (const k of ['preview', 'full', 'fallback']) {
    slots[k].tiles = []
    slots[k].ready = false
  }
}

function onContextRestored() {
  if (unmounted) return
  if (initWebGL()) {
    refreshBgColor()
    const pSrc = props.previewSrc
    const fSrc = props.fallbackSrc
    const fullSrc = props.fullSrc
    clearSlot('preview')
    clearSlot('fallback')
    clearSlot('full')
    if (pSrc) load('preview', pSrc)
    if (fSrc) load('fallback', fSrc)
    if (fullSrc && props.useFull) load('full', fullSrc)
    renderNow(false)
  }
}

watch(() => [props.previewSrc, props.fallbackSrc], ([p, f], oldVal) => {
  if (oldVal && (oldVal[0] !== p || oldVal[1] !== f)) {
    if (oldVal[0] !== p) clearSlot('preview')
    if (oldVal[1] !== f) clearSlot('fallback')
  }
  load('preview', p)
  load('fallback', f)
  renderNow(false)
}, { immediate: false })

watch(() => props.fullSrc, (s, oldS) => {
  if (oldS && oldS !== s) {
    clearSlot('full')
  }
  if (s && props.useFull) load('full', s)
  renderNow(false)
}, { immediate: false })

watch(() => props.useFull, (u) => {
  if (u && props.fullSrc) {
    // 留在当前图期间不再 2.5s 卸载原图纹理，避免临界缩放反复解码 18MB+ 原图
    load('full', props.fullSrc)
  }
  renderNow(false)
})

watch(() => [props.scale, props.tx, props.ty, props.rot, props.flopX, props.grayscale], ([s, x, y, r, fx, g]) => {
  view.scale = s ?? 1
  view.tx = x ?? 0
  view.ty = y ?? 0
  view.rot = r ?? 0
  view.flopX = !!fx
  view.grayscale = !!g
  renderNow(false)
})

watch(() => [props.width, props.height], () => {
  renderNow(false)
})

watch(() => props.bgColor, () => {
  refreshBgColor()
  renderNow(false)
})

onMounted(() => {
  unmounted = false
  const cv = glCanvasEl.value
  if (cv) {
    cv.addEventListener('webglcontextlost', onContextLost)
    cv.addEventListener('webglcontextrestored', onContextRestored)
  }
  if (!initWebGL() && cv) {
    cv.style.display = 'none'
  }
  refreshBgColor()

  if (typeof MutationObserver !== 'undefined') {
    themeObserver = new MutationObserver(() => {
      refreshBgColor()
      renderNow(false)
    })
    themeObserver.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['data-theme'],
    })
  }

  resize()
  if (props.previewSrc) load('preview', props.previewSrc)
  if (props.fallbackSrc) load('fallback', props.fallbackSrc)
  if (props.fullSrc && props.useFull) load('full', props.fullSrc)

  try {
    ro = new ResizeObserver(resize)
    if (stageEl.value) ro.observe(stageEl.value)
  } catch {}
  window.addEventListener('resize', resize)
  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    const watchDpr = () => {
      if (dprCleanup) { dprCleanup(); dprCleanup = null }
      const mq = window.matchMedia(`(resolution: ${window.devicePixelRatio || 1}dppx)`)
      const onDprChange = () => {
        if (unmounted) return
        resize()
        watchDpr()
      }
      mq.addEventListener?.('change', onDprChange, { once: true })
      dprCleanup = () => mq.removeEventListener?.('change', onDprChange)
    }
    watchDpr()
  }
})

onBeforeUnmount(() => {
  unmounted = true
  if (rawRaf) { cancelAnimationFrame(rawRaf); rawRaf = 0 }
  if (dprCleanup) { dprCleanup(); dprCleanup = null }
  ro?.disconnect()
  ro = null
  themeObserver?.disconnect()
  themeObserver = null
  window.removeEventListener('resize', resize)
  const cv = glCanvasEl.value
  if (cv) {
    cv.removeEventListener('webglcontextlost', onContextLost)
    cv.removeEventListener('webglcontextrestored', onContextRestored)
  }
  clearSlot('preview')
  clearSlot('full')
  clearSlot('fallback')
  if (gl) {
    try {
      if (vbo) gl.deleteBuffer(vbo)
      if (vao) gl.deleteVertexArray(vao)
      if (program) gl.deleteProgram(program)
    } catch {}
  }
  if (cv) {
    cv.width = 0
    cv.height = 0
  }
  if (fallbackImgEl.value) {
    fallbackImgEl.value.src = ''
  }
  gl = null
  program = null
  vao = null
  vbo = null
  locs = null
  webglReady = false
})

defineExpose({ drawAt, setInteractive, getPerfStats })
</script>

<template>
  <div ref="stageEl" class="canvas-stage" aria-hidden="true">
    <canvas ref="glCanvasEl" class="gl-canvas" />
    <img ref="fallbackImgEl" class="fallback-img" draggable="false" alt="" />
  </div>
</template>

<style scoped>
.canvas-stage {
  position: absolute;
  inset: 0;
  overflow: hidden;
  pointer-events: none;
  user-select: none;
  contain: strict;
}
.gl-canvas {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  display: block;
  pointer-events: none;
  user-select: none;
}
.fallback-img {
  position: absolute;
  left: 50%;
  top: 50%;
  display: block;
  max-width: none;
  max-height: none;
  transform-origin: center center;
  will-change: transform;
  backface-visibility: hidden;
  pointer-events: none;
  user-select: none;
  visibility: hidden;
}
</style>
