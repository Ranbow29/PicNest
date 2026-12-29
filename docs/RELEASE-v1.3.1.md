# PicNest v1.3.1 (纯 Rust 原生 Direct3D 11 零延迟灯箱 · WebGL2 硬件舞台 · 超大原图跟手拖拽)

> 🎨 **专为画师、原画设计师与视觉创作者打造的轻量级开源本地素材管理中心**  
> 本次版本针对 **大图灯箱拖拽与缩放跟手度** 进行了一次彻底的底层架构跃迁：在 Windows 上引入 **纯 Rust 原生 Direct3D 11 + DXGI Flip-Model Mailbox 独立视口引擎**，绕开 WebView2 / Chromium 的浏览器输入与合成管线，让千万像素原稿的平移与滚轮缩放真正做到“贴死鼠标指针、零频闪零掉帧”，同时绿色便携包依然控制在 **`5.00 MB`**。

---

## ✨ v1.3.1 核心更新亮点

### 1. 纯 Rust 原生 Direct3D 11 + DXGI Mailbox 硬件灯箱引擎（Windows）
- **独立 Owned `WS_POPUP` 零频闪视口**：拥有独立的 DWM 顶层合成层，彻底根绝与 WebView2 DirectComposition 表面同级重叠导致的偶发抢层频闪；主窗拖动（`WM_MOVE`）、最小化/托盘恢复与跨屏 DPI 切换（如 `1.25×` 主屏 ⇄ `2.5×` 数位屏）锁步跟随，点击即唤醒主窗且绝不抢占 WebView2 键盘焦点（`← / → / Esc / 0 / 1-5` 照常生效）。
- **零 IPC 鼠标热路径 + Mailbox 低延迟提交**：拖拽（`WM_MOUSEMOVE`）与滚轮缩放（`WM_MOUSEWHEEL`，支持高精度触控板连续缩放）直接在 Win32 主线程零 IPC 闭环完成；采用 `BufferCount = 3` + `DXGI_SWAP_EFFECT_FLIP_DISCARD` + `IDXGIDevice1::SetMaximumFrameLatency(1)` + `Present(0, 0)` Mailbox 模式，在 VSync 前持续覆写最新光标帧，无撕裂、无排队背压。
- **原图画质与超大分辨率无卡顿**：硬件 `GenerateMips` + `8×` 各向异性过滤；单纹理直出上限 `16384px`，超长条漫与巨幅原稿自动 `4096px` GPU 瓦片分块；旋转 / 水平翻转 / 黑白预览直进 HLSL Shader；后台多线程 EXIF 方向矫正解码（不透明 JPG 走零乘法快速通道，透明图预乘 Alpha 消除黑边）、6 槽预览纹理 LRU；拖拽过程中如原图恰好解码完成会自动暂存至松手瞬间上传，拖动中途零掉帧，翻图或关闭灯箱时立即清空旧解码队列释放内存。

### 2. 原生 D3D11 ⇄ WebGL2 双层像素级无缝交接
- **WebGL2 零重绘纹理引擎（兼作简报模式与兜底主引擎）**：彻底取代旧版 2D Canvas `overscan` 与同步 `ctx.drawImage` 悬崖重绘，改为全 WebGL2 GPU 纹理管线（硬件 Mipmap + 各向异性过滤、8192px 单纹理与 2048px 自动分块、`fetch + createImageBitmap` 后台线程解码、`pointerrawupdate` 高回报率坐标直推）。
- **零黑闪无缝退让**：WebGL2 舞台常驻像素对齐垫底；开灯箱 FLIP 入场动效期间由 WebGL2 流畅播放、Rust 后台并行预解码上显存，落地 0ms 无缝切入原生 D3D11；移入底部 Dock（含 24px 边界迟滞防抖）、右键菜单、裁切、顶栏弹板、更新窗、长任务浮条、侧栏/详情面板拖宽，以及 GIF / SVG / AVIF 等非内置解码格式时自动无感让位。
- **纯净画作焦点**：移除灯箱与简报模式的流光模糊图底背景与多重投影，灯箱顶栏采用与舞台一致的纯色底，杜绝高光原图下顶栏控件失焦及跨层接缝。

### 3. 全站拖拽与交互顺滑度打磨
- **消除侧栏/详情拖宽“橡皮筋”滞后**：拖拽调整侧栏或详情宽度期间禁用 `margin-left` 340ms 缓动并将 `localStorage` 持久化延迟至松手落盘，拖宽 1:1 跟手。
- **消除灯箱拖图期间后台干扰**：灯箱开启时自动卸载黑曜棱镜潮汐层并暂停全局 `pointermove` 监听与画纸 SVG 噪点叠加，拖图期间自动关闭详情面板毛玻璃模糊，释放全部合成带宽给画面。
- **修复原生拖出（`WH_MOUSE_LL`）阻塞**：`drag.rs` 缓存主窗 `HWND` 改用直接 Win32 `GetWindowRect` 轮询窗口边界，消除跨线程阻塞 Tauri 主消息循环；网格重排指示线改走 `translate3d` GPU 合成。

### 4. 自动更新抗 403 限流加固
- **零配额 GitHub 网页全功能兜底链**：修复共享代理节点触发 GitHub REST API 403 限流（每小时 60 次）时 `curl --fail` 误杀兜底逻辑的问题；当 API 受限时自动无缝切换至 `releases/latest` + `expanded_assets` + Raw Release Markdown 通道，同样完整获取版本号、更新日志、便携包下载直链与官方 SHA-256 校验和，国内共享节点也能一键热更新。

---

## 📦 下载与校验 (Assets)

| 文件名 | 说明 | 文件大小 | SHA-256 校验和 |
| :--- | :--- | :--- | :--- |
| **`PicNest-v1.3.1-windows-x64-portable.zip`** | 绿色便携包（内含 `PicNest.exe` 与画师指南） | **5.00 MB** | `DAD7F3684E08B855B475F54D0EA0D562AE4B0141BDC5DC6A4AD995AAEA15DFEB` |

> **使用方法**：
> - **全新使用**：解压 `PicNest-v1.3.1-windows-x64-portable.zip` 到任意目录双击 `PicNest.exe` 即可使用。
> - **老版本升级**：v1.3.0 / v1.2.x / v1.1.x 用户可在软件内点击「? 帮助」→「检查新版本」，自动校验 SHA-256 无感热更新。
