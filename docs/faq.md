# 常见问题

## 安装相关

### Q: Docker 容器无法启动？
A: 检查端口是否被占用，确保挂载路径有读写权限。

### Q: 如何查看程序版本？
A: 启动时日志会显示版本号，或访问 Web 界面的设置页面。

## 凭据相关

### Q: 如何获取 B站凭据？
A: 
1. 登录 bilibili.com
2. F12 打开开发者工具
3. Application > Cookies > bilibili.com
4. 找到 SESSDATA、bili_jct、DedeUserID

### Q: 凭据过期了怎么办？
A: 重新获取并在设置页面更新即可，已下载的内容不受影响。

## 下载相关

### Q: 下载失败怎么办？
A: 
- 检查凭据是否有效
- 查看日志了解具体错误
- 系统会自动重试失败的任务

### Q: 支持什么画质？
A: 自动选择账号权限内的最高画质，大会员支持 4K。

### Q: 下载速度慢？
A: 在设置中增加「下载线程数」（默认 4）。这个值对 B 站、抖音等外源生效：
- YouTube 用单独的「YouTube 单文件连接数」（默认 16，范围 1~32），它与「下载线程数」互不影响，调大它能直接给单个 YouTube 文件开更多连接；
- 走代理下载 YouTube 时，单条连接通常 1MB/s 左右就饱和，把「YouTube 单文件连接数」调到 16 以上才能跑满带宽；
- 以上设置对已经开始的下载任务不生效，改完对后续新任务生效。

## 功能相关

### Q: 如何过滤不想要的视频？
A: 在视频源设置中配置过滤规则：
- 时间过滤
- 时长过滤
- 关键词过滤

### Q: 支持弹幕下载吗？
A: 支持，目前只输出 ASS 格式弹幕文件（XML 弹幕暂未支持）。

### Q: 同样是英文视频，中文字幕为什么有时是纯中文、有时是中英双语？
A: 字幕文件是平台返回什么就存什么，程序不做翻译或拼接，差异来自命中的那条字幕轨：
- 上传者传了「中英对照」的人工字幕 → 拿到双语；
- 上传者只翻了中文，或命中 YouTube 的自动翻译轨 → 拿到纯中文；
- 视频只有原语言的自动字幕 → 拿到原语言字幕。

想要稳定拿到双语，把视频源的「AI 字幕优先语言」选成「中文 + 英语（双语）」（对应的值写法是 `zh-CN+en`）：
- 程序会分别下载中文字幕轨和英文字幕轨，按**时间轴重叠度**合并成一条 `xxx.zh-CN-en.vtt`，英文在上、中文在下，与两条轨的行数是否一致无关；
- 自动识别（ASR）轨里的 `<c>` / `<00:00:01.000>` 内联标签会被清洗掉；
- 找不到对照语言轨时自动降级为单语字幕，不会让整个字幕任务失败；
- 中文字幕轨本身已经是「中英对照」（常见于人工上传的双语字幕）时，不会把英文再叠一遍，也不会多生成一份内容重复的合并文件；
- 自动翻译轨（`tlang=`）容易触发 429，候选轨之间会自动退避重试并依次回退。

### Q: B 站视频也能拿到中英双语字幕吗？
A: 可以，同样把「AI 字幕优先语言」选成「中文 + 英语（双语）」。B 站的落盘方式和 YouTube 不同：

- 每条字幕轨依旧各自写成 `{视频名}.{语言}.srt`（如 `xxx.zh-CN.srt`、`xxx.en-US.srt`），这是原有行为，未做改动；
- 额外再合并出一条 `{视频名}.zh-CN-en.srt`，时间轴以目标语言轨为准，英文在上、中文在下，播放器里即双语同屏；
- 只有一条轨、或两条轨语言相同（如 `zh-CN` 与 `zh-Hans`）时不生成合并文件，日志会给出已下载语言列表，不会让字幕子任务失败；
- `{视频名}.{语言}.srt` 里的那条字幕本身已是中英对照时不生成合并文件（日志会写明「本身已是双语」），避免播放器里出现两条内容相同的字幕轨；
- 开启「下载 AI 字幕」时，双语设置会额外取回对照语言的 AI 轨（如 `ai-en`），否则上游只能拿到单语。

和 YouTube 一样，双语的前提是源站真的提供了两条不同语言的轨；如果上传者只传了一条中英对照的人工轨，拿到的就是那一条，程序不会自行翻译。

### Q: 可以下载会员专享视频吗？
A: 需要使用大会员账号的凭据。

### Q: 一直无法下载，提示Operation not permitted 怎么办？
A: 
- 项目更新后，和教程有点不一样了，特别是更新为webUI，不用在配置文件里面写映射时。
- 现在不用再把下载目录映射为原来固定的某个目录。
- 例如：/media，或者/download，而是直接把你要下载文件的目录映射出来，不用理会项目内部目录。
- 你可以按照这个方法，试一下。希望能帮到你。

## aria2 / yt-dlp 下载失败（国内网络或镜像失效）

**现象**：启用 aria2 或首次使用 YouTube 时，日志出现「下载 aria2 包失败」「下载 yt-dlp 返回错误状态」或校验失败；或者连接 GitHub 长时间无响应。

**原因**：
- 程序内置的 aria2 下载地址已改成 `r2d.dnof.net` 的公开分享直链（`https://r2d.dnof.net/files/tools/aria2/...`，免鉴权，与官方发布同一份文件、sha256 相同）。旧的 `/file/<id>` 地址需要 API key 鉴权，匿名访问返回 `401 INVALID_API_KEY`，程序已不再使用。
- yt-dlp 官方下载走 GitHub，国内网络可能很慢或连不上（可配镜像或按下面手动放置）。

**方式一：手动下载离线包（国内网络推荐）**

公开分享页（免登录，含 `tools/aria2` 与 `tools/yt-dlp` 全部文件，可直接对照 sha256）：<https://r2d.dnof.net/share/143a2bbac81d45a2>

国内盘：<https://wwbat.lanzouw.com/b01i60dxoh> 提取码 `3crm`

包含：
- aria2 1.37.0：Windows x64 / x86、Linux x86_64 / aarch64 / armv7 / arm / i686 / LoongArch64 的 musl 静态构建，以及源码；
- yt-dlp 2026.10.26：Windows、Linux（glibc 与 musl 两种）、macOS、armv7l、Python zipapp；
- `CHECKSUMS.txt` 校验和。

注意：glibc 与 musl 构建不能混用；群晖 NAS 用的是 glibc 系统，请选 glibc 版 yt-dlp。

放置路径 = `<配置目录>/tools/...`，各部署方式的配置目录不同：

| 部署方式 | 配置目录 |
|---|---|
| Docker（官方镜像） | `/app/.config/bili-sync`（容器内路径，对应你挂载出来的配置卷） |
| 群晖套件 | `/var/packages/bili-sync-up/var/config` |
| Windows 裸程序 | `%APPDATA%\bili-sync` |
| Linux 裸程序 | `~/.config/bili-sync` |
| macOS 裸程序 | `~/Library/Application Support/bili-sync` |
| 自定义 | 环境变量 `BILI_SYNC_CONFIG_DIR` 指定的目录 |

具体例子：

- Linux x86_64（Docker）：`/app/.config/bili-sync/tools/aria2/1.37.0/linux-x86_64/aria2c`；
- Windows：`%APPDATA%\bili-sync\tools\aria2\1.37.0\windows-x86_64\aria2c.exe`。

**aria2 的 `<target_key>`**（文件名：Linux/macOS 为 `aria2c`，Windows 为 `aria2c.exe`）：

| 平台 | target_key |
|---|---|
| Windows x86_64 | `windows-x86_64` |
| Linux x86_64 | `linux-x86_64` |
| Linux aarch64 | `linux-aarch64` |

**yt-dlp 的 `<target_key>` 与文件名**（目录 = `<配置目录>/tools/yt-dlp/<target_key>/`）：

| 平台 | target_key | 文件名 |
|---|---|---|
| Windows x86_64 | `windows-x86_64` | `yt-dlp.exe` |
| Windows x86（32 位） | `windows-x86` | `yt-dlp.exe` |
| Windows aarch64 | `windows-aarch64` | `yt-dlp.exe` |
| Linux x86_64（musl） | `linux-x86_64-musl` | `yt-dlp` |
| Linux aarch64（musl） | `linux-aarch64-musl` | `yt-dlp` |
| Linux x86_64（glibc） | `linux-x86_64` | `yt-dlp` |
| Linux aarch64（glibc） | `linux-aarch64` | `yt-dlp` |
| Linux armv7l | `linux-armv7l` | `yt-dlp_linux_armv7l`（**整个 zip 解压进去，连同 `_internal/` 目录**） |
| macOS（Universal） | `macos-universal` | `yt-dlp` |

不想按目录结构放，也可以直接设置环境变量 `BILI_SYNC_YTDLP_PATH` 指向任意位置的 yt-dlp 可执行文件。

**方式二：配置镜像目录**

把同名压缩包（aria2）或同名资产 + `SHA2-256SUMS`（yt-dlp）放到自己的 Web 目录 / 对象存储，再设置环境变量：

```bash
# aria2 镜像：目录下放 aria2-x86_64-linux-musl_static.zip 等同名压缩包
BILI_SYNC_ARIA2_MIRROR_BASE=https://your-mirror.example.com/aria2

# yt-dlp 镜像：目录下放 yt-dlp_linux 等同名资产和 SHA2-256SUMS
BILI_SYNC_YTDLP_MIRROR_BASE=https://your-mirror.example.com/yt-dlp
```

- 值末尾的 `/` 可写可不写，程序会去掉；
- yt-dlp 的官方源在国内经常很慢，可以直接把 `BILI_SYNC_YTDLP_MIRROR_BASE` 设为 `https://r2d.dnof.net/files/tools/yt-dlp`（该目录有各平台资产与 `SHA2-256SUMS`，可直接通过程序校验）；
- aria2 仍会校验 sha256，镜像里必须是同名同内容的压缩包；
- yt-dlp 镜像必须同时提供 `SHA2-256SUMS`，程序按它校验下载结果。

**配置目录在哪**：
- Docker：`/app/.config/bili-sync`（容器内路径），对应你挂载出来的配置卷；
- 群晖套件：`/var/packages/bili-sync-up/var/config`（即套件说明里的 `var/config`）；
- Windows：`%APPDATA%\bili-sync`；
- 其它部署方式见 [安装指南](./installation.md)。

放好后重启程序即可，已下载完成的内容不需要重下。

## 故障排除

### Q: Web 界面打不开？
A: 
- 确认程序正在运行
- 检查防火墙设置
- 尝试 http://127.0.0.1:12345

### Q: 日志在哪里查看？
A: Web 界面的"日志"页面可以实时查看，或查看 data 目录下的日志文件。

### Q: 如何重置所有配置？
A: 删除 data 目录下的 data.sqlite 文件，重启程序。

## 媒体服务器相关

### Q: Jellyfin 中字幕显示为方块怎么办？
A: 这是 Jellyfin 字幕渲染的常见问题，特别是 ASS 格式的弹幕字幕。解决方案：

1. **检查 Jellyfin 的字幕渲染设置**
   - 在 Jellyfin 管理面板中：控制台 → 播放 → 字幕
   - 确保字幕模式设置为"始终烧录"或"自动"
   - 不要选择"仅限图像格式"

2. **检查转码设置**
   - 控制台 → 播放 → 转码
   - 启用"允许字幕提取"
   - 字幕编码器设置为"自动"或"srt"

3. **强制字幕烧录**
   - 播放时点击齿轮图标 → 质量
   - 选择一个需要转码的质量（不是"直接播放"）
   - 这会强制 Jellyfin 将字幕烧录到视频中

4. **安装服务器字体（Linux）**
   ```bash
   # 安装中文字体
   sudo apt-get install fonts-noto-cjk
   # 或
   sudo apt-get install fonts-wqy-microhei fonts-wqy-zenhei
   # 刷新字体缓存
   fc-cache -fv
   ```

5. **客户端解决方案**
   - 使用 Chrome/Edge 浏览器效果更好
   - 尝试使用 Jellyfin 客户端而不是 Web 界面
   - 移动设备使用官方 Jellyfin 应用

注意：如果 Emby 能正常显示同样的字幕文件，说明文件本身没问题，是 Jellyfin 的渲染配置问题。

## 下载暂存目录需要配置吗？

不需要。默认会把下载中的中间文件（`.tmp_video` / `.tmp_audio` / `.resume` 等）写到**下载目录的上一级**的隐藏目录 `.bili-sync-staging`，合并、大小校验通过后再搬回媒体目录，所以媒体库里不会出现半成品。

例如源目录是 `/volume1/downloads/合集`，暂存目录就是 `/volume1/downloads/.bili-sync-staging`。上一级目录不可写时会自动退回视频源目录内部，仍然失败才回到旧行为（中间文件写在媒体文件旁边）并在日志里提示。

只有在下面这些情况才需要手动填写「下载暂存目录」：

- 想把暂存放到别的磁盘 / 存储池（跨盘搬移会多一次整文件拷贝）；
- 想固定一个位置，提前建好目录并授权；
- 系统提示自动暂存目录不可用。

填写时必须是绝对路径，留空即自动模式。设置页的「清理暂存残留」会清空当前与历史暂存目录里的残留文件（暂存目录本身保留），只在没有下载任务时可用。

## 文件名里的 emoji 会被去掉吗？

会。部分网盘（例如百度网盘）不接受文件名里含 emoji 或颜文字符号，上传会直接失败。因此设置页新增了「文件名严格清洗」，**默认开启**：新下载文件的标题会去掉 emoji、变体选择符以及颜文字常用的组合符/修饰符，例如 `🎃👻`、`(•̀ω•́)✧` 这类符号不会出现在最终文件名里；中文、英文、数字和常规标点保持原样。

关闭后恢复原来的命名行为（emoji 会保留）。该开关只影响**之后新下载**的文件，已经下载好的文件不会改名；如果历史文件名需要清理，请手动重命名后让媒体库重新扫描。

## 其他问题

### Q: 如何从原版 bili-sync（amtoaer/bili-sync）迁移过来？
A: 
1. 停掉旧程序，先备份原配置目录里的 `data.sqlite`
2. 让本项目使用这个 `data.sqlite`：把它放进本项目的配置目录后直接启动；或者在设置页「数据库管理」里用「导入备份包」上传原版备份，点「恢复」后重启
3. 首次启动会自动补齐新表并把原版配置迁移到新配置表；日志会列出已映射 / 未映射字段，旧配置原值保存在 `legacy_config_unmapped` 里备查
4. 订阅源、下载状态和保存路径都会保留，已下载完成的视频不会重新下载；原版的「下载规则」和「按规则决定是否下载」功能已移除，迁移后不生效，旧登录凭证过期时重新导入即可

### Q: 为什么从原版迁移后配置变了？
A: 新版把原版的收藏夹 / 合集 / 投稿默认路径（`favorite_default_path` 等）迁移成了「快捷订阅路径模板」；弹幕自动更新策略只保留开关，阶段间隔改用新版默认值。这两项旧值都会记进 `legacy_config_unmapped`，可以按需在设置页重新调整。

更多问题请访问 [GitHub Issues](https://github.com/NeeYoonc/bili-sync-up/issues)
