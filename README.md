# RShell

RShell 是一个基于 Rust + egui 的跨平台 SSH / SFTP / WSL / RDP 工作台。界面采用高密度运维工作台布局，终端、远程桌面与双栏 Xftp 文件管理都作为同级 Tab 内容存在。

当前版本已经接入真实 SSH/SFTP、Windows WSL 本地终端和 RDP 远程桌面：终端使用 VT100 屏幕缓冲呈现输出，SFTP 使用真实的远端目录、上传、下载、编辑、chmod 与 MD5/SHA 校验流程，RDP 使用 IronRDP 帧缓冲渲染。

## 已实现

- 无边框桌面窗口、应用内菜单栏、快捷键与窗口缩放控制
- 中英文界面，默认跟随系统语言
- 系统 UI 字体与等宽字体枚举、选择与即时预览，无内嵌字体
- Tabler SVG 矢量图标，运行期着色
- 递归主机目录树、主机连接状态与活动会话属性
- 主机连接信息编辑，支持改名、改地址/端口、切换认证方式与移动目录
- 主机与文件夹可在递归目录树中拖拽移动，也可右键上移/下移调整同级顺序，顺序持久化保存
- 主机颜色标签与备注：编辑连接时选色、写多行备注；颜色用于侧栏图标和终端标签，备注可在侧栏属性、悬停提示和主机搜索中使用
- 最近会话：打开过的主机按时间倒序记录在 SQLite，空工作区直接列出并支持一键重新打开
- 登录后启动命令：每台主机可配置多条命令（每行一条），终端连接成功后按顺序自动执行
- 会话级环境变量：每台主机可配置多行 `KEY=VALUE`，SSH / WSL 终端登录后注入当前 shell（值按字面写入，不做变量展开）
- 端口转发：在侧栏「隧道」页管理 `-L` 本地转发、`-R` 远程转发和 `-D` 动态 SOCKS5，列表可直接停止或删除
- 隧道配置持久化：通过列表底部的「添加隧道」新建并保存为主机的隧道配置，可标记“自动启动”，主机连接成功后自动开启；删除主机会清理其配置
- 会话导入：从 `~/.ssh/config` 或 Xshell `.xsh` 文件导入主机，导入到当前选中的文件夹（Xshell 加密密码、ProxyJump/Include 不导入）
- 侧栏搜索按需展开，标题栏提供设置与配色入口
- 真实 SSH 终端 / SFTP 同级标签
- SSH 连接后静默识别 Linux 发行版或 Windows，并更新、持久化主机树图标
- WSL 本地 Shell（Windows ConPTY，可选择发行版）
- RDP 远程桌面（IronRDP）：文本剪贴板双向同步、剪贴板文件复制（本机 ⇄ 远程，支持文件夹递归）、窗口尺寸变化时动态协商分辨率、远端桌面全屏、鼠标/键盘输入；不把本地磁盘映射进远程（不使用盘符重定向），多显示器暂不支持
- SSH 密码、RShell 托管私钥、文件系统私钥与 OpenSSH Agent 认证
- SSH 跳板机：主机可选用库内另一台 SSH 主机作为跳板，经 direct-tcpip 建立到目标的连接（跳板机需已保存凭据或使用 Agent）
- 堡垒机半自动登录：可将一台 SSH 主机标记为堡垒机（深信服 / 通用手工，奇安信、新华三占位），目标资产经堡垒机连接时自动选择资产、输入目标用户名和密码；支持暂停后继续、取消与复制当前屏幕（暂不含 keyboard-interactive / OTP）
- SSH 主机密钥 TOFU 校验，指纹持久化到 SQLite
- SSH 心跳与网络质量：每台主机可配置 keepalive 间隔（0 关闭），连接后侧栏属性实时显示延迟与抖动，抖动过高会写入日志
- VT100 终端解析、ANSI 颜色、滚动回看、PTY resize 与直接键盘输入
- 终端 IME 输入（中文等输入法提交文本直接发送到会话）
- `Ctrl+Tab` / `Ctrl+Shift+Tab` 切换标签，`Alt+1..9` 直达标签
- 可配置快捷键：设置中可修改新建/关闭/切换标签、终端查找、快速打开与重连的组合键，支持恢复默认
- 终端复制粘贴：`Ctrl+Shift+C` / `Ctrl+Shift+V` 与右键菜单，可选“选中即复制”和中键粘贴
- `Ctrl+Shift+F` 终端查找：匹配高亮、Enter / Shift+Enter 或 F3 / Shift+F3 跳转，支持回滚缓冲
- 可选会话日志：后台线程同时写入本地文件与 SQLite，去除 ANSI 控制符；文件按 10 MB 轮转，SQLite 记录可在“会话日志检索”窗口按内容、主机或 IP 搜索，并支持导出 CSV 与按保留天数自动清理
- 关键字高亮：设置中维护关键字与颜色，终端命中行着色并在状态栏显示命中数
- SSH 断线自动重连：按 2/4/8/16/30 秒退避，最多 5 次；手动断开和正常 `exit` 不触发
- 双击选词、三击选行、`Shift+点击` 扩展选区
- 终端配色主题（RShell Dark、Solarized Dark、Dracula、Paper）
- 真实 SFTP 双栏浏览、上传/下载进度、远端编辑、chmod 与 MD5/SHA 校验
- SFTP 默认跟随同主机终端的当前目录，可手动关闭跟随
- SFTP 本地/远端正栏路径可直接编辑并按回车跳转
- Windows 本地路径菜单提供 Home 与可用盘符，路径输入、联想和复制路径会统一目录分隔符
- SFTP 地址栏输入时联想下一级目录，文件列表内置 `..` 父目录行；名称、大小和修改时间列支持点击升降序排序
- SFTP 文件列表支持文件级复制与粘贴：可从资源管理器粘贴文件/文件夹到本地或远端，也可复制远端文件/文件夹后在资源管理器中粘贴；`Ctrl+A` 或右键菜单可全选当前目录
- SFTP 文件与文件夹支持 F2 或慢速二次单击原地重命名，Enter 提交、Esc 取消（本地与远端窗格均可用）
- 本地窗格与系统文件管理器中的文件/文件夹都可拖到远端窗格上传；文件夹会先按层级创建远端目录，再递归排队文件；拖动时跟随光标显示首个文件名，多选时附带文件总数
- 传输可靠性：失败自动重试并从已传字节处续传，最终失败的任务可在队列中手动“续传”；设置中可选择同名文件覆盖、跳过或重命名（追加 `(1)`、`(2)` 后缀）
- 传输队列按可折叠目录树展示文件和子目录，根节点显示源文件夹完整路径，子节点显示相对层级；折叠后仍显示整个文件夹的聚合进度，文件夹与文件条目均可暂停、恢复、续传、移除和提升优先级，并发任务数可在设置中配置为 1–5
- 递归分栏树、可拖拽分隔条、Tab 拖拽到窗格四边拆分
- 直接编辑、chmod、MD5 面板
- `Ctrl+P` 命令面板：搜索命令，或按名称 / IP / 用户直接打开主机
- 可折叠日志 / 传输 / 隧道控制台
- SQLite 持久化主机树与设置
- 可选软件密码、Argon2id 密钥派生、ChaCha20-Poly1305 字段加密
- 系统凭据库自动解锁，支持记住一周、一月或永久
- RShell 托管私钥导入与加密存储；Key 认证可选择托管密钥或文件系统路径
- 忘记密码时保留主机名称、IP 与层级，清除身份凭据
- 自定义 TOML 配置与开发专用固定数据库

## 构建

要求 Rust 1.99.1 或更新版本，以及 Windows MSVC 构建环境。SQLite 由 `rusqlite` 的 `bundled` 特性随应用编译。

```powershell
cargo test
cargo build --release --bin rshell
```

Windows 可执行文件位于：

```text
target\release\rshell.exe
```

## 安装包

GitHub Actions 会构建 Windows x64（绿色 EXE、静态 CRT 绿色 EXE、安装器
EXE、MSI、ZIP）、Windows ARM64（绿色 EXE、安装器 EXE、ZIP）、Linux
x64/ARM64（DEB、RPM）和 macOS ARM64（DMG）。
推送 `v*` 标签会创建 GitHub Release；也可以在 Actions 中手动运行
`package` 工作流。

Windows ARM64 暂不提供 MSI：当前使用的 WiX 3 不支持 ARM64 安装包格式。

打包脚本位于 `scripts/`。

## 模块结构

应用编排已按行为域拆分，`app/mod.rs` 只保留状态结构与 eframe 生命周期：

```text
src/app/
  bootstrap.rs       启动、数据库、字体、自动解锁
  queries.rs         只读查询、日志、主题与字体切换
  sessions.rs        主机、连接、标签、分栏
  terminal_ops.rs    终端命令与广播
  transfers.rs       SFTP 传输队列
  file_actions.rs    编辑、chmod、MD5
  security_flow.rs   密码、锁定与凭据重置
  persistence.rs     主机树与设置持久化
  runtime.rs         帧更新与快捷键
  state.rs           应用层 UI 状态与草稿

src/ui/
  shell/             标题栏、菜单、快捷栏、状态栏
  sidebar/           主机树、隧道/队列面板、属性检查器
  workspace/         递归分栏、标签栏、空窗格与拖放预览
  sftp/              SFTP 双栏浏览、文件表格与工具栏
  dialogs/           统一紧凑标题栏、设置、安全、主机、文件工具与命令面板

src/ssh/
  mod.rs             异步 SSH/SFTP worker、WSL ConPTY worker、认证、终端通道、传输与主机密钥校验

src/rdp/
  mod.rs             IronRDP 连接、帧缓冲缓存、RDP 输入事件

src/domain/
  host.rs            主机与递归目录树
  workspace.rs       分栏树与标签移动
  terminal.rs        终端标签与输出
  transfer.rs        传输、隧道、日志与文件条目
  settings.rs        主题、语言和持久化设置

src/local_fs.rs      本地目录、文件预览与写入
```

## 数据与配置

默认数据目录：

```text
~/.config/rshell/
```

配置文件查找顺序：

1. `RSHELL_CONFIG` 环境变量
2. 可执行文件旁的 `config.toml`
3. `~/.config/rshell/config.toml`
4. 无配置时使用 `~/.config/rshell/rshell.db`

配置示例：

```toml
[storage]
database = "~/.config/rshell/rshell.db"
```

相对数据库路径以配置文件所在目录为基准，支持 `~` 与绝对路径。

开启会话日志后，日志文件默认写入：

```text
~/.config/rshell/logs/
```

文件按 `时间_主机名_tab<id>.log` 命名，单文件超过 10 MB 时自动轮转为 `-2`、`-3` 后缀。
同一份输出同时按行写入 SQLite 的 `session_logs` 表，供应用内检索；“清空检索记录”只删除
SQLite 记录，不删除日志文件。设置中的“保留天数”会在启动或修改该设置时清理超期的检索记录
与日志文件（0 表示永久保留）；检索窗口可把当前结果导出为 CSV。

## 调试

开发和真实主机联调统一使用默认数据库：

```text
~/.config/rshell/rshell.db
```

Debug 构建还支持直接打开视觉测试场景：

```powershell
$env:RSHELL_DEBUG_SCENE = "sftp"   # terminal | sftp | split
```

生产启动不会自动写入任何演示主机或标签。

## 安全模型

- 主机名称、IP、端口、备注、启动命令和目录层级保持明文，便于忘记密码后仍保留服务器目录。
- 用户名、密码、密钥引用等敏感字段使用 ChaCha20-Poly1305 加密。
- RShell 托管的 SSH 私钥内容同样使用 ChaCha20-Poly1305 加密；文件系统密钥只保存路径引用，不纳入 RShell 的加密保护。
- SSH 服务端主机密钥使用首次信任（TOFU）并记录 SHA-256 指纹；后续指纹不一致会拒绝连接。
- 软件密码经 Argon2id 派生后封装数据密钥，应用只保存封装结果。
- 会话日志（本地文件与 SQLite 检索记录）保存原始终端输出，不做加密，可能包含敏感信息；该功能默认关闭。
- 自动解锁密钥存放在操作系统凭据库，不随 SQLite 数据库迁移。
- 迁移到新机器后，即使曾选择“永久记住”，首次打开仍要求输入软件密码。

## 当前范围与下一步

真实 SSH/SFTP 已完成第一版纵向切片。下一步优先把日常终端手感做到 Xshell 水平，
再补齐 Jump host / 隧道、会话标签与启动命令等能力；详细的竞品观察、优先级和版本节奏见
[ROADMAP.md](ROADMAP.md)。

当前仍不包含：

- 带口令私钥的解锁提示
- Windows/macOS 任务栏进度联动、安装器代码签名与自动更新

RDP 使用独立的 IronRDP 连接器，已支持剪贴板文本与文件双向复制、动态分辨率协商和全屏；远程指针位图、音频与多显示器暂未实现。文件通过剪贴板传输（复制后即准备文件），不使用本地磁盘的盘符重定向。旧数据库中的 PSRP 主机会在加载时迁移为 RDP。

## 依赖

`eframe 0.37`、`egui_extras 0.37`、`fontdb`、`rusqlite`、`rfd`、`argon2`、`chacha20poly1305`、`keyring`、`getrandom`、`chrono`、`serde`、`toml`、`tokio`、`russh`、`russh-sftp`、`portable-pty`、`ironrdp-client`、`ironrdp-pdu`、`smallvec`、`vt100`。

常规界面图标来自 [Tabler Icons](https://github.com/tabler/tabler-icons)，使用 MIT License；操作系统品牌图标来自 Simple Icons（CC0）。许可证和来源说明位于 `assets/icons/`。

