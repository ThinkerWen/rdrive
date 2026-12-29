<p align="center">
  <img src="docs/assets/logo.png" alt="rdrive logo" width="112">
</p>

<h1 align="center">rdrive</h1>

<p align="center">自托管的个人云盘与媒体工作台，使用 Rust 与 React 构建。</p>

<p align="center">
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-1.89%2B-000000?logo=rust&logoColor=white" alt="Rust"></a>
  <a href="https://react.dev/"><img src="https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=white" alt="React"></a>
  <a href="./Dockerfile"><img src="https://img.shields.io/badge/Docker-ready-2496ED?logo=docker&logoColor=white" alt="Docker"></a>
  <a href="./Cargo.toml"><img src="https://img.shields.io/badge/version-0.4.0-blue" alt="Version"></a>
  <a href="./LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-blue" alt="License"></a>
</p>

rdrive 将文件管理、相册、视频、音乐、文档、分享、私密空间、图床与设备同步整合在一个自托管服务中。后端基于 Rust（Axum + SQLite），前端基于 React 19，适合部署在个人服务器、NAS 或容器环境。

## 功能特性

- **文件管理**：文件夹、上传、下载、重命名、批量删除、回收站恢复与彻底删除、配额管理。
- **可靠传输**：分片上传、断点续传、整体 SHA-256 校验、幂等完成、取消上传、单段 Range 流式下载。
- **去重与秒传**：按内容哈希复用物理对象，支持秒传、重复检测，以及跳过 / 保留副本 / 覆盖已有文件。
- **媒体中心**：按 MIME 自动归类为相册、视频与音乐；支持相册集合、在线播放、缩略图与预览图。
- **实况照片**：支持 Apple Live Photo 配对与 Android Motion Photo 识别，相册中可播放动态片段。
- **媒体元数据**：解析 EXIF、GPS、拍摄时间与音视频技术参数，支持按关键词、时间、地点搜索与排序。
- **媒体整理**：地图聚类、RAW+JPEG / 连拍分组、重复引用展示、那年今日与往月回忆。
- **文档预览**：Markdown、CSV 与代码语法高亮预览；文本文件支持编辑、版本记录与 ETag 并发保护。
- **分享**：统一公开链接，支持密码、有效期、访问 / 下载次数上限与随时撤销。
- **私密空间**：独立密码解锁的隔离空间，与媒体列表、搜索、分享、回收站和设备同步严格隔离。
- **图床与 PicGo**：可开关的图床模块，提供不可变短链、图床 Token、PicGo 上传器插件与兼容入口。
- **设备与同步**：一次性配对码、独立设备凭据、全量快照、增量变更、墓碑与离线 mutation 同步。
- **对象存储**：支持本地磁盘与 S3 兼容存储，可在设置页切换，上传与下载均由服务端流式代理。
- **账户与安全**：首次运行初始化所有者、Argon2id 密码哈希、可撤销会话、HttpOnly Cookie、Bearer Token 与头像上传。
- **部署友好**：提供多阶段 Dockerfile 与 docker-compose.yml，镜像内置前端产物、ffmpeg 与 HEIC 解码工具。

## 快速开始

### 使用 Docker Compose（推荐）

需要已安装 Docker 与 Docker Compose。

```bash
git clone https://github.com/ThinkerWen/rdrive.git
cd rdrive
docker compose up -d --build
```

服务默认监听 `http://127.0.0.1:2778`，可通过 `RDRIVE_PORT` 调整宿主机映射端口。SQLite 数据库与对象文件持久化在 `rdrive-data` 数据卷的 `/data` 目录中。Compose 会同时启动 HTTP 服务与周期维护进程 `rdrive-worker`。

首次打开页面时选择初始化所有者，或者调用初始化接口：

```bash
curl -X POST http://127.0.0.1:2778/api/v1/auth/initialize \
  -H "content-type: application/json" \
  -d '{"username":"owner","password":"change-this-password"}'
```

常用命令：

```bash
docker compose ps          # 查看状态
docker compose logs -f     # 查看日志
docker compose down        # 停止服务，数据卷保留
```

### 从源码运行

环境要求：Rust 1.89+、Node.js 22+、pnpm 10+。建议安装 `ffmpeg` / `ffprobe` 以获得完整的媒体元数据与视频预览能力；HEIC 解码需要 `heif-convert` 或 macOS 自带的 `sips`。缺少这些工具不会阻断上传，无法生成的预览或字段会被标记为 `unsupported`，原始文件保持不变。

```bash
cp .env.example .env

# 构建前端
cd web
pnpm install
pnpm build
cd ..

# 启动服务，默认 http://127.0.0.1:2778
cargo run --release
```

前端开发时可以使用 Vite 代理：

```bash
# 终端 1：启动后端
cargo run

# 终端 2：启动前端开发服务器
cd web && pnpm dev
```

其他后端入口：

```bash
cargo run --bin rdrive-worker                                      # 周期维护与媒体重试
cargo run --bin rdrive-migrate -- preflight --legacy-db old.db     # 旧版 z-drive 数据库只读预检
```

## 配置

支持项目根目录 `.env` 文件或环境变量。常用配置如下：

Web「设置 → 站点与上传」可修改浏览器标签标题、默认分片大小、单个分片上限和媒体上传上限。媒体上限按网盘中单个图片、视频或音频文件计算，默认 0（不限）；图床使用独立上限。标题默认为 `RDrive`，网站图标固定使用 `web/public/favicon.png`。

在「设置 → 图床」可修改公网地址和单张图片上限。两块设置均保存在 SQLite 中，清空单项并保存即可恢复部署默认值。头像上限由 `RDRIVE_MAX_AVATAR_BYTES` 控制。

分片大小至少为 64 KiB，默认分片不能超过单个分片上限。新建上传会话读取最新配置，续传沿用创建会话时的设置。修改公网地址后，新生成和重新复制的图床链接会使用新地址。

工作台页面可通过 `/settings`、`/gallery`、`/files/<文件夹 ID>` 等路径直接打开。反向代理应将工作台路径交给 RDrive 的前端入口处理。

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `RDRIVE_BIND` | `127.0.0.1:2778` | HTTP 监听地址 |
| `RDRIVE_DATA_DIR` | `data` | 数据根目录 |
| `RDRIVE_DATABASE_PATH` | `data/rdrive.db` | SQLite 数据库文件 |
| `RDRIVE_STORAGE_PATH` | `data/objects` | 本地对象、上传暂存与媒体临时文件目录 |
| `RDRIVE_BACKUP_DIR` | `<data>/backups` | 一致性数据库快照与对象副本备份目录 |
| `RDRIVE_WEB_DIR` | `web/dist` | 前端构建产物目录 |
| `RDRIVE_STORAGE_BACKEND` | `local` | 初始存储后端：`local` 或 `s3`；后台保存设置后以后台为准 |
| `RDRIVE_S3_ENDPOINT` | 未设置 | S3 兼容服务地址，例如 `http://127.0.0.1:9000` |
| `RDRIVE_S3_REGION` | `us-east-1` | S3 区域 |
| `RDRIVE_S3_BUCKET` | 未设置 | S3 Bucket，需提前创建 |
| `RDRIVE_S3_PREFIX` | 空 | Bucket 内的对象前缀 |
| `RDRIVE_S3_ACCESS_KEY` | 未设置 | S3 Access Key |
| `RDRIVE_S3_SECRET_KEY` | 未设置 | S3 Secret Key，日志与 Debug 输出会脱敏 |
| `RDRIVE_DEFAULT_QUOTA_BYTES` | 20 GiB | 初始所有者配额 |
| `RDRIVE_DEFAULT_CHUNK_BYTES` | 4 MiB | 默认分片大小 |
| `RDRIVE_MAX_PART_BYTES` | 32 MiB | 单个分片大小上限 |
| `RDRIVE_MAX_IMAGEBED_BYTES` | 50 MiB | 单张图床图片大小上限 |
| `RDRIVE_MAX_AVATAR_BYTES` | 5 MiB | 账户头像上传大小上限 |
| `RDRIVE_PUBLIC_BASE_URL` | 未设置 | 图床短链使用的公网基地址，例如 `https://drive.example.com` |
| `RDRIVE_COOKIE_SECURE` | `false` | HTTPS 部署时应设为 `true` |
| `RDRIVE_CORS_ORIGIN` | 未设置 | 跨源部署时允许的精确 Origin |
| `RDRIVE_MAINTENANCE_INTERVAL_SECONDS` | `3600` | 周期维护间隔（秒） |
| `RDRIVE_FFMPEG` | 从 `PATH` 查找 | 可选：ffmpeg 可执行文件路径 |
| `RDRIVE_FFPROBE` | 从 `PATH` 查找 | 可选：ffprobe 可执行文件路径 |
| `RDRIVE_HEIF_CONVERT` | 从 `PATH` 查找 | 可选：heif-convert 可执行文件路径 |
| `RDRIVE_SIPS` | 从 `PATH` 查找 | 可选：macOS sips 可执行文件路径 |

Docker 单独运行示例：

```bash
docker build -t rdrive:0.4.0 .
docker run -d --name rdrive \
  --restart unless-stopped \
  -p 2778:2778 \
  -v rdrive-data:/data \
  rdrive:0.4.0

# 可选：周期维护进程
docker run -d --name rdrive-worker \
  --no-healthcheck \
  --restart unless-stopped \
  -v rdrive-data:/data \
  rdrive:0.4.0 rdrive-worker
```

容器默认以 UID/GID `10001` 运行；使用宿主机目录挂载数据时，需要先执行 `chown -R 10001:10001 ./data`。

## S3 对象存储

登录后在“设置”页面中可在“本地磁盘”与“S3 兼容存储”之间切换，并填写 Endpoint、Region、Bucket、Prefix 与访问凭据。设置保存在 SQLite 中，保存后立即对后续新上传的文件、文档与媒体派生对象生效；未在后台保存设置时，使用以下环境变量作为初始配置：

```dotenv
RDRIVE_STORAGE_BACKEND=s3
RDRIVE_S3_ENDPOINT=http://127.0.0.1:9000
RDRIVE_S3_REGION=us-east-1
RDRIVE_S3_BUCKET=rdrive
RDRIVE_S3_PREFIX=objects
RDRIVE_S3_ACCESS_KEY=minioadmin
RDRIVE_S3_SECRET_KEY=minioadmin
```

使用前需要先创建 Bucket，并授予该前缀下的 `PutObject`、`GetObject`、`DeleteObject` 与分片上传权限，rdrive 不会自动创建 Bucket。上传分片先写入本地暂存目录，完成时经服务端流式写入 S3；读取时由服务端按 Range 流式返回。Secret Key 保存在本地 SQLite 中，请像保护数据库文件一样保护其文件权限。

本地与 S3 之间切换不会在保存设置时自动迁移已有对象：旧对象仍按数据库中记录的 `storage_id` 从原后端读取，新对象写入当前默认后端。在“设置 → 存储运维”中可以复制并校验全部已有对象，再原子切换数据库定位；旧副本保留 24 小时后由维护任务回收。已有 S3 对象后暂不允许更换 Endpoint、Bucket 或 Prefix，避免旧对象失去关联。

## v0.4.0 发布记录

- 增加批量整理、目录上传、ZIP 下载、最近访问、收藏、搜索和历史版本。历史版本最多保留 7 个、最长 7 天，回收站默认保留 7 天。
- 增加相册整理、分享收集、会话管理、存储检查与后台迁移、定时备份和隔离恢复。升级前请保留数据库和对象的独立副本。
- Compose 中 Web 服务负责定时备份，Worker 负责周期清理。独立启动服务时默认由 Web 执行清理。仅在独立 Worker 运行时为 Web 设置 `RDRIVE_EXTERNAL_MAINTENANCE=true`。
- 同步操作结果保留 30 天。超过窗口的待确认操作应先核对服务端状态再重试。

## 存储运维与灾难恢复

“设置 → 存储运维”提供按后端和用途统计的物理用量、对象完整性检查（可选 SHA-256 校验）、本地与 S3 间迁移以及缩略图和播放派生资源重建。完整性检查默认只报告问题，不会自动删除或覆盖原件。

“设置 → 备份与恢复”可以配置自动备份间隔、保留份数以及备份目标，也可立即创建备份。备份目标支持两种选择：

- **本地目录**：默认使用 `RDRIVE_BACKUP_DIR`，也可以在设置中填写自定义目录（绝对路径或相对服务工作目录的路径）。
- **远程 S3 兼容存储**：填写 Endpoint、Region、Bucket、Prefix、Access Key 与 Secret Key，备份包会上传到该 Bucket 的 Prefix 下。这里维护的是独立灾备用的**单个** S3 配置，与“存储模式”中的单个 S3 相互独立，不影响在线对象存储选择。Secret Key 只写入数据库，接口只返回“是否已配置”，留空保存时会沿用上次密钥。

每个备份包包含经 `VACUUM INTO` 生成并校验的 SQLite 快照、原件与头像的独立副本以及带大小和 SHA-256 的 `manifest.json`；缩略图和播放派生资源不进入备份包，恢复后由媒体任务重建。远程备份会先上传数据库快照与全部对象，最后才上传 `manifest.json`，未完成的包不会被列为可用备份。自动备份默认关闭，间隔为 1–168 小时，保留 1–30 份。

在线服务不会直接覆盖当前数据库。恢复先在独立目录验证数据库、清单、原件副本及短链引用，再构造一个本地存储模式的新实例；历史同步游标会失效并要求客户端重新建立快照：

```bash
# 只校验，不改动任何数据
rdrive-admin verify-bundle /data/backups/20261231T020000Z-1a2b3c4d

# 恢复到全新数据目录；目标必须不存在
rdrive-admin restore-bundle \
  /data/backups/20261231T020000Z-1a2b3c4d \
  /srv/rdrive-restored

# 确认后使用独立端口和恢复目录启动验证
RDRIVE_BIND=127.0.0.1:2779 \
RDRIVE_DATA_DIR=/srv/rdrive-restored \
RDRIVE_DATABASE_PATH=/srv/rdrive-restored/rdrive.db \
RDRIVE_STORAGE_PATH=/srv/rdrive-restored/objects \
RDRIVE_WEB_DIR=$PWD/web/dist \
target/release/rdrive

# 远程 S3 备份包：校验或恢复到全新数据目录
rdrive-admin verify-remote-bundle /data/rdrive.db 20261231T020000Z-1a2b3c4d
rdrive-admin restore-remote-bundle \
  /data/rdrive.db \
  20261231T020000Z-1a2b3c4d \
  /srv/rdrive-restored
```

恢复实例默认使用本地存储，并清除原备份目标与定时设置。请在恢复实例中重新配置备份。数据库快照可能包含存储访问凭据，应限制备份包读取权限。若源数据库丢失，可用独立保管的凭据下载整个备份 ID 目录，保留对象层级，然后使用本地校验和恢复命令。

`verify-remote-bundle` / `restore-remote-bundle` 会从数据库中读取已保存的远程备份配置并下载对应备份包，适合异地灾备演练；如果线上配置改过密钥，请确保当前数据库中的配置仍能访问旧备份。S3 存储模式中的对象也会通过已配置凭据下载到备份包，因此本地备份目录需要放在独立磁盘，远程备份应使用与在线对象 Bucket 不同的 Bucket 或 Prefix；仅保存对象键或同一存储桶的快照不能应对 Bucket 丢失。备份目录和文件在 Unix 上分别限制为 `0700` 与 `0600`。

## 开发与测试

```bash
# 代码检查与测试
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 前端构建
cd web && pnpm build
```

测试使用真实 SQLite 与临时对象目录，覆盖上传、去重、配额、Range、回收站、分享、私密空间、媒体元数据、图床、设备同步与 HTTP 接口等主要链路。设置 `RDRIVE_TEST_S3_*` 环境变量后，`crates/rdrive-infra/tests/s3_storage.rs` 还会连接真实 S3 兼容服务，验证上传、Range、合并、派生对象与幂等删除。

## 项目结构

```text
.
├── src/
│   ├── lib.rs                 # 配置、适配器装配与 Router
│   ├── main.rs                # HTTP 服务入口
│   └── bin/
│       ├── rdrive-worker.rs   # 周期维护
│       └── rdrive-migrate.rs  # 旧库只读预检
├── crates/
│   ├── rdrive-domain/         # 领域实体与规则
│   ├── rdrive-application/    # 用例、端口 trait 与编排
│   ├── rdrive-infra/          # SQLite、密码哈希、本地 / S3 存储适配器
│   ├── rdrive-http/           # Axum 路由、认证、Range 与流式响应
│   ├── rdrive-jobs/           # 后台维护任务
│   └── rdrive-migration/      # 旧系统预检与迁移扩展点
├── migrations/                # SQLite schema 初始化脚本
├── tests/                     # 集成测试
├── web/                       # React 前端
├── integrations/picgo/        # PicGo 上传器插件
├── docs/
│   ├── assets/logo.png        # 项目 Logo
│   └── openapi.yaml           # OpenAPI 3.1 接口定义
├── LICENSE
├── Dockerfile
└── docker-compose.yml
```

## API 文档

完整的 HTTP 接口定义见 [docs/openapi.yaml](docs/openapi.yaml)，接口基路径为 `/api/v1`。健康检查接口为 `GET /api/v1/health`。浏览器会话使用 HttpOnly Cookie，原生客户端或第三方工具可使用 `Authorization: Bearer`。

## 部署建议

- 使用 HTTPS 反向代理时设置 `RDRIVE_COOKIE_SECURE=true`，并配置 `RDRIVE_PUBLIC_BASE_URL`，避免图床短链依赖请求的 Host 头。
- 反向代理的请求体上限应覆盖当前分片、图床与头像上限，并为 multipart 表单预留空间。请正确转发 `Range` 请求头与 `206` 响应。
- 图床短链 `/i/` 需要直接转发到 rdrive，并保留 `Content-Type`、`ETag` 与缓存头。
- 公网部署建议在反向代理层对登录、分享解锁与图床上传增加速率限制。
- 不要直接暴露 SQLite 数据库文件、对象目录或 `.env` 文件；请定期备份整个数据目录。

## 参与贡献

欢迎提交 Issue 与 Pull Request。提交前请确保以下检查通过：

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd web && pnpm build
```

## 许可证

本项目采用 [AGPL-3.0](LICENSE) 许可证开源。

