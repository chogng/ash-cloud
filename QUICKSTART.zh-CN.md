# Ash Cloud 局域网部署

使用分享、文件和协作时，只需在提供服务的电脑上安装。客户端使用带有「设置 → Ash Cloud」的 Ash。要从 Mac 发起 Windows 测试，请直接看[远程测试](#远程测试)。无需 Cloudflare、Docker 或外部数据库。

## 1. 安装 Ash Cloud

以下方式任选一种。安装不会自动开放网络端口。先在准备长期运行服务的账户下安装，后续启动、更新、卸载都使用这个账户。

### macOS 和 Linux 一键安装

```sh
curl -fsSL https://github.com/chogng/ash-cloud/releases/latest/download/install.sh | sh
export PATH="$HOME/.local/bin:$PATH"
```

脚本自动识别平台和架构，下载最新稳定版并核对 SHA-256 和程序版本。默认安装到 `~/.local/bin/ash-cloud`。如果该目录尚未加入 PATH，可将第二行写入当前 Shell 的启动配置。无需 sudo、Rust 或 Node.js。

### Homebrew 安装

```sh
brew install chogng/tap/ash-cloud
```

### Windows x64 一键安装

在 PowerShell 中运行以下命令。

```powershell
irm https://github.com/chogng/ash-cloud/releases/latest/download/install.ps1 | iex
```

默认安装到 `%LOCALAPPDATA%\Programs\ash-cloud\bin`，并将该目录加入用户 PATH。

两个脚本都拒绝覆盖同名程序。可在安装前设置环境变量 `ASH_CLOUD_VERSION=0.1.1` 指定版本，或用 `ASH_CLOUD_BIN_DIR` 指定绝对路径并自行维护 PATH。也可先查看 [Shell 脚本](https://github.com/chogng/ash-cloud/blob/main/deploy/install.sh) 或 [PowerShell 脚本](https://github.com/chogng/ash-cloud/blob/main/deploy/install.ps1)。已安装的用户请看[更新](#数据与升级)。

新安装用 `ash-cloud up` 启动。已有独立协作服务的用户，请先按下方步骤导入再启动。本文后续示例中的 `./ash-cloud` 和 `.\ash-cloud.exe` 都可以直接写成 `ash-cloud`。

### 手动下载

从 [GitHub Releases](https://github.com/chogng/ash-cloud/releases/latest) 下载对应平台的压缩包，核对 `SHA256SUMS` 后解压到固定目录。macOS 版本使用临时签名，未经 Apple 公证。Windows 版本没有发布者签名。

macOS 通用包适用于 Apple 芯片和 Intel。Linux 服务器用 `uname -m` 查看架构，`x86_64` 选 x64，`aarch64` 选 ARM64。Windows 请选择 x64 包。管理页面和数据库迁移已内置在可执行文件中，部署时只需复制对应平台的程序。

### 已有独立协作服务时先导入

新安装可直接进入第 2 步。已有 `ash-collab-server` 的用户如需保留协作数据，请在新版 Ash Cloud **首次启动前**导入。先结束通话，停止旧协作服务和目标 Ash Cloud，备份原数据。将下方示例路径替换为旧服务实际使用的 SQLite 文件。

```sh
./ash-cloud admin import-collaboration /srv/ash/collaboration.sqlite3
```

导入会保留旧库和成员凭据。目标目录已有协作库时会拒绝覆盖。使用自定义目录时，每条命令都要指定相同的 `--data-dir`。如需沿用协作管理密钥，请在首次启动前将原密钥保存到数据目录下的私有文件 `collaboration.token`，或通过环境变量 `ASH_COLLABORATION_BEARER_TOKEN` 提供。否则会生成新密钥。服务器地址变更后，成员需使用新地址和原登录凭据重新连接。请保留原部署，直到确认频道和笔记都可用。详细步骤见[协作迁移指南](docs/collaboration.md)。

## 2. 启动服务

在解压目录打开终端，运行对应命令。

macOS 和 Linux

```sh
./ash-cloud up
```

Windows PowerShell

```powershell
.\ash-cloud.exe up
```

`up` 自动选择局域网 IPv4 地址，在后台启动 HTTPS 服务，并在终端显示地址、二维码和一次性配对码。只在可信局域网使用，请勿转发到公网。

使用 `ash-cloud status` 查看服务状态，`ash-cloud down` 停止服务。仅本机使用可改用 `ash-cloud up --local`。

### Linux 开机自启

支持 systemd 的 Linux 主机可以使用用户级服务。如果之前执行了 `ash-cloud up`，请先用 `ash-cloud down` 停止，再运行以下命令。

```sh
ash-cloud service install
ash-cloud service status
ash-cloud pair
```

安装会立即启动，并设置登录自启。服务器需要在无人登录时开机启动，可按需运行 `loginctl enable-linger "$USER"`。该设置作用于当前账户的所有用户服务，卸载 Ash Cloud 时不会自动撤销。

默认每次启动自动检测局域网地址。也可用 `ash-cloud service install --local` 仅监听本机，或用 `ash-cloud service install --lan 192.168.1.10 --port 8976` 固定地址和端口。systemd 不会自动继承交互终端的所有环境变量，需要持久化的配置请单独设置。

| 操作 | 命令 |
| --- | --- |
| 启动、停止、重启 | `ash-cloud service start`、`ash-cloud service stop`、`ash-cloud service restart` |
| 查看日志 | `journalctl --user -u ash-cloud.service` |
| 停止并移除自启动，保留程序和数据 | `ash-cloud service uninstall` |

使用 Homebrew 时也可以用 `brew services start ash-cloud` 和 `brew services stop ash-cloud` 管理登录自启。同一实例只选一种启动方式。

## 3. 在 Ash 桌面端配对

1. 在同一局域网的电脑上打开「设置 → Ash Cloud → 扫码配对」。选择「使用摄像头扫描」对准终端二维码，或选择含二维码的 PNG、JPEG、WebP 图片。核对服务器地址后点击「连接」。
2. 也可直接在「局域网」列表中选择服务器，输入终端显示的配对码。可以整段粘贴，也可以省略连字符。
3. 连接后即可使用分享、站点和文件。Ash 会在本机安全存储中记住连接。服务端保留原数据目录和地址时，重启后无需再次输入。安全存储不可用时，Ash 会提示重启客户端后重新配对。

二维码和文字配对码共用一次授权，有效期 5 分钟，任一方式成功后两者同时失效。图片仅在本地识别，截图请妥善保管并在配对后删除。配对会授予分享、站点和文件的管理权限，请仅给可信设备使用。配对另一台电脑或配对码已过期时，在服务端运行 `./ash-cloud pair`，Windows 使用 `.\ash-cloud.exe pair`。新码会替换未使用的旧码，不影响已配对的客户端。

### 连接协作空间

频道、消息、笔记和共享文档使用 Ash Cloud 主端口。用本机管理密钥打开「系统设置 → 协作服务」查看地址。需要创建协作空间时，在服务器运行 `./ash-cloud collaboration-token`，将地址和协作密钥填入 Ash 创建空间的窗口。其他成员通过邀请加入。设备配对不会自动授予协作权限，撤销设备后仍需单独管理空间成员。

浏览器使用共享文档和频道笔记时，可在「文档协作」页面添加可信来源，或在启动前把编辑器的实际来源填入 `ASH_COLLABORATION_ALLOWED_ORIGIN`，多个来源用英文逗号分隔。局域网协作客户端需单独信任服务器的 `ash-cloud-ca.crt`，配对不会修改系统证书库。

### 在本机管理协作服务

在服务器上打开 [本机控制台](http://127.0.0.1:8876/#channels)，使用安装管理员密钥登录。侧栏「协作服务」包含五个页面，局域网、配对设备和协作代理均不提供这些管理接口。

- **频道管理** 支持创建空间、连接已有空间、管理频道树、邀请成员和修改角色。创建时需要协作密钥，连接时需要成员登录密钥。请妥善保存仅显示一次的所有者密钥。
- **文档协作** 显示房间版本、检查点和最近一分钟内在线的客户端。独立房间的成员管理需要所有者凭据。频道笔记沿用频道权限。点击「管理来源」可即时更新配置文件中的编辑器来源，环境变量中的来源仍然生效。
- **通话管理** 区分登记设备和当前连接，显示当前媒体房间的运行时长。结束通话需要通话所有者密钥。
- **会议管理** 显示转写状态、纪要版本及任务认领统计。默认永久保留。启用 1 至 3650 天的保留策略后，系统每分钟最多永久删除 100 场到期的已结束会议及其转写、纪要和认领记录，包含现有历史。已有备份和发布到其他位置的副本不受影响。恢复备份也会恢复策略。
- **媒体服务** 支持检查 LiveKit 管理接口、启动托管进程和在没有房间时重启。文件配置的托管服务可以切换启动模式。切换至按需启动不会中断当前进程。客户端音视频传输需要另外验证。

空间成员和房间密钥只在当前页面使用。离开页面后需要重新验证。手动修改配置文件后，请重启服务加载变更，再用控制台修改配置。

### 可选的 LiveKit 通话

默认不启用通话。使用独立运行的外部服务时，配置 `ASH_LIVEKIT_SERVER_URL`、`ASH_LIVEKIT_API_URL`、`ASH_LIVEKIT_API_KEY` 和 `ASH_LIVEKIT_API_SECRET`。要让 Ash Cloud 管理本机进程，请再指定独立安装的 `ASH_LIVEKIT_SERVER_PATH` 和私有配置文件 `ASH_LIVEKIT_CONFIG` 的绝对路径，管理地址使用 `http://127.0.0.1:端口`。

| 本机模式 | 行为 |
| --- | --- |
| `always` | 随 Ash Cloud 启动，进程意外退出后自动拉起。启动失败时会重试，其他服务可继续使用。 |
| `onDemand`（默认） | 首次授权通话或恢复房间操作时启动，通话结束后继续运行，异常退出后下次请求时再启动。 |

在 `collaboration.json` 的 `livekit` 对象里设置 `"mode": "always"`，或在环境变量配置方式下设置 `ASH_LIVEKIT_MODE=always`。修改后重启 Ash Cloud。两种本机模式都会随 `down` 退出。常驻模式不会额外设置系统开机自启。

媒体客户端直连 LiveKit，跨设备通话需要单独配置可访问的信令地址和媒体端口。详见[配置与验证](docs/collaboration.md#optional-livekit)。

### 保留原有 Tailscale 地址

可在数据目录的 `collaboration.json` 中持久化代理和 LiveKit 配置。文件里的 `livekit` 与 `ASH_LIVEKIT_*` 环境变量只能选择一种。沿用原部署时，停用旧的独立进程和自启动脚本，保留 Tailscale Serve 映射。参见[完整配置示例](docs/collaboration.md#tailscale-serve)。

| 入口示例 | 用途 |
| --- | --- |
| HTTPS 8444 → `127.0.0.1:7883` | 协作专用接口。客户端继续使用原地址，禁止将管理端口 8876 转发出去。 |
| WSS 8443 → `127.0.0.1:7880` | 信令入口。常驻模式下随服务启用，按需模式待机期间可能返回 502。 |
| Tailscale IPv4 上的 UDP 7882 | 客户端直连的媒体端口，在 LiveKit 配置中指定。 |

运行 `./ash-cloud admin status` 或打开「系统设置 → 协作服务」查看代理地址和进程状态。即使使用 `up --local` 关闭局域网监听，已配置的协作代理仍会启用。停止 Ash Cloud 会一并停止它启动的 LiveKit，保留 Serve 映射。

## 4. 使用 Web 控制台

服务启动后，在服务端打开 [本机控制台](http://127.0.0.1:8876/)。运行 `./ash-cloud token` 获取管理密钥，Windows 使用 `.\ash-cloud.exe token`。前端内嵌在程序中，无需单独安装或部署。

| 页面 | 可以完成的操作 |
| --- | --- |
| 概览 | 查看服务器地址、存储空间、内容数量和最近操作，使用快捷入口 |
| 分享管理 | 创建 Markdown 分享、预览公开内容、复制链接、调整有效期、撤销 |
| 文件管理 | 拖放或选择多个文件上传、下载、创建和撤销限时链接、删除 |
| 站点管理 | 发布 HTML 或静态目录、更新、回滚、下线和删除站点 |
| 设备管理 | 配对内容管理或执行设备、查看执行授权与忙闲状态、重命名设备、撤销权限 |
| 数据库 | 查看容量与迁移记录、运行健康检查、创建和校验备份、恢复到新目录 |
| 操作审计 | 按设备和本地日期筛选操作，包括开始和结束当天 |
| 系统设置 | 查看协作地址和通话模式、管理容量与清理策略、停用待用配对码、设置浏览器自动退出时间 |

设备、数据库、审计、存储策略和配对码管理仅限本机主密钥。局域网网页和普通配对凭据只能管理内容和自己的浏览器偏好。配对需要开启局域网模式，可在「设备管理 → 配对设备」中生成二维码，用 Ash 客户端扫码。配对码不能用于登录控制台。

勾选保持登录时，管理密钥保存在当前标签页的会话存储中。默认闲置 30 分钟退出，可在「系统设置」中修改。共享电脑上请主动退出。右上角可切换深浅色，手机上通过左上角菜单导航。

控制台首次分批载入分享、站点和文件，之后只拉取有变化的内容。可见页面每 30 秒刷新，设置页和编辑弹窗打开期间暂停。也可手动刷新。每页显示 25 项，搜索覆盖当前列表的所有页。私有对话不会进入目录。设备最近使用时间每分钟最多更新一次。

也可以在服务端运行下列命令。请把 `DEVICE_ID` 替换为列表中的完整 32 位 ID。Windows PowerShell 中使用 `.\ash-cloud.exe`。

```sh
./ash-cloud admin status
./ash-cloud admin devices
./ash-cloud admin audit --limit 25
./ash-cloud admin audit --device DEVICE_ID
./ash-cloud admin rename DEVICE_ID "工作电脑"
./ash-cloud admin revoke DEVICE_ID
```

在「操作审计」可以按时间倒序查看最近 10,000 条操作。选择单台设备的「操作记录」可以查看它的配对、重命名和内容变更。设备撤销后仍可用原 ID 查询。命令行的 `nextBefore` 有值时，把它传给 `admin audit --before` 继续查看，设备筛选条件需一并保留。

审计从升级后开始，记录已提交的管理操作和自动清理。私有分享只记录动作，不保存分享 ID。日志不含密钥、下载地址、文件名或正文。只有服务端本机的主密钥可以查询，普通配对设备无权读取。

撤销授权后，该设备无法再用原配对凭据管理内容，其他设备和已经发布的链接继续可用。若要恢复权限，重新配对即可。独立保存的分享所有者凭据和阅读凭据仍然有效，需要停止访问时请另行撤销相应链接。

## 远程测试

在 Mac 上保存代码，授权后就能让 Windows 运行命令、测试当前修改，并在 Mac 上查看输出和退出码。无需配置 SSH、提交代码或在 Windows 上克隆仓库。

**准备环境**  在可信局域网内选一台主机运行 `./ash-cloud up`，建议使用常在线的主机。Mac 和 Windows 都主动连接 Cloud，只有服务端需要开放 Cloud 的局域网主端口。服务端和两台设备都要使用支持执行协议 v2 的版本，原有执行设备配对可继续使用。运行快照测试还需要两端安装近期版本的 Git，并在 Windows 上准备项目需要的测试工具。仅运行普通命令时无需 Git。

如果旧版服务仍在运行，请先按[数据与升级](#数据与升级)的步骤备份、检查并重启到新版。替换磁盘上的程序后，原来的后台进程仍使用旧版。控制台复制的命令假定程序在 `PATH` 中。从解压目录运行时，Mac 用 `./ash-cloud`，Windows PowerShell 用 `.\ash-cloud.exe`。

### 用 Ash 桌面端远程执行

使用带「远程执行」功能的 Ash 桌面版时，只有服务主机需要单独安装 Cloud。两台电脑都能访问 Cloud 显示的局域网地址即可。日常使用不用配置 SSH，也不用在执行端打开终端。

1. 在 Cloud 的本机控制台打开「设备管理 → 添加执行设备」。用同一账户名和不同设备名，依次给两台电脑各生成一个设备码。设备码 5 分钟内有效，用完一个再创建下一个。
2. 在每台电脑打开 Ash 的「设置 → Ash Cloud → 远程执行」，填入服务地址和对应设备码，点击「添加设备」。文件管理的配对权限不能用来执行命令。
3. 在执行端（例如 Windows）选择允许访问的发起设备（例如 Mac），点击「允许设备」，在系统对话框核对账户和完整设备 ID，选择「允许，直到撤销」。**被授权的设备可以使用当前系统用户的权限执行任意程序。** 建议使用专用的普通用户。
4. 在 Mac 的同一设置页选择「执行环境」。输入 `cargo test --locked` 并点击「测试 Git 项目」，选择仓库目录。当前快照覆盖整个仓库中已跟踪的文件，含未提交的变更，不含未跟踪文件。请先检查已跟踪的密钥。要检查环境，可输入 `git --version`，点击「运行命令」，它会在目标用户的主目录中执行。参数用空格分隔，带空格的参数请加引号。
5. 看到任务 ID 后可以关闭发起端。回来后在「最近任务」中点击「查看日志」即可取回输出和退出码。可以在这里停止任务。命令面板也提供「Ash Cloud：在设备上测试项目」「Ash Cloud：在设备上运行命令」「Ash Cloud：远程设备与任务」。

两端的角色可以互换。双向访问需要双方各授权一次。每个执行端当前允许一个发起设备，同时运行一个任务。系统安全存储保存授权和所选设备。Windows 关闭最后一个窗口后，有授权的 Ash 会继续在托盘运行。可按需打开 Ash 已有的登录自启选项。完全退出执行端 Ash、关机或在执行端「撤销授权」都会停止本机任务并清除内存中的任务记录。下次启动会自动恢复未撤销的授权，重装或重新配对后身份变更则需要重新授权。

选择的执行环境作用于 Ash Cloud 远程命令和项目测试。目标离线或系统不匹配时不会转到本机运行。桌面版和下面的命令行方式使用独立的设备凭据，同一设备名只能注册一次。仅用桌面版时可以跳过命令行设置。

### 在 Ash 对话里测试当前项目

在支持 Cloud 测试工具的 Ash 桌面端，打开当前 Git 仓库根目录，直接说「在 Win 上测试一下当前项目，把失败日志发给我」，也可以指定设备和命令，例如「在 build-pc 上跑 cargo test --locked」。Agent 按项目选测试命令，使用当前对话的工作目录。发起端沿用 Ash 的命令审批设置，执行端授权一次后无需逐次操作，也不需要配置 SSH。

- 指定系统时优先使用匹配的已选设备，否则查找同账户下唯一匹配且已授权的在线设备。存在多个候选时可以指定设备名。不会更改手动选择，也不会退回本机执行。
- 保存修改后再发起测试。对话里的远程测试自动同步已跟踪文件的工作区改动和 Git 未忽略的所有新文件，包括 Agent 新建的源码和测试。无需 `git add` 或提交，原暂存区保持不变。Git 会应用各级 `.gitignore`、`.git/info/exclude` 和全局忽略规则。请检查未忽略的本地配置和密钥。已跟踪文件即使匹配忽略规则也会发送。执行端需要 Git 和相应工具链。
- 对话会收到设备、命令、快照标识、包含的未跟踪文件数量、同步方式、代码上传字节数、缓存复用情况、任务号、日志末尾和退出状态。长测试返回任务号后可以断开。重连后在原对话说「看看刚才的远程测试结果」，Ash 会按原任务号查询。日志截断或提交时断线没拿到任务号时，先在原设备的「最近任务」里核对。

### 重复测试与缓存

升级 Cloud 服务端和两端的 Ash 设备组件后，对话、桌面手动测试和 `device test` 自动使用增量同步。首次传完整快照。之后仍在本机检查工作区，只上传变化的 Git 对象。删除和重命名也会同步。内容相同的快照上传 0 字节代码，命令和日志照常传输。旧版组件仍使用全量传输。

执行端为当前授权保留最近两个项目的独立临时工作目录。不同发送设备、仓库路径和是否包含新文件的选择分别隔离。每次执行前恢复源码并删除上次测试留下的杂项文件，保留 `node_modules/`、`target/`、`.venv/`、`.gradle/` 等目录。`package.json`、`pnpm-lock.yaml`、`Cargo.lock`、`pyproject.toml` 等已识别的依赖文件变化时会清空这些缓存。首次或依赖变化后，按项目要求在执行端安装依赖。每次都执行 `npm ci` 仍会重装。

发起端或 Cloud 暂时断线时，只要执行端的 Ash 仍在运行，缓存就能保留。执行端重启、撤销授权、取消任务、超时或工作目录被淘汰后，下次重新全量同步。已保存且未撤销的授权会在执行端重启时自动恢复。

### 可选的命令行配对

这里的账户由这台 Cloud 的管理员创建，只在该实例内有效。Ash 桌面端登录和分享、文件的配对权限保持独立。已配对内容管理的设备首次使用远程执行时也要单独连接一次。

1. 在 Cloud 主机用 `./ash-cloud token` 登录[本机控制台](http://127.0.0.1:8876/#devices)，打开「设备管理 → 添加执行设备」。填入账户 `studio` 和设备名 `mac`。也可以在主机运行 `./ash-cloud pair --account studio --name mac`。
2. 在 Mac 上运行下方的连接命令，用页面显示的实际 LAN 地址替换示例地址。根据提示输入刚生成的设备码。即便服务就运行在这台 Mac 上，也要使用 LAN 地址。
3. Mac 成功连接后，再为 `studio` 下的 `win` 生成新码，或在主机运行 `./ash-cloud pair --account studio --name win`。在 Windows PowerShell 运行对应命令并输入新码。每个码仅能使用一次，5 分钟内有效。生成新码会替换尚未使用的旧码。

Mac

```sh
./ash-cloud device connect https://192.168.1.10:8876
```

Windows PowerShell

```powershell
.\ash-cloud.exe device connect https://192.168.1.10:8876
.\ash-cloud.exe device list
```

### 在 Windows 授权 Mac

确认发起设备的名称和 ID。控制台点 `win` 这一行的「远程执行」，选择 `mac`，即可复制带完整设备 ID 的命令。也可以在 Windows PowerShell 里按名称授权。

```powershell
.\ash-cloud.exe device serve --allow mac
```

**授权允许对方以当前 Windows 用户的权限运行任意程序。** 请使用专用普通用户，仅授权自己信任的设备。看到 `Ready` 后保持 Windows 清醒并保留终端。可用 `--dir C:\work` 指定普通命令的起始目录，用 `--timeout 600` 限制每次执行时间，默认 3600 秒，最长 43200 秒，包含上传和检出时间。目录和临时仓库都不限制程序的系统权限。

### 在 Mac 执行命令或测试代码

以下命令从程序所在目录运行，示例项目位于相邻的 `../ash` 目录。将路径和 `--` 后面的测试命令换成项目实际值。

```sh
./ash-cloud device list
./ash-cloud device exec win --os windows -- git --version
./ash-cloud device test win --repo ../ash --os windows --dry-run -- cargo test --locked
./ash-cloud device test win --repo ../ash --os windows -- cargo test --locked
```

- `exec` 在 Windows 指定的起始目录执行程序。`--` 后逐个传递参数，标准输入关闭。需要多条命令可调用脚本，例如 `-- powershell.exe -NoProfile -NonInteractive -File scripts/test.ps1`。
- `test` 在 Windows 的独立临时仓库中执行。默认取整个 Git 仓库已跟踪文件的当前内容，包含未提交的修改、删除和已暂存的新文件。用 `--dry-run` 在本机预览。确认后可在 `--` 前加 `--include-untracked`，带上未忽略的新文件。请检查已跟踪的密钥及新文件。Cloud 主机中转两段加密连接，能读取传输内容，不保存命令、快照或输出。
- 单次压缩包最大 512 MiB。首次全量，后续增量，沿用桌面端的缓存规则。原仓库历史不会随附，暂不支持子模块。用 Git 忽略本机的依赖和编译产物。
- `--os windows` 会在发送命令或代码前核对系统。设备名只用来选设备，给 Mac 取名为 `win` 仍然会被拒绝。目标离线时不会改用本机执行。每台目标设备同时运行一个任务。

### Mac 断线后取回日志和结果

等 Mac 终端显示 `Job cmd-…` 再合盖。这表示目标端已经接收完整快照并启动任务。也可以加 `--detach`，启动成功后只在标准输出打印任务 ID，立即返回。下例在 Mac 终端运行。

```sh
job=$(./ash-cloud device test win --repo ../ash --os windows --detach -- cargo test --locked)
./ash-cloud device jobs win
./ash-cloud device resume win "$job"
echo $?
```

- Mac 断线或退出终端后，已启动的测试继续在 Windows 上运行。即使 Cloud 同时离线，任务仍能执行到完成或超时。恢复连接后，Windows 会重新核验发起设备的 ID。
- 保持 Mac 终端打开时，检测到断线后会自动尝试重连 30 秒，从上次确认的位置继续读取。重新打开终端时，用 `./ash-cloud device jobs win` 找到完整 ID，再执行 `./ash-cloud device resume win 任务ID`。默认从最早保留的日志开始，运行中会持续输出，结束后返回原退出码。也可以加 `--from 字节位置`，按两条输出流合并后的字节数续读。
- `jobs` 按开始时间倒序列出任务。`outcome` 为 `null` 表示执行中，`{"exit":0}` 表示成功。若上传中断或启动确认丢失，先查任务列表，避免重复启动。Cloud 不自动重发启动或取消请求。
- 发起端按 Ctrl+C 只停止查看。要终止任务，运行 `./ash-cloud device cancel win 任务ID`。**执行端**按 Ctrl+C 会关闭授权、停止在跑的任务并清除该次授权下的所有记录。
- 日志和结果只保存在 Windows 的 `device serve` 进程内存中。最多保留最近 8 个任务，结束后保留 1 小时。每个任务最多保留最近 8 MiB、8192 个输出块，超限时丢弃最早的内容并提示缺失字节数。执行端重启后无法恢复。

### 停止或撤销授权

授权只对启动时选中的设备 ID 有效。结束 `serve` 后，下次只需重新授权。要移除设备，在控制台「设备管理」撤销该设备，或在主机执行 `./ash-cloud admin revoke 设备完整ID`。在线执行端收到撤权后会停止任务。执行端离线时，要到重连核验后才能收到撤权。如需在断网期间立即停止，请在执行端按 Ctrl+C。同名新设备需要重新授权。

在设备本机运行 `device disconnect` 可撤销自身并清除本地凭据。若旧地址已无法连接，用 `device disconnect --local-only` 清除本机保存的连接，再由管理员在原主机撤销旧设备。每个数据目录保存一份执行身份，请妥善保管数据目录下的 `device` 文件夹。

## 可选的 SSH 连接

已有 SSH 环境时，也可以用以下命令直连。此路径使用 SSH 账户和密钥，两台电脑都不用执行 `ash-cloud up`。断线后取回任务的功能仅适用于上面的 Cloud 设备命令。

### 首次配置

1. 两端安装近期版本的 Git 和本版 Ash Cloud。Windows 端将 `ash-cloud.exe` 所在目录、Git 和测试工具加入测试账户的 `PATH`，确保从 SSH 登录后也能找到它们。
2. 在 Windows 按微软指南[启用 OpenSSH Server](https://learn.microsoft.com/zh-cn/windows-server/administration/openssh/openssh_install_firstuse)，为专用的普通测试账户[设置公钥登录](https://learn.microsoft.com/zh-cn/windows-server/administration/openssh/openssh_keymanagement)。私钥保留在 Mac 上。建议只允许可信局域网或私有网络访问。
3. 如果已有 SSH 别名，可直接复用。否则可在 Mac 的 `~/.ssh/config` 添加以下配置，把地址和用户名替换为实际值。

```sshconfig
Host win
    HostName 192.168.1.20
    User tester
```

在 Mac 上运行 `ash-cloud ssh win`。第一次连接时先和 Windows 端核对主机密钥指纹。登录后用 `exit` 返回 Mac，再检查系统、架构、Git 和 Cloud 版本。检测和测试要求已信任主机密钥，并能免交互登录。

```sh
ash-cloud remote check win
```

### 每次测试

在 Mac 的项目目录中运行。下例先本地预览，再执行 Rust 测试。系统检查发现目标不是 Windows 时，会在上传前停止。

```sh
ash-cloud remote test win --os windows --dry-run -- cargo test --locked
ash-cloud remote test win --os windows -- cargo test --locked
```

- 没有把程序放进 Mac 的 `PATH` 时，可以在解压目录用 `./ash-cloud remote test win --repo /path/to/project --os windows -- cargo test --locked`。
- 默认发送整个仓库中已跟踪文件的当前内容，包含已暂存的新文件、未暂存的修改和删除。未跟踪文件默认跳过。预览会列出未跟踪且未被忽略的文件。确认后可以只暂存需要的新文件，或在 `--` 前加 `--include-untracked` 全部带上。已跟踪的密钥也会被发送，请先检查。
- 每次都发送完整的压缩快照。Windows 用独立临时仓库和一个临时提交运行测试，原有工作目录不受同步影响。不会复制提交历史，也不会自动准备依赖。暂不支持子模块。需要多条命令时，可在仓库里放一个脚本，使用 `-- powershell.exe -NoProfile -NonInteractive -File scripts/test.ps1`。重复编译时可给 Cargo 指定这个项目专用的缓存目录，例如 `-- cargo test --locked --target-dir C:/build-cache/ash`。
- 测试使用远端账户权限，临时目录不能隔离程序行为。只在受信任的机器上运行可信代码。适合命令行测试，需要桌面交互的测试需另行准备登录会话。
- 日志实时回到 Mac，测试退出码会传回本地。正常结束后清理临时目录和构建产物。连接中断时会报错，不会自动重跑。重新发起前请先检查远端进程和临时目录。

## 常见问题

- 普通终端自动显示二维码，重定向输出时可用 `up --qr` 或 `pair --qr` 强制显示。请勿分享终端输出。二维码供 Ash 客户端识别，普通相机不会打开管理网页。
- 搜索不到时，检查客户端是否允许访问局域网，以及防火墙是否允许局域网的 UDP 48876。也可以在 Ash 中手动输入终端显示的完整 LAN 地址，再输入配对码。
- 多网卡选错地址时，先执行 `down`，再用 `up --lan 192.168.1.10` 指定本机实际地址。仅在本机使用时运行 `up --local`。服务器地址发生变化后，重新选择并配对。
- `status` 查看状态，`down` 停止服务。重启电脑后需再次执行 `up`。用系统服务管理器托管时，可运行前台命令 `start --lan 192.168.1.10`，再用同一账户执行 `pair`。
- 只向可信局域网放行 TCP 8876、私有聊天端口 8877 和已发布站点的端口（从 18080 开始）。
- 配对的证书信任仅对相应客户端生效，不修改系统证书库。外部浏览器打开 HTTPS 分享、站点或下载链接，仍需信任该服务器的 `ash-cloud-ca.crt`。不要把配对码给只需查看链接的人。不要分享 `ca.key`、`admin.token`、`collaboration.token` 或整个数据目录。
- 服务器本机的浏览器控制台在 [http://127.0.0.1:8876/](http://127.0.0.1:8876/)，管理密钥可在服务端用 `token` 命令查看。

## 数据与升级

**从 v0.1.0 升级**

v0.1.0 缺少验证 GitHub HTTPS 证书所需的根证书。Homebrew 用户可照常用 Homebrew 升级。脚本安装或手动解压的用户请先停服并备份数据，再按下方手动升级步骤校验下载包，仅替换可执行文件。沿用原数据目录和启动参数，已有数据库请先运行 `ash-cloud admin check` 再重启。从 v0.1.1 起可直接用内置更新命令。

### 脚本安装或手动解压

```sh
ash-cloud update --check
ash-cloud update
```

第一条只检查，第二条更新到最新稳定版。也可用 `ash-cloud update --version X.Y.Z` 指定更高的稳定版本。为保护已迁移的数据库，更新命令拒绝降级。

更新前请结束通话和执行任务。程序会先下载、核对 SHA-256 和版本，再停止正在运行的实例。已有数据库时，它会在数据目录的 `update-backups/` 下创建并校验备份，用新版本只读检查数据库，通过后再替换程序。之前运行的实例会使用原端口和地址重新启动，systemd 实例交回用户服务启动。之前停止的实例保持停止。备份含有密钥，不会自动轮换，请妥善保存并定期整理。

需要使用相同的数据目录和环境变量。如果多个实例共用程序，或还运行了设备代理、中继等进程，请先全部停止，分别备份后再更新。

### Homebrew 更新

使用原来的启动方式停服，例如 `ash-cloud down` 或 `brew services stop ash-cloud`。确认每条命令成功后再继续。

```sh
ash-cloud admin backup "$HOME/ash-cloud-backup-$(date +%Y%m%d-%H%M%S)"
brew update
brew upgrade ash-cloud
ash-cloud admin check
```

检查通过后再用 `ash-cloud up` 或 `brew services start ash-cloud` 启动。Cargo 安装的版本也应由 Cargo 重新安装。

### 数据目录和手动迁移

默认数据位于 macOS 和 Linux 的 `~/.local/share/ash-cloud`（设置了 `XDG_DATA_HOME` 时用该目录下的 `ash-cloud`），Windows 的 `%LOCALAPPDATA%\Ash Cloud`。可用 `--data-dir` 或 `ASH_CLOUD_DATA` 指定其他目录，各次命令需保持一致。

首次运行 `up` 会自动建表。有完整迁移记录的 v1 至 v5 数据库会升级到 v6，保留原有内容和设备。已有设备不会自动获得执行权限。重置前的开发数据库与新基线不兼容，请保留原目录，改用空目录。若原服务仍占用默认端口，请先停止原服务，或给新服务指定其他端口。

例如，`./ash-cloud up --data-dir ./ash-v6 --port 8976` 会使用独立目录和端口。后续命令也要指定该目录。新实例有独立的证书和凭据，需要重新配对。

手动升级前请先停服并备份，使用新程序的 `admin check` 只读检查数据库。它会核对迁移记录、实际表结构、索引、触发器、外键、正文摘要、孤立内容、端口、站点入口、容量统计和同步记录的连续性。升级后使用 `admin status` 查看迁移记录和空间使用量。

## 存储与版本管理

用本机管理密钥登录，打开「系统设置 → 存储与清理策略」。默认总配额为 10 GiB，按分享、文件和站点去重后的内容计算。每次上传前，磁盘可用空间需要覆盖本次上传大小和默认预留的 256 MiB。分享还受 512 MiB 有效链接配额限制。空间不足时上传返回 507，仍可删除和撤销。数据库索引、日志和备份也会占用磁盘。

```sh
./ash-cloud admin policy --limit-mib 10240 --reserve-mib 256
./ash-cloud admin policy --keep-versions 0 --max-age-days 0
```

默认关闭自动删除历史版本。可分别设置每个站点保留的最近版本数和保留天数，填 0 关闭对应规则。超出任一限制的版本会在发布、启动或每分钟清理时永久删除，当前版本与最新版本始终保留。启用前请先备份。也可在「站点管理 → 历史版本」手动删除非当前版本。

## 备份与恢复

本机「数据库」页可创建和校验备份，任务在服务端后台执行。这里仅列出当前数据目录 `web-backups/` 下的 Web 备份，和命令行、定时备份分开管理。请定期把重要备份复制到其他受保护的磁盘。

「恢复副本」先验证备份，再写入 `web-restores/` 下的全新目录，不会覆盖当前数据库。复制完成后页面显示新目录路径，请记下路径。若要切换，先停止当前服务，再用新的 `--data-dir` 启动。切换前请复核旧设备和链接的授权。原目录下的恢复副本也含密钥，请妥善保管。

在线和停服时都能创建备份。备份包含内容库、协作库、管理密钥、协作密钥和已有的 CA 私钥。请将 `collaboration.json`、LiveKit 可执行文件、YAML 和媒体密钥另行备份到受保护且不会被发布的目录。备份和恢复的目标目录均须尚未存在。

```sh
./ash-cloud admin backup ./private-snapshots/before-upgrade
./ash-cloud admin verify-backup ./private-snapshots/before-upgrade
./ash-cloud admin restore ./private-snapshots/before-upgrade --data-dir ./restored
./ash-cloud admin check --data-dir ./restored
```

恢复后，审计记录也会回到备份时的状态。控制台遇到失效的同步游标会自动重新载入目录。切换到恢复后的目录前，请先停止原服务，后续命令保持相同的地址、端口和 `--data-dir ./restored`。恢复旧备份可能使后来撤销的设备和链接重新生效，请复核授权。

需要自动备份时，在启动 `up` 或 `start` 前将环境变量 `ASH_CLOUD_BACKUP_DIR` 设为专用私有目录。服务启动时及之后每小时检查一次，每个 UTC 日备份一次，每个管理密钥保留最近 7 份自动备份。手动备份单独保留。失败后下次检查重试，后台运行时查看 `service.log`。

大量删除后 SQLite 会复用空闲页。若要缩小数据库文件，请先备份、停服、预留临时磁盘空间，再运行 `./ash-cloud admin vacuum`。程序会在压缩前后检查完整性。

## 卸载与清除本机数据

如果设置过自启动，请先运行 `ash-cloud service uninstall` 或 `brew services stop ash-cloud`。使用 Homebrew 或 Cargo 安装时，请停服后分别用 `brew uninstall ash-cloud` 或 `cargo uninstall ash-cloud` 卸载，默认保留数据。需要清除服务端数据时，请先核对下方的 `--purge --keep-binary` 选项。Windows 用户可在卸载后从环境变量中移除安装脚本添加的 PATH 条目。

使用过远程执行的电脑请先运行 `./ash-cloud device disconnect` 撤销设备并清除本机凭据。服务端的卸载和备份只处理服务端数据，执行设备的私有凭据保存在独立的 `device` 目录中。

先运行 `./ash-cloud uninstall` 预览目标路径。清除前请使用 `./ash-cloud uninstall --purge` 核对文件列表，并将需要保留的内容和主机配置另行备份。只有加上 `--yes` 才会执行。自定义数据目录请始终传入相同的 `--data-dir`。Windows 使用 `.\ash-cloud.exe`。

| 命令 | 结果 |
| --- | --- |
| `./ash-cloud uninstall --yes` | 停止所选实例及其托管的 LiveKit，删除当前可执行文件，保留数据供重装使用。 |
| `./ash-cloud uninstall --purge --yes` | 同时永久删除该实例的内容库、协作库、密钥、证书、日志和标准位置的 LiveKit 文件。 |
| `./ash-cloud uninstall --purge --keep-binary --yes` | 清除所选实例，保留可执行文件。多个实例共用同一程序时可用。 |

命令不会递归删除目录。备份、恢复副本、外部文件和非标准文件会保留，可能仍含有私人数据。Tailscale Serve 映射和系统证书信任设置不会改变。源码目录里的启动脚本会保留，再次运行时会重新构建缺失的程序。
