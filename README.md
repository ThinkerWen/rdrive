# rdrive v0.2

`rdrive` 是将原 `z-drive` 重写为 Rust 后的个人云工作台。文件、相册、视频、音乐、文档片段和私密空间不再是多套独立系统，而是同一所有者存储内核上的视图与隔离空间；Web 与未来 Flutter 客户端共享同一套 HTTP、权限、版本与同步规则。

完整架构与取舍见 [架构设计文档](docs/rdrive-architecture-design.md)，语言无关接口契约见 [OpenAPI v1](docs/openapi.yaml)。

## v0.2 已实现

- **统一工作台**：文件、相册、视频、音乐、文档片段、私密空间、分享、回收站、设备与同步共用导航与 API 客户端；前端基于 React 19、Tailwind CSS v4 与 shadcn/ui，视觉语言参考 Cloudreve 的中性灰画布、白色圆角表面、紧凑列表和圆润图标体系，物品右键菜单也使用统一的 shadcn `ContextMenu`；代码与素材均为独立实现。
- **身份与安全**：首个所有者初始化、Argon2id 密码、可撤销浏览器会话、HttpOnly Cookie、Bearer 会话、独立设备凭据、所有者管理操作与设备凭据隔离。
- **私密空间**：独立的 `space=private` 命名空间，需要单独设置访问密码才能进入；密码使用 Argon2id（每次哈希随机盐）保存，解锁后签发 30 分钟有效的随机 grant（数据库只存哈希），浏览器使用 `Path=/api/v1/vault` 的 HttpOnly Cookie，Flutter/原生客户端可使用 `X-Vault-Token`。私密目录、私密回收站和私密上传接口与文件搜索、相册/视频/音乐、文档、分享、默认回收站及设备同步严格隔离。
- **文件内核**：逻辑节点、不可变版本、随机 Blob 键、同级命名唯一约束、移动/重命名不触碰物理对象、递归回收与恢复、配额预留与结算。
- **流式传输**：分片会话、流式落盘、分片校验和、整体 SHA-256 检测、合并、幂等完成、取消、单段 Range 下载，不在内存中缓存整个文件。
- **重复文件处理**：上传完成后先调用 `POST /uploads/{id}/check` 检测同名与内容重复，再由用户选择跳过、仍然保留或覆盖（仅同名文件）；默认空间与私密空间严格隔离。内容去重按 `owner_id + space + checksum_sha256 + size_bytes` 复用物理 Blob 并维护 `ref_count`，逻辑配额仍按文件节点大小计算；覆盖会更新已有节点的版本而不是新建节点。
- **分享**：统一访问链接、Argon2id 分享密码、短期 grant、有效期、访问/下载上限、撤销。密码不进入 URL，响应不返回密码哈希。
- **媒体分类与相册**：按 MIME 自动投影为相册（`image/*`）、视频（`video/*`）、音乐（`audio/*`）。仅相册保留集合与成员增删，移出集合不影响原文件；视频提供弹窗播放，音乐提供列表与底部播放器。媒体资产仅从默认空间生成，私密文件不会出现在任何媒体列表。
- **HEIC 与实况照片**：上传后保留原始 Blob 不可变，由后台媒体任务生成 `preview_web`、`thumb_md` JPEG 派生图和实况动态片段。HEIC/HEIF 通过 `heif-convert` 或 macOS `sips` 解码；Apple Live Photo 首版按同目录、同基名的 HEIC/JPG + MOV 自动配对，Android Motion Photo 识别 XMP `MicroVideoOffset` 或尾部内嵌 `ftyp` MP4。动态片段统一转为 H.264/AAC MP4（最长 30 秒），相册显示 `LIVE` 标识并支持悬停、长按和弹窗播放。派生对象不计入逻辑配额，随原文件版本失效并异步回收。
- **媒体元数据**：Worker 使用纯 Rust 的 `nom-exif` 解析 JPEG/HEIC/AVIF/RAW 等图片 EXIF 与 MOV/MP4/WebM/MKV 轨道标签，并用 `ffprobe` 补充编码、码率、帧率、色彩、采样率、声道等媒体技术参数；音频封面不会被误当作视频流。结果按 `node_version_id` 写入 `media_metadata` 异步缓存，读取只回放当前版本，覆盖文件后旧结果立即不可见并重新抽取。相册/视频/音乐列表返回精简摘要，详情接口返回完整字段；拍摄时间会同步到 `media_assets.capture_time` 参与排序。元数据不计逻辑配额。
- **文档片段**：文本文件共享 Blob/版本/回收站/同步模型，支持 Markdown/CSV/代码高亮预览、语言识别、不可变新版本和 `If-Match`/ETag 并发保护。
- **同步协议**：一次性配对码、设备凭据、单事务 bootstrap 快照、单调 `sync_seq` 增量流、墓碑、过期游标 `resync_required`、离线 mutation 幂等与版本冲突。
- **可靠性**：所有可见状态写入在同一 SQLite 事务中记录同步变更；过期上传释放预留；零引用 Blob 经 24 小时宽限期和两阶段状态机回收；增量日志保留最近 100,000 条。
- **任务与迁移工具**：`rdrive-worker` 周期维护与媒体重试；`rdrive-migrate preflight` 只读检查旧库结构。数据库迁移按版本顺序应用：`0002_vault_and_music.sql`（`schema_version < 2`）为历史节点与上传会话补充 `space=default`，`0003_upload_dedup.sql`（`schema_version < 3`）为 Blob 补充 owner/space 归属、上传会话 checksum 缓存与内容去重索引，`0004_media_derivatives.sql`（`schema_version < 4`）增加媒体处理状态、实况关联与派生对象表，`0005_media_metadata.sql`（`schema_version < 5`）增加按版本缓存的元数据表并安排历史媒体重算。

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

## 配置

支持项目根目录 `.env` 或环境变量：

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `RDRIVE_BIND` | `127.0.0.1:7331` | HTTP 监听地址 |
| `RDRIVE_DATA_DIR` | `data` | 默认数据根目录 |
| `RDRIVE_DATABASE_PATH` | `data/rdrive.db` | SQLite 文件 |
| `RDRIVE_STORAGE_PATH` | `data/objects` | 本地 Blob 根目录 |
| `RDRIVE_WEB_DIR` | `web/dist` | 前端构建产物 |
| `RDRIVE_DEFAULT_QUOTA_BYTES` | 20 GiB | 初始所有者配额 |
| `RDRIVE_DEFAULT_CHUNK_BYTES` | 4 MiB | 默认分片大小 |
| `RDRIVE_MAX_PART_BYTES` | 32 MiB | 单分片上限 |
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
│   ├── rdrive-infra/          # SQLite/SQLx、Argon2id、本地对象存储适配器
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

当前测试使用真实 SQLite 与临时对象目录，覆盖完整服务链路和 HTTP 传输，包括：所有者初始化、同级重名、分片上传与幂等完成、内容重复检测与物理 Blob 复用、逻辑配额、跳过/保留副本/覆盖策略、覆盖版本与文件夹保护、跨空间去重隔离、Range、回收站、密码分享与 grant、ETag、相册成员语义、设备配对/吊销、增量同步、幂等 mutation、流式 HTTP 上传和 `206` 响应，以及音乐分类、EXIF/GPS/拍摄参数抽取、元数据版本化回放与覆盖失效、音乐/位置容器标签映射和私密空间隔离/独立密码流程。

## v0.2 边界

这是可运行、可验证的初版，不宣称已经完成生产级 M6：

- 当前只实现本地对象存储与单个 SQLite 实例；端口已隔离，对象存储后端和 PostgreSQL 适配器尚未提供。
- 实况照片首版支持 Apple 同目录同基名配对与 Android 常见 XMP 内嵌格式；Apple content identifier 精确配对、更多厂商私有 Motion Photo 变体、Live Photo 编辑版本合并尚未实现，无法识别的图片会安全降级为普通照片。HEIC 与动态片段转换依赖本机外部工具，缺少工具时只标记状态而不会修改原始文件。
- 元数据已覆盖 EXIF 相机/镜头/曝光/GPS/时间、容器创作者/版权/音乐标签和 ffprobe 音视频技术参数；厂商私有 MakerNote 的逐项标准化、反向地理编码、人脸/物体识别不在当前范围，未知容器标签保留在 `extra`。详情页展开地理位置时会由浏览器直接加载 OpenStreetMap 瓦片，不经过 rdrive 服务端；外部地图需联网访问。
- 旧数据迁移目前只有只读预检，**不会写入或导入数据**；正式导入需要停止旧服务后按设计文档的迁移阶段执行。
- 同步已支持 bootstrap、delta、墓碑和离线 mutation；服务器主动唤醒通道（APNs/FCM/WebSocket）尚未接入，客户端先使用前台/周期 delta。
- Flutter App 不在本仓库内；`docs/openapi.yaml`、独立设备凭据、配对流程、同步接口和移动上传能力已经为它固定边界。
- 分享解锁尚无分布式限流与审计后台；公网部署应在反向代理层增加速率限制，并在后续版本加入应用层限流。
- 私密空间的独立密码是访问隔离与二次门禁，**不是静态加密/端到端加密**：Blob 仍以明文保存在对象目录，拥有数据库和对象目录读权限的人可以直接读取。若要实现服务端不可读，需要后续引入 owner 私密密钥派生与 Blob AEAD 加密方案。
- v0.2 尚未提供私密空间改密/找回页面，也没有把私密空间加入 App 同步协议；服务端只保存不可逆哈希，因此忘记私密密码无法从服务端恢复。Flutter 后续接入私密空间时必须走单独的交互式解锁，不沿用设备同步凭据。
- 文件移动、批量操作和完整版本历史已具备领域/数据库基础，但 Web 初版只暴露改名、上传、下载、删除、恢复与清理等主要操作。
- 前端已完成统一壳层、shadcn 组件、明暗主题和移动端侧栏；设计文档中的编译期 feature registry、命令面板、拖拽/框选、全局任务中心、右侧详情栏和完整版本历史仍未接入。工作台视觉与交互在 v0.2 初版范围内保持一致，后续扩展这些能力不需要改变后端契约。
