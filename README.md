# rdrive v0.2

`rdrive` 是将原 `z-drive` 重写为 Rust 后的个人云工作台。文件、相册、视频、音乐、文档片段和私密空间不再是多套独立系统，而是同一所有者存储内核上的视图与隔离空间；Web 与未来 Flutter 客户端共享同一套 HTTP、权限、版本与同步规则。

完整架构与取舍见 [架构设计文档](docs/rdrive-architecture-design.md)，语言无关接口契约见 [OpenAPI v1](docs/openapi.yaml)。

## v0.2 已实现

- **统一工作台**：文件、相册、视频、音乐、文档片段、私密空间、分享、回收站、设备与同步共用导航与 API 客户端；前端基于 React 19、Tailwind CSS v4 与 shadcn/ui，视觉语言参考 Cloudreve 的中性灰画布、白色圆角表面、紧凑列表和圆润图标体系，物品右键菜单也使用统一的 shadcn `ContextMenu`；代码与素材均为独立实现。
- **身份与安全**：首个所有者初始化、Argon2id 密码、可撤销浏览器会话、HttpOnly Cookie、Bearer 会话、独立设备凭据、所有者管理操作与设备凭据隔离。
- **账户头像**：网页端与 App 共用 `GET/PUT/DELETE /api/v1/auth/avatar`，支持 PNG、JPEG、GIF 与 WebP，默认上限 5 MiB。头像单独保存在 `user_avatars` 与 `avatars/` 对象路径中，不创建文件节点、不进入媒体索引，也不占用云盘配额。
- **私密空间**：独立的 `space=private` 命名空间，需要单独设置访问密码才能进入；密码使用 Argon2id（每次哈希随机盐）保存，解锁后签发 30 分钟有效的随机 grant（数据库只存哈希），浏览器使用 `Path=/api/v1/vault` 的 HttpOnly Cookie，Flutter/原生客户端可使用 `X-Vault-Token`。私密目录、私密回收站和私密上传接口与文件搜索、相册/视频/音乐、文档、分享、默认回收站及设备同步严格隔离。
- **文件内核**：逻辑节点、不可变版本、随机 Blob 键、同级命名唯一约束、移动/重命名不触碰物理对象、递归回收与恢复、配额预留与结算。
- **流式传输**：分片会话、流式落盘、分片校验和、整体 SHA-256 检测、合并、幂等完成、取消、单段 Range 下载，不在内存中缓存整个文件。
- **对象存储**：除本地磁盘外，支持 S3 兼容存储作为主存储。客户端 SDK 使用 `minio-rs`，Adapter 封装在 `rdrive-infra`，业务层只依赖 `BlobStore` 与 `BlobLocator(storage_id, key)`；上传仍由服务端代理接收分片并写入本地 staging，完成时再流式写入 S3。切换到 S3 后，数据库里 `storage_id=local` 的旧对象仍可从本地读取。
- **重复文件处理**：上传完成后先调用 `POST /uploads/{id}/check` 检测同名与内容重复，再由用户选择跳过、仍然保留或覆盖（仅同名文件）；默认空间与私密空间严格隔离。内容去重按 `owner_id + space + checksum_sha256 + size_bytes` 复用物理 Blob 并维护 `ref_count`，逻辑配额仍按文件节点大小计算；覆盖会更新已有节点的版本而不是新建节点。
- **分享**：统一访问链接、Argon2id 分享密码、短期 grant、有效期、访问/下载上限、撤销。密码不进入 URL，响应不返回密码哈希。
- **媒体分类与相册**：按 MIME 自动投影为相册（`image/*`）、视频（`video/*`）、音乐（`audio/*`）。仅相册保留集合与成员增删，移出集合不影响原文件；视频提供弹窗播放，音乐提供列表与底部播放器。媒体资产仅从默认空间生成，私密文件不会出现在任何媒体列表。
- **HEIC 与实况照片**：上传后保留原始 Blob 不可变，由后台媒体任务生成 `preview_web`、`thumb_md` JPEG 派生图和实况动态片段。HEIC/HEIF 通过 `heif-convert` 或 macOS `sips` 解码；Apple Live Photo 首版按同目录、同基名的 HEIC/JPG + MOV 自动配对，Android Motion Photo 识别 XMP `MicroVideoOffset` 或尾部内嵌 `ftyp` MP4。动态片段统一转为 H.264/AAC MP4（最长 30 秒），相册显示 `LIVE` 标识并支持悬停、长按和弹窗播放。派生对象不计入逻辑配额，随原文件版本失效并异步回收。
- **媒体元数据**：Worker 使用纯 Rust 的 `nom-exif` 解析 JPEG/HEIC/AVIF/RAW 等图片 EXIF 与 MOV/MP4/WebM/MKV 轨道标签，并用 `ffprobe` 补充编码、码率、帧率、色彩、采样率、声道等媒体技术参数；音频封面不会被误当作视频流。结果按 `node_version_id` 写入 `media_metadata` 异步缓存，读取只回放当前版本，覆盖文件后旧结果立即不可见并重新抽取。相册/视频/音乐列表返回精简摘要，详情接口返回完整字段；拍摄时间会同步到 `media_assets.capture_time` 参与排序。元数据不计逻辑配额。
- **媒体发现与整理（Phase 4）**：`GET /api/v1/media` 支持关键词、时间范围与带位置筛选，关键词同时匹配文件名及相机/镜头/创作者/标题/专辑/描述元数据，并覆盖全局去重后同一文件实体的所有可见引用名；新增 `/media/map` 按 zoom + bbox 返回地图聚簇、`/media/stacks` 归组 RAW+JPEG 与连拍、`/media/duplicates` 展示相同内容的不同目录入口（只移除引用，不自动删文件）、`/media/memories` 返回那年今日与往月回忆。`/capabilities` 同步声明 `timeline_search`、`map_clusters`、`stacks`、`duplicate_groups`、`memories`。
- **文档片段**：文本文件共享 Blob/版本/回收站/同步模型，支持 Markdown/CSV/代码高亮预览、语言识别、不可变新版本和 `If-Match`/ETag 并发保护。
- **同步协议**：一次性配对码、设备凭据、单事务 bootstrap 快照、单调 `sync_seq` 增量流、墓碑、过期游标 `resync_required`、离线 mutation 幂等与版本冲突。
- **可靠性**：所有可见状态写入在同一 SQLite 事务中记录同步变更；过期上传释放预留；零引用 Blob 经 24 小时宽限期和两阶段状态机回收；增量日志保留最近 100,000 条。
- **任务与迁移工具**：`rdrive-worker` 周期维护与媒体重试；`rdrive-migrate preflight` 只读检查旧库结构。数据库迁移按版本顺序应用：`0002_vault_and_music.sql`（`schema_version < 2`）为历史节点与上传会话补充 `space=default`，`0003_upload_dedup.sql`（`schema_version < 3`）为 Blob 补充 owner/space 归属、上传会话 checksum 缓存与内容去重索引，`0004_media_derivatives.sql`（`schema_version < 4`）增加媒体处理状态、实况关联与派生对象表，`0005_media_metadata.sql`（`schema_version < 5`）增加按版本缓存的元数据表并安排历史媒体重算，`0006_storage_backends.sql`（`schema_version < 6`）为 Blob、派生对象和上传会话补充 `storage_id`，旧记录统一默认为 `local`。

## 快速开始

环境要求：Rust 1.89+（edition 2024 与 let-chains，当前环境 1.100）、Node.js 22+、pnpm 10+。EXIF 与常见轨道标签由 `nom-exif` 原生解析，不依赖系统库；完整技术参数与媒体预览建议安装 `ffmpeg`/`ffprobe`，HEIC 解码需要 `heif-convert` 或 macOS 自带的 `sips`。缺少工具不会阻断上传，无法生成的预览或字段会标记为 `unsupported` 并保留原文件。

也可以直接使用 Docker 部署，镜像已内置前端产物和媒体处理工具。

```bash
# 1. 构建前端
cd web
pnpm install
pnpm build
cd ..

# 2. 启动服务（默认 http://127.0.0.1:7331）
cargo run --release
```

首次打开页面选择“首次部署？初始化所有者”，或调用：

```bash
curl -X POST http://127.0.0.1:7331/api/v1/auth/initialize \
  -H 'content-type: application/json' \
  -d '{"username":"owner","password":"change-this-password"}'
```

开发前端时可使用 Vite 代理：

```bash
# 终端 1
cargo run

# 终端 2
cd web && pnpm dev
```

## Docker 部署

仓库提供多阶段 `Dockerfile` 和 `docker-compose.yml`。镜像内包含前端静态文件、`ffmpeg`/`ffprobe`、`heif-convert`（Debian `libheif-examples`）、`tini` 和健康检查，无需在宿主机安装 Rust、Node 或媒体工具。

```bash
# 构建并启动 HTTP 服务与周期维护 worker
docker compose up -d --build

# 查看状态与日志
docker compose ps
docker compose logs -f rdrive

# 停止服务（数据保留在 rdrive-data 卷）
docker compose down
```

默认访问 `http://127.0.0.1:7331`，SQLite 数据库与对象文件持久化在 `rdrive-data` 卷的 `/data` 目录。首次启动后按“快速开始”初始化所有者。

不使用 Compose 时也可以单独运行：

```bash
docker build -t rdrive:0.2.0 .
docker run -d --name rdrive \
  --restart unless-stopped \
  -p 7331:7331 \
  -v rdrive-data:/data \
  rdrive:0.2.0

# 可选：启动周期维护进程
docker run -d --name rdrive-worker \
  --no-healthcheck \
  --restart unless-stopped \
  -v rdrive-data:/data \
  rdrive:0.2.0 rdrive-worker
```

容器默认以 UID/GID `10001` 运行；如果改为宿主机目录挂载，需要先执行 `chown -R 10001:10001 ./data`。通过 HTTPS 反向代理部署时设置 `RDRIVE_COOKIE_SECURE=true`。Compose 中的 `rdrive-worker` 负责周期维护和媒体重试，单独运行 `rdrive` 时仍会执行媒体预处理循环，但不会自动执行清理维护任务。

## S3 对象存储

登录后进入左侧“设置”页面即可在“本地磁盘”和“S3 兼容存储”之间切换，并填写 Endpoint、Region、Bucket、Prefix 与访问凭据。设置保存在 SQLite 的 `app_settings` 表中，保存后立即对后续的新上传文件、文档 Blob 和媒体派生对象生效，`rdrive` 与 `rdrive-worker` 会读取同一份持久化配置；本地 `RDRIVE_STORAGE_PATH` 继续用于上传暂存、本地旧对象和媒体临时文件。

也可以在首次启动时通过环境变量设置默认后端。数据库中尚未保存设置时使用以下环境变量；一旦在后台保存，后台设置优先。

```dotenv
RDRIVE_STORAGE_BACKEND=s3
RDRIVE_S3_ENDPOINT=http://127.0.0.1:9000
RDRIVE_S3_REGION=us-east-1
RDRIVE_S3_BUCKET=rdrive
RDRIVE_S3_PREFIX=objects
RDRIVE_S3_ACCESS_KEY=minioadmin
RDRIVE_S3_SECRET_KEY=minioadmin
```

启动前需要先创建 Bucket，并授予该前缀下的 `PutObject`、`GetObject`、`DeleteObject` 与分片上传权限。rdrive 不会在启动时自动创建 Bucket，也不会把密钥写入日志或响应。对象在数据库中保存 `storage_id + storage_key`，实际 S3 Key 会拼接 `RDRIVE_S3_PREFIX`；因此同一个 Bucket 可以按前缀隔离多套环境。

后台页面不会回显已保存的 Secret Key，留空保存表示保持原密钥不变。Secret Key 会保存在本地 SQLite 中，请像保护数据库文件一样保护它的文件权限；切换到本地存储时仍会保留已有 S3 配置，以便继续读取历史 S3 对象。已有 S3 对象后暂不允许直接更换 Endpoint、Bucket 或 Prefix，避免旧对象失去关联，但可以修改 Region 或轮换访问凭据。

当前阶段采用服务端代理模式：

- 分片仍落到本地 staging，保留既有断点续传、整体校验、去重与补偿逻辑。
- 完成上传时在本地合并校验，再通过 `minio-rs` 流式 `PutObjectContent` 上传；超过单次上传阈值时 SDK 自动拆分 S3 Multipart，不会把整文件读入内存。
- 读取通过 `GetObject` + Range 流式返回，由服务端反代给浏览器或 Flutter 客户端。
- 在本地与 S3 之间切换不会搬移旧对象；对象按 `storage_id` 继续走原适配器读取，新对象写入当前选择的默认后端。暂不提供预签名直传、WebDAV 和自动迁移对象。

## 图床与 PicGo

图床功能默认关闭。“设置 / 图床”可以开启或关闭该功能，开启后侧边栏显示“图床”标签，可在页面中上传、复制短链或 Markdown、移入回收站；关闭后隐藏标签，并立即拒绝图床上传、PicGo 请求与 `/i/` 短链访问。设置页还可以为 PicGo 生成独立的 `imagebed:upload` Token。Token 只在创建或重置后显示一次，数据库只保存摘要和指纹；重置需要再次输入当前账号密码，并立即撤销旧 Token。图床外部上传不接受 Cookie 或同步设备凭据，只接受 `Authorization: Bearer` 的登录令牌或图床 Token。

原生上传入口：

```bash
curl https://drive.example.com/api/v1/imagebed/upload \
  -H "Authorization: Bearer rdi_img_..." \
  -H "Idempotency-Key: 8b8e5a47-..." \
  -F "file=@screenshot.png"
```

上传完成后返回随机短码和规范扩展名组成的不可变公开地址，例如：

```text
https://drive.example.com/i/FSVo48a2.png
```

`/i/{slug}.{ext}` 使用 `inline` 和一年期 `immutable` 缓存。删除文件或移入回收站会立即撤销源站访问，但已经进入浏览器或 CDN 的缓存不会被远程清除。短码不使用文件名或内容哈希，也不做大小写归一化，以便按原值迁移旧 zdrive 图片链接。

PicGo 用户安装仓库内的上传器插件：

```bash
picgo add ./integrations/picgo
picgo use uploader rdrive
```

然后在插件配置里填写服务地址和设置页生成的图床 Token。插件没有第三方运行时依赖，不保存账号密码。

图床文件同时保存在“我的空间”根目录下的“图床”文件夹，首次上传时自动创建；浏览器中的“图床”标签用于管理公开图片。

能够自定义完整远端地址、Bearer Token 且直接发送文件字节的工具，可以填写 `https://drive.example.com/api/v1/picgo`。该远程兼容入口支持 `files` Multipart 请求，不支持本机路径列表或空请求剪贴板。

反向代理需要把 `/i/` 直接转给 rdrive，并保留 `Content-Type`、`ETag` 与缓存头。公网部署建议设置 `RDRIVE_PUBLIC_BASE_URL`，避免上传响应依赖请求的 `Host` 头临时拼接域名。

## 配置

支持项目根目录 `.env` 或环境变量：

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `RDRIVE_BIND` | `127.0.0.1:7331` | HTTP 监听地址 |
| `RDRIVE_DATA_DIR` | `data` | 默认数据根目录 |
| `RDRIVE_DATABASE_PATH` | `data/rdrive.db` | SQLite 文件 |
| `RDRIVE_STORAGE_PATH` | `data/objects` | 本地 Blob、上传 staging 与媒体临时目录根路径 |
| `RDRIVE_STORAGE_BACKEND` | `local` | 初始默认后端：`local` 或 `s3`；后台保存设置后以后台为准 |
| `RDRIVE_S3_ENDPOINT` | 未设置 | 初始 S3 配置，例如 `http://127.0.0.1:9000` |
| `RDRIVE_S3_REGION` | `us-east-1` | S3 区域 |
| `RDRIVE_S3_BUCKET` | 未设置 | S3 模式下必填，Bucket 需预先存在 |
| `RDRIVE_S3_PREFIX` | 空 | Bucket 内的对象前缀，可留空 |
| `RDRIVE_S3_ACCESS_KEY` | 未设置 | 初始 S3 Access Key |
| `RDRIVE_S3_SECRET_KEY` | 未设置 | 初始 S3 Secret Key，日志与 Debug 输出会脱敏 |
| `RDRIVE_WEB_DIR` | `web/dist` | 前端构建产物 |
| `RDRIVE_DEFAULT_QUOTA_BYTES` | 20 GiB | 初始所有者配额 |
| `RDRIVE_DEFAULT_CHUNK_BYTES` | 4 MiB | 默认分片大小 |
| `RDRIVE_MAX_PART_BYTES` | 32 MiB | 单分片上限 |
| `RDRIVE_MAX_IMAGEBED_BYTES` | 50 MiB | 单张图床图片上限 |
| `RDRIVE_MAX_AVATAR_BYTES` | 5 MiB | 账户头像上传上限 |
| `RDRIVE_PUBLIC_BASE_URL` | 未设置 | 图床返回的规范公网基地址，例如 `https://drive.example.com` |
| `RDRIVE_COOKIE_SECURE` | `false` | HTTPS 部署时必须设为 `true` |
| `RDRIVE_CORS_ORIGIN` | 未设置 | 跨源部署时允许的精确 Origin |
| `RDRIVE_MAINTENANCE_INTERVAL_SECONDS` | `3600` | worker 维护周期 |
| `RDRIVE_FFMPEG` | 从 `PATH` 查找 | 可选：FFmpeg 可执行文件覆盖路径 |
| `RDRIVE_FFPROBE` | 从 `PATH` 查找 | 可选：FFprobe 可执行文件覆盖路径 |
| `RDRIVE_HEIF_CONVERT` | 从 `PATH` 查找 | 可选：`heif-convert` 覆盖路径 |
| `RDRIVE_SIPS` | 从 `PATH` 查找 | 可选：macOS `sips` 覆盖路径 |

反向代理应将请求体上限至少设为 `RDRIVE_MAX_PART_BYTES`，并转发 Range 头。生产环境不要直接暴露 SQLite 文件或对象目录。

## 工程布局

布局遵循 Cargo Package Layout，入口保持在根 package，可复用业务放在各自的 library crate：

```text
.
├── src/
│   ├── lib.rs                 # 组合根：配置、适配器装配、Router
│   ├── main.rs                # rdrive HTTP 入口
│   └── bin/
│       ├── rdrive-worker.rs   # 周期维护
│       └── rdrive-migrate.rs  # 旧库只读预检
├── crates/
│   ├── rdrive-domain/         # 实体、错误与领域规则；不依赖 SQLx/Axum
│   ├── rdrive-application/    # 用例、端口 trait、事务外编排
│   ├── rdrive-infra/          # SQLite/SQLx、Argon2id、Local/S3 对象存储适配器
│   ├── rdrive-http/           # Axum 适配器、Cookie/Bearer、Range、流
│   ├── rdrive-jobs/           # 维护 worker
│   └── rdrive-migration/      # 旧系统预检与后续导入扩展点
├── migrations/                # SQLite schema
├── tests/                     # 真实 SQLite + 对象目录端到端测试
├── web/                       # React 19 + TypeScript + Vite + Tailwind CSS v4 + shadcn/ui
├── Dockerfile                 # 多阶段构建：前端、Rust 二进制、运行时媒体工具
├── docker-compose.yml         # HTTP 服务 + 维护 worker + 数据卷
└── docs/
    ├── rdrive-architecture-design.md
    └── openapi.yaml
```

依赖方向固定为 `入口/适配器 → application → domain`。更换 PostgreSQL、S3 或接入后台任务队列时，只替换 `infra` 对端口的实现。

## 后端入口

```bash
# HTTP 服务
cargo run --bin rdrive

# 周期维护（可与 HTTP 服务同时运行）
cargo run --bin rdrive-worker

# 只读检查旧 z-drive SQLite
cargo run --bin rdrive-migrate -- preflight --legacy-db /path/to/z_drive.db
```

## 测试与检查

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd web && pnpm build
```

当前测试使用真实 SQLite 与临时对象目录，覆盖完整服务链路和 HTTP 传输，包括：所有者初始化、同级重名、分片上传与幂等完成、内容重复检测与物理 Blob 复用、逻辑配额、跳过/保留副本/覆盖策略、覆盖版本与文件夹保护、跨空间去重隔离、Range、回收站、密码分享与 grant、ETag、相册成员语义、设备配对/吊销、增量同步、幂等 mutation、流式 HTTP 上传和 `206` 响应，以及音乐分类、EXIF/GPS/拍摄参数抽取、元数据版本化回放与覆盖失效、音乐/位置容器标签映射、私密空间隔离/独立密码流程、图床 Token 重置、上传幂等、`/i` 不可变短链和 PicGo 兼容响应、媒体搜索/位置筛选（含引用别名搜索）、RAW 资产组、重复组、地图聚簇与 Memories 端点。`rdrive-infra/tests/s3_storage.rs` 在提供 `RDRIVE_TEST_S3_*` 环境变量时会连接真实 S3 兼容服务，验证上传、Range、合并、派生对象、空对象与幂等删除。

## v0.2 边界

这是可运行、可验证的初版，不宣称已经完成生产级 M6：

- 对象存储已支持本地与 S3 兼容服务，数据库当前仍为单个 SQLite 实例；S3 暂未提供预签名直传、WebDAV 和本地对象自动迁移，PostgreSQL 适配器尚未提供。
- 图床初版支持 PNG、JPEG、GIF、WebP 与 AVIF，默认拒绝 SVG 和 HEIC；它直接发布上传的原始字节，尚未自动移除 EXIF/GPS 等元数据，也没有 WebP/AVIF 动态转换。公开上传前应自行确认图片元数据。
- 实况照片首版支持 Apple 同目录同基名配对与 Android 常见 XMP 内嵌格式；Apple content identifier 精确配对、更多厂商私有 Motion Photo 变体、Live Photo 编辑版本合并尚未实现，无法识别的图片会安全降级为普通照片。HEIC 与动态片段转换依赖本机外部工具，缺少工具时只标记状态而不会修改原始文件。
- 元数据已覆盖 EXIF 相机/镜头/曝光/GPS/时间、容器创作者/版权/音乐标签和 ffprobe 音视频技术参数；厂商私有 MakerNote 的逐项标准化、反向地理编码、人脸/物体识别不在当前范围，未知容器标签保留在 `extra`。详情页展开地理位置时会由浏览器直接加载 OpenStreetMap 瓦片，不经过 rdrive 服务端；外部地图需联网访问。
- 媒体发现已提供搜索、时间/位置筛选、地图聚类、Stacks、重复引用组与 Memories；人脸识别、自动 Tag、OCR、语义/向量搜索等依赖模型的能力不在当前范围，共享相册、反向地理编码与双向同步仍后置。重复项只提供人工移除引用入口，不会自动删除文件。
- 旧数据迁移目前只有只读预检，**不会写入或导入数据**；正式导入需要停止旧服务后按设计文档的迁移阶段执行。
- 同步已支持 bootstrap、delta、墓碑和离线 mutation；服务器主动唤醒通道（APNs/FCM/WebSocket）尚未接入，客户端先使用前台/周期 delta。
- Flutter App 不在本仓库内；`docs/openapi.yaml`、独立设备凭据、配对流程、同步接口和移动上传能力已经为它固定边界。
- 分享解锁尚无分布式限流与审计后台；公网部署应在反向代理层增加速率限制，并在后续版本加入应用层限流。
- 私密空间的独立密码是访问隔离与二次门禁，**不是静态加密/端到端加密**：Blob 仍以明文保存在对象目录，拥有数据库和对象目录读权限的人可以直接读取。若要实现服务端不可读，需要后续引入 owner 私密密钥派生与 Blob AEAD 加密方案。
- v0.2 尚未提供私密空间改密/找回页面，也没有把私密空间加入 App 同步协议；服务端只保存不可逆哈希，因此忘记私密密码无法从服务端恢复。Flutter 后续接入私密空间时必须走单独的交互式解锁，不沿用设备同步凭据。
- 文件移动、批量操作和完整版本历史已具备领域/数据库基础，但 Web 初版只暴露改名、上传、下载、删除、恢复与清理等主要操作。
- 前端已完成统一壳层、shadcn 组件、明暗主题和移动端侧栏；设计文档中的编译期 feature registry、命令面板、拖拽/框选、全局任务中心、右侧详情栏和完整版本历史仍未接入。工作台视觉与交互在 v0.2 初版范围内保持一致，后续扩展这些能力不需要改变后端契约。
