# PicNest (图巢) 🪺

<p align="center">
  <img src="branding/final/picnest-icon-256.png" width="128" height="128" alt="PicNest Logo" />
</p>

<p align="center">
  <strong>直链索引 · 物理无损 · 暖纸金调 · 专为画师与创作者打造的桌面图片素材管理中心</strong><br>
  <em>The in-place, non-destructive desktop digital asset manager for artists and creators.</em>
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-blue.svg" alt="License: GPL-3.0"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-brightgreen.svg" alt="Platform">
  <img src="https://img.shields.io/badge/version-v1.3.1-orange.svg" alt="Version">
  <img src="https://img.shields.io/badge/rust-1.80%2B-dea584.svg" alt="Rust">
  <img src="https://img.shields.io/badge/tauri-v2-24c8db.svg" alt="Tauri v2">
  <img src="https://img.shields.io/badge/vue-3.5-brightgreen.svg" alt="Vue">
</p>

---

## 📖 为什么诞生？(Our Philosophy)

市面上许多传统的素材管理软件（如 Eagle），习惯将用户珍藏的图片复制打碎进私有的 `images/<id>.info/` 深度平铺结构中。一旦脱离软件，原本整洁的文件夹层级就会化为乌有，原图名也被剥夺，形成了事实上的“数据黑盒绑定”。

**PicNest 坚信：你的物理文件系统本身才是唯一的真理。**

- **直链索引（In-place Direct Link）**：直接以你的本地文件夹为根。PicNest **绝不复制、绝不搬迁、绝不打散**你的原图，物理目录就是分类树。
- **数据随盘（In-root Metadata）**：根内隐藏 `.picnest/meta.json` 自动跟随硬盘漫游，标签、注释、评分与层级信息拔盘即走；支持 **30 秒防抖增量写入与 `.tmp` 原子重命名落盘**（意外强杀/断电也能保住快照），并自动裁剪空排序数组以适配 OneDrive 等同步盘。
- **移出不伤骨肉**：在 PicNest 中“移出根目录”只解除索引，磁盘文件永不触碰。
- **自由与纯净**：开源遵循 **GPL-3.0**，彻底剥离第三方商业平台与遥测代码，无内购、无联网绑定；核心功能完全离线可用，只有可选的 AI 查重需要你自备 OpenAI 兼容 API。

---

## ✨ 核心特性 (Highlights)

### 📸 全屏截图批注与置顶穿透描图 (`Alt+Q` / `Alt+Shift+P`)
- **冻结截屏与智能识窗**：按 `Alt+Q`（支持顶栏自定义）瞬时冻结全部显示器画面，自动感知窗口轮廓，框选即可复制、入库或发起视觉操作。
- **可二次编辑矢量批注**：内置矩形、椭圆、实心箭头、自由画笔、马赛克、序号标点与可编辑文字工具，支持全批注二次选中、拖拽位移、四角缩放与双击改字，1:1 物理像素无损合成导出。
- **置顶参考贴图 & PureRef 级纯净穿透**：一键将截图悬浮置顶，支持 120Hz 原生跨屏拖拽、混合 DPI 相对缩放不跳变、`Alt+滚轮` 调透明度、镜像/灰度观察；开启穿透后永久锁定 `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`，绝不打断 XP-Pen / Wacom 数位笔在 CSP 中的落笔与压感，按全局热键（默认 `Alt+Shift+P`，可在顶栏设置绑定数位屏侧键）或托盘菜单随时切换。

### 🎨 创作者级视觉与交互手感
- **纸金美学与浮岛微光**：主面板采用浮岛投影设计，卡片边缘配备细腻顶缘高光，搭配自然入场波浪。
- **十一套定制主题与动效转场**：内置暖砂、靛夜、灰白、炭黑、墨黑、跟随系统等静谧阅读主题，以及**酸性印刷（Acid Print）、终末工业（Endfield · 白纸/暗夜）、黑曜棱镜（Obsidian Prism · 暗夜/冷晶）**等动态视觉主题，配备主题专属入场转场动画。
- **Wenku8 灵动微动效**：文件夹展开与交互配备丝滑弹簧回弹手势，兼具高级感与灵动生命力。
- **有界虚拟网格**：网格采用 1024px 有界缩略图缓存降级链，即使浏览十万张大图也不会击穿 Chromium 解码内存预算，彻底告别裂图与卡死。
- **原生 Direct3D 11 零延迟灯箱与极简简报**：双击大图采用纯 Rust 原生 Direct3D 11 + DXGI Flip-Model Mailbox 硬件视口与 WebGL2 双层无缝引擎，超大原图拖拽与滚轮缩放紧贴鼠标指针、零频闪零掉帧；内置相邻预解码池与柔和交互音效（可在设置关闭），浏览切换与删除还原更加跟手。
<img width="1750" height="1125" alt="image" src="https://github.com/user-attachments/assets/70093c79-469b-4d87-b770-6827d7c4a3ae" />
<img width="1794" height="1354" alt="image" src="https://github.com/user-attachments/assets/3eed7506-616f-42b2-ba02-03ff20cf372e" />

### 📂 灵活排序与物理改名双轨制
- **默认手动排序**：支持鼠标任意拖动自由调序，新图入库自动置顶（`sort_order=0`）。
- **物理改名同步（可选开关）**：开启后，调序会自动执行原子两阶段文件重命名（`01_原名.ext`），资源管理器里也能直接呈现相同顺序。
- **一键隐藏排序编号**：顶栏一键切换 `01` 隐藏编号模式，只在显示层剔除数字前缀，磁盘文件名不动。
- **一键清除全局编号**：如果不想保留文件名编号，右键根文件即可一键安全恢复全库原始干净文件名。

### 🔍 双轨查重引擎 (Duplicate Hunter)
- **精确查重**：按文件体积智能分桶，并发流式 MD5 比对，支持随时秒级取消与进度反馈，保留最新/最大/最旧快捷清理。
- **视觉 AI 查重**：
  - 本地流水线：**dHash 候选初筛 → 32×32 色块比对 + 64-bit pHash 二次筛选**，在本地斩断 97.5% 无效计算；**支持水平翻转镜像不变感知**（基于 2D-DCT 奇偶对称变换双向取最小汉明距离，识别画师库中的水平镜像改图）。
  - 云端大模型视觉判断：仅将高度疑似的候选缩略图（绝不上传原图）交给 OpenAI 兼容的视觉 API 判定，支持费用预估与本地密钥安全加密存储。
<img width="1450" height="980" alt="image" src="https://github.com/user-attachments/assets/b77ec82f-6c6c-4249-b61c-5e863a02ed9e" />

### 🧩 画师零门槛插件系统 (Plugin Sandbox)
无需配置任何编程环境，画师和创作者也能轻松打造属于自己的扩展：
- **Theme 插件**：纯 CSS 变量覆盖，改改颜色就能做出一套全新皮肤！
- **Renderer 插件**：单文件 HTML 沙箱隔离（无 Node 越权风险），通过 postMessage 安全接口读取当前库只读数据，轻松写出色卡面板、番茄钟、参考画板。
- **插件管理库**：应用内自带插件库，支持直接从文件夹加载或从社区 Registry ZIP 安装/启停/卸载。

### 🌐 自研浏览器采集扩展 (MV3 Extension v0.3.4)
- 支持 Edge 与 Chrome（开发者模式一键加载，便携包与 Release 资产均已提供）。
- **本地安全握手**：采用 32 位随机密钥 `X-PicNest-Token` 鉴权，仅授权扩展可接入本地 `127.0.0.1:41600` 接口。
- **按住采集手势**：网页图片上按住 0.4 秒弹出环形分类面板，支持拖拽保存到指定文件夹或库根，支持覆盖/跳过查重。
- **三大站无损原图与自动降级**：内置遮罩层与 `display: contents` 坐标穿透，原生适配 **花瓣（自动剥离缩略图后缀直取无损原图 + 正确 Referer 防 `567`）**、**Pinterest（自动升级 `/originals/` 与视频直链提取）**、**Pixiv（自动提取或推导 `img-original` 原图并附带回退保险链）**。

> #### 💡 浏览器采集扩展极速上手指南（画师专属保姆级教程）
> 
> **第一步：30 秒安装到浏览器（Edge / Chrome 通用）**
> 1. 打开你的浏览器扩展管理页面：
>    - **Edge 用户**在地址栏输入并回车：`edge://extensions`
>    - **Chrome 用户**在地址栏输入并回车：`chrome://extensions`
> 2. 打开页面上的 **「开发人员模式 (Developer mode)」** 开关（通常在右上角或左下角）；
> 3. 点击左上方出现的 **「加载解压缩的扩展 / 加载已解压的扩展程序」** 按钮；
> 4. 选中解压出来的 **`extension`** 文件夹，点击“选择文件夹”即可安装完成！
> 5. *(推荐)* 点击浏览器地址栏右侧的拼图小图标 🧩，将「PicNest 图巢采集」固定在工具栏，点开可以随时预设保存文件夹。
> 
> **第二步：安全密钥首次配对（仅首次需要，10 秒永久绑定）**
> 1. **复制密钥**：打开 PicNest 桌面端，点击右上角 **「窗口与个性化设置」** 图标（图钉图标）→ 找到 **「采集扩展配对密钥」** → 点击 **「复制密钥」**。
> 2. **完成授权**：点击浏览器工具栏上的「PicNest 图巢采集」图标打开弹窗（或在任意网页按住图片弹出的内嵌授权栏中），粘贴密钥并点击 **「配对」**。
> 3. **永久免密**：当弹窗显示绿色 **「已连接」** 并载入你的根文件列表时即完成绑定，密钥将加密保存在浏览器扩展本地沙箱内，后续无需重复输入。（若需测试未配对流程或重绑，点弹窗右上角 **「解除配对」** 或在桌面设置内点 **「重置」** 即可）。
> 
> **第三步：画师专属 3 种神仙采集姿势**
> - **姿势 1 · 神仙长按手势（最爽）**：在网页任意图片上**按住鼠标左键约 0.4 秒**（光标处出现金色环形进度条）→ 弹出分类面板 → 直接拖进目标文件夹（或左侧大片「未分类/库根」）松开即可保存！
> - **姿势 2 · 右键一键存图**：在网页图片上点击鼠标右键 → 选择 **「保存图片到图巢」**。
> - **姿势 3 · 网页可见区截图**：在网页空白处点击鼠标右键 → 选择 **「保存页面截图到图巢」**。
> 
> **⚠️ 画师常见避坑与站点技巧**：
> - ❗ **请保持 PicNest 软件在后台运行**：扩展通过本地安全通道（`127.0.0.1:41600`）将图片交给软件下载；若软件未启动，扩展会提示“未连接”。
> - ❗ **Pinterest / Pixiv 卡片采集**：v0.3.4 已全面适配卡片遮罩层与原图推导，可直接在瀑布流卡片上右键「保存图片到图巢」或按住 0.4 秒唤出面板。
> - ❗ **花瓣网（huaban.com）采集技巧**：v0.3.4 已全面修复花瓣发现页与详情页采集（支持直接按住左键 0.4 秒穿透遮罩并自动升级无损原图）；若使用右键菜单，因花瓣前端拦截了原生右键，请按住 **`Shift + 鼠标右键`** 穿透唤出系统菜单点击「保存至图巢」。
> - ❗ **安装/更新扩展后，旧页面提示失效时**：扩展会自动探测并优先原地重建采集监听；若旧页面无响应，点扩展弹窗顶部的「修复本页」或刷新一次页面即可。
> - ❗ **遇到相同图片会自动提示**：扩展内置查重，若图库已有此图，按住面板会弹出提醒，可自由选择【跳过】、【覆盖旧图】或【仍然保存】。

### 🦅 Eagle 库无损物化迁移向导
- 内置向导工具，一键解析 Eagle `.library` 的平铺碎片，自动将其还原重构成直观、清晰的常规物理文件夹树。
- 完整恢复 100% 的原始标签、URL、评分与缩略图。

### 以及还有黑白预览，色板筛选，标签筛选，全屏预览，库内挂载旋转翻转等等功能等你来探索
<img width="1393" height="1116" alt="image" src="https://github.com/user-attachments/assets/59eec8c4-1758-40e1-b3aa-1fa7a838f0dc" />

---

## 🚀 画师与用户快速上手 (Portable Download)

PicNest 是专为创作者打造的绿色便携软件：

1. 前往 [Releases 页面](https://github.com/Ranbow29/PicNest/releases) 下载最新的便携包：  
   `PicNest-v1.3.1-windows-x64-portable.zip`
2. 解压到你的电脑任意目录（如 `D:\PicNest`）。
3. 双击运行 `PicNest.exe`，点击左侧添加你的本地图片文件夹，即刻开启极致看图体验！
4. **一键热更新**：软件自带静默检测与帮助窗「检查新版本」入口，支持自动下载 GitHub Release 并完成 **SHA-256 校验与免安装热替换**（全自动保留你的本地配置与用户数据）。

> 便携包发布在 [Releases](https://github.com/Ranbow29/PicNest/releases) 页面；源码以本仓库 + `source/` 镜像提供。

> 💡 **绿色便携**：数据存储在本地，不写注册表。若想卸载，直接将软件目录扔进回收站即可，你的原始图片绝不受任何影响。

---

## 🎨 画师 5 分钟极速插件教程

做插件完全不需要碰底层代码！

### 制作专属配色主题 (Theme)
1. 新建一个文件夹 `my-theme`；
2. 里面放两个文件：
   - `plugin.json`：
     ```json
     {
       "id": "com.artist.mytheme",
       "name": "初音绿微光",
       "version": "1.0.0",
       "type": "theme",
       "entry": "theme.css"
     }
     ```
   - `theme.css`：
     ```css
     :root {
       --accent: #39c5bb;
       --accent-hover: #4de0d6;
     }
     ```
3. 打开 PicNest，左下角进入「插件库」→ 点击「从文件夹安装」选择你的目录，秒级生效！

*(更多高级插件接口与示例见 [docs/PLUGIN.md](docs/PLUGIN.md) 与 [examples/plugins/](examples/plugins/))*

---

## 💻 开发者构建 (Developer Setup)

本仓库包含 **UI 源码 + 主进程补丁 + PicRand 2.77.0 主进程/preload 源码镜像**，不包含便携运行时。
`app/`（Electron/Chromium 运行时、`node_modules`、`PicNest.exe`、前端 dist）约 1.4 GB，已在 `.gitignore`
中排除；**全新 clone 不能直接 `npm run dev`**，需要先准备运行时。

### 1. 准备 app/ 运行时（二选一）

- **只改 UI / 本地使用**：从 [Releases](https://github.com/Ranbow29/PicNest/releases) 下载便携包，
  解压后把整个 `app/` 放到仓库根；或在已解压的 PicNest 目录旁开发。
- **从源码重建主进程**：准备 PicRand 2.77.0 的原始 `app/` 运行时（可执行文件 + `app/resources/app/node_modules`）。
  `source/picrand-2.77.0/` 只提供主进程/preload/worker 源码镜像，不包含 Electron 运行时与依赖。

> `node tools/patches/apply.mjs` 在 `app/resources/app/out` 不存在时会从 `source/picrand-2.77.0`
> 初始化源码并打补丁，但 Electron 运行时、原生依赖与可执行文件仍需由上面的 `app/` 提供。

### 2. 构建 UI 与主进程补丁

```bash
cd ui
npm ci
npm run build          # 产物自动写入 app/resources/app/dist
cd ..
node tools/patches/apply.mjs
```

### 3. 可选：写入 exe 图标与 VersionInfo

```bash
npm i -D resedit       # 仅首次
node tools/patches/patch-exe-resources.mjs
# 若运行时仍是 PicRand.exe：
# node tools/patches/patch-exe-resources.mjs --exe app/PicRand.exe --out app/PicNest.exe
```

### 本地 Dev 调试模式

```bash
# 终端 1: 启动 Vite 开发服务器
cd ui && npm run dev

# 终端 2: 启动 Electron（需先准备 app/ 运行时）
powershell "$env:PICNEST_DEV='1'; Start-Process 'app\PicNest.exe' -ArgumentList '--remote-debugging-port=9222' -WorkingDirectory 'app'"
```

### 浏览器采集扩展

`edge://extensions` / `chrome://extensions` 打开开发者模式 → 「加载解压缩的扩展」→ 选择 `extension/`。
当前扩展版本 **0.3.4**；已接入 `X-PicNest-Token` 本地鉴权、弹窗配对与一键解绑，支持 **花瓣网（无损原图 + EdgeOne Referer 修复 + DOM 穿透）**、**Pinterest（链接遮罩层右键穿透 + `/originals/` 原图与 MP4 视频解析）**、**Pixiv（`img-original` 多扩展名推导）** 的原图升级与自动降级兜底链。扩展会自动探测页面里的旧脚本/失效监听器：优先 cleanup + 原地重建，无 cleanup 的极旧脚本只在 Pinterest 页自动刷新一次；content script 每 2.5s 自检，页面清掉监听器也能自愈。扩展面板顶部可查看「本页采集」状态并点「修复本页」。回归测试：`npm run test:extension` / `npm run test:extension:e2e`。

---

## 📜 许可证与归属 (License & Attribution)

- **主项目授权**：本项目遵循 **[GNU General Public License v3.0 (GPL-3.0)](LICENSE)** 自由软件协议开源。
  - 版权归属：Copyright (C) 2026 **Ranbow29**
- **上游血统**：衍生自 **PicRand 2.77.0**，保留其 GPL-3.0 原始授权声明。
- **动效文件夹图标**：移植自 **Wenku8** (`archive_icon_fold_art`)，遵循 GPL-2.0-or-later 许可。
- **完整第三方组件与法务说明**：请参阅根目录 **[NOTICE](NOTICE)** 文件。

---

<p align="center">
  <em>Made with 💖 for digital artists, illustrators, and creators everywhere.</em>
</p>
