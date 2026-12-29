//! 原生 Direct3D 11 + DXGI Flip-Model 低延迟灯箱引擎（仅 Windows 生效）
//!
//! 架构要点：
//! 1. 作为 Tauri 主窗口的 `WS_CHILD | WS_CLIPSIBLINGS` 子窗体挂在灯箱内容区，不抢占键盘焦点。
//! 2. 鼠标拖拽（`WM_MOUSEMOVE`）与滚轮缩放（`WM_MOUSEWHEEL`）直接在 Win32 主线程零 IPC 闭环执行，
//!    彻底绕开 WebView2 跨进程转发、Chromium BeginMainFrame VSync 憋帧与浏览器合成队列。
//! 3. 采用 `DXGI_SWAP_EFFECT_FLIP_DISCARD` + `DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT`
//!    + `SetMaximumFrameLatency(1)` + `Present(0, 0)`（Mailbox 语义：无撕裂、零排队背压、微秒级提交）。
//! 4. 支持硬件 Mipmap（`GenerateMips`）+ 8× 各向异性过滤、16384px 单纹理与超大分辨率自动 4096px 分块、
//!    旋转/镜像/黑白直进 HLSL Shader、后台多线程 EXIF 矫正解码与 4 槽预览纹理 LRU。
//! 5. 当底部工具条、右键菜单、裁切或任意弹窗出现时由前端即时隐藏子窗体，无缝露出底下坐标 100% 像素对齐的 WebGL2 舞台。

use serde::Deserialize;
use serde_json::json;
use tauri::{AppHandle, WebviewWindow};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeSyncPayload {
    pub visible: bool,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub dpr: f64,
    pub viewer_left: f64,
    pub viewer_top: f64,
    pub viewer_w: f64,
    pub viewer_h: f64,
    pub main_client_h: f64,
    pub center_offset_x: f64,
    pub center_offset_y: f64,
    pub tx: f64,
    pub ty: f64,
    pub scale: f64,
    pub rot: i32,
    pub flop_x: bool,
    pub grayscale: bool,
    pub bg_r: f32,
    pub bg_g: f32,
    pub bg_b: f32,
    pub force_transform: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeImagePayload {
    pub key: String,
    pub version: u64,
    pub preview_path: Option<String>,
    pub full_path: Option<String>,
    pub fallback_path: Option<String>,
    pub width: u32,
    pub height: u32,
    pub use_full: bool,
}

/// 纯数学辅助：以光标相对 `.viewer` 中心的坐标为锚点计算缩放后的新 `(tx, ty, scale)`。
pub fn compute_wheel_zoom(
    tx: f64,
    ty: f64,
    scale: f64,
    wheel_delta: i16,
    cursor_x_css: f64,
    cursor_y_css: f64,
    view_w_css: f64,
    view_h_css: f64,
    center_offset_x: f64,
    center_offset_y: f64,
) -> (f64, f64, f64) {
    let s0 = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    if wheel_delta == 0 {
        return (tx, ty, s0);
    }
    let steps = (wheel_delta as f64 / 120.0).clamp(-4.0, 4.0);
    let k = 1.12_f64.powf(steps);
    let s1 = (s0 * k).clamp(0.05, 8.0);
    if (s1 - s0).abs() < 1e-9 {
        return (tx, ty, s0);
    }
    let px = cursor_x_css - (view_w_css * 0.5) - center_offset_x;
    let py = cursor_y_css - (view_h_css * 0.5) - center_offset_y;
    let nx = px - (s1 / s0) * (px - tx);
    let ny = py - (s1 / s0) * (py - ty);
    (nx, ny, s1)
}

/// 纯数学辅助：根据尺寸上限生成纹理瓦片矩形列表 `(sx, sy, sw, sh)`。
pub fn compute_tile_grid(nat_w: u32, nat_h: u32, max_single: u32, tile_dim: u32) -> Vec<(u32, u32, u32, u32)> {
    if nat_w == 0 || nat_h == 0 {
        return Vec::new();
    }
    if nat_w <= max_single && nat_h <= max_single {
        return vec![(0, 0, nat_w, nat_h)];
    }
    let step = tile_dim.max(256);
    let mut out = Vec::new();
    let mut sy = 0;
    while sy < nat_h {
        let sh = step.min(nat_h - sy);
        let mut sx = 0;
        while sx < nat_w {
            let sw = step.min(nat_w - sx);
            out.push((sx, sy, sw, sh));
            sx += step;
        }
        sy += step;
    }
    out
}

/// 纯数学辅助：就地将直通 RGBA 像素转为预乘 Alpha（消除透明边缘 Mipmap 采样黑边）。
pub fn premultiply_rgba_in_place(rgba: &mut [u8]) {
    for px in rgba.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a == 255 {
            continue;
        }
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
            continue;
        }
        px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
        px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
        px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
    }
}

/// 快速路径：不透明 RGB8 → RGBA8（跳过逐像素乘法，99% JPG 走此路径）。
pub fn rgb_to_opaque_rgba(rgb: &[u8]) -> Vec<u8> {
    let pixels = rgb.len() / 3;
    let mut out = vec![255u8; pixels * 4];
    for (src, dst) in rgb.chunks_exact(3).zip(out.chunks_exact_mut(4)) {
        dst[0] = src[0];
        dst[1] = src[1];
        dst[2] = src[2];
    }
    out
}

pub fn should_use_full_res(scale: f64, width: u32, height: u32, dpr: f64) -> bool {
    let max_dim = width.max(height) as f64;
    if max_dim <= 0.0 {
        return false;
    }
    scale * max_dim * dpr.max(1.0) > 2150.0
}

#[cfg(windows)]
mod win_d3d {
    use super::*;
    use image::{DynamicImage, ImageDecoder, ImageReader};
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::ffi::c_void;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::Instant;
    use tauri::Emitter;
    use windows::core::{Interface, PCSTR, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
    use windows::Win32::Graphics::Direct3D::{
        ID3DBlob, D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_11_1, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
        D3D_SRV_DIMENSION_TEXTURE2D,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
        ID3D11Query, ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState,
        ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER,
        D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BUFFER_DESC,
        D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_WRITE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_FILTER_ANISOTROPIC, D3D11_MAP_WRITE_DISCARD,
        D3D11_MAPPED_SUBRESOURCE, D3D11_QUERY_DESC, D3D11_QUERY_EVENT, D3D11_RASTERIZER_DESC,
        D3D11_RESOURCE_MISC_GENERATE_MIPS, D3D11_SAMPLER_DESC, D3D11_SDK_VERSION,
        D3D11_TEX2D_SRV, D3D11_TEXTURE2D_DESC, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DEFAULT,
        D3D11_USAGE_DYNAMIC, D3D11_VIEWPORT, D3D11_SHADER_RESOURCE_VIEW_DESC,
        D3D11_SHADER_RESOURCE_VIEW_DESC_0,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
    };
    use windows::Win32::Graphics::Dxgi::{
        IDXGIDevice, IDXGIDevice1, IDXGIFactory2, IDXGISwapChain1, DXGI_ERROR_DEVICE_REMOVED,
        DXGI_ERROR_DEVICE_RESET, DXGI_MWA_NO_ALT_ENTER, DXGI_PRESENT, DXGI_SCALING_STRETCH,
        DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD,
        DXGI_USAGE_RENDER_TARGET_OUTPUT,
    };
    use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient, ValidateRect};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GetForegroundWindow, KillTimer,
        LoadCursorW, RegisterClassExW, SetCursor, SetForegroundWindow, SetTimer,
        SetWindowPos, ShowWindow, CS_DBLCLKS, IDC_HAND, MA_NOACTIVATE, SWP_NOACTIVATE,
        SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNA, WM_CAPTURECHANGED,
        WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
        WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR,
        WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOPARENTNOTIFY, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    const TIMER_RETRY_PRESENT: usize = 1;
    const TIMER_WHEEL_SYNC: usize = 2;
    const MAILBOX_MIN_INTERVAL_US: u128 = 3300; // ~300Hz Mailbox 覆写：距 120Hz/240Hz VSync ≤3.3ms，无撕裂无背压
    const MAX_SINGLE_TEX: u32 = 16384;
    const TILE_DIM: u32 = 4096;
    const PREVIEW_LRU_CAP: usize = 6;

    const HLSL_SHADER: &str = r#"
cbuffer ViewerCB : register(b0) {
    float4 u_tileRect;
    float2 u_imgSize;
    float2 u_viewSize;
    float2 u_translate;
    float  u_scale;
    float  u_rotCos;
    float  u_rotSin;
    float  u_flopX;
    float  u_gray;
    float  _pad0;
    float4 u_bgColor;
};

struct VSOut {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VSOut vs_main(uint vid : SV_VertexID) {
    float2 q = float2((vid & 1) ? 1.0 : 0.0, (vid & 2) ? 1.0 : 0.0);
    float2 p = u_tileRect.xy + q * u_tileRect.zw - u_imgSize * 0.5;
    if (u_flopX > 0.5) p.x = -p.x;
    float2 pr = float2(p.x * u_rotCos - p.y * u_rotSin, p.x * u_rotSin + p.y * u_rotCos);
    float2 sc = pr * u_scale + u_translate;
    float2 ndc = float2(sc.x / max(u_viewSize.x * 0.5, 1.0), -sc.y / max(u_viewSize.y * 0.5, 1.0));
    VSOut o;
    o.pos = float4(ndc, 0.0, 1.0);
    o.uv = q;
    return o;
}

Texture2D u_tex : register(t0);
SamplerState u_samp : register(s0);

float4 ps_main(VSOut inp) : SV_TARGET {
    float4 c = u_tex.Sample(u_samp, inp.uv);
    float3 rgb = c.rgb;
    if (u_gray > 0.5) {
        float luma = dot(rgb, float3(0.2126, 0.7152, 0.0722));
        rgb = float3(luma, luma, luma);
    }
    rgb = rgb + u_bgColor.rgb * (1.0 - c.a);
    return float4(rgb, 1.0);
}
"#;

    #[repr(C)]
    #[derive(Copy, Clone)]
    struct ViewerCB {
        tile_rect: [f32; 4],
        img_size: [f32; 2],
        view_size: [f32; 2],
        translate: [f32; 2],
        scale: f32,
        rot_cos: f32,
        rot_sin: f32,
        flop_x: f32,
        gray: f32,
        _pad0: f32,
        bg_color: [f32; 4],
    }

    #[derive(Copy, Clone, PartialEq, Eq)]
    enum SlotKind {
        Fallback,
        Preview,
        Full,
    }

    struct DecodedUpload {
        epoch: u64,
        kind: SlotKind,
        cache_key: String,
        nat_w: u32,
        nat_h: u32,
        rgba: Vec<u8>,
    }

    #[derive(Clone)]
    struct GpuTile {
        srv: ID3D11ShaderResourceView,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    }

    #[derive(Clone)]
    struct GpuImage {
        cache_key: String,
        nat_w: u32,
        nat_h: u32,
        tiles: Vec<GpuTile>,
    }

    static DECODE_GEN: AtomicU64 = AtomicU64::new(1);
    static UPLOAD_QUEUE: OnceLock<Mutex<VecDeque<DecodedUpload>>> = OnceLock::new();
    static STATS_SNAPSHOT: OnceLock<Mutex<serde_json::Value>> = OnceLock::new();
    static CLASS_REGISTERED: OnceLock<bool> = OnceLock::new();

    fn upload_queue() -> &'static Mutex<VecDeque<DecodedUpload>> {
        UPLOAD_QUEUE.get_or_init(|| Mutex::new(VecDeque::new()))
    }

    fn stats_snapshot() -> &'static Mutex<serde_json::Value> {
        STATS_SNAPSHOT.get_or_init(|| Mutex::new(json!({ "supported": true, "initialized": false })))
    }

    fn wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn decode_image_file(path: &str) -> Result<(u32, u32, Vec<u8>), String> {
        let p = Path::new(path);
        if !p.exists() {
            return Err("文件不存在".to_string());
        }
        let reader = ImageReader::open(p)
            .map_err(|e| format!("打开图片失败: {e}"))?
            .with_guessed_format()
            .map_err(|e| format!("识别图片格式失败: {e}"))?;
        let mut decoder = reader.into_decoder().map_err(|e| format!("初始化解码器失败: {e}"))?;
        let orient = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
        let mut dyn_img = DynamicImage::from_decoder(decoder).map_err(|e| format!("解码图片失败: {e}"))?;
        dyn_img.apply_orientation(orient);
        let w = dyn_img.width();
        let h = dyn_img.height();
        if w == 0 || h == 0 {
            return Err("空图片尺寸".to_string());
        }
        let rgba = match dyn_img {
            DynamicImage::ImageRgb8(rgb) => rgb_to_opaque_rgba(rgb.as_raw()),
            other => {
                let mut buf = other.into_rgba8().into_raw();
                premultiply_rgba_in_place(&mut buf);
                buf
            }
        };
        Ok((w, h, rgba))
    }

    fn spawn_decode(app: AppHandle, epoch: u64, kind: SlotKind, path: String, version: u64) {
        let cache_key = format!("{}|{}", path, version);
        std::thread::spawn(move || {
            if DECODE_GEN.load(Ordering::Acquire) != epoch {
                return;
            }
            let Ok((nat_w, nat_h, rgba)) = decode_image_file(&path) else {
                return;
            };
            if DECODE_GEN.load(Ordering::Acquire) != epoch {
                return;
            }
            {
                let mut q = upload_queue().lock().unwrap_or_else(|e| e.into_inner());
                // 同槽位只保留最新一条
                q.retain(|item| !(item.epoch == epoch && item.kind == kind));
                q.push_back(DecodedUpload {
                    epoch,
                    kind,
                    cache_key,
                    nat_w,
                    nat_h,
                    rgba,
                });
            }
            let _ = app.run_on_main_thread(|| {
                ENGINE.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(eng) = guard.as_mut() {
                            eng.drain_uploads();
                        }
                    }
                });
            });
        });
    }

    fn compile_hlsl(entry: &str, target: &str) -> Result<ID3DBlob, String> {
        let entry_c = std::ffi::CString::new(entry).map_err(|e| e.to_string())?;
        let target_c = std::ffi::CString::new(target).map_err(|e| e.to_string())?;
        let mut blob: Option<ID3DBlob> = None;
        let mut err_blob: Option<ID3DBlob> = None;
        let hr = unsafe {
            D3DCompile(
                HLSL_SHADER.as_ptr() as *const c_void,
                HLSL_SHADER.len(),
                PCSTR::null(),
                None,
                None,
                PCSTR(entry_c.as_ptr() as *const u8),
                PCSTR(target_c.as_ptr() as *const u8),
                0,
                0,
                &mut blob,
                Some(&mut err_blob),
            )
        };
        if let Err(e) = hr {
            let msg = if let Some(eb) = err_blob {
                unsafe {
                    let slice = std::slice::from_raw_parts(eb.GetBufferPointer() as *const u8, eb.GetBufferSize());
                    String::from_utf8_lossy(slice).trim().to_string()
                }
            } else {
                e.to_string()
            };
            return Err(format!("HLSL compile {entry} failed: {msg}"));
        }
        blob.ok_or_else(|| format!("HLSL blob missing for {entry}"))
    }

    struct NativeViewerEngine {
        app: AppHandle,
        owner_hwnd: HWND,
        hwnd: Option<HWND>,
        device: ID3D11Device,
        ctx: ID3D11DeviceContext,
        factory: IDXGIFactory2,
        swap_chain: Option<IDXGISwapChain1>,
        rtv: Option<ID3D11RenderTargetView>,
        event_query: Option<ID3D11Query>,
        vs: ID3D11VertexShader,
        ps: ID3D11PixelShader,
        cb: ID3D11Buffer,
        sampler: ID3D11SamplerState,
        rasterizer: ID3D11RasterizerState,
        adapter_name: String,

        want_visible: bool,
        owner_hidden: bool,
        hwnd_shown: bool,
        disabled: bool,
        dirty: bool,
        retry_armed: bool,
        wheel_sync_armed: bool,
        last_present_at: Instant,
        transform_seq: u64,

        bound_x: i32,
        bound_y: i32,
        screen_x: i32,
        screen_y: i32,
        phys_w: u32,
        phys_h: u32,
        dpr: f64,
        viewer_left: f64,
        viewer_top: f64,
        viewer_w: f64,
        viewer_h: f64,
        main_client_h: f64,
        center_offset_x: f64,
        center_offset_y: f64,

        tx: f64,
        ty: f64,
        scale: f64,
        rot: i32,
        flop_x: bool,
        grayscale: bool,
        bg_color: [f32; 4],

        dragging: bool,
        did_drag: bool,
        drag_start_x: i32,
        drag_start_y: i32,
        drag_base_tx: f64,
        drag_base_ty: f64,
        dock_hover_sent: bool,
        last_wheel_sync: Instant,

        current_gen: u64,
        current_key: String,
        current_version: u64,
        logical_w: u32,
        logical_h: u32,
        use_full: bool,
        full_path: Option<String>,
        full_requested: bool,
        fallback_tex: Option<GpuImage>,
        preview_tex: Option<GpuImage>,
        full_tex: Option<GpuImage>,
        pending_full_upload: Option<DecodedUpload>,
        preview_lru: VecDeque<GpuImage>,

        present_count: u64,
        last_present_us: u64,
        max_present_us: u64,
        upload_ms: f64,
    }

    impl Drop for NativeViewerEngine {
        fn drop(&mut self) {
            self.destroy_surface();
        }
    }

    impl NativeViewerEngine {
        fn ensure_window_class() -> Result<(), String> {
            if *CLASS_REGISTERED.get().unwrap_or(&false) {
                return Ok(());
            }
            unsafe {
                let hinst = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;
                let cls_name = wide_null("PicNestNativeD3DViewport");
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    style: CS_DBLCLKS,
                    lpfnWndProc: Some(native_viewport_wndproc),
                    hInstance: hinst.into(),
                    hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
                    lpszClassName: PCWSTR(cls_name.as_ptr()),
                    ..Default::default()
                };
                let atom = RegisterClassExW(&wc);
                if atom == 0 {
                    return Err("RegisterClassExW failed".to_string());
                }
            }
            let _ = CLASS_REGISTERED.set(true);
            Ok(())
        }

        fn create(app: AppHandle, owner_hwnd: HWND) -> Result<Self, String> {
            Self::ensure_window_class()?;

            let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
            let mut device: Option<ID3D11Device> = None;
            let mut ctx: Option<ID3D11DeviceContext> = None;
            let mut chosen = D3D_FEATURE_LEVEL(0);
            unsafe {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    Default::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    Some(&mut chosen),
                    Some(&mut ctx),
                )
                .map_err(|e| format!("D3D11CreateDevice: {e}"))?;
            }
            let device = device.ok_or_else(|| "D3D11Device missing".to_string())?;
            let ctx = ctx.ok_or_else(|| "D3D11DeviceContext missing".to_string())?;

            let dxgi_device: IDXGIDevice = device.cast().map_err(|e| format!("cast IDXGIDevice: {e}"))?;
            if let Ok(dxgi_dev1) = device.cast::<IDXGIDevice1>() {
                unsafe { let _ = dxgi_dev1.SetMaximumFrameLatency(1); }
            }
            let adapter = unsafe { dxgi_device.GetAdapter().map_err(|e| format!("GetAdapter: {e}"))? };
            let adapter_name = unsafe {
                adapter
                    .GetDesc()
                    .map(|d| {
                        let end = d.Description.iter().position(|&c| c == 0).unwrap_or(d.Description.len());
                        String::from_utf16_lossy(&d.Description[..end])
                    })
                    .unwrap_or_else(|_| "D3D11 Hardware".to_string())
            };
            let factory: IDXGIFactory2 = unsafe { adapter.GetParent().map_err(|e| format!("GetParent IDXGIFactory2: {e}"))? };

            let mut event_query: Option<ID3D11Query> = None;
            let qdesc = D3D11_QUERY_DESC {
                Query: D3D11_QUERY_EVENT,
                MiscFlags: 0,
            };
            unsafe {
                let _ = device.CreateQuery(&qdesc, Some(&mut event_query));
            }

            let vs_blob = compile_hlsl("vs_main", "vs_5_0")?;
            let ps_blob = compile_hlsl("ps_main", "ps_5_0")?;
            let mut vs: Option<ID3D11VertexShader> = None;
            let mut ps: Option<ID3D11PixelShader> = None;
            unsafe {
                let vs_bytes = std::slice::from_raw_parts(vs_blob.GetBufferPointer() as *const u8, vs_blob.GetBufferSize());
                device.CreateVertexShader(vs_bytes, None, Some(&mut vs)).map_err(|e| format!("CreateVertexShader: {e}"))?;
                let ps_bytes = std::slice::from_raw_parts(ps_blob.GetBufferPointer() as *const u8, ps_blob.GetBufferSize());
                device.CreatePixelShader(ps_bytes, None, Some(&mut ps)).map_err(|e| format!("CreatePixelShader: {e}"))?;
            }
            let vs = vs.ok_or_else(|| "vs missing".to_string())?;
            let ps = ps.ok_or_else(|| "ps missing".to_string())?;

            let cb_desc = D3D11_BUFFER_DESC {
                ByteWidth: std::mem::size_of::<ViewerCB>() as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                ..Default::default()
            };
            let mut cb: Option<ID3D11Buffer> = None;
            unsafe {
                device.CreateBuffer(&cb_desc, None, Some(&mut cb)).map_err(|e| format!("CreateBuffer: {e}"))?;
            }
            let cb = cb.ok_or_else(|| "cb missing".to_string())?;

            let samp_desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_ANISOTROPIC,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MipLODBias: 0.0,
                MaxAnisotropy: 8,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                BorderColor: [0.0; 4],
                MinLOD: 0.0,
                MaxLOD: f32::MAX,
            };
            let mut sampler: Option<ID3D11SamplerState> = None;
            unsafe {
                device.CreateSamplerState(&samp_desc, Some(&mut sampler)).map_err(|e| format!("CreateSamplerState: {e}"))?;
            }
            let sampler = sampler.ok_or_else(|| "sampler missing".to_string())?;

            let rast_desc = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                DepthClipEnable: false.into(),
                ..Default::default()
            };
            let mut rasterizer: Option<ID3D11RasterizerState> = None;
            unsafe {
                device.CreateRasterizerState(&rast_desc, Some(&mut rasterizer)).map_err(|e| format!("CreateRasterizerState: {e}"))?;
            }
            let rasterizer = rasterizer.ok_or_else(|| "rasterizer missing".to_string())?;

            let engine = Self {
                app,
                owner_hwnd,
                hwnd: None,
                device,
                ctx,
                factory,
                swap_chain: None,
                rtv: None,
                event_query,
                vs,
                ps,
                cb,
                sampler,
                rasterizer,
                adapter_name,
                want_visible: false,
                owner_hidden: false,
                hwnd_shown: false,
                disabled: false,
                dirty: false,
                retry_armed: false,
                wheel_sync_armed: false,
                last_present_at: Instant::now(),
                transform_seq: 0,
                bound_x: 0,
                bound_y: 0,
                screen_x: 0,
                screen_y: 0,
                phys_w: 64,
                phys_h: 64,
                dpr: 1.0,
                viewer_left: 0.0,
                viewer_top: 0.0,
                viewer_w: 64.0,
                viewer_h: 64.0,
                main_client_h: 64.0,
                center_offset_x: 0.0,
                center_offset_y: 0.0,
                tx: 0.0,
                ty: 0.0,
                scale: 1.0,
                rot: 0,
                flop_x: false,
                grayscale: false,
                bg_color: [0.055, 0.063, 0.082, 1.0],
                dragging: false,
                did_drag: false,
                drag_start_x: 0,
                drag_start_y: 0,
                drag_base_tx: 0.0,
                drag_base_ty: 0.0,
                dock_hover_sent: false,
                last_wheel_sync: Instant::now(),
                current_gen: 0,
                current_key: String::new(),
                current_version: 0,
                logical_w: 0,
                logical_h: 0,
                use_full: false,
                full_path: None,
                full_requested: false,
                fallback_tex: None,
                preview_tex: None,
                full_tex: None,
                pending_full_upload: None,
                preview_lru: VecDeque::new(),
                present_count: 0,
                last_present_us: 0,
                max_present_us: 0,
                upload_ms: 0.0,
            };
            engine.publish_stats();
            Ok(engine)
        }

        fn destroy_surface(&mut self) {
            if self.dragging {
                self.dragging = false;
                unsafe { let _ = ReleaseCapture(); }
            }
            self.disarm_retry_timer();
            self.disarm_wheel_timer();
            self.dirty = false;
            self.rtv = None;
            unsafe {
                self.ctx.OMSetRenderTargets(None, None);
                self.ctx.Flush();
            }
            self.swap_chain = None;
            if let Some(hwnd) = self.hwnd.take() {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    let _ = DestroyWindow(hwnd);
                }
            }
            self.set_hwnd_shown(false);
        }

        fn ensure_surface(&mut self, sx: i32, sy: i32, w: u32, h: u32) -> Result<(HWND, bool), String> {
            let nw = w.max(2);
            let nh = h.max(2);
            if let Some(hwnd) = self.hwnd {
                if self.swap_chain.is_some() {
                    return Ok((hwnd, false));
                }
            }
            self.destroy_surface();
            let hinst = unsafe { GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))? };
            let cls_name = wide_null("PicNestNativeD3DViewport");
            // 按需新建 Owned WS_POPUP + 全新 DXGI SwapChain：
            // 退出灯箱或隐藏切图时旧窗体与旧交换链已彻底销毁，物理上杜绝 DWM 残留上一张图前端缓冲残像！
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOPARENTNOTIFY,
                    PCWSTR(cls_name.as_ptr()),
                    PCWSTR::null(),
                    WS_POPUP,
                    sx,
                    sy,
                    nw as i32,
                    nh as i32,
                    Some(self.owner_hwnd),
                    None,
                    Some(hinst.into()),
                    None,
                )
                .map_err(|e| format!("CreateWindowExW: {e}"))?
            };
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: nw,
                Height: nh,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 3,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                Flags: 0,
            };
            let swap_chain = unsafe {
                self.factory
                    .CreateSwapChainForHwnd(&self.device, hwnd, &desc, None, None)
                    .map_err(|e| {
                        let _ = DestroyWindow(hwnd);
                        format!("CreateSwapChainForHwnd: {e}")
                    })?
            };
            unsafe {
                let _ = self.factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
            }
            self.hwnd = Some(hwnd);
            self.swap_chain = Some(swap_chain);
            self.screen_x = sx;
            self.screen_y = sy;
            self.phys_w = nw;
            self.phys_h = nh;
            if let Err(e) = self.recreate_rtv() {
                self.destroy_surface();
                return Err(e);
            }
            Ok((hwnd, true))
        }

        fn wait_gpu_sync(&self) {
            let Some(ref q) = self.event_query else {
                unsafe { self.ctx.Flush(); }
                return;
            };
            unsafe {
                self.ctx.End(q);
                self.ctx.Flush();
            }
            let mut done: u32 = 0;
            let t0 = Instant::now();
            while t0.elapsed().as_millis() < 16 {
                let ok = unsafe {
                    self.ctx
                        .GetData(q, Some(&mut done as *mut u32 as *mut c_void), 4, 0)
                        .is_ok()
                };
                if ok && done != 0 {
                    break;
                }
                std::thread::yield_now();
            }
        }

        fn recreate_rtv(&mut self) -> Result<(), String> {
            self.rtv = None;
            let Some(ref sc) = self.swap_chain else {
                return Err("SwapChain missing".to_string());
            };
            let back_buf: ID3D11Texture2D = unsafe {
                sc.GetBuffer(0).map_err(|e| format!("SwapChain GetBuffer: {e}"))?
            };
            let mut rtv: Option<ID3D11RenderTargetView> = None;
            unsafe {
                self.device
                    .CreateRenderTargetView(&back_buf, None, Some(&mut rtv))
                    .map_err(|e| format!("CreateRenderTargetView: {e}"))?;
            }
            self.rtv = rtv;
            Ok(())
        }

        fn resize_if_needed(&mut self, w: u32, h: u32) {
            let nw = w.max(2);
            let nh = h.max(2);
            if nw == self.phys_w && nh == self.phys_h && self.rtv.is_some() {
                return;
            }
            self.phys_w = nw;
            self.phys_h = nh;
            let Some(ref sc) = self.swap_chain else {
                return;
            };
            self.rtv = None;
            unsafe {
                self.ctx.OMSetRenderTargets(None, None);
                self.ctx.Flush();
                let hr = sc.ResizeBuffers(
                    0,
                    nw,
                    nh,
                    DXGI_FORMAT_UNKNOWN,
                    DXGI_SWAP_CHAIN_FLAG(0),
                );
                if hr.is_err() {
                    self.disabled = true;
                    self.want_visible = false;
                    self.destroy_surface();
                    return;
                }
            }
            if self.recreate_rtv().is_err() {
                self.disabled = true;
                self.want_visible = false;
                self.destroy_surface();
            }
        }

        fn arm_retry_timer(&mut self) {
            if !self.retry_armed {
                if let Some(hwnd) = self.hwnd {
                    self.retry_armed = true;
                    unsafe {
                        let _ = SetTimer(Some(hwnd), TIMER_RETRY_PRESENT, 4, None);
                    }
                }
            }
        }

        fn disarm_retry_timer(&mut self) {
            if self.retry_armed {
                self.retry_armed = false;
                if let Some(hwnd) = self.hwnd {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_RETRY_PRESENT);
                    }
                }
            }
        }

        fn arm_wheel_timer(&mut self) {
            if let Some(hwnd) = self.hwnd {
                self.wheel_sync_armed = true;
                unsafe {
                    let _ = SetTimer(Some(hwnd), TIMER_WHEEL_SYNC, 50, None);
                }
            }
        }

        fn disarm_wheel_timer(&mut self) {
            if self.wheel_sync_armed {
                self.wheel_sync_armed = false;
                if let Some(hwnd) = self.hwnd {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_WHEEL_SYNC);
                    }
                }
            }
        }

        fn set_hwnd_shown(&mut self, shown: bool) {
            if self.hwnd_shown == shown {
                return;
            }
            self.hwnd_shown = shown;
            let _ = self.app.emit("picnest:native-viewer-state", json!({ "shown": shown }));
        }

        fn owner_client_to_screen(&self, cx: i32, cy: i32) -> (i32, i32) {
            let mut pt = POINT { x: cx, y: cy };
            unsafe {
                let _ = ClientToScreen(self.owner_hwnd, &mut pt);
            }
            (pt.x, pt.y)
        }

        fn sync_pos_to_owner(&mut self) {
            if self.disabled || !self.want_visible || self.owner_hidden || self.phys_w < 4 || self.phys_h < 4 {
                return;
            }
            let Some(hwnd) = self.hwnd else {
                return;
            };
            let (sx, sy) = self.owner_client_to_screen(self.bound_x, self.bound_y);
            if sx != self.screen_x || sy != self.screen_y {
                self.screen_x = sx;
                self.screen_y = sy;
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        sx,
                        sy,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
        }

        fn set_owner_hidden(&mut self, hidden: bool) {
            if self.owner_hidden == hidden {
                return;
            }
            self.owner_hidden = hidden;
            if hidden {
                self.destroy_surface();
            } else {
                self.show_if_ready();
            }
        }

        fn show_if_ready(&mut self) {
            if self.disabled || !self.want_visible || self.owner_hidden || self.phys_w < 4 || self.phys_h < 4 {
                return;
            }
            if self.active_image().is_none() {
                return;
            }
            let (sx, sy) = self.owner_client_to_screen(self.bound_x, self.bound_y);
            let Ok((hwnd, _fresh)) = self.ensure_surface(sx, sy, self.phys_w, self.phys_h) else {
                self.disabled = true;
                return;
            };
            if !self.hwnd_shown {
                self.screen_x = sx;
                self.screen_y = sy;
                self.try_present(0);
                // 等待 GPU 将新图首帧完全光栅进交换链后再显窗（~0.1ms），彻底杜绝首帧黑闪或残像
                self.wait_gpu_sync();
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        sx,
                        sy,
                        self.phys_w as i32,
                        self.phys_h as i32,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    let _ = ShowWindow(hwnd, SW_SHOWNA);
                }
                self.set_hwnd_shown(true);
            } else {
                if sx != self.screen_x || sy != self.screen_y {
                    self.screen_x = sx;
                    self.screen_y = sy;
                    unsafe {
                        let _ = SetWindowPos(
                            hwnd,
                            None,
                            sx,
                            sy,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }
                self.try_present(0);
            }
        }

        fn upload_gpu_image(&mut self, up: &DecodedUpload) -> Result<GpuImage, String> {
            let t0 = Instant::now();
            let grid = compute_tile_grid(up.nat_w, up.nat_h, MAX_SINGLE_TEX, TILE_DIM);
            let mut tiles = Vec::with_capacity(grid.len());
            let mut slice_buf: Vec<u8> = Vec::new();
            let full_stride = (up.nat_w as usize) * 4;

            for (sx, sy, sw, sh) in grid {
                let tex_desc = D3D11_TEXTURE2D_DESC {
                    Width: sw,
                    Height: sh,
                    MipLevels: 0,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
                };
                let mut tex: Option<ID3D11Texture2D> = None;
                unsafe {
                    self.device
                        .CreateTexture2D(&tex_desc, None, Some(&mut tex))
                        .map_err(|e| format!("CreateTexture2D: {e}"))?;
                }
                let tex = tex.ok_or_else(|| "Texture2D missing".to_string())?;

                let row_pitch = sw * 4;
                if sx == 0 && sy == 0 && sw == up.nat_w && sh == up.nat_h {
                    unsafe {
                        self.ctx.UpdateSubresource(
                            &tex,
                            0,
                            None,
                            up.rgba.as_ptr() as *const c_void,
                            row_pitch,
                            0,
                        );
                    }
                } else {
                    let tile_row = (sw as usize) * 4;
                    slice_buf.resize(tile_row * (sh as usize), 0);
                    for row in 0..(sh as usize) {
                        let src_off = (sy as usize + row) * full_stride + (sx as usize) * 4;
                        let dst_off = row * tile_row;
                        slice_buf[dst_off..dst_off + tile_row]
                            .copy_from_slice(&up.rgba[src_off..src_off + tile_row]);
                    }
                    unsafe {
                        self.ctx.UpdateSubresource(
                            &tex,
                            0,
                            None,
                            slice_buf.as_ptr() as *const c_void,
                            row_pitch,
                            0,
                        );
                    }
                }

                let srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_SRV {
                            MostDetailedMip: 0,
                            MipLevels: u32::MAX,
                        },
                    },
                };
                let mut srv: Option<ID3D11ShaderResourceView> = None;
                unsafe {
                    self.device
                        .CreateShaderResourceView(&tex, Some(&srv_desc), Some(&mut srv))
                        .map_err(|e| format!("CreateShaderResourceView: {e}"))?;
                }
                let srv = srv.ok_or_else(|| "SRV missing".to_string())?;
                unsafe {
                    self.ctx.GenerateMips(&srv);
                }

                tiles.push(GpuTile {
                    srv,
                    x: sx as f32 / up.nat_w as f32,
                    y: sy as f32 / up.nat_h as f32,
                    w: sw as f32 / up.nat_w as f32,
                    h: sh as f32 / up.nat_h as f32,
                });
            }

            self.upload_ms = t0.elapsed().as_secs_f64() * 1000.0;
            Ok(GpuImage {
                cache_key: up.cache_key.clone(),
                nat_w: up.nat_w,
                nat_h: up.nat_h,
                tiles,
            })
        }

        fn push_preview_lru(&mut self, img: GpuImage) {
            self.preview_lru.retain(|x| x.cache_key != img.cache_key);
            self.preview_lru.push_back(img);
            while self.preview_lru.len() > PREVIEW_LRU_CAP {
                self.preview_lru.pop_front();
            }
        }

        fn find_preview_lru(&mut self, cache_key: &str) -> Option<GpuImage> {
            if let Some(pos) = self.preview_lru.iter().position(|x| x.cache_key == cache_key) {
                let item = self.preview_lru.remove(pos)?;
                self.preview_lru.push_back(item.clone());
                return Some(item);
            }
            None
        }

        fn drain_uploads(&mut self) {
            let items: Vec<DecodedUpload> = {
                let mut q = upload_queue().lock().unwrap_or_else(|e| e.into_inner());
                q.drain(..).collect()
            };
            let mut changed = false;
            for up in items {
                if up.epoch != self.current_gen {
                    continue;
                }
                if up.kind == SlotKind::Full && self.dragging && (self.preview_tex.is_some() || self.fallback_tex.is_some()) {
                    // 拖拽过程中暂存原图，松手瞬间再上传，彻底避免拖动中插卡顿
                    self.pending_full_upload = Some(up);
                    continue;
                }
                if let Ok(gpu_img) = self.upload_gpu_image(&up) {
                    match up.kind {
                        SlotKind::Fallback => self.fallback_tex = Some(gpu_img),
                        SlotKind::Preview => {
                            self.push_preview_lru(gpu_img.clone());
                            self.preview_tex = Some(gpu_img);
                        }
                        SlotKind::Full => self.full_tex = Some(gpu_img),
                    }
                    changed = true;
                }
            }
            if changed {
                self.show_if_ready();
                self.publish_stats();
            }
        }

        fn flush_pending_full(&mut self) {
            if let Some(up) = self.pending_full_upload.take() {
                if up.epoch == self.current_gen {
                    if let Ok(gpu_img) = self.upload_gpu_image(&up) {
                        self.full_tex = Some(gpu_img);
                        self.show_if_ready();
                        self.publish_stats();
                    }
                }
            }
        }

        fn maybe_trigger_full_decode(&mut self) {
            if self.full_requested || self.full_tex.is_some() {
                return;
            }
            let mw = if self.logical_w > 0 {
                self.logical_w
            } else {
                self.preview_tex.as_ref().map(|t| t.nat_w).unwrap_or(0)
            };
            let mh = if self.logical_h > 0 {
                self.logical_h
            } else {
                self.preview_tex.as_ref().map(|t| t.nat_h).unwrap_or(0)
            };
            if self.use_full || should_use_full_res(self.scale, mw, mh, self.dpr) {
                if let Some(fp) = self.full_path.clone() {
                    self.use_full = true;
                    self.full_requested = true;
                    spawn_decode(self.app.clone(), self.current_gen, SlotKind::Full, fp, self.current_version);
                }
            }
        }

        fn active_image(&self) -> Option<&GpuImage> {
            if self.use_full {
                if let Some(ref f) = self.full_tex {
                    return Some(f);
                }
            }
            if let Some(ref p) = self.preview_tex {
                return Some(p);
            }
            if let Some(ref fb) = self.fallback_tex {
                return Some(fb);
            }
            self.full_tex.as_ref()
        }

        fn try_present(&mut self, _wait_ms: u32) {
            if self.disabled || !self.want_visible || self.phys_w == 0 || self.phys_h == 0 {
                return;
            }
            let Some(rtv) = self.rtv.clone() else {
                return;
            };
            self.dirty = false;
            self.disarm_retry_timer();

            let t0 = Instant::now();
            self.last_present_at = t0;
            let vp = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: self.phys_w as f32,
                Height: self.phys_h as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };

            unsafe {
                self.ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
                self.ctx.RSSetViewports(Some(&[vp]));
                self.ctx.RSSetState(&self.rasterizer);
                self.ctx.ClearRenderTargetView(&rtv, &self.bg_color);
            }

            let active = self.active_image().cloned();
            if let Some(img) = active {
                let mut mw = if self.logical_w > 0 { self.logical_w as f32 } else { img.nat_w as f32 };
                let mut mh = if self.logical_h > 0 { self.logical_h as f32 } else { img.nat_h as f32 };
                if img.nat_w > 0 && img.nat_h > 0 && mw > 0.0 && mh > 0.0 {
                    let nr = img.nat_w as f32 / img.nat_h as f32;
                    let tr = mw / mh;
                    if (nr - tr).abs() > 0.08 {
                        // EXIF 旋转或元数据尺寸暂不同步时直接用解码尺寸绘制，绝不跳空帧闪屏
                        mw = img.nat_w as f32;
                        mh = img.nat_h as f32;
                    }
                }
                if mw > 0.0 && mh > 0.0 && self.scale > 0.0 {
                    let dpr = self.dpr.max(1.0);
                    let view_w_css = (self.phys_w as f64 / dpr) as f32;
                    let view_h_css = (self.phys_h as f64 / dpr) as f32;
                    let rad = (self.rot as f64).to_radians();
                    let cos_r = rad.cos() as f32;
                    let sin_r = rad.sin() as f32;

                    unsafe {
                        self.ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                        self.ctx.IASetInputLayout(None);
                        self.ctx.VSSetShader(&self.vs, None);
                        self.ctx.PSSetShader(&self.ps, None);
                        self.ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
                        self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
                        self.ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
                    }

                    for tile in &img.tiles {
                        let cb_data = ViewerCB {
                            tile_rect: [tile.x * mw, tile.y * mh, tile.w * mw, tile.h * mh],
                            img_size: [mw, mh],
                            view_size: [view_w_css, view_h_css],
                            translate: [
                                (self.tx + self.center_offset_x) as f32,
                                (self.ty + self.center_offset_y) as f32,
                            ],
                            scale: self.scale as f32,
                            rot_cos: cos_r,
                            rot_sin: sin_r,
                            flop_x: if self.flop_x { 1.0 } else { 0.0 },
                            gray: if self.grayscale { 1.0 } else { 0.0 },
                            _pad0: 0.0,
                            bg_color: self.bg_color,
                        };
                        unsafe {
                            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                            if self.ctx.Map(&self.cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped)).is_ok() {
                                std::ptr::copy_nonoverlapping(
                                    &cb_data as *const ViewerCB,
                                    mapped.pData as *mut ViewerCB,
                                    1,
                                );
                                self.ctx.Unmap(&self.cb, 0);
                            }
                            self.ctx.PSSetShaderResources(0, Some(&[Some(tile.srv.clone())]));
                            self.ctx.Draw(4, 0);
                        }
                    }
                }
            }

            let Some(ref sc) = self.swap_chain else {
                return;
            };
            let hr = unsafe { sc.Present(0, DXGI_PRESENT(0)) };
            if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
                self.disabled = true;
                self.want_visible = false;
                self.destroy_surface();
                return;
            }
            let us = t0.elapsed().as_micros() as u64;
            self.present_count = self.present_count.saturating_add(1);
            self.last_present_us = us;
            if us > self.max_present_us {
                self.max_present_us = us;
            }
            if self.present_count <= 5 || self.present_count % 30 == 0 {
                self.publish_stats();
            }
        }

        fn emit_sync(&mut self, dragging: bool) {
            self.transform_seq = self.transform_seq.saturating_add(1);
            let _ = self.app.emit(
                "picnest:native-viewer-sync",
                json!({
                    "seq": self.transform_seq,
                    "tx": self.tx,
                    "ty": self.ty,
                    "scale": self.scale,
                    "dragging": dragging,
                }),
            );
        }

        fn apply_sync(&mut self, p: NativeSyncPayload) {
            if self.disabled {
                return;
            }
            self.dpr = p.dpr.max(1.0);
            self.viewer_left = p.viewer_left;
            self.viewer_top = p.viewer_top;
            self.viewer_w = p.viewer_w.max(1.0);
            self.viewer_h = p.viewer_h.max(1.0);
            self.main_client_h = p.main_client_h.max(1.0);
            self.center_offset_x = p.center_offset_x;
            self.center_offset_y = p.center_offset_y;
            self.rot = p.rot;
            self.flop_x = p.flop_x;
            self.grayscale = p.grayscale;
            self.bg_color = [p.bg_r, p.bg_g, p.bg_b, 1.0];

            // 仅在前端显式强制覆盖（适配/1:1/顶栏滑条/切图/从兜底层接回）时才接管变换，
            // 彻底杜绝滚轮缩放或异步回流时旧 scale 反冲造成画幅来回跳闪！
            if p.force_transform.unwrap_or(false) {
                self.tx = p.tx;
                self.ty = p.ty;
                self.scale = p.scale.clamp(0.05, 8.0);
            }

            if !p.visible || p.w < 4 || p.h < 4 {
                self.want_visible = false;
                self.dock_hover_sent = false;
                // 隐藏即销毁旧交换链表面（保留 Device/Shader/纹理），杜绝任何残像闪帧（Dock 旋转/切图/重开灯箱均零残像）
                self.destroy_surface();
                self.publish_stats();
                return;
            }

            let nw = p.w as u32;
            let nh = p.h as u32;
            let size_changed = nw != self.phys_w || nh != self.phys_h;
            let (sx, sy) = self.owner_client_to_screen(p.x, p.y);
            let pos_changed = p.x != self.bound_x || p.y != self.bound_y || sx != self.screen_x || sy != self.screen_y;
            self.bound_x = p.x;
            self.bound_y = p.y;

            if !self.want_visible {
                self.want_visible = true;
                self.dock_hover_sent = false;
            }

            if self.hwnd.is_some() {
                if size_changed {
                    // 先重建交换链并立刻渲染新尺寸帧，再同步窗体大小，杜绝 ResizeBuffers 后闪一帧空黑
                    self.resize_if_needed(nw, nh);
                    if self.active_image().is_some() && !self.owner_hidden {
                        self.try_present(0);
                    }
                    self.screen_x = sx;
                    self.screen_y = sy;
                    if let Some(hwnd) = self.hwnd {
                        unsafe {
                            let _ = SetWindowPos(
                                hwnd,
                                None,
                                sx,
                                sy,
                                p.w,
                                p.h,
                                SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                    }
                } else if pos_changed {
                    self.screen_x = sx;
                    self.screen_y = sy;
                    if let Some(hwnd) = self.hwnd {
                        unsafe {
                            let _ = SetWindowPos(
                                hwnd,
                                None,
                                sx,
                                sy,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                    }
                }
            } else {
                self.phys_w = nw.max(2);
                self.phys_h = nh.max(2);
                self.screen_x = sx;
                self.screen_y = sy;
            }

            self.show_if_ready();
            self.maybe_trigger_full_decode();
            self.publish_stats();
        }

        fn apply_image(&mut self, p: NativeImagePayload) {
            if self.disabled {
                return;
            }
            let same_image = self.current_key == p.key && self.current_version == p.version;
            self.logical_w = p.width;
            self.logical_h = p.height;
            self.use_full = p.use_full;

            if !same_image {
                let epoch = DECODE_GEN.fetch_add(1, Ordering::AcqRel) + 1;
                self.current_gen = epoch;
                // 切图瞬间立即清空上一张图尚未消费的解码缓冲，防止高速翻图时内存瞬时堆积
                if let Ok(mut q) = upload_queue().lock() {
                    q.retain(|item| item.epoch == epoch);
                }
                self.current_key = p.key;
                self.current_version = p.version;
                self.fallback_tex = None;
                self.preview_tex = None;
                self.full_tex = None;
                self.pending_full_upload = None;
                self.full_path = p.full_path.clone();
                self.full_requested = false;

                // 若切新图时窗口处于隐藏态（例如在底部 Dock 切图或关灯箱后重开），直接销毁旧交换链，
                // 物理抹除上一张图的 DWM 前端缓冲，杜绝切回显窗瞬间闪出一帧上一张图残像！
                if !self.hwnd_shown {
                    self.destroy_surface();
                }

                if let Some(prev) = p.preview_path.filter(|s| !s.is_empty()) {
                    let ck = format!("{}|{}", prev, p.version);
                    if let Some(hit) = self.find_preview_lru(&ck) {
                        self.preview_tex = Some(hit);
                    } else {
                        spawn_decode(self.app.clone(), epoch, SlotKind::Preview, prev, p.version);
                    }
                }
                if self.preview_tex.is_none() {
                    if let Some(fb) = p.fallback_path.filter(|s| !s.is_empty()) {
                        let ck = format!("{}|{}", fb, p.version);
                        if let Some(hit) = self.find_preview_lru(&ck) {
                            self.fallback_tex = Some(hit);
                        } else {
                            spawn_decode(self.app.clone(), epoch, SlotKind::Fallback, fb, p.version);
                        }
                    }
                }
                if p.use_full {
                    if let Some(fp) = self.full_path.clone().filter(|s| !s.is_empty()) {
                        self.full_requested = true;
                        spawn_decode(self.app.clone(), epoch, SlotKind::Full, fp, p.version);
                    }
                }
                if self.active_image().is_some() {
                    self.show_if_ready();
                } else if self.hwnd_shown || self.hwnd.is_some() {
                    // 新图纹理尚未到达 GPU：销毁含旧图缓冲的交换链，露出底下 WebGL2 预加载帧，新图就绪后再全新建立
                    self.destroy_surface();
                }
                self.publish_stats();
                return;
            }

            // 同一张图补齐迟到的预览或全分辨率路径
            if let Some(prev) = p.preview_path.filter(|s| !s.is_empty()) {
                let ck = format!("{}|{}", prev, p.version);
                let already = self.preview_tex.as_ref().map(|t| t.cache_key == ck).unwrap_or(false);
                if !already {
                    if let Some(hit) = self.find_preview_lru(&ck) {
                        self.preview_tex = Some(hit);
                        self.show_if_ready();
                    } else {
                        spawn_decode(self.app.clone(), self.current_gen, SlotKind::Preview, prev, p.version);
                    }
                }
            }
            if let Some(fp) = p.full_path.filter(|s| !s.is_empty()) {
                let path_changed = self.full_path.as_deref() != Some(fp.as_str());
                if path_changed {
                    self.full_path = Some(fp);
                    self.full_tex = None;
                    self.full_requested = false;
                }
            }
            self.maybe_trigger_full_decode();
            self.show_if_ready();
            self.publish_stats();
        }

        fn hide(&mut self, release_textures: bool) {
            self.want_visible = false;
            self.dock_hover_sent = false;
            // 无论临时隐藏还是退出灯箱，均销毁旧表面彻底消除 DWM 旧前端缓冲残像
            self.destroy_surface();
            if release_textures {
                DECODE_GEN.fetch_add(1, Ordering::AcqRel);
                if let Ok(mut q) = upload_queue().lock() {
                    q.clear();
                }
                self.current_key.clear();
                self.current_version = 0;
                self.fallback_tex = None;
                self.preview_tex = None;
                self.full_tex = None;
                self.pending_full_upload = None;
                self.full_requested = false;
                self.preview_lru.clear();
            }
            self.publish_stats();
        }

        fn publish_stats(&self) {
            let active = self.active_image();
            let using_full = self.use_full && self.full_tex.is_some();
            let val = json!({
                "supported": true,
                "initialized": true,
                "disabled": self.disabled,
                "visible": self.hwnd_shown,
                "wantVisible": self.want_visible,
                "adapter": self.adapter_name,
                "mailbox": true,
                "usingFull": using_full,
                "texW": active.map(|a| a.nat_w).unwrap_or(0),
                "texH": active.map(|a| a.nat_h).unwrap_or(0),
                "tiles": active.map(|a| a.tiles.len()).unwrap_or(0),
                "presentCount": self.present_count,
                "lastPresentUs": self.last_present_us,
                "maxPresentUs": self.max_present_us,
                "uploadMs": (self.upload_ms * 100.0).round() / 100.0,
            });
            if let Ok(mut g) = stats_snapshot().lock() {
                *g = val;
            }
        }
    }

    thread_local! {
        static ENGINE: RefCell<Option<NativeViewerEngine>> = const { RefCell::new(None) };
    }

    fn loword_i16(v: usize) -> i32 {
        (v as u16) as i16 as i32
    }

    fn hiword_i16(v: usize) -> i32 {
        ((v >> 16) as u16) as i16 as i32
    }

    unsafe extern "system" fn native_viewport_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_MOUSEACTIVATE => {
                // 不抢占 WebView2 键盘焦点；若主窗此时在后台（如刚从 Eagle 切回），顺手把主窗提至前台
                ENGINE.with(|cell| {
                    if let Ok(guard) = cell.try_borrow() {
                        if let Some(eng) = guard.as_ref() {
                            if eng.hwnd == Some(hwnd) {
                                unsafe {
                                    if GetForegroundWindow() != eng.owner_hwnd {
                                        let _ = SetForegroundWindow(eng.owner_hwnd);
                                    }
                                }
                            }
                        }
                    }
                });
                return LRESULT(MA_NOACTIVATE as isize);
            }
            WM_SETCURSOR => {
                unsafe {
                    if let Ok(cur) = LoadCursorW(None, IDC_HAND) {
                        SetCursor(Some(cur));
                        return LRESULT(1);
                    }
                }
            }
            WM_PAINT => {
                unsafe { let _ = ValidateRect(Some(hwnd), None); }
                ENGINE.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(eng) = guard.as_mut() {
                            if eng.hwnd == Some(hwnd) && eng.hwnd_shown {
                                eng.try_present(8);
                            }
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_TIMER => {
                if wparam.0 == TIMER_RETRY_PRESENT {
                    ENGINE.with(|cell| {
                        if let Ok(mut guard) = cell.try_borrow_mut() {
                            if let Some(eng) = guard.as_mut() {
                                if eng.hwnd == Some(hwnd) && eng.dirty && eng.hwnd_shown {
                                    eng.try_present(0);
                                } else if eng.hwnd == Some(hwnd) {
                                    eng.disarm_retry_timer();
                                }
                            }
                        }
                    });
                    return LRESULT(0);
                }
                if wparam.0 == TIMER_WHEEL_SYNC {
                    ENGINE.with(|cell| {
                        if let Ok(mut guard) = cell.try_borrow_mut() {
                            if let Some(eng) = guard.as_mut() {
                                if eng.hwnd == Some(hwnd) {
                                    eng.disarm_wheel_timer();
                                    eng.emit_sync(eng.dragging);
                                }
                            }
                        }
                    });
                    return LRESULT(0);
                }
            }
            WM_LBUTTONDOWN => {
                let x = loword_i16(lparam.0 as usize);
                let y = hiword_i16(lparam.0 as usize);
                unsafe { let _ = SetCapture(hwnd); }
                ENGINE.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(eng) = guard.as_mut() {
                            if eng.hwnd == Some(hwnd) {
                                eng.dragging = true;
                                eng.did_drag = false;
                                eng.drag_start_x = x;
                                eng.drag_start_y = y;
                                eng.drag_base_tx = eng.tx;
                                eng.drag_base_ty = eng.ty;
                                eng.dock_hover_sent = false;
                                eng.emit_sync(true);
                            }
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let x = loword_i16(lparam.0 as usize);
                let y = hiword_i16(lparam.0 as usize);
                ENGINE.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(eng) = guard.as_mut() {
                            if eng.hwnd != Some(hwnd) {
                                return;
                            }
                            if eng.dragging {
                                let dpr = eng.dpr.max(1.0);
                                let dx = (x - eng.drag_start_x) as f64 / dpr;
                                let dy = (y - eng.drag_start_y) as f64 / dpr;
                                if dx * dx + dy * dy > 16.0 {
                                    eng.did_drag = true;
                                }
                                eng.tx = eng.drag_base_tx + dx;
                                eng.ty = eng.drag_base_ty + dy;
                                // 零延迟 Mailbox 热路径：直刷 DWM 待翻页后备缓冲，最新坐标距 VSync ≤3.3ms
                                if eng.last_present_at.elapsed().as_micros() >= MAILBOX_MIN_INTERVAL_US {
                                    eng.try_present(0);
                                } else {
                                    eng.dirty = true;
                                    eng.arm_retry_timer();
                                }
                            } else {
                                // 非拖动状态：检测鼠标进入底部悬浮工具条触发区（62px × 420px，与前端 86px 退出形成 24px 迟滞防抖）
                                let dpr = eng.dpr.max(1.0);
                                let win_x = (eng.bound_x + x) as f64 / dpr;
                                let win_y = (eng.bound_y + y) as f64 / dpr;
                                let from_bottom = eng.main_client_h - win_y;
                                let from_center = (win_x - (eng.viewer_left + eng.viewer_w * 0.5)).abs();
                                let in_dock = (0.0..=62.0).contains(&from_bottom) && from_center <= 210.0;
                                if in_dock && !eng.dock_hover_sent {
                                    eng.dock_hover_sent = true;
                                    let _ = eng.app.emit("picnest:native-viewer-dock-hover", json!({ "show": true }));
                                }
                            }
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED => {
                if msg == WM_LBUTTONUP {
                    unsafe { let _ = ReleaseCapture(); }
                }
                ENGINE.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(eng) = guard.as_mut() {
                            if eng.hwnd == Some(hwnd) && eng.dragging {
                                eng.dragging = false;
                                if eng.dirty {
                                    eng.try_present(16);
                                }
                                eng.emit_sync(false);
                                eng.flush_pending_full();
                            }
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_LBUTTONDBLCLK => {
                ENGINE.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(eng) = guard.as_mut() {
                            if eng.hwnd == Some(hwnd) {
                                let _ = eng.app.emit("picnest:native-viewer-dblclick", json!({}));
                            }
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_RBUTTONDOWN => {
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                let x = loword_i16(lparam.0 as usize);
                let y = hiword_i16(lparam.0 as usize);
                ENGINE.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(eng) = guard.as_mut() {
                            if eng.hwnd == Some(hwnd) {
                                let dpr = eng.dpr.max(1.0);
                                let client_x = (eng.bound_x + x) as f64 / dpr;
                                let client_y = (eng.bound_y + y) as f64 / dpr;
                                eng.emit_sync(false);
                                let _ = eng.app.emit(
                                    "picnest:native-viewer-contextmenu",
                                    json!({ "clientX": client_x, "clientY": client_y }),
                                );
                            }
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) as u16) as i16;
                let mut pt = POINT {
                    x: loword_i16(lparam.0 as usize),
                    y: hiword_i16(lparam.0 as usize),
                };
                unsafe { let _ = ScreenToClient(hwnd, &mut pt); }
                ENGINE.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(eng) = guard.as_mut() {
                            if eng.hwnd != Some(hwnd) {
                                return;
                            }
                            let dpr = eng.dpr.max(1.0);
                            let view_w_css = eng.phys_w as f64 / dpr;
                            let view_h_css = eng.phys_h as f64 / dpr;
                            let (nx, ny, ns) = compute_wheel_zoom(
                                eng.tx,
                                eng.ty,
                                eng.scale,
                                delta,
                                pt.x as f64 / dpr,
                                pt.y as f64 / dpr,
                                view_w_css,
                                view_h_css,
                                eng.center_offset_x,
                                eng.center_offset_y,
                            );
                            eng.tx = nx;
                            eng.ty = ny;
                            eng.scale = ns;
                            if eng.dragging {
                                eng.drag_base_tx = nx;
                                eng.drag_base_ty = ny;
                                eng.drag_start_x = pt.x;
                                eng.drag_start_y = pt.y;
                            }
                            eng.try_present(0);
                            eng.maybe_trigger_full_decode();
                            if eng.last_wheel_sync.elapsed().as_millis() >= 40 {
                                eng.last_wheel_sync = Instant::now();
                                eng.disarm_wheel_timer();
                                eng.emit_sync(eng.dragging);
                            } else {
                                eng.arm_wheel_timer();
                            }
                        }
                    }
                });
                return LRESULT(0);
            }
            _ => {}
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    pub fn sync_on_main(app: AppHandle, window: WebviewWindow, payload: NativeSyncPayload) -> serde_json::Value {
        let Ok(raw_hwnd) = window.hwnd() else {
            return json!({ "ok": false, "error": "missing parent hwnd" });
        };
        let parent_raw = raw_hwnd.0 as isize;
        let app_c = app.clone();
        let res = app.run_on_main_thread(move || {
            ENGINE.with(|cell| {
                let mut guard = cell.borrow_mut();
                if guard.is_none() {
                    if !payload.visible {
                        return;
                    }
                    match NativeViewerEngine::create(app_c, HWND(parent_raw as *mut c_void)) {
                        Ok(eng) => *guard = Some(eng),
                        Err(e) => {
                            crate::media_server::diag_push(&format!("native_viewer init failed: {e}"));
                            if let Ok(mut st) = stats_snapshot().lock() {
                                *st = json!({ "supported": true, "initialized": false, "error": e });
                            }
                            return;
                        }
                    }
                }
                if let Some(eng) = guard.as_mut() {
                    eng.apply_sync(payload);
                }
            });
        });
        match res {
            Ok(_) => json!({ "ok": true }),
            Err(e) => json!({ "ok": false, "error": e.to_string() }),
        }
    }

    pub fn set_image_on_main(app: AppHandle, window: WebviewWindow, payload: NativeImagePayload) -> serde_json::Value {
        let Ok(raw_hwnd) = window.hwnd() else {
            return json!({ "ok": false, "error": "missing parent hwnd" });
        };
        let parent_raw = raw_hwnd.0 as isize;
        let app_c = app.clone();
        let res = app.run_on_main_thread(move || {
            ENGINE.with(|cell| {
                let mut guard = cell.borrow_mut();
                if guard.is_none() {
                    match NativeViewerEngine::create(app_c, HWND(parent_raw as *mut c_void)) {
                        Ok(eng) => *guard = Some(eng),
                        Err(e) => {
                            crate::media_server::diag_push(&format!("native_viewer init failed: {e}"));
                            if let Ok(mut st) = stats_snapshot().lock() {
                                *st = json!({ "supported": true, "initialized": false, "error": e });
                            }
                            return;
                        }
                    }
                }
                if let Some(eng) = guard.as_mut() {
                    eng.apply_image(payload);
                }
            });
        });
        match res {
            Ok(_) => json!({ "ok": true }),
            Err(e) => json!({ "ok": false, "error": e.to_string() }),
        }
    }

    pub fn hide_on_main(app: AppHandle, release_textures: bool) -> serde_json::Value {
        let res = app.run_on_main_thread(move || {
            ENGINE.with(|cell| {
                if let Some(eng) = cell.borrow_mut().as_mut() {
                    eng.hide(release_textures);
                }
            });
        });
        match res {
            Ok(_) => json!({ "ok": true }),
            Err(e) => json!({ "ok": false, "error": e.to_string() }),
        }
    }

    pub fn sync_owner_pos_direct() {
        ENGINE.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut() {
                if let Some(eng) = guard.as_mut() {
                    eng.sync_pos_to_owner();
                }
            }
        });
    }

    pub fn set_owner_hidden_direct(hidden: bool) {
        ENGINE.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut() {
                if let Some(eng) = guard.as_mut() {
                    eng.set_owner_hidden(hidden);
                }
            }
        });
    }

    pub fn set_owner_hidden_on_main(app: &AppHandle, hidden: bool) {
        let _ = app.run_on_main_thread(move || {
            set_owner_hidden_direct(hidden);
        });
    }

    pub fn current_stats() -> serde_json::Value {
        stats_snapshot()
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| json!({ "supported": true, "initialized": false }))
    }
}

#[tauri::command]
pub fn native_viewer_sync(
    app: AppHandle,
    window: WebviewWindow,
    payload: NativeSyncPayload,
) -> serde_json::Value {
    #[cfg(windows)]
    {
        win_d3d::sync_on_main(app, window, payload)
    }
    #[cfg(not(windows))]
    {
        let _ = (app, window, payload);
        json!({ "ok": false, "supported": false })
    }
}

#[tauri::command]
pub fn native_viewer_set_image(
    app: AppHandle,
    window: WebviewWindow,
    payload: NativeImagePayload,
) -> serde_json::Value {
    #[cfg(windows)]
    {
        win_d3d::set_image_on_main(app, window, payload)
    }
    #[cfg(not(windows))]
    {
        let _ = (app, window, payload);
        json!({ "ok": false, "supported": false })
    }
}

#[tauri::command]
pub fn native_viewer_hide(app: AppHandle, release_textures: Option<bool>) -> serde_json::Value {
    #[cfg(windows)]
    {
        win_d3d::hide_on_main(app, release_textures.unwrap_or(false))
    }
    #[cfg(not(windows))]
    {
        let _ = (app, release_textures);
        json!({ "ok": false, "supported": false })
    }
}

#[tauri::command]
pub fn native_viewer_stats() -> serde_json::Value {
    #[cfg(windows)]
    {
        win_d3d::current_stats()
    }
    #[cfg(not(windows))]
    {
        json!({ "supported": false })
    }
}

pub fn sync_owner_pos_direct() {
    #[cfg(windows)]
    {
        win_d3d::sync_owner_pos_direct();
    }
}

pub fn on_owner_resized_direct(w: u32, h: u32) {
    #[cfg(windows)]
    {
        if w == 0 || h == 0 {
            win_d3d::set_owner_hidden_direct(true);
        } else {
            win_d3d::set_owner_hidden_direct(false);
            win_d3d::sync_owner_pos_direct();
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (w, h);
    }
}

pub fn set_owner_hidden(app: &AppHandle, hidden: bool) {
    #[cfg(windows)]
    {
        win_d3d::set_owner_hidden_on_main(app, hidden);
    }
    #[cfg(not(windows))]
    {
        let _ = (app, hidden);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_zoom_keeps_anchor_point_invariant_with_center_offset() {
        // .viewer (0,0,1000,800) center=(500,400); native HWND (0,42,1000,758) center=(500,421)
        // center_offset_y = 400 - 421 = -21; cursor at viewer center -> native client y = 358
        let (tx, ty, sc) = compute_wheel_zoom(0.0, 0.0, 1.0, 120, 500.0, 358.0, 1000.0, 758.0, 0.0, -21.0);
        assert!((sc - 1.12).abs() < 1e-9);
        assert!(tx.abs() < 1e-9);
        assert!(ty.abs() < 1e-9);

        // Cursor 100px right of center should shift tx left by 100*(1.12-1)=12px
        let (tx2, ty2, sc2) = compute_wheel_zoom(0.0, 0.0, 1.0, 120, 600.0, 358.0, 1000.0, 758.0, 0.0, -21.0);
        assert!((sc2 - 1.12).abs() < 1e-9);
        assert!((tx2 - (-12.0)).abs() < 1e-6);
        assert!(ty2.abs() < 1e-9);
    }

    #[test]
    fn tile_grid_keeps_single_texture_up_to_16k_and_slices_giants() {
        assert_eq!(compute_tile_grid(2500, 6361, 16384, 4096), vec![(0, 0, 2500, 6361)]);
        let giant = compute_tile_grid(5000, 20000, 16384, 4096);
        assert_eq!(giant.len(), 2 * 5);
        assert_eq!(giant[0], (0, 0, 4096, 4096));
        assert_eq!(*giant.last().unwrap(), (4096, 16384, 904, 3616));
    }

    #[test]
    fn premultiply_and_rgb_expansion_preserve_exact_pixels() {
        let mut px = vec![200, 100, 50, 128, 255, 0, 12, 0, 10, 20, 30, 255];
        premultiply_rgba_in_place(&mut px);
        assert_eq!(&px[0..4], &[100, 50, 25, 128]);
        assert_eq!(&px[4..8], &[0, 0, 0, 0]);
        assert_eq!(&px[8..12], &[10, 20, 30, 255]);

        let out = rgb_to_opaque_rgba(&[12, 34, 56, 78, 90, 120]);
        assert_eq!(out, vec![12, 34, 56, 255, 78, 90, 120, 255]);
    }
}
