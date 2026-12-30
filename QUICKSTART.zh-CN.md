# Ash Cloud 局域网部署

只在提供服务的电脑上安装。客户端使用带有「设置 → Ash Cloud」的 Ash。无需 Cloudflare、Docker 或外部数据库。

## 1. 解压到固定目录

macOS 通用包适用于 Apple 芯片和 Intel。Linux 服务器用 `uname -m` 查看架构，`x86_64` 选 x64，`aarch64` 选 ARM64。Windows 请选择 x64 包。

在解压目录打开终端。将命令中的 `192.168.1.10` 换成这台电脑自己的局域网 IPv4 地址。可以在 macOS 的网络设置中查看，Linux 用 `ip -4 addr`，Windows 用 `ipconfig`。

## 2. 启动服务

macOS 和 Linux

```sh
./ash-cloud up --lan 192.168.1.10
./ash-cloud status
./ash-cloud token
```

Windows PowerShell

```powershell
.\ash-cloud.exe up --lan 192.168.1.10
.\ash-cloud.exe status
.\ash-cloud.exe token
```

`up` 在后台运行，`down` 停止。省略 `--lan` 时只监听本机。重启电脑后需重新启动服务。若用系统服务管理器托管，运行前台命令 `start --lan 192.168.1.10`，使用同一账户和数据目录。请勿同时运行两个实例。

## 3. 在 Ash 中连接

1. 查看 `status` 打印的 LAN 地址和 CA 证书路径。通过可信渠道将 **ash-cloud-ca.crt** 复制到使用者的设备，核对后在操作系统或浏览器中信任。不要分享 `ca.key`、`admin.token` 文件或整个数据目录。
2. 在 Ash 桌面端打开「设置 → Ash Cloud」，选择与 LAN 地址一致的服务器。自动发现不可用时可手动输入完整的 HTTPS 地址。
3. 连接后可使用 Share。需要管理 Sites 和 Files 时，将服务端 `token` 命令显示的管理密钥填入设置。密钥有完整管理权限，仅提供给管理员。也可在服务器本机浏览器中打开 http://127.0.0.1:8876/ 并输入密钥。
4. 只对可信局域网放行 TCP 8876、私有聊天用的 8877、已发布站点的实际端口（从 18080 开始），以及自动发现使用的 UDP 48876。不要做公网端口转发。建议固定服务器 IP。

## 数据与升级

默认数据位于 macOS 和 Linux 的 `~/.local/share/ash-cloud`（设置了 `XDG_DATA_HOME` 时用该目录下的 `ash-cloud`），Windows 的 `%LOCALAPPDATA%\Ash Cloud`。可用 `--data-dir` 或 `ASH_CLOUD_DATA` 指定其他目录，各次命令需保持一致。

更新时先执行 `down`，备份完整数据目录，再替换可执行文件并运行原启动命令。早期独立二进制默认使用启动目录下的 `data`，升级时请显式指定原目录。保留数据目录可沿用原证书、密钥和发布历史。
