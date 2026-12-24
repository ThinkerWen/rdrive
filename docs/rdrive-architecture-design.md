# rdrive（Rust 重写）架构与产品设计文档

> 状态：评审稿 v0.2  
> 输入基线：`z-drive v0.8.0 (0261cf9)`、空工程 `rdrive`  
> 外部参考：Cloudreve 后端 `4ed77c1`、Cloudreve frontend `092c1f5`  
> 范围：后端重写、数据模型重构、前端信息架构与视觉重构、设备同步预留、旧数据迁移

## 1. 执行摘要

z-drive 的功能边界是清晰的，但实现上把“文件系统、传输、分享、统计、展示”混在了三套平行功能里。最大的风险不是 Python 性能，而是**数据库与文件系统没有一致性边界、上传全量进内存、物理路径绑定逻辑目录、分享与鉴权各自复制且缺少并发约束**。直接翻译成 Rust 只会把这些设计问题原样保留下来。

建议把 rdrive 做成一个**模块化单体**：Rust 后端负责领域与基础设施，React + TypeScript 前端负责交互。核心决策如下：

1. **统一资源内核**：只有一个用户命名空间；Drive、Gallery、Snippets 是同一节点树上的文件视图、媒体视图和文档视图，共用版本、物理对象、配额、回收站、分享和审计能力。
2. **逻辑节点与物理对象分离**：`nodes` 只表达目录树和命名，`blobs` 是不可变物理内容，`node_versions` 关联二者。移动、重命名不再碰磁盘；复制变成写元数据和增加对象引用；秒传变成真正的零字节复制。
3. **数据库是可见性来源，对象存储是可回收内容**：上传先落暂存区，验证后再提升为正式对象；删除先进入回收站，再由异步任务和 GC 清理。跨存储操作不使用“分布式事务”，而使用 staging、事务 outbox、补偿和周期对账。
4. **所有重 I/O 离开请求线程并流式处理**：上传、下载、打包、缩略图、元数据提取、统计聚合全部流式化或任务化，禁止在内存里合并整个文件。
5. **一套通用访问链接模型**：网盘文件/目录、图库图片、代码片共用 `access_links`，统一密码、过期、次数限制、撤销、访问授权和审计。
6. **Rust 采用 Axum + Tokio + SQLx**，通过端口与适配器隔离数据库、对象存储、队列和时钟；重任务由 SQL 持久化任务队列驱动。
7. **前端借鉴 Cloudreve 的工作台结构，而不是复制其 MUI 实现**：统一壳层、目录树、命令区、列表/网格/画廊视图、右侧详情栏、全局任务中心和公共分享页。
8. **同步是一等协议能力，不是第四套文件系统**：从首版起为所有变更保留单调递增的变更序列和墓碑，设备通过配对、同步配置、快照/增量游标、离线命令批次和复用上传链路接入；手机相册、桌面目录和 CLI 共用同一协议。

目标不是做一个“Rust 版 FastAPI 代码”，而是一个数据不丢、上传不爆内存、分享可撤销、移动目录 O(1)、后续可扩展多用户与对象存储的个人云平台。

---

## 2. 目标、边界与原则

### 2.1 目标

- **数据正确性优先**：任何时刻都不能出现数据库指向不存在的文件、分享泄露已删除内容、配额被并发击穿。
- **大文件友好**：上传/下载内存占用与文件大小解耦；分片上传可重试、可恢复、可并发。
- **单一事实来源**：文件内容只在对象存储；元数据只在数据库；代码片不再同时存数据库文本和磁盘文件；图片不再由独立图库服务管理物理文件。
- **统一权限模型**：用户、分享、签到 URL、直链都走同一授权语义。
- **日常操作达到现代网盘体验**：拖拽上传、目录树、多选、批量操作、详情栏、任务中心、公共预览页、暗色模式、移动端可用。
- **可运维**：迁移、备份、恢复、对账、指标、请求追踪、优雅停机是首版能力，不是补丁。
- **可演进**：首版不引入微服务，但模块依赖单向、接口稳定，未来可拆出 Worker 或独立搜索服务。
- **为多端同步预留**：所有核心写操作天然产生可消费的变更事件，设备身份与权限可独立撤销，移动端无需依赖浏览器会话或专用文件接口。

### 2.2 首版范围

- 单实例部署，默认 SQLite；同一套代码支持 PostgreSQL。
- 个人模式（单管理员/单 owner），但数据模型从第一天保留 `owner_id`、会话、配额和按 owner 隔离的命名空间，避免以后做多用户时重写表结构。
- 本机存储与 S3 兼容存储两个后端；后端接口允许未来接入 OSS/COS/OneDrive 等。
- 云盘文件/目录、图库媒体视图、代码片段、分享管理、回收站、统计、异步任务。
- 公共分享页、范围请求下载、断点续传、缩略图、批量打包下载。

### 2.3 首版非目标

- 微服务、消息中间件、Redis 强依赖。
- 完整多租户 SaaS、计费、复杂组织架构。
- 视频转码/HLS、Office 在线编辑、WebDAV、WOPI。这些可以复用存储内核，但不应阻塞首版。
- 一次接入十种云厂商。先验证 Local + S3 契约，再扩展适配器。
- 手机 App 和双向相册同步不在首版交付范围；首版只交付协议地基（变更序列、幂等、设备权限边界、媒体资产/相册模型），避免后续返工。

### 2.4 设计原则

1. **可见性先于物理动作**：创建时“对象先落地、后发布元数据”；删除时“先停止可见、后清理物理对象”。
2. **元数据变更不级联物理路径**：对象 key 不可变，目录树只是数据库关系。
3. **强一致只给必须强一致的计数**：配额、分享次数、删除状态用事务；浏览量等分析数据允许异步和近似。
4. **领域层不依赖框架**：Axum、SQLx、OpenDAL 只能出现在外围适配器。
5. **默认可恢复**：崩溃后遗留无引用对象可以 GC；绝不能遗留“有引用但对象已删”。

---

## 3. 现状审查

### 3.1 代码与功能基线

扫描到的 z-drive 后端约 4.6k 行 Python、35 个模块，前端约 9.4k 行 TypeScript/TSX。前端四个文件承担了主要页面逻辑：`App.tsx` 1584 行、`cloud-page.tsx` 1816 行、`snippet-page.tsx` 1222 行、`public-pages.tsx` 514 行。仓库中未发现自动化测试目录。

值得保留的部分：

- 功能覆盖完整：上传、目录、批量操作、分享、过期/次数限制、图库统计、代码高亮、公共访问页都已存在。
- 零外部依赖的部署体验很好：SQLite + 本地目录，一个进程即可运行。
- 公共 URL 形态简单，适合通过兼容层平滑迁移。
- 前端已有 shadcn/Radix、CodeMirror、暗色模式和基础响应式布局，不需要推翻技术选型。

### 3.2 问题清单

#### P0：数据一致性与安全性

| 问题 | 代码证据 | 后果 |
| --- | --- | --- |
| 数据库与文件系统双写，无事务/补偿 | `app/services/cloud.py` 的 `save_file_bytes` 先写磁盘、后提交数据库；`delete_item` 直接删除物理文件再把行标为软删除 | 提交失败留下孤儿文件；删文件后数据库回滚会导致记录指向已不存在的文件；软删除语义与物理删除冲突 |
| 上传与合并整文件进内存 | `cloud.py:195`、`gallery.py:167` 使用 `await file.read()`；`cloud_chunk_upload.py:83` 把全部分片拼成 `bytes` | 大文件上传、图片处理、分片合并可能导致进程 OOM；并发越高越严重 |
| 分享密码使用无盐 SHA-256 | `cloud_share.py:19`、`snippet.py:138` | 彩虹表和离线爆破成本低；两套实现还各自复制 |
| 密码进入 URL 查询参数并下发给客户端 | `app/api/routes/cloud.py:279-284` 拼接 `?password=...` | 泄露到访问日志、浏览器历史、Referer、代理和监控系统 |
| 默认凭据与弱会话设计 | `.env.example`、`docker-compose.yml` 提供固定默认值；JWT 只有 `sub/exp`，Cookie 未设 `Secure`，无撤销与 CSRF 防护 | 默认部署可直接接管；令牌泄露无法主动失效 |
| 未处理异常把 `str(exc)` 返回客户端 | `app/core/http.py` 的全局异常处理 | 生产环境泄露路径、SQL、内部实现细节 |

#### P1：领域模型、并发与性能

| 问题 | 代码证据 | 后果 |
| --- | --- | --- |
| 物理对象路径绑定逻辑目录 | `storage_path` 随重命名/移动被重写，目录移动会更新所有后代路径，并同步 `rename`/`copytree` 磁盘目录 | 移动一个目录需要 O(后代数) 更新；文件系统操作和数据库更新无法原子提交；目录规模越大越脆弱 |
| 复制与秒传不是真复制/秒传 | `copy_item` 使用 `shutil.copy2`/`copytree`；`fast_save_existing_file` 也物理复制 | 占用双倍磁盘、耗时 O(文件大小)，hash 秒传名不副实 |
| 缺少数据库约束与并发控制 | 无“同父目录活跃名称唯一”约束；无版本号/行锁；创建目录和上传采用查重后插入 | 并发请求可产生同名节点、上传任务重复计数、分享码碰撞 |
| 配额只存在于配置和报表 | `cloud_total_space_mb` 在 summary 中计算，上传前没有原子预留 | 并发上传可突破配额；已用空间不包含上传中任务和回收站 |
| 异步路由里执行同步阻塞操作 | Pillow、`shutil`、`zipfile`、SQLAlchemy 同步查询直接出现在 `async` 路由/服务 | 阻塞 Tokio/事件循环的同类问题：一个打包或图片任务拖慢所有请求 |
| 后台调度不可靠 | `app/core/corn.py` 使用进程内 `schedule`，每分钟全量扫描；启动时同步执行 | 多实例重复执行；宕机丢失调度；启动被重任务阻塞；无重试、租约、死信 |
| 列表无分页/游标 | 云盘 `list_items` 返回全部节点；代码片列表加载全部并附带完整内容和已渲染 HTML | 大目录/大代码库响应巨大；前端与数据库都被拖慢 |
| 分析统计与业务写入耦合 | `record_access` 每次访问同步写日志、读改计数、提交；`date.today()` 使用主机时区而非应用时区 | 热点文件访问放大数据库写入；计数存在丢失更新；跨时区统计错位；日志无限增长 |

#### P1：重复模型与契约问题

- `DriveShare` 与 `SnippetShare` 各有一套密码、过期、计数、清理逻辑，能力却逐渐分叉；图库又有一套 `access_mode/sign`。三者对“可访问、可下载、已过期、已耗尽”的定义不一致。
- `Image`、`DriveItem`、`Snippet` 各自管理文件落盘和存在性检查；图库删除只软删数据库、不清理原图和预览，云盘删除却立即删物理文件。
- 代码片同时保存 `code_content` 和 `content_path`。更新时先写新文件、提交数据库、再删旧文件；删除时先删文件再提交数据库。任一步崩溃都可能丢内容或留下孤儿。
- 接口以中间件事后“包一层 JSON”为统一格式，流式响应/文件响应容易绕过或出错；错误码永远是 `-1`，缺少稳定的领域错误码。
- 时间被格式化为本地时区字符串返回，丢失时区信息，也不利于跨客户端排序。
- `get_external_base_url` 无条件信任 `X-Forwarded-Proto/Host`，在代理配置不当时可被 Host 头污染生成恶意链接。
- 数据库用 `create_all` 加 SQLite 手写 `ALTER TABLE`，没有可审计的迁移版本；SQLite 外键默认关闭，且未配置 WAL/busy timeout。

#### P2：前端结构与体验

| 问题 | 代码证据 | 后果 |
| --- | --- | --- |
| 路由、鉴权、列表、上传、弹窗状态集中在单组件 | `web/src/App.tsx:158-193` 连续定义 30 余个 `useState` | 任一状态变化都可能触发大范围重渲染；功能无法独立测试和复用 |
| 一个页面一个巨型组件 | `cloud-page.tsx` 1816 行、`snippet-page.tsx` 1222 行 | 业务规则、请求、展示和弹窗强耦合，修改风险高 |
| 通过错误文案正则判断 toast 类型 | `App.tsx:294` `notify()` 用中文/英文关键词匹配“失败/错误/500” | 后端文案一改，成功/失败提示就判错；无法基于错误码处理 |
| 三套功能像三个独立小应用 | 侧边栏把“上传文件/文件管理/分享管理/统计”拆成多个子页面 | 用户心智被页面切碎；搜索、选择、分享、任务无法跨模块复用 |
| 服务端状态、URL 状态、临时 UI 状态混在一起 | 列表刷新、筛选、分页多靠局部 state；除路径外很少进入 URL | 刷新/分享链接丢失视图状态；缓存与竞态难处理 |
| 代码片列表返回 `highlighted_html` 与全文 | `snippet.py` 在列表序列化时逐条高亮并返回完整内容 | 带宽和 CPU 浪费；HTML 拼接增加 XSS/转义面；前端已有 CodeMirror/Shiki 可做展示 |

---

## 4. Cloudreve 参考结论

### 4.1 后端值得借鉴的设计

Cloudreve v4 的核心优势是“把文件系统当成独立领域”，而不是在路由里操作磁盘：

- `ent/schema/file.go` 的 `File` 表达逻辑目录树（父子边、名称、所有者、大小、主实体、能力属性），实体 `ent/schema/entity.go` 独立保存物理对象、大小、`reference_count` 和存储策略。
- `File` 有 `(file_children, name)` 唯一索引和按父目录/类型/时间/大小的组合索引，说明目录命名约束和浏览排序是领域不变量，不应交给应用层“先查再插”。
- `pkg/filemanager/fs` 用 URI 抽象定位资源，`manager` 协调文件操作，`driver` 屏蔽具体存储；上传不是“上传完再写一行记录”，而是 session、分片确认、完成、失败回收的完整生命周期。
- `service/explorer/upload.go` 对并发分片做了显式处理：确认 chunk index、校验期望长度、`MarkChunkUploaded` 原子记账，只有所有分片到齐才完成上传。这个细节正好可以避免 z-drive 分片乱序/重复计数的问题。
- `pkg/queue` 是持久化、可恢复、有状态迁移和重试的任务系统；缩略图、元数据、回收、打包等都是任务，不占用请求生命周期。
- `application/dependency` 统一装配数据库、KV、存储策略、任务队列、缩略图流水线、事件总线等依赖，而不是在模块导入时创建全局服务对象。

借鉴原则：**逻辑与物理分离、能力由策略/驱动提供、重任务异步化、依赖显式装配**。不照搬其 Go 结构、ent、Redis 强依赖和完整管理后台复杂度。

### 4.2 前端值得借鉴的设计

Cloudreve frontend 呈现的是一套成熟的“文件工作台”信息架构：

- 固定壳层：顶部栏提供全局新建、搜索、上传任务中心、主题切换、设置、用户入口；左侧持久抽屉放目录树、页面导航和容量摘要。
- 主区域是一个统一 Explorer，而不是“上传页/文件页”两个割裂页面。支持列表、网格、画廊三种视图，视图切换和排序是 Explorer 的能力。
- 顶部有面包屑和上下文操作区；选择文件后出现批量操作；右侧可展开约 300px 的详情栏；右键菜单、拖拽、框选、分页/懒加载都属于同一交互模型。
- 任务中心是可恢复的任务列表，显示进度、速度、失败重试，而不是上传完弹一个 toast 就结束。
- 视觉语言克制：浅色用中性灰画布 + 白色表面，暗色用深灰表面；主色只做强调；圆角规则统一（外层/卡片约 12px，菜单项约 8px），更多依赖细边框和层级而不是重阴影；按钮不使用夸张渐变。
- 图标采用圆润、厚实的视觉风格：导航与文件类型图标在选中/激活时使用实心填充，非选中状态使用描边或双色；文件类型通过有限语义色区分，不把整页做成高饱和彩色面板。
- 响应式上，移动端把侧栏变为弹层，任务中心变全屏抽屉，主操作仍可触达。

本项目继续使用 React、Tailwind 和 Radix/shadcn 即可实现同样结构，不需要迁移到 MUI，也不应复制 Cloudreve 的组件代码和视觉资产。

### 4.3 许可边界

`z-drive` 当前为 AGPL-3.0，Cloudreve 为 GPL-3.0。参考交互、架构思想和公开协议没有问题；若直接复制 Cloudreve 代码、样式或资源，需要单独做许可证兼容性与署名评估。建议 rdrive 采用 clean-room 实现：只吸收原则和交互模式，代码、组件和品牌资产全部重写；同时在项目启动阶段确认 rdrive 的发布许可证。以下内容均为设计建议，不构成法律意见。

---

## 5. 目标架构

### 5.1 架构风格：模块化单体 + 端口适配器

首版只部署一个服务进程，可选启用同进程 Worker。模块之间通过应用用例和端口通信，不共享可变全局状态。

```mermaid
flowchart TB
    Web[React SPA] --> HTTP[Axum HTTP / OpenAPI]
    Clients[Mobile / Desktop Sync] --> HTTP
    HTTP --> APP[Application Use Cases]

    APP --> ID[Identity & Devices]
    APP --> KERNEL[Storage Kernel]
    APP --> TRANSFER[Transfer]
    APP --> SYNC[Sync Protocol]
    APP --> LINKS[Access Links]
    APP --> MEDIA[Media & Collections]
    APP --> DOCS[Documents / Snippets]
    APP --> OPS[Jobs / Audit / Analytics]

    KERNEL --> PORTS[Ports]
    TRANSFER --> PORTS
    SYNC --> PORTS
    LINKS --> PORTS
    MEDIA --> PORTS
    DOCS --> PORTS
    OPS --> PORTS

    PORTS --> DB[(SQLx Repository)]
    PORTS --> BLOB[(BlobStore: Local / S3)]
    PORTS --> CACHE[(Cache / Signer)]
    PORTS --> CLOCK[Clock / ID Generator]

    KERNEL --> OUTBOX[(Transactional Outbox)]
    MEDIA --> OUTBOX
    OUTBOX --> WORKER[Background Worker]
    WORKER --> BLOB
    WORKER --> DB
    WORKER --> PUSH[Push Adapter]
```

### 5.2 上下文划分

| 上下文 | 负责 | 不负责 |
| --- | --- | --- |
| Identity & Devices | 用户、浏览器会话、API Token、设备配对、设备凭据与 scope、撤销、登录限流、账户配额 | 文件内容、分享展示 |
| Storage Kernel | 命名空间、目录树、节点、版本、Blob、回收站、配额、GC、变更序列与 change log | HTTP、图片缩略图、设备同步状态机 |
| Transfer | 上传 session、分片、下载、范围请求、打包任务、存储后端选择 | 目录语义、分享密码 |
| Sync | 同步配置、bootstrap/增量游标、离线命令批次、冲突策略编排、设备唤醒通知 | 另一套文件存储/上传协议、OS 相册 API |
| Access Links | 通用分享/直链、密码、过期、次数、授权 grant、能力判定 | 具体页面渲染、缩略图生成 |
| Media & Collections | 媒体资产分组、EXIF/尺寸、缩略图/预览派生、相册集合、图库查询 | 另一套文件存储、另一套分享、设备游标 |
| Documents / Snippets | 文档元数据、语言、标签、保存冲突；正文复用节点版本和 Blob | 服务端拼高亮 HTML、重复存全文 |
| Vault Space | 独立密码、短期 grant、私密目录/回收站/上传与默认空间的硬隔离 | 公开分享、媒体投影、设备同步、磁盘静态加密 |
| Operations | 任务队列、outbox、审计、访问事件、日聚合、清理与对账 | 业务主流程同步等待 |

所有内容都属于同一个 owner，但在存储内核中分成两个隔离空间：`default` 工作台空间与 `private` 私密空间。工作台视图只投影 `default`，私密空间通过独立密码和 `space=private` 命名空间隔离：

- 文件视图展示完整目录树。
- 媒体分类是默认空间中媒体文件的查询投影：`image/*` 为相册（`photo`），`video/*` 为视频（`video`），`audio/*` 为音乐（`music`）；没有独立媒体文件系统。
- 相册集合是持久集合，成员指向默认空间中的媒体资产；视频和音乐不共享相册集合，但仍使用相同节点、版本、Blob、回收站与配额内核。
- 私密空间是 `space=private` 的独立目录树、回收站和上传会话，不出现在文件、相册、视频、音乐、文档、分享、默认回收站、集合或设备同步的投影中。
- 代码片是“带文档元数据、可由编辑器打开”的文本文件查询投影；正文仍是版本 Blob。

跨视图不复制节点或物理内容；默认空间文件可以分享、移动、回收和参与版本控制。工作台中的“相册/视频/音乐/文档”只是同一内核的查询投影和快捷入口，不是独立命名空间；私密空间则是单独的访问边界，而不是简单的前端隐藏。

#### 工作台子功能契约

“三种功能”不再对应三套独立页面和接口，而是注册到同一个 Workbench 的三个 feature/module。工作台统一提供导航壳层、资源树、选择与多选、命令分发、上传任务、分享、搜索、通知、详情栏和预览容器；子功能只声明自己的差异。

| 能力 | 公共工作台 | 文件视图 | 图库视图 | 代码片视图 |
| --- | --- | --- | --- | --- |
| 数据来源 | 单一节点/版本/Blob 内核 | 全部节点 | 媒体资产/元数据投影 | 文档元数据投影 |
| 默认视图 | 统一 Explorer 容器 | 列表/网格 | 画廊/时间分组 | 列表/编辑器 |
| 专属命令 | 新建、上传、分享、删除、移动 | 目录、归档、版本 | 媒体筛选、原图、EXIF | 新建/编辑、标签、保存版本 |
| 详情栏 | 可折叠容器 | 文件属性、版本、分享 | 尺寸、EXIF、来源 | 语言、标签、行数、版本 |
| 上传策略 | 任务队列/分片/配额 | 任意文件 | 媒体类型与缩略图 | 文本导入或编辑器创建 |

实现上是**编译期注册表**，不是运行时插件系统：后端在 `rdrive-application` 中按 feature 暴露命令/查询，前端在 `features/registry.ts` 注册路由、视图、命令和面板。工作台组件只依赖统一契约，不写 `if (section === "gallery")` 式分支。这样新增“文档/收藏”只需要新增一个 feature 和少数扩展点。

媒体视图由同一个 `GalleryView` 契约按 `kind` 参数化（`photo | video | music`），只在数据结构允许的能力上分叉：相册支持集合，视频提供弹窗播放，音乐提供列表和底部播放器。私密空间不注册为普通媒体 feature，而是独立的 `Vault` 上下文，避免任何“过滤条件漏写”导致私密文件进入投影。

### 5.3 Cargo 布局与 Rust workspace

按 Cargo Book 的 [Package Layout](https://doc.rust-lang.org/cargo/guide/project-layout.html) 组织：根目录是主 package，使用默认的 `src/main.rs`、`src/lib.rs`、`src/bin/`、`tests/`、`benches/`、`examples/`；领域边界用 workspace 内部 crate 强制。

```text
rdrive/
├── Cargo.toml                  # [package] rdrive + [workspace] members
├── Cargo.lock
├── src/
│   ├── lib.rs                  # 组合根：装配依赖，导出 run/build_app/build_worker
│   ├── main.rs                 # 默认二进制：解析启动配置，调用 lib
│   └── bin/
│       ├── rdrive-worker.rs    # 独立 Worker 模式
│       └── rdrive-migrate.rs   # 迁移 CLI
├── crates/
│   ├── rdrive-domain/          # 实体、值对象、领域事件、策略；无 I/O 框架依赖
│   ├── rdrive-application/     # 用例、命令/查询、feature 模块、端口 trait
│   ├── rdrive-infra/           # SQLx、BlobStore、密码、签名、配置、时钟、ID
│   ├── rdrive-http/            # Axum 路由、提取器、Problem Details、OpenAPI
│   ├── rdrive-jobs/            # 任务处理器：缩略图、GC、聚合、清理
│   └── rdrive-migration/       # 旧数据导出、校验、导入与断点续跑
├── migrations/                 # SQLx 版本化迁移
├── tests/                      # 跨 crate 集成、HTTP 与存储契约测试
├── benches/                    # 上传流、目录查询等基准
├── examples/                   # 可运行示例，如 standalone worker
├── web/                        # React + TypeScript
└── docs/
```

每个内部 crate 也遵循标准 package 结构：`Cargo.toml` + `src/lib.rs`，确实需要集成测试时才增加该 crate 自己的 `tests/`。二进制、示例、基准和集成测试文件名用 `kebab-case`，Rust 模块用 `snake_case`；多文件二进制/测试按 Cargo 约定使用“目录 + `main.rs`”。

关键约定：

- `src/main.rs` 和 `src/bin/*` 只做参数/模式选择与启动，不放业务逻辑；组合与依赖装配集中在 `src/lib.rs`，集成测试可以直接构建应用而不拉起子进程。
- `rdrive-domain` 不依赖 `sqlx/axum/opendal`；`rdrive-application` 只定义端口和用例。
- `rdrive-infra`、`rdrive-http`、`rdrive-jobs`、`rdrive-migration` 通过实现端口接入应用层；根 package 负责把具体适配器注入应用。
- 数据库迁移放 `migrations/`（SQLx 约定），Web 前端是独立工具链目录，不伪装成 Rust crate。

依赖方向固定为：

```text
rdrive（入口与组合根）
  -> rdrive-http / rdrive-jobs / rdrive-migration / rdrive-infra
  -> rdrive-application
  -> rdrive-domain
```

其中 `rdrive-application` 和 `rdrive-domain` 不能反向依赖任何适配器。

建议的组件选型：

| 关注点 | 选型 | 说明 |
| --- | --- | --- |
| HTTP | `axum` + `tower-http` | 提取器、路由和中间件组合成熟，异步生态完整 |
| 数据库 | `sqlx` | 显式 SQL、异步、事务和版本化迁移，可同时覆盖 SQLite/PostgreSQL |
| 对象存储 | `minio-rs`（封装为 `BlobStore`） | Local/S3 起步，能力与预签名由适配器自检，不泄漏到领域层；当前 S3 采用服务端代理上传/读取 |
| 并发与流 | `tokio`、`bytes`、`futures` | 固定缓冲区流式 I/O、取消、有界并发 |
| 安全 | `argon2`、`secrecy`、`hmac`、`subtle`、`rand` | 密码、密钥保管、签名和常量时间比较 |
| 媒体 | `image`、`nom-exif`，可选 `ffmpeg`/`ffprobe` 子进程 | `nom-exif` 纯 Rust 解析图片 EXIF、HEIC/AVIF/RAW 与 MOV/MP4/WebM/MKV 轨道标签；ffprobe 补充编码/码率/帧率/色彩等技术参数，所有任务设资源与超时上限 |
| API 契约 | `utoipa` + 前端生成器 | OpenAPI 与服务端类型同源 |
| 可观测性 | `tracing`、`tracing-subscriber` | 请求/任务 span、结构化日志、请求 ID 关联 |

### 5.4 关键设计模式

| 问题 | 模式 | 落点 |
| --- | --- | --- |
| 路由直接访问数据库/磁盘，难测试 | 六边形架构、依赖注入、Adapter | 用例只依赖 Repository/BlobStore/Queue 等端口，组合根装配 |
| 事务边界散落 | Repository + Unit of Work | 每个命令显式开启事务；仓储不自行 commit |
| 存储后端和预览能力需要扩展 | Strategy + Registry/Factory | `BlobStore`、`StorageSelector`、`PreviewGenerator`、`PasswordHasher` 按能力注册 |
| 上传/分享/节点生命周期复杂 | State Machine | 状态与合法迁移集中在领域层，数据库用约束/版本号兜底 |
| DB 与对象存储无法共事务 | Saga/Compensation + Transactional Outbox | 对象先 staged；提交后发布事件；失败由补偿任务清理 |
| 访问统计拖慢主链路 | CQRS-lite + 领域事件 | 写模型只记事实/outbox，聚合读模型异步生成 |
| 授权散落各路由 | Policy / Authorizer | `AccessPolicy` 根据主体、节点、链接能力统一判定 |
| 横切逻辑重复 | Decorator / Tower Layer | 请求 ID、鉴权、CSRF、限流、追踪作为中间件组合 |
| 重试导致重复创建 | Idempotency Key + 唯一约束 | 上传完成、创建分享、批量任务显式幂等 |

模式只用于解决确定的问题，不引入通用框架、服务定位器或全局可变单例。

---

## 6. 领域与数据模型

### 6.1 核心不变量

1. 活跃目录下同一父节点、同一规范化名称只能有一个活跃节点。
2. 任何活跃文件节点必须指向一个 `ready` 版本；版本必须指向 `ready` Blob。
3. 节点移动不能形成环，目录深度有上限（如 64）。
4. 逻辑配额按节点大小统计，包含回收站，不因物理去重而减少；物理占用单独统计。
5. 分享访问次数、一次性消费、配额预留必须在数据库事务中原子更新。
6. 可见节点永远不引用已删除对象；无引用对象可以短期存在并由 GC 删除。
7. 密码、会话令牌、签名密钥不得出现在 URL、访问日志或错误响应中。
8. 每个会改变同步可见状态的写操作，必须在同一事务获得 owner 级 `sync_seq` 并写 `sync_changes`。
9. 删除必须以墓碑保存在保留窗口内；游标过期只能触发安全重建，不能把未知状态解释成删除。
10. 相册 membership 的移除不等于删除文件；删除文件与移出相册是两个独立命令。

### 6.2 逻辑节点、版本与物理对象

```mermaid
erDiagram
    USERS ||--o{ NODES : owns
    NODES ||--o{ NODES : parent_of
    NODES ||--o{ NODE_VERSIONS : has
    NODE_VERSIONS }o--|| BLOBS : references
    STORAGE_BACKENDS ||--o{ BLOBS : stores
    NODES ||--o{ ACCESS_LINKS : exposed_by
    MEDIA_ASSETS ||--o{ MEDIA_ASSET_FILES : groups
    NODES ||--o{ MEDIA_ASSET_FILES : provides
    COLLECTIONS ||--o{ COLLECTION_ITEMS : contains
    MEDIA_ASSETS ||--o{ COLLECTION_ITEMS : included_in
    USERS ||--o{ DEVICES : pairs
    DEVICES ||--o{ SYNC_PROFILES : configures
    USERS ||--o{ SYNC_CHANGES : emits
    UPLOAD_SESSIONS ||--o{ UPLOAD_PARTS : receives
```

#### `nodes`

- `id`：对外 UUIDv7；数据库内部可用同值主键，避免暴露自增 ID。
- `owner_id`、`parent_id`、`name`、`name_key`（NFC + 大小写折叠后的唯一键）。
- `space`：`default | private`，默认空间与私密空间各自拥有独立目录树和同名索引；v0.2 由迁移 `0002_vault_and_music.sql` 增加，历史节点自动归入 `default`。
- `kind`：`folder | file`。文档不是独立存储类型，而是带文档元数据的文本文件。
- `current_version_id`、`size_bytes`、`mime_type`。
- `version`：乐观锁版本号；`change_seq`：最近一次变更的 owner 级序列；`created_at/updated_at`。
- `trashed_at`：仅用于标记回收站入口；状态见下文“回收站”。

关键约束：

- 唯一部分索引 `(owner_id, space, COALESCE(parent_id, ''), name_key) WHERE in_trash = 0`，保证两个空间互不冲突且同级重名约束不被私密文件绕过。
- 外键 `parent_id -> nodes.id`、`current_version_id -> node_versions.id`。
- 查询索引覆盖 `(owner_id, space, parent_id, in_trash, kind)`、`(owner_id, space, in_trash, trash_root_id)` 及变更序列。

**不保存完整路径**。面包屑通过递归 CTE 或按需缓存得到。重命名、移动只改一行 `parent_id/name`，不触碰后代和物理对象。

#### `node_versions`

- `id`、`node_id`、`version_no`、`blob_id`、`size_bytes`、`created_by`、`created_at`。
- 唯一约束 `(node_id, version_no)`；`nodes.current_version_id` 指向当前版本。
- 文档每次保存生成新版本；同一 Blob 可以被多个版本/节点引用。

#### `blobs`

- `id`、`storage_id`、`object_key`、`size_bytes`、`checksum_sha256`。
- `encryption_key_id`、`encryption_metadata`（可选）。
- `state`：`staging | ready | delete_pending | deleted`。
- `ref_count`、`created_at`、`ready_at`、`last_verified_at`。

`object_key` 是随机生成、不可变的存储键，例如 `blobs/{uuid}`，不包含用户名、目录名或原文件名；`BlobLocator(storage_id, key)` 把对象位置与具体后端解耦，S3 前缀只在适配器内拼接，不进入业务键。当前 v0.2 的物理去重键是 `(owner_id, space, storage_id, checksum_sha256, size_bytes)`：只在同一所有者的同一空间、同一存储后端内复用 `state='active'` 且仍有引用的 Blob，默认不跨 owner、不跨 `default/private`，也不会把一个后端的对象键误用到另一个后端。旧数据迁移后 `storage_id='local'`，切到 S3 后仍由本地适配器回放。未来引入客户端加密时再扩展 `encryption_key_id`。

`ref_count` 与 `node_versions` 的引用一一对应：新增节点版本或文档版本引用 Blob 时加一；覆盖文件时保留旧版本历史，因此旧版本 Blob 的引用不会因新版本写入而减少；节点彻底清除时按该节点全部版本逐条递减，归零后才能进入 GC。覆盖同一内容时新旧版本可指向同一 Blob，引用计数仍然准确累加/递减。

#### 存储设置与运行时切换

- `app_settings(key='storage')` 以 JSON 保存后端选择与 S3 非敏感配置/凭据；后台“设置”页通过 `GET/PUT /admin/settings/storage` 读写，仅允许浏览器所有者会话访问。接口只返回 `secret_key_configured`，不回传 Secret Key。
- 环境变量是数据库尚无配置时的启动默认值，后台保存后以数据库为准；`rdrive` 与 `rdrive-worker` 共用同一数据库，并在写入默认后端、媒体处理与清理前刷新配置。
- `StorageRouter` 维护本地与 S3 适配器，`default_storage_id` 决定新对象写入位置；读取与删除始终按对象自身的 `BlobLocator.storage_id` 路由，因此切换不会使旧对象失联。
- S3 已有对象时禁止直接更换 Endpoint、Bucket 或 Prefix，允许修改 Region 和轮换凭据；对象自动迁移、预签名直传与 WebDAV 明确不在 v0.2 范围内。

#### 回收站

- 每个 owner 有一个特殊回收站根节点。删除时只把被删子树的根移动到回收站根下，设置其 `trashed_at`，并在 `trash_entries(root_node_id, original_parent_id, original_name, deleted_at, expires_at)` 记录原位置。
- 一个节点是否处于回收站，以它是否位于回收站根子树为准；`trashed_at` 只标记子树入口。按节点 ID 直接访问时也必须验证祖先链，不能只看目标行字段，否则可能通过 ID 读到已删除目录里的子文件。
- 后代节点完全不动；恢复时移回原父目录或用户指定目录，冲突则生成新名称。
- 回收站期间 Blob 引用不变，不触发物理操作；到期清空由 Worker 执行。

### 6.3 配额与分配

`accounts` 维护 `quota_bytes`、`used_bytes`、`reserved_bytes`。用条件更新实现原子预留：

```sql
UPDATE accounts
SET reserved_bytes = reserved_bytes + :size
WHERE id = :owner_id
  AND used_bytes + reserved_bytes + :size <= quota_bytes
RETURNING reserved_bytes;
```

- 创建上传 session 时预留；完成时在同一事务内把预留转为已用；取消、失败过期时释放。
- 逻辑配额始终按节点当前版本大小计算，**不因物理 Blob 去重而减少**；去重只节省物理对象占用。覆盖文件时按新旧版本大小差额调整 `used_bytes`（`reserved_bytes` 仍按新文件大小释放），因此先前的配额预留与最终结算保持一致。
- 复制节点时只增加新节点的逻辑配额，不复制物理 Blob；保存文档版本时按新旧大小差额调整；从回收站恢复不改变配额。
- 回收站仍计入 `used_bytes`，彻底清除时才扣减。
- 每日对账任务从节点汇总重算 `used_bytes`，修复历史漂移；正常写入不依赖全量扫描。

### 6.4 通用访问链接

用一张 `access_links` 取代 `DriveShare`、`SnippetShare` 和图库签名规则：

- `id`、`token`（URL 安全随机值，唯一）、`owner_id`、`target_node_id`。
- `capabilities`：`list`、`preview`、`download`、`save_to_my_drive`（后续）等能力位。
- `password_hash`（Argon2id，可空）、`expires_at`。
- `max_views`、`max_downloads`、`max_content_accesses`、当前计数。
- `status`：`active | revoked | expired | exhausted`，`version` 用于并发更新。
- `created_at`、`last_accessed_at`。

`target_node_id` 可以是文件、目录或文档。目录分享不复制子节点；访问时按当前目录树实时解析，因此撤销和删除立即生效。

- 图库“单图公开访问”就是 `target=image node`、具备 `preview/download` 能力的访问链接。
- 代码片分享就是 `target=带文档元数据的文本文件节点` 的访问链接，不再有第二套次数/过期逻辑。
- 旧 `short_code/share_code` 可迁移为 `token`，通过兼容路由映射。

`access_grants` 保存解锁后的短期授权（只存 token hash、link、过期时间、撤销时间）。密码提交成功后写入 `HttpOnly`、作用域限定到该链接的 Cookie；下载或跳转对象存储时由服务端换取短时签名 URL，密码永不进入 URL。

### 6.5 媒体与文档

- 媒体分类完全由 MIME 投影：`image/* -> photo`、`video/* -> video`、`audio/* -> music`。上传完成时只在 `default` 空间写入 `media_assets`，因此私密空间文件自然不会进入相册、视频或音乐列表。扩展名可保守补全浏览器缺失的 HEIC/HEIF、MOV 与常见音视频 MIME，但原始 Blob 不因分类而改写。
- 视频与音乐不需要独立存储表；它们复用节点、版本、Blob、Range 下载和配额。音乐播放器只读取同一内容接口，视频同理。
- `media_metadata(owner_id, asset_id, node_id, node_version_id, status, error, metadata_json, extracted_at)`：由 Worker 按当前 `node_version_id` 异步抽取并按版本缓存。`status` 为 `pending | ready | failed | unsupported`；读取时联表校验节点当前版本，覆盖后旧版本结果立即不可见并在成功处理后替换。列表只返回尺寸、时长、码率、设备、相机、创作者、拍摄时间、GPS、音乐标题/艺术家/专辑等精简摘要；`GET /api/v1/nodes/{id}/metadata` 返回完整结构化字段与未知容器标签 `extra`。元数据不占逻辑配额，也不改变原始 Blob。
- `derivatives(source_version_id, profile, object_key, status)`：缩略图/预览图是缓存派生，不属于用户文件、不计入配额、可重建。
- 后台媒体处理以资产 `processing_status`（`pending -> processing -> ready | failed | unsupported`）幂等领取；处理结果按 `(node_version_id, profile)` 写入派生表，读取时只接受节点当前版本。处理中或失败不会修改原文件；覆盖产生新版本后旧派生不再对外可见并进入回收。
- HEIC/HEIF 首版使用 `heif-convert`，macOS 可回退 `sips`，统一生成浏览器与 Flutter 都可直接读取的 JPEG `preview_web`/`thumb_md`。音视频与实况动态片段由 FFmpeg 转为 H.264/AAC MP4；本机工具通过端口实现隔离，不进入 HTTP 或 Store 层。
- Apple Live Photo 首版在同一默认空间、同一父目录内按大小写不敏感的基名配对 HEIC/JPG 与 MOV，结果写入 `media_assets.subtype=live_photo`、`motion_node_id` 和 `media_asset_files(role=motion)`；配对后的 MOV 在视频列表隐藏，但原节点、版本、下载和同步语义不变。Android Motion Photo 从 JPEG/HEIC 的 XMP `MicroVideoOffset` 或尾部内嵌 `ftyp` 提取 MP4，标记 `subtype=motion_photo`、`motion_source=embedded`。后续可在同一资产聚合层替换或补充 Apple content identifier 与厂商私有解析，不改变相册和客户端协议。
- 动态片段统一限制时长与派生输出大小，默认静音悬停播放；显式操作可带声音播放。动态派生属于缓存，移动、重命名和相册集合不触发重做，源版本或配对动态文件变化才重新生成。
- 元数据抽取与预览派生解耦于 HTTP/Store：`rdrive-infra` 的 `metadata` 模块只负责 `nom-exif` 标签规范化，`media` 模块用 `ffprobe` 补充技术参数并合并到领域 `MediaMetadata`。解析失败不会阻断上传或破坏预览，只会将元数据状态标记为 `failed`；无可用字段时为 `unsupported`。拍摄时间有绝对时区时换算为 UTC 参与相册排序，同时保留本地时间与原始偏移用于详情展示；无时区时保留本地时间并用 UTC 近似值排序，避免展示误判。
- 文本/代码文档的正文存为版本 Blob；`document_meta` 只存语言、标签绑定等轻量元数据。列表接口不返回正文，详情接口返回原始文本与 ETag。
- 高亮在前端完成。服务端不做逐条 Pygments 渲染，不返回 `highlighted_html`，减少 CPU、响应体积与 XSS 面。

### 6.6 传输与任务表

#### `upload_sessions`

- `id`、`owner_id`、`space`（`default | private`）、`target_parent_id`、`name_key/name`、`size_bytes`、`mime_type`。
- `chunk_size`、`part_count`、`checksum_sha256`（check 阶段缓存的整体 SHA-256；任一分片重传时清空）、`mode`（relay/direct）。
- `state`、`reserved_bytes`、`expires_at`、`idempotency_key`、`created_at/updated_at`。
- 状态：`created -> uploading -> verifying -> committing -> completed`，异常分支 `canceled | failed | expired`。

#### `upload_parts`

- `(session_id, part_no)` 唯一；`size_bytes`、`checksum`、`storage_etag`、`received_at`。
- 重传同一 part 仅替换内容并重算进度，不重复累加字节数。

#### `jobs` 与 `outbox_events`

- `jobs`：`id`、`kind`、`payload`、`state`、`attempts`、`run_after`、`lease_until`、`lease_owner`、`last_error`、`unique_key`、时间戳。
- `outbox_events`：与业务事务同提交的领域事件，Dispatcher 领取后转为任务或调用消费者；`event_id` 保证消费幂等。

### 6.7 媒体资产、相册与同步元数据

#### 媒体资产

手机相册里的一张“照片”不一定等于一个文件：Live Photo、RAW+JPEG、编辑后的 rendition 都可能包含多个文件。存储内核仍以一个节点对应一个不可变版本 Blob，媒体层增加资产聚合：

- `media_assets`：`id`、`owner_id`、`primary_file_id`、`asset_kind`（photo/video/music，后续可扩展 live_photo）、`capture_time`、`created_at`。仅默认空间节点产生媒体资产投影。
- `media_asset_files`：`asset_id`、`node_id`、`role`（primary/live_video/edit/raw），唯一约束 `(asset_id, node_id, role)`。
- 首版可以每个资产只包一个主文件；以后接入 Live Photo 只需增加关联文件，不需要重写相册、同步或分享模型。

#### 相册/集合

- `collections`：`id`、`owner_id`、`name`、`description`、`created_at/updated_at`。
- `collection_items`：`collection_id`、`asset_id`、`added_at`、`position`，唯一约束 `(collection_id, asset_id)`。
- 相册是持久集合而不是物理目录。同一资产可以属于多个相册；从相册移除只删除 membership，不删除文件或资产。彻底删除媒体必须走文件回收站语义。

#### 设备与同步配置

- `devices`：`id`、`owner_id`、`name`、`platform`（ios/android/desktop/cli）、`app_version`、`status`、`last_seen_at`、`created_at`。
- `device_credentials`：`id`、`device_id`、`token_hash`、`scopes`、`expires_at`、`revoked_at`、`last_used_at`、`rotated_from`。只存令牌哈希，刷新时轮换，撤销设备即全部失效。
- `sync_profiles`：`id`、`device_id`、`name`、`scope_type`（folder/album/media）、`scope_id`、`direction`（upload_only/download_only/bidirectional）、`filters`、`delete_policy`、`conflict_policy`、`enabled`、`last_seen_at`。
- 同步配置表达“设备上哪个相册/目录与云端哪个范围如何同步”。服务器不保存设备本地路径或 OS 相册 ID；它们由客户端本地数据库保存，只有需要诊断时才在客户端日志中脱敏显示。

#### 变更序列与墓碑

- 每个 owner 维护单调递增的 `sync_seq`（`sync_sequences` 表原子更新），业务事务修改节点、资产、相册 membership 时同时写入 `sync_changes`。
- `sync_changes(owner_id, seq, entity_type, entity_id, operation, version, snapshot, changed_at)`：
  - `operation` 至少包含 `upsert`、`delete`、`move`、`enter_scope`、`leave_scope`、`membership_add`、`membership_remove`。
  - `snapshot` 是变更后的同步所需元数据快照；删除保留墓碑，不依赖查询已删除行。
  - 主键 `(owner_id, seq)`，按 `seq` 游标读取；日志有保留窗口和压缩任务。游标过期时服务端返回明确的 `resync_required`，客户端必须走安全全量重建。
- 变更写入与业务状态在同一数据库事务中，避免“文件改了但同步客户端看不到”或“看到了但实际没改”。

### 6.8 空间隔离与私密空间（v0.2 落地）

私密空间不是前端隐藏，也不是第二个数据库，而是同一存储内核中受独立密码门禁保护的 `space=private` 隔离命名空间：

- `nodes`、`upload_sessions` 增加 `space`（`default | private`）；迁移 `0002_vault_and_music.sql` 为旧数据设置默认值 `default`，因此已有文件和目录无需重写。同级唯一索引、回收站索引和目录查询都包含 `space`。
- 默认空间投影只查询 `space=default`：文件树、全局搜索、媒体资产（相册/视频/音乐）、相册集合、文档、分享、默认回收站和设备同步均不会返回私密节点。向这些入口提交私密节点 ID 会被空间校验拒绝。
- 私密空间有独立的 `/api/v1/vault/*` 资源、回收站和上传会话，不能通过 `/nodes/{id}/content`、`/shares`、`/documents` 或 `/devices/sync/*` 读取或引用。私密上传不会写入 `media_assets`，因此不会出现在视频/音乐分类。
- 私密空间写入仍在同一事务中推进 owner 的 `sync_seq` 并记录变更（实体类型为 `vault_node`），但设备 bootstrap 只返回默认空间，delta 明确过滤 `vault_node`；v0.2 不向任何设备同步私密内容。
- `vault_settings.owner_id -> password_hash` 保存独立的 Argon2id PHC 字符串；每次哈希由 `OsRng` 生成随机盐，服务端不保存可逆密码，也不与登录密码复用。密码长度约束为 8–256 个字符，首次设置后 v0.2 暂不提供改密/找回页面。
- 解锁成功后签发 32 字节随机 grant，数据库 `vault_grants` 只保存其 SHA-256 哈希、过期时间和撤销时间，默认 TTL 30 分钟。浏览器收到 `rdrive_vault` Cookie（`HttpOnly; SameSite=Lax; Path=/api/v1/vault`，HTTPS 加 `Secure`）；Flutter 等原生客户端使用 `X-Vault-Token` 请求头，二者等价。
- `require_vault` 总是先要求有效的所有者会话（不接受设备凭据替代），再要求有效私密空间 grant；注销登录、显式锁定都会撤销该所有者的全部有效私密空间 grant，过期/撤销 grant 由维护任务清理。

**安全边界**：v0.2 的独立密码是访问隔离与二次门禁，不等同于静态加密或端到端加密。文件 Blob 仍以明文形式保存在本地对象目录；拥有数据库和对象目录读权限的人仍可直接读取内容。后续若需要“服务端也不可读”，应在此空间模型上增加独立的密钥层级：owner 的 vault 主密钥由独立口令派生（Argon2id/KEK）并封装数据密钥，Blob 写入前做 AEAD 加密，且密钥轮换、恢复、同步和迁移都按私密空间单独设计；不能把当前 grant 伪装成加密实现。

### 6.9 图床与 PicGo 兼容（v0.2 落地）

图床是现有上传、Blob 去重、元数据和存储路由之上的用例，不建立第二套文件系统：

- 图床功能默认关闭，开关保存在 `app_settings` 的 `imagebed` 记录中。关闭时侧边栏不显示“图床”标签，上传、PicGo 兼容入口、Token 重置和 `/i/{slug}.{ext}` 全部被后端拦截；开启后显示“图床”标签，提供浏览器会话鉴权的上传、列表与移入回收站能力。
- `api_tokens` 保存按用途划分的访问令牌摘要。图床 Token 只有 `imagebed:upload` 作用域，明文仅在创建或重置后返回一次；重置需要再次校验当前账号密码并立即撤销旧值。Cookie 与同步设备凭据不能用于图床上传。
- `image_publications` 将不可枚举的 `slug`、规范扩展名和文件版本绑定。公开路径为 `/i/{slug}.{ext}`，响应使用 `inline`、ETag 与长期不可变缓存；移入回收站会同步撤销发布记录，文件内容更新不会悄悄改变旧短链。
- `imagebed_requests` 保存短期幂等键与内容摘要，相同请求重试返回同一结果，相同键承载不同内容时返回冲突。上传仍走现有分片暂存与完成流程，因此本地盘和 S3 模式自动一致。
- HTTP 层提供原生 `/api/v1/imagebed/upload` 和隔离的 `/api/v1/picgo` 协议翻译。PicGo 的正式兼容方式是 `integrations/picgo` 上传器插件；兼容入口不接受本机路径列表、剪贴板或浏览器 Origin。

当前初版只直接发布 PNG、JPEG、GIF、WebP、AVIF 原始字节；HEIC 浏览器副本、公开副本元数据清理与按需格式变换属于后续增强，不应被误认为已经受隐私清洗保护。

---

## 7. 关键链路设计

### 7.1 上传

```mermaid
stateDiagram-v2
    [*] --> Created: 校验元数据并原子预留配额
    Created --> Uploading: 客户端获取分片策略
    Uploading --> Uploading: PUT part（幂等）
    Uploading --> Verifying: 所有 part 到齐
    Verifying --> ConflictCheck: POST /check 计算 SHA-256 并检测冲突
    ConflictCheck --> Committing: strict / keep_both / overwrite
    ConflictCheck --> Canceled: 用户选择 skip
    Committing --> Completed: 对象 ready + 元数据事务提交
    Uploading --> Canceled: 用户取消
    Uploading --> Expired: 超时回收
    Verifying --> Failed: 校验失败
    Committing --> Failed: 可补偿失败
```

1. `POST /uploads` 校验父目录、名称、MIME、大小和配额，创建 session 并返回 `upload_id`、分片大小、上限、过期时间。
2. 本机/中转模式：`PUT /uploads/{id}/parts/{n}` 流式写入本地 staging，同时增量计算校验和。每片记录大小与校验和；允许重复上传、乱序到达和有限并发。当前 S3 也与本机模式共用 staging，避免网络抖动影响分片接收。
3. 提升到 S3：complete 前在本地合并并复核整体 SHA-256，再用 `minio-rs` 的流式 `PutObjectContent` 写入目标 `BlobLocator`；大对象由 SDK 自动拆分 Multipart，服务端不整文件读入内存。直传模式（预签名 multipart）保留为后续优化，不改变数据库与客户端契约。
4. `POST /uploads/{id}/check` 在合并前顺序读取暂存分片并计算整体 SHA-256（固定缓冲区，不占内存全文），缓存到 session；返回 `name_conflict`、`content_duplicate`、`suggested_name`、`overwrite_target`。冲突检测只读，不创建节点；`content_duplicate` 仅匹配同 owner/space 中当前版本内容一致的可见文件。
5. 前端冲突弹窗统一提供：`skip`（取消上传并释放预留，不调用 complete）、`keep_both`（内容重复仍保存为独立逻辑节点；同名时在事务内生成 `name (1).ext` 并用 `renamed=true` 返回）、`overwrite`（仅同名目标是文件时允许，更新已有节点的版本而不是新建节点）。complete 使用 `?policy=strict|keep_both|overwrite`，默认 `strict` 保持旧客户端兼容：同名冲突返回 409，内容重复仍复用 Blob。
6. `POST /uploads/{id}/complete` 是幂等操作。用 SQLite `BEGIN IMMEDIATE` 写事务串行化提交：
   - 校验 part 集合、总大小、分片长度；若 check 缓存了整体 hash，则复核合并结果一致，防止检测后重传分片绕过策略。
   - 将暂存内容提升为不可变正式对象；本地后端用同文件系统原子 rename，S3 后端用流式 PutObject/Multipart 完成。
   - 在一个数据库事务内按冲突策略查找/复用或创建 Blob、创建节点或覆盖版本、同步媒体投影、按差额更新配额、将 session 标为完成、写 outbox。
   - 复用已有物理 Blob 时，服务层删除本次刚合并出的临时目标对象，只保留数据库引用的原对象；复用仍在逻辑配额中按节点大小计入。
   - 返回 `{ node, blob_reused, overwritten, renamed }`；响应丢失后重试 complete 返回同一结果。冲突返回 409 时保留 session 与暂存分片，允许用户重新选择策略或 cancel，不自动丢弃。
7. 任一步失败：数据库不发布节点；本次合并出的对象立即补偿删除，暂存分片保留至取消/过期清理；若对象已提升但事务提交失败，对象成为宽限期的无引用候选，由 GC 回收。

核心约束：

- 请求内存占用由固定缓冲区决定，不随文件大小增长。
- 分片索引、大小和总长度由服务端校验，不能信任客户端声明的 `total_chunks`。
- 上传 session 持久化到数据库，进程重启后可查状态并继续；暂存元数据不再散落为不可审计 JSON 文件。
- 每个 session 绑定 owner 和过期时间，后续分片/完成必须校验归属。

### 7.2 复制、移动、重命名、删除

| 操作 | 元数据动作 | 物理动作 |
| --- | --- | --- |
| 重命名 | 更新节点 `name/name_key/version`，检查同父唯一 | 无 |
| 移动 | 事务内检查目标非自身后代，更新 `parent_id` | 无 |
| 复制文件 | 新节点 + 新版本，指向同一 Blob，增加引用计数与逻辑配额 | 无字节复制 |
| 复制目录 | 批量创建节点/版本引用；大树转异步任务，返回 `job_id` | 无字节复制 |
| 删除 | 移到回收站根，写 `trash_entries` | 无 |
| 恢复 | 移回原父目录或目标目录，处理重名 | 无 |
| 彻底清除 | 事务删除版本/节点、递减引用计数、扣配额、写 outbox | Worker 删除零引用 Blob |

Blob 删除顺序必须是“数据库先标记 `delete_pending`，对象存储删除成功后再标 `deleted`”。若删除对象失败，重试任务继续处理；若数据库失败，对象仍可被下一次 GC 识别。周期对账执行 mark-and-sweep，并设置新对象宽限期，避免误删正在提交的上传。

### 7.3 分享访问

1. `POST /access-links` 创建链接，校验目标属于当前 owner；密码只以 Argon2id 哈希入库。
2. 访问 `GET /public/{token}` 返回资源摘要和 `locked` 状态，不返回密码或内部物理路径。
3. 如需密码，`POST /public/{token}/unlock` 在限流下验证，成功后签发作用域受限的短时 grant，写入 `HttpOnly` Cookie。
4. 列表、预览、下载都先执行 `AccessPolicy`：链接状态/过期、grant、目标仍存在、能力位、次数限制。
5. 一次性、最大访问次数、最大下载次数在真正内容访问时用条件更新原子消费；普通页面打开不计为下载。失败请求不消耗次数。
6. 目录分享通过 share-scoped children 接口浏览，每个节点重新验证是否位于共享根之下，防止通过猜 ID 越权。
7. 撤销链接立即改变状态并使 grant 失效；删除/移入回收站的目标在解析时立即拒绝。

### 7.4 内容分发与打包

- 下载支持 `Range`、`If-Range`、ETag、206 Partial Content，并返回准确的 `Content-Length`、`Content-Disposition`、`X-Content-Type-Options: nosniff`。
- 本机后端由 Tokio 异步文件流发送；对象存储后端可重定向到短时预签名 URL，授权在签发前完成。
- 批量打包不阻塞请求：创建 `archive` 任务并流式写 ZIP，或对支持范围读取的对象边读边写；客户端通过任务/下载资源获取结果。临时包有过期时间和配额/磁盘上限。
- 图片缩略图是派生任务；首次请求可返回占位/202 并触发任务，不要求同步 Pillow 式处理。原始文件与派生缓存分离，删除原文件后派生缓存异步清理。

### 7.5 统计与分析

把两种数据分开：

- **强一致计数**：分享已用次数、下载次数、配额。与内容访问事务绑定，不能丢。
- **分析事件**：浏览、来源、地区等。通过 outbox/异步写入 `access_events`，按小时/日增量聚合到 `daily_stats`，允许最终一致。

事件带唯一 `event_id`，聚合 upsert 幂等；日分区/保留策略避免无限增长。默认只存截断后的 UA、来源域名和带轮换盐的 IP 哈希，不长期保存完整 IP。计数语义明确为“有效内容访问”，按 session/时间去重，避免刷新刷高。

---

## 8. API 设计

### 8.1 通用规则

- 前缀 `/api/v1`，所有时间用 UTC RFC 3339；对外 ID 用 UUIDv7，不暴露自增主键。
- 成功响应：`{ "data": ..., "meta": { "request_id": "..." } }`；列表在 `meta` 放 `next_cursor/has_more`。
- 错误响应使用稳定领域码，而不是统一 `code=-1`：

```json
{
  "error": {
    "code": "node_name_conflict",
    "message": "同一目录下已存在同名项目",
    "details": { "parent_id": "..." },
    "request_id": "01J..."
  }
}
```

- HTTP 状态码保持语义：400 参数、401 未认证、403 无权限、404 不存在、409 冲突、412 前置条件失败、413 过大、422 校验失败、429 限流、500 内部错误、503 暂不可用。内部异常只记录日志，不返回原始错误文本。
- 列表用不透明游标分页，不支持任意深度 offset。排序键包含唯一 ID 作为 tie-breaker。
- 修改类请求支持 `If-Match`（节点/文档版本）或 `Idempotency-Key`；重复请求返回原结果。
- 所有响应带 `X-Request-Id`；日志与 span 使用同一 ID，并对敏感字段脱敏。
- 接口由 `utoipa` 生成 OpenAPI，前端客户端类型由生成器产出，契约变更进入 CI 检查。

### 8.2 主要资源

| 资源 | 代表接口 |
| --- | --- |
| 认证 | `POST /auth/login`、`POST /auth/logout`、`GET /auth/me`、`GET /capabilities` |
| 命名空间/目录树 | `GET /namespace`、`GET /nodes/{id}/children?cursor=&sort=&filter=`、`GET /nodes/{id}/breadcrumbs` |
| 节点操作 | `POST /nodes`、`PATCH /nodes/{id}`、`POST /nodes/{id}/move`、`POST /nodes/{id}/copy`、`DELETE /nodes/{id}` |
| 回收站 | `GET /trash`、`POST /trash/{id}/restore`、`DELETE /trash/{id}`、`DELETE /trash` |
| 上传 | `POST /uploads`、`GET /uploads/{id}`、`PUT /uploads/{id}/parts/{n}`、`POST /uploads/{id}/check`、`POST /uploads/{id}/complete?policy=strict\|keep_both\|overwrite`、`DELETE /uploads/{id}` |
| 内容 | `GET /nodes/{id}/content`、`HEAD /nodes/{id}/content`、`GET /nodes/{id}/thumbnail?profile=` |
| 相册/媒体资产 | `GET /media/assets/{id}`、`POST/GET/PATCH/DELETE /collections`、`POST/DELETE /collections/{id}/items/{asset_id}` |
| 访问链接 | `POST /access-links`、`GET /access-links`、`DELETE /access-links/{id}` |
| 公共访问 | `GET /public/{token}`、`POST /public/{token}/unlock`、`GET /public/{token}/nodes/{node_id}`、`GET /public/{token}/download` |
| 文档 | `GET /nodes/{id}/document`、`PUT /nodes/{id}/document`（带 ETag）、`GET /nodes/{id}/versions` |
| 私密空间 | `GET /vault/status`、`POST /vault/setup|unlock|lock`、`GET/POST /vault/nodes*`、`GET /vault/nodes/{id}/content`、`GET/DELETE /vault/trash`、`POST /vault/trash/restore|purge`、`/vault/uploads*` |
| 设备与同步 | 见第 11.5 节：配对、profile、bootstrap、changes、mutations、push endpoint |
| 任务 | `GET /jobs/{id}`、`POST /jobs/{id}/cancel` |
| 统计 | `GET /analytics/overview`、`GET /analytics/events`（游标/时间窗） |

上传完成、目录大树复制、批量打包等耗时操作返回 `202 Accepted` 与 job/operation 资源，前端复用统一任务模型。

---

## 9. 安全设计

### 9.1 身份与会话

- 首次启动从一次性 bootstrap 配置创建管理员并立即持久化 Argon2id 密码哈希；生产模式禁止启动于默认密码/默认 JWT secret。
- 浏览器使用服务端保存的 opaque session（数据库/缓存保存 token 哈希），Cookie 设置 `HttpOnly + Secure + SameSite=Lax`，登录/登出/改密时轮换或撤销。JWT 仅在确有外部 API 需求时作为短期 access token 使用，并包含 `iss/aud/jti` 与密钥轮换。
- App/桌面端不复用浏览器 Cookie。设备通过一次性配对码绑定 owner，使用独立、可轮换、带最小 scope 的设备凭据；撤销设备立即失效，push 只携带通用唤醒信号，不携带文件名/路径。
- 状态变更请求校验 `Origin`/`Sec-Fetch-Site`，配合 SameSite 与 CSRF token；不要依赖“只接受 JSON”。
- 密码哈希用 Argon2id 并做参数升级；登录、分享解锁、签名 URL 校验做分层限流与审计，不把“用户不存在”和“密码错误”暴露为可枚举差异。
- 旧 z-drive 的分享密码是无盐 SHA-256，迁移时不能直接升级为 Argon2。建议无密码链接自动迁移，带密码链接标记需重新生成；若必须平滑过渡，只能验证旧哈希成功后立即重哈希并记录升级，且应将未升级哈希视为遗留风险。
- 私密空间使用独立的 Argon2id 密码哈希和 30 分钟短期 grant，不把“登录成功”当成“私密空间已解锁”；具体隔离矩阵、Cookie/Header 交付和“不等于静态加密”的边界见 6.8。

### 9.2 分享与签名

- 密码只在 `POST unlock` 请求体中出现；成功后用作用域 Cookie grant 或短时签名访问令牌，不支持把密码放进预览/下载 URL。
- 一次性/次数限制通过原子条件更新消费，不能“先查询再自增”。
- 直链签名包含资源、方法、有效期、随机 nonce；用 HMAC-SHA256，常量时间校验，按 key id 支持轮换。签名 URL 权限不超过当前授权。
- 公共目录浏览逐层校验节点归属共享根，拒绝任意 ID 枚举；文件响应设置 `Content-Disposition` 和 `nosniff`。SVG/HTML/Markdown 预览放沙箱 iframe 或独立不可信源，禁止脚本执行。

### 9.3 上传与内容安全

- 流式读取时按声明上限截断，超限即中止；不能先读完再判断大小。
- 通过魔数/内容嗅探确定类型，不信任客户端 `Content-Type` 和扩展名；图片解码设置像素上限，防“解压炸弹”。
- 压缩包处理校验路径穿越、符号链接和总解压大小；远程下载若以后支持，必须做 SSRF 防护（私网/链路本地地址、重定向逐跳校验、DNS rebinding 防护）。
- 病毒扫描作为可选异步任务和 Blob 状态 `quarantined`，不阻塞首版核心。

### 9.4 部署与代理

- 公共 base URL 由配置决定；只有来自显式配置的可信代理地址才接受 `X-Forwarded-*`，否则忽略。避免 Host 头污染生成外链。
- 日志脱敏 password、token、Cookie、Authorization、签名参数；错误追踪记录内部因果链但不返回客户端。
- 文件系统和数据库备份加密，密钥不写入代码仓库；启动时检查弱配置并失败关闭。

---

## 10. 可靠性、运维与一致性

### 10.1 任务系统

- 使用数据库 `jobs` 表而不是进程内调度：Worker 以租约领取任务，心跳续租，超时可重领；处理器必须幂等。
- 指数退避 + 最大尝试次数 + 死信状态；失败原因持久化，可在 UI/CLI 查看和重试。
- PostgreSQL 使用 `FOR UPDATE SKIP LOCKED` 支持多 Worker；SQLite 单进程串行领取，配合 `WAL`、`busy_timeout`、`foreign_keys=ON` 和短写事务。
- 任务类型：缩略图、媒体元数据、上传过期、分享过期、回收站清除、Blob GC、统计聚合、对账、归档打包、旧数据导入、change log 压缩/游标清理、push 唤醒。
- 启动顺序：加载并校验配置 -> 运行迁移 -> 启动任务恢复/Worker -> 标记 ready。优雅停机停止领取新任务，给租约内任务留出完成时间，再退出。

### 10.2 一致性与对账

跨数据库和对象存储没有原子事务，因此定义明确方向：

- **创建**：staging 对象先写 -> 验证 -> 提升为正式对象 -> DB 事务发布引用。DB 失败时留下可识别孤儿，GC 清理。
- **删除**：DB 先撤销引用/标 `delete_pending` -> Worker 删除对象 -> 标 `deleted`。对象删除失败可重试。
- **对账**：定期比较数据库引用与后端对象列表。发现“引用的对象缺失”进入告警和隔离，不自动编造数据；发现“零引用对象超过宽限期”进入 GC。
- 引用计数只用于快速判断，周期对账以版本/节点引用关系为准，防止计数漂移导致误删。

### 10.3 数据库

- 所有 schema 变化通过 SQLx 迁移文件，迁移有校验和、只能在事务内应用；禁止 `create_all`。
- SQLite 是个人单机默认；PostgreSQL 是推荐的生产/多实例模式。SQL 尽量使用双方都支持的子集，递归查询、部分索引等差异在适配层测试。
- 核心表有外键、唯一约束、check 约束和覆盖索引；不把不变量只写在 service 中。
- 备份策略：
  - SQLite：在线 backup API 或停写快照，配合对象目录增量备份。
  - PostgreSQL：`pg_dump`/物理备份 + 对象存储版本化/快照。
  - 备份必须包含“数据库 + 对象数据 + 配置密钥”三部分，并定期演练恢复。

### 10.4 可观测性

- `tracing` 结构化日志：request_id、actor_id、operation、node_id、job_id、latency、result；敏感字段过滤。
- 指标：请求延迟/错误率、上传吞吐与失败、任务队列深度/延迟/死信、GC 数量、无引用对象数、DB 连接池、磁盘/后端容量；同步上线后增加设备最后同步时间、delta 延迟、游标过期率和冲突率。
- 健康检查分离 `/health/live`（进程存活）和 `/health/ready`（DB 可连、迁移完成、Worker 可用）。
- SLO 以行为定义：任何已发布节点可下载；进程崩溃重启后重启前后的上传 session 可查询/恢复；1 GiB 上传的常驻内存保持在固定预算；分享撤销在下一次请求即生效。

---

## 11. 移动端同步与设备接入

### 11.1 目标与边界

手机同步（尤其是相册备份/双向同步）不能建成一组“手机专用上传接口”，否则以后桌面端、CLI 或另一款 App 会复制同样的逻辑。正确做法是提供语言无关、可恢复、可增量同步的协议，并复用现有节点、Blob、上传、相册和访问链接能力。

- **首个移动场景**建议做单向、可中断的“相册备份/上传到云端相册”，它只需要上传、幂等和游标，不急于做双向冲突合并。
- 协议从第一版就预留 `upload_only`、`download_only`、`bidirectional` 三种方向和冲突策略；后续桌面文件夹同步、双向相册同步复用同一协议。
- 原生同步不采用 WebDAV 作为核心协议。WebDAV 缺少高效的变更游标、墓碑、相册 membership 和冲突语义；未来可以把 WebDAV 作为独立适配层，映射到同一套存储/同步内核。
- 音视频原文件不因同步而转码。平台特有的 Live Photo、RAW+JPEG、编辑 rendition 在媒体资产层组合，不把“一个相册项目 = 一个文件”写死。

### 11.2 同步对象、范围与方向

同步单位不是“页面”，而是 `sync_profile` 所描述的一个范围：

| 场景 | scope | 同步对象 | 典型方向 |
| --- | --- | --- | --- |
| 手机相机胶卷备份 | `album` 或 `media` | 媒体资产（含其文件组）与相册 membership | `upload_only` |
| 某个手机相册双向同步 | `album` | 资产、成员关系、元数据 | `bidirectional` |
| 桌面某个文件夹同步 | `folder` | 节点树、版本、墓碑 | 双向/单向 |
| 只读离线浏览 | `folder`/`media` | 元数据 + 按需下载内容 | `download_only` |

关键语义：

- 从相册移除成员只改变 `collection_items`，不删除文件或资产；文件删除是另一个命令，并受 `delete_policy` 控制。
- 设备本地相册 ID、本地文件 URI、缓存状态由客户端保存。服务端只知道设备、同步配置、远端集合和同步进度，避免把 OS 实现细节写进服务器。
- 一个同步配置必须有明确的 `scope_id` 和权限范围。设备不能通过修改节点 ID 越权访问同步范围外的节点。
- 设备同步只覆盖 `space=default`；私密空间不进入 bootstrap/delta/mutation。未来若允许 App 访问私密空间，必须使用独立的用户交互解锁流程和单独授权，不得复用设备同步凭据绕过独立密码。

### 11.3 协议流程

客户端只需要实现五类动作：配对、建立同步配置、全量引导、拉取增量、提交离线变更；文件字节复用现有 Transfer API。

#### 0. 能力协商

`GET /api/v1/capabilities` 返回：

- 同步协议版本、游标格式和是否支持批量 mutation。
- 最大分页数、推荐分片大小、支持的 checksum（至少 SHA-256）、是否支持直传和 Range。
- 支持的冲突策略、是否支持媒体资产/Live Photo。

旧 App 根据能力降级，不依赖服务端版本号硬编码。

#### 1. 设备配对与授权

1. 已登录的 Web/管理端生成短时、一次性的配对码（QR 或手动输入），绑定 owner 和允许的 scope。
2. App 提交配对码与设备信息，换取 `device_id`、短期 access credential 和可轮换的 refresh credential。
3. 设备令牌只授予必要 scope，例如 `sync:media:write`、`sync:album:read`；不是管理员 JWT，也不能访问浏览器 Cookie 会话。
4. 任一时刻可以在设备列表撤销设备；撤销后 access/refresh 立即失效，正在进行的请求重新鉴权失败。

#### 2. 全量引导（bootstrap）

首次同步不逐页轮询目录：

1. 客户端请求该 `sync_profile` 的 snapshot，服务端返回一个高水位 `snapshot_seq = H`。
2. 按不透明游标分页返回范围内的节点/资产/相册成员；每页带 `next_cursor`。
3. 客户端把所有条目应用到本地数据库后，再从 `since=H` 拉取变更。Snapshot 期间发生的修改（`seq > H`）由后续 delta 补齐；如果条目已被修改/删除，以 delta 的墓碑/新版本为准。
4. Snapshot 过期或范围发生结构性移动时返回 `resync_required`，客户端重启 bootstrap，不把“未拿到”的方式当成删除。

服务端可通过一致性读快照或按 `change_seq <= H` 过滤实现 bootstrap；不管用哪种实现，协议保证 `snapshot + changes since H` 最终得到可重复的结果。

#### 3. 增量拉取（delta）

`GET /sync/profiles/{id}/changes?since={cursor}&limit=...` 返回按 `seq` 排序的变更：

- `upsert`：节点/资产/相册元数据的新快照（含版本和 ETag）。
- `delete`：墓碑，只携带删除对象 ID 和 `seq`，不携带已删除内容。
- `move`：父节点或相册位置变化。
- `enter_scope` / `leave_scope`：节点子树进入/离开同步范围，客户端据此增减映射，不把离开范围误判成云端删除。
- `membership_add` / `membership_remove`：相册成员变化。

客户端按页应用，只有本地事务提交后才推进 cursor。服务端返回 `next_cursor`、`has_more`；游标已过期时返回稳定错误 `sync_cursor_expired`/`resync_required`，绝不返回“空结果”让客户端误删本地数据。

#### 4. 离线命令批次

移动端离线时可能累积重命名、移动、加入/移出相册、删除到回收站等元数据操作。联网后调用批量接口：

```text
POST /api/v1/sync/profiles/{id}/mutations
{
  "mutations": [
    { "mutation_id": "client-uuid", "type": "rename", "node_id": "...", "base_version": 7, "name": "..." },
    { "mutation_id": "client-uuid-2", "type": "collection_remove", "collection_id": "...", "asset_id": "..." }
  ]
}
```

- 每个 mutation 带 `mutation_id`（幂等键）和 `base_version`/ETag。
- 响应逐项返回 `applied`、`conflict` 或 `failed`，并带服务器当前版本/冲突对象；不是“整批静默成功”。
- 批量接口只是应用层命令的 facade，内部仍调用相同的节点/相册用例，不绕过领域校验。
- 文件创建/内容变更先走既有 upload session，完成时以幂等参数附带目标父节点/相册关联；字节传输不与元数据批次耦合。

#### 5. 图片/视频上传

客户端先计算 SHA-256 和大小，调用 upload session：

1. 命中已有 Blob 时可秒传，只创建新节点/版本和资产关联。
2. 未命中则分片并发上传，服务端校验大小/校验和、原子提交版本，再写 `sync_changes`。
3. 上传中断后按 session ID/part index 恢复；客户端本地保留待完成上传记录和重试策略。
4. 同一设备重复提交同一个 `mutation_id` 或同一个 checksum 不产生重复资产；服务端返回已有结果。

#### 6. 唤醒而非推送数据

- App 注册 APNs/FCM 或 Web Push endpoint；服务端只发送“有变更”的轻量唤醒信号，不发送文件名、路径、相册名等隐私内容。
- 客户端收到唤醒后执行 delta；推送丢失时依靠退避轮询和下次启动同步保证最终一致。
- 移动 OS 的后台执行不确定：协议必须允许 App 随时被挂起、重启、断网，不能依赖长连接或后台常驻。

### 11.4 冲突与删除规则

同步的关键不是“谁最后写入”，而是**不静默丢用户数据**。

| 冲突 | 默认策略 | 说明 |
| --- | --- | --- |
| 同节点不同内容 | 保留新版本并生成冲突副本/冲突版本 | 不自动覆盖另一台设备刚写入的内容；用户可在版本历史中处理 |
| 同目录重命名/移动到同一名称 | 服务端返回 `409_version_conflict` 和当前节点 | 客户端可重试为新名称或进入冲突列表 |
| 一端编辑、另一端删除 | 保留编辑结果为新/冲突节点 | 删除是墓碑，不能把另一端的未同步修改静默删掉 |
| 相册 membership 并发增删 | 幂等集合操作，按版本顺序应用 | 只影响相册成员关系，不删除文件；可重放 |
| 内容 hash 相同 | 复用 Blob 并完成节点/资产关联 | 不重复上传、不重复计物理空间 |
| 游标过期或快照失效 | 安全重建本地视图 | 不能先清空本地再下载，必须先完成新 snapshot 再切换本地状态 |

默认冲突策略应保守：`conflict_copy` 优先于 `server_wins`。`client_wins` 或自动覆盖只作为明确选择的策略，且不能越过配额和权限检查。

### 11.5 接口与模块职责

| 模块 | 拥有的状态/职责 | 绝对不能做 |
| --- | --- | --- |
| Identity & Devices | 设备、配对码、scope、短期凭据、轮换、撤销 | 读取文件内容或维护同步游标 |
| Storage Kernel | 节点、版本、Blob、配额、回收站、`change_seq`/change log | 根据设备类型分支、调用 OS 相册 API |
| Transfer | upload session、分片、校验、Range、归档 | 决定相册 membership 或同步冲突策略 |
| Sync | sync profile、bootstrap/delta、mutation 批处理、冲突编排、push 唤醒 | 直接写文件系统、复制一套 CRUD/上传逻辑 |
| Media & Collections | 媒体资产、EXIF、缩略图、相册和成员关系 | 持有设备游标、决定哪些设备能拉取 |
| Access Links | 人工分享、密码/次数/过期、授权 | 复用为设备后台同步隧道 |
| Operations | jobs、outbox、change log 清理/压缩、推送适配器、审计 | 把重 I/O 放回请求主链路 |

建议保留以下清晰边界：

```text
设备 API（rdrive-http）
  -> Sync Use Cases（rdrive-application）
      -> Storage / Transfer / Media 的既有 Use Cases

Storage / Media 写入
  -> 同事务写 change_seq + sync_changes
  -> outbox -> push wake / 统计 / 派生任务
```

`Sync` 不拥有另一套文件表，也不绕过 `AccessPolicy`。设备范围、权限、配额、名称冲突、回收站都要经过与 Web 端完全相同的领域规则；这样网页上传、App 上传和桌面同步不会出现三种行为。

建议的接口面：

| 接口 | 用途 |
| --- | --- |
| `GET /api/v1/capabilities` | 协议版本、分页/分片限制、checksum、直传与冲突策略协商 |
| `POST /api/v1/devices/pairing-codes` | Web 端生成一次性配对码/QR |
| `POST /api/v1/devices/pair` | App 换取设备身份与 scope 凭据 |
| `GET /api/v1/devices`、`DELETE /api/v1/devices/{id}` | 查看、撤销设备 |
| `POST/GET/PATCH/DELETE /api/v1/sync/profiles` | 管理设备同步范围、方向、过滤器和删除策略 |
| `POST /api/v1/sync/profiles/{id}/bootstrap` | 高水位快照分页 |
| `GET /api/v1/sync/profiles/{id}/changes?since=` | 增量变更/墓碑/范围变化 |
| `POST /api/v1/sync/profiles/{id}/mutations` | 离线元数据命令批次，逐项返回结果 |
| `POST /api/v1/uploads...` | 复用既有分片/直传/幂等上传，不新增手机专用字节接口 |
| `PUT /api/v1/devices/{id}/push-endpoint` | 注册唤醒端点；只接收通用唤醒，不携带敏感信息 |

### 11.6 客户端边界与可复用的 Rust 核心

同步状态机可以独立于 UI/平台：

```text
移动平台适配层：
  PhotoKit / MediaStore / 文件系统扫描、后台调度、网络状态、推送、本地 SQLite
                    ↓
Sync Engine（纯协议状态机）：
  cursor、pending mutations、重试、幂等、冲突处理、资产/文件映射
                    ↓
生成的 OpenAPI Client / Transfer Client
```

如果未来移动端采用 Rust 核心（直接 Rust、UniFFI、JNI 或 Swift interop），可以新增纯库 `crates/rdrive-sync-core`，只放协议状态机和冲突算法，不依赖 `tokio`、`sqlx`、PhotoKit 或 MediaStore。若使用 Flutter/React Native/原生实现，则按同一协议和 OpenAPI 生成客户端即可，服务端无需改动。

客户端本地至少保存：

- `device_id/profile_id`、服务器游标、最后确认时间；
- `remote_id ↔ local_asset_id/local_path` 映射；
- 每个条目的 `base_version`、ETag、checksum；
- 待提交 mutation 队列、上传 session/part 进度和重试次数；
- 冲突副本与最近同步错误，方便 UI 展示和重试。

### 11.7 预留节奏

同步不应在第一版就完整实现，但以下能力必须从第一天埋好，否则后续会重写核心写路径：

- M0：定义 `SyncProfile`、`ChangeEvent`、游标、设备 scope 的接口；不实现设备 UI。
- M1：所有节点/版本/回收站 mutation 在同一事务写 `change_seq` 与 change log；稳定 UUIDv7、幂等键和墓碑从第一版存在。
- M2：上传 session、校验和、分片恢复与 capability 协议稳定；同步直接复用。
- M3：媒体资产/相册 membership 模型到位；手机端即使只做相机胶卷备份，也不需要临时加“特例表”。
- 移动端 MVP：优先实现配对 + `upload_only` 相册备份 + 断点续传 + 状态查询；此时不做复杂双向冲突 UI。
- 后续版本：开启 delta 下载、双向相册/文件夹、冲突副本、桌面端和 Live Photo 资产组；协议版本和 capability 协商保证旧 App 不会被强制升级。

---

## 12. 前端重构设计

### 12.1 信息架构

保留功能分区，但把交互统一到一个工作台壳层：

```text
┌─────────────────────────────────────────────────────────────────────┐
│ 顶栏：视图切换  新建▾  搜索/命令面板      上传任务  主题  用户     │
├──────────────┬──────────────────────────────────────┬───────────────┤
│ 导航/目录树   │ 面包屑 + 当前视图操作 + 视图/排序     │ 详情栏（可选）│
│ 文件          │                                      │ 预览/属性     │
│ 相册/视频/音乐│   列表 / 网格 / 画廊 / 播放器 / 代码片 │ 标签/分享     │
│ 文档          │   多选工具条 / 拖拽 / 框选            │ 版本/统计     │
│ 私密空间      │   独立解锁、私密目录/回收站           │ 仅私密内容    │
│ 分享          │                                      │               │
│ 回收站        │                                      │               │
│ 容量摘要      │                                      │               │
└──────────────┴──────────────────────────────────────┴───────────────┘
```

- 删除独立的“上传文件/文件管理/分享管理/统计”二级菜单。上传是全局动作，任务是全局抽屉，分享是全局管理页，统计是概览页。
- 上传/拖拽/粘贴在任意视图可用；目标目录从当前上下文预填，可改选。
- 文件、相册、视频、音乐和文档列表共享选择、排序、删除、恢复与任务反馈；相册保留集合，视频提供弹窗播放，音乐提供列表和底部播放器，文档提供编辑器与标签。私密空间使用独立壳层入口，不参与公开分享和设备同步。
- 分享管理统一展示所有视图的链接、目标、状态、过期、访问次数和最近访问，不再维护三张菜单。
- 前端以 `features/registry.ts` 注册视图入口及其路由、默认布局、命令、过滤器、详情面板和上传策略；`WorkbenchShell`、`Explorer`、上传中心和详情栏不感知底层是哪一种视图。首版不做动态加载插件，保持编译期类型检查和可预测的打包结果。
- 设置中预留“设备与同步”页面：Web 端生成配对码/QR、查看设备与同步配置、最近同步时间，并支持立即撤销；具体 App 未上线时不展示空壳入口。

### 12.2 视觉语言

参考 Cloudreve 的克制工作台风格，而不是复制其像素：

- 画布、表面、浮层用语义 token 区分；浅色为中性灰画布 + 白色表面，暗色为深灰画布 + 稍亮表面。主色只用于主按钮、选中态和链接。
- 统一圆角：外层/面板 12–16px，按钮/输入/菜单项 8–12px，侧栏导航使用胶囊形选中态；边框优先于阴影，浮层使用轻量 elevation。
- 4/8px 间距体系；列表行高紧凑但可点击区域不小于 36px，移动端不小于 44px。
- 字体继续使用 Geist Sans/系统中文字体回退；字号层级控制在 12/13/14/16/20/28。
- 所有颜色、圆角、间距、动效都写入 CSS variables / Tailwind theme；暗色由同一语义 token 派生，避免在各组件写 `dark:` 拼色。
- 应用级导航与文件类型统一使用 `@phosphor-icons/react`：激活状态 `fill`，文件类型使用圆润实心图标，文档/工具状态可使用 `duotone`；shadcn 控件内部继续保留 Lucide 小图标。危险操作使用红色但仅在确认步骤强化，不制造整页警告感。
- 物品右键菜单使用 shadcn `ContextMenu`（Radix 原语），与下拉菜单共享同一套 popover 表面、圆角、阴影与键盘导航，不使用浏览器原生菜单；文本编辑区保留系统菜单以支持剪切/复制/粘贴。
- 动效 120–180ms，尊重 `prefers-reduced-motion`。

建议以语义变量起步，而不是在组件里散落色值（实现时再按品牌色调整并做对比度校验）：

| Token | 浅色起点 | 暗色起点 |
| --- | --- | --- |
| `--shell` | `#F1F3F5` | `#14161A` |
| `--background` | `#FFFFFF` | `#1B1E24` |
| `--muted` | `#F3F5F7` | `#272B34` |
| `--border` | `#E7E9EE` | `#303540` |
| `--primary` | `#0666EB` | `#4D8DF7` |
| `--text-primary` | `#16181D` | `#F3F4F6` |
| `--text-secondary` | `#667085` | `#9AA3B2` |
| `--primary` | `#2563EB` | `#60A5FA` |
| `--danger` | `#DC2626` | `#F87171` |

圆角使用 `--radius-panel: 12px`、`--radius-control: 8px`、`--radius-chip: 6px`；阴影只用于浮层和拖拽预览，正文区域依赖边框与背景层级。

### 12.3 路由与布局

推荐使用嵌套路由（React Router 或 TanStack Router）：

- `(app)` 壳层：`/files/:nodeId?`、`/gallery`、`/videos`、`/music`、`/vault`、`/snippets`、`/snippets/:nodeId`、`/shares`、`/trash`、`/analytics`、`/settings`、`/settings/devices`。
- `(public)` 独立壳层：`/s/:token`、`/s/:token/f/:nodeId`，不加载管理端导航和上传逻辑。
- 路径、筛选、排序、视图模式进入 typed search params；刷新、复制链接可还原上下文。选中集合、右键菜单、拖拽状态留在内存。
- 路由级懒加载 Explorer、代码编辑器、图表、预览器；首屏只加载壳层与当前视图。

### 12.4 状态与数据层

| 状态类型 | 方案 | 示例 |
| --- | --- | --- |
| 服务端状态 | TanStack Query | 节点列表、详情、分享、任务、统计；按 parent/filter/cursor 建 key，光标分页，失效精确到父目录 |
| URL 状态 | 路由 + typed search params | 当前视图、目录、排序、筛选、搜索词、详情节点 |
| 临时 UI 状态 | Zustand 切片或局部 state | 多选、拖拽、右键菜单、弹窗、侧栏开合 |
| 表单 | React Hook Form + Zod | 登录、重命名、分享设置、文档元数据 |
| 上传 | 独立 UploadManager 状态机 + 并发池 | 队列、分片、暂停/重试、速度、任务持久化到 IndexedDB |

原则：**服务端数据不复制到全局 store**。API 客户端统一处理 Problem Details、request_id、AbortSignal、401 跳转和错误码映射，不再按文案正则猜错误类型。

上传器应借鉴 Cloudreve 的“任务中心”模型：每个任务有明确状态（排队/准备/上传/校验/完成/失败/取消）、分片进度、重试策略；刷新页面后能凭 session ID 恢复。并发、分片大小由服务端能力和用户设置决定。

### 12.5 Explorer 交互

- 三种视图：列表（列可配置）、网格（缩略图可选）、画廊（自适应列宽、按日期分组可选）。
- 顶部：面包屑可编辑/拖放移动；右侧排序、筛选、视图切换、密度。
- 多选后出现上下文条：下载、分享、移动、复制、标签、删除；不可用操作禁用并给出原因。
- 右键菜单与顶部操作共用同一命令定义，避免行为分叉；支持键盘导航、Shift 连选、Cmd/Ctrl 多选、Delete、F2、Enter 打开。
- 拖拽：文件从系统拖入上传；节点拖到文件夹/面包屑移动；拖拽时显示合法目标和禁止环提示。
- 详情栏展示预览、名称、大小、类型、创建/更新时间、校验和、版本、分享入口、标签；不把“属性”做成独立弹窗。
- 空状态、加载骨架、错误重试、无权限、任务处理中、离线/断开要分别设计，不只显示一个 toast。
- 移动端：左侧导航变抽屉，详情变底部 sheet，操作收敛到更多菜单，触控命中区达标。

### 12.6 公共分享页

- 以内容预览为第一屏：图片/视频/文档直接预览；文件显示名称、大小、类型和下载按钮；目录显示可浏览文件列表。
- 需密码时只显示轻量解锁卡，不泄露文件名等敏感信息；解锁后状态持久化到当前会话。
- 过期/撤销/次数耗尽的页面明确区分原因和可执行动作，不把它们都映射成 404。
- 页面不暴露内部节点 ID、物理路径或管理接口；下载按钮由服务端完成授权并返回流或短时签名 URL。

### 12.7 前端工程质量

- 组件按 `features/files`、`features/gallery`、`features/snippets`、`features/shares`、`features/upload`、`features/tasks` 拆分；共享 UI 放 `components/ui`，不再往单页组件堆逻辑。
- 使用生成的 API 类型；禁止手写重复的请求/响应 interface 漂移。
- 虚拟滚动用于大列表/任务列表；图片懒加载 + `srcset`/尺寸占位，避免布局抖动。
- 无障碍目标 WCAG 2.2 AA：键盘可达、焦点可见、对话框焦点陷阱、ARIA live 播报上传结果、对比度检查。
- 国际化从文案表开始，日期/数字用 Intl 按 locale 格式化；后端只传 UTC 时间。

---

## 13. 旧数据迁移与兼容

### 13.1 映射

| z-drive 数据 | rdrive |
| --- | --- |
| `DriveItem` 活跃行 | `nodes` + `node_versions` + `blobs`；目录只映射为 folder 节点 |
| `Image` | 文件节点 + `media_asset`/`media_metadata`；迁移时默认放入普通文件夹 `/图库`，原图变 Blob，预览变 derivative |
| `Snippet` | 带 `document_meta` 的文本文件节点 + 版本 Blob + 标签绑定；默认放入普通文件夹 `/代码片` |
| `DriveShare` / `SnippetShare` | `access_links`，保留 token/share_code 作为兼容 token |
| 图库 `sign/access_mode` | `access_links` 或显式 capability 规则；全局签名改为 HMAC 策略 |
| 访问日志/统计 | 导入历史聚合；明细按保留策略裁剪，不直接把无限日志原样搬入 |
| 软删除行 | 只对仍存在物理文件的记录恢复到回收站；缺失文件进入迁移异常报告，不伪造成功 |

### 13.2 迁移步骤

1. **预检**：只读扫描数据库与磁盘目录，识别绝对路径、旧 `original/preview` 目录、缺失文件、重复 hash、异常分享码、损坏图片，生成报告。
2. **停写快照**：个人部署可接受短维护窗口，先做一致性快照；比复杂的双写更安全、更容易验证。
3. **导入 CLI**：`rdrive migrate import --source ... --dry-run`，流式复制文件并校验 SHA-256，按批次提交，记录 checkpoint，可中断续跑；同一 Blob 只复制一次。
4. **兼容链接**：保留 `/i/{short}.{ext}`、`/f/{code}`、`/p/{code}`、旧图库预览路径的 301/307 映射；无密码链接可透明跳转新 `/s/{token}`。带密码旧链接不能可靠保留查询参数密码，建议提示重新生成或走一次性的旧哈希升级流程。
5. **校验**：对比节点数、文件数、逻辑总大小、逐文件 hash、有效分享数、关键 URL 可访问性；抽样执行下载、范围请求、缩略图、回收站和权限测试。
6. **切换**：新服务读取迁移后数据，旧服务只读备份保留一个回滚窗口；确认无异常后下线旧服务。
7. **回滚**：因为采用停写快照，回滚只需恢复旧服务数据目录与数据库备份；迁移期间不双写，避免回滚时出现分叉。

迁移工具本身不依赖 HTTP 层，使用与生产相同的领域服务和仓储适配器，因此迁移路径会被同一套约束与测试覆盖。

---

## 14. 测试与验收

### 14.1 测试层次

- **领域单元/性质测试**：名称规范化与唯一性、环检测、深度限制、配额条件更新、分享状态机、一次性消费；用 `proptest` 覆盖随机操作序列的不变量。
- **仓储集成测试**：SQLite 与 PostgreSQL 都跑同一套契约测试；事务回滚、唯一冲突、游标稳定性、递归查询。
- **存储适配器契约测试**：Local 与 MinIO/S3 跑同一套 put/get/range/multipart/presign/delete/list 测试。
- **失败注入**：对象提升后 DB 失败、DB 提交后响应丢失、分片重复/乱序、Worker 租约过期、GC 与上传竞争、分享并发消费。
- **HTTP 契约测试**：错误码、状态码、ETag、Range、缓存头、Cookie 属性和 OpenAPI 与前端生成类型的一致性。
- **同步协议测试**：用可注入时钟/故障的协议模拟器测试 snapshot 高水位、delta 分页、游标过期、批量 mutation 幂等和范围进出；真实手机不是前置条件。
- **前端测试**：Vitest 测状态机/命令/权限显示，Playwright 测上传、浏览、分享、公共页、键盘与移动端关键路径。
- **迁移演练**：用真实结构生成的匿名数据集与一份生产快照副本重复演练，校验 hash、数量和兼容 URL。

### 14.2 关键验收场景

1. 上传 10 GiB 文件并中途杀掉进程：重启后 session 仍可查询、已完成分片不丢失、续传完成后 hash 一致，进程内存不随文件大小线性增长。
2. 并发 50 个请求上传同一目录同名文件：仅合法请求成功，其余得到稳定的 `node_name_conflict` 或自动重命名策略结果，不产生重复活跃节点。
3. 移动/重命名包含一万个后代的目录：请求只改一个节点，响应与后代数量无关，物理对象不变。
4. 复制 10 GiB 文件或秒传：完成时间接近元数据操作，无额外物理字节。
5. 删除目录：立即从普通列表消失、可从回收站恢复；到期清理后 Blob 引用计数归零，GC 删除对象，期间无悬空引用。
6. 两个客户端同时消费一次性分享：只有一个成功，另一个得到耗尽错误；密码从不出现在 URL/日志。
7. 分享撤销、节点移入回收站、修改密码后，旧 grant 立即失效。
8. 断电/异常退出后执行对账：不丢失任何已提交节点，不删除宽限期内的新对象，孤儿对象最终被回收。
9. 旧数据迁移后：节点数量、逻辑大小、逐文件 hash、有效分享和兼容 URL 全部通过校验。
10. 手机离线多日后按 cursor 恢复增量同步：无重复资产、无漏墓碑；游标过期时返回 `resync_required`，客户端先完成新 snapshot 再切换，不误删本地数据。
11. 两台设备并发修改同一节点名称/内容或一端删除另一端编辑：不静默覆盖，按策略产生明确冲突结果或冲突副本。
12. 从相册移除资产只减少 membership，不删除 Blob；撤销设备后旧凭据立即不能拉取任何同步范围。
13. 私密空间与默认空间双向隔离：私密文件不出现在文件、相册、视频、音乐、文档、分享、默认回收站和同步的任意响应中；未解锁、错误密码、过期或已撤销 grant 均不能读取私密节点。
14. 私密空间创建/解锁使用独立密码的 Argon2id 哈希；音乐/视频按 MIME 正确分类，音频文件不进入视频或相册。

---

## 15. 分阶段落地

### M0：契约与地基

- 按 Cargo 根 package + 内部 workspace crates 建立骨架，完成错误模型、配置校验、SQLx 迁移、结构化日志、请求 ID、OpenAPI 骨架。
- 定义 Workbench 视图/能力契约与编译期注册表的最小接口，避免后续把三个视图写成三套页面。
- 定义 `ChangeEvent`、`SyncProfile`、设备 scope 和游标的接口；不实现设备管理 UI。
- 确定许可证和浏览器会话/CSRF 方案。
- 先写领域不变量与仓储/存储适配器契约测试。

**退出标准**：空服务可启动、迁移可回滚、CI 跑通 lint/test/build；接口错误格式稳定。

### M1：存储内核与最小可用传输

- 实现 users/sessions/nodes/blobs/versions、配额预留、单一命名空间、目录树、回收站。
- 实现 Local BlobStore、流式单文件上传、Range 下载、节点列表/移动/重命名/删除/恢复。
- 完成任务表、事务 outbox、`change_seq`/`sync_changes`、墓碑和幂等键基础；所有核心写操作从第一天产生变更事件。

**退出标准**：数据一致性、并发名称、配额、崩溃恢复和大文件内存预算测试通过。

### M2：分片上传、分享与安全

- 持久化 upload session/parts、S3 适配器、服务端代理上传/读取、幂等 complete、过期清理；预签名直传作为后续传输优化。
- 通用 access links、Argon2id、unlock grant、次数原子消费、公共访问 API、限流和 CSRF。
- 异步扫描/补偿/GC 对账。

**退出标准**：分片乱序/重试、并发消费、撤销、越权访问和故障注入测试通过。

### M3：媒体、文档与任务中心

- `media_asset`、相册集合与 membership、media metadata、缩略图/预览派生、图库查询投影。
- 文档版本、ETag 并发保存、标签、异步统计聚合。
- 前端先搭新壳层、Query/路由/任务中心、Explorer 列表/网格/图库，以及可注册视图/能力的 feature registry。

**退出标准**：图库与代码片不再有独立存储/分享实现；删除、恢复、分享在三个视图中行为一致；媒体资产可包含多个文件角色而不破坏相册模型。

### M4：前端完成与迁移

- 代码编辑器分屏页、公共分享页、分享管理中心、统计、移动浏览器、无障碍。
- 旧数据预检、导入 CLI、兼容 URL、校验报告和回滚演练。

**退出标准**：生产副本迁移演练通过；关键用户路径 E2E 通过；安全与性能基线达标。

### M5：同步协议与移动端 MVP（核心稳定后启动）

- 设备配对/二维码、scope 凭据与撤销、同步配置、bootstrap/delta、离线 mutation 批次和 push 唤醒。
- 首个 App 建议实现 `upload_only` 相册备份：相机胶卷 → 云端相册，复用 M2 的分片上传、秒传和断点恢复。
- Web 端提供设备与同步管理页面；后续再开启双向文件夹/相册同步和桌面端。

**退出标准**：弱网/杀进程后可恢复；重复提交不产生重复资产；设备撤销立即生效；相册移除不删除文件；协议契约与旧客户端兼容。

### M6：生产加固与可选扩展

- PostgreSQL 压测、多 Worker、备份恢复演练、指标告警。
- 视需求增加 WebDAV、更多存储后端、全文搜索、版本保留策略、病毒扫描。

---

## 16. 待确认决策与风险

### 16.1 需要拍板

1. **许可证**：z-drive 是 AGPL-3.0。rdrive 是独立重写还是衍生项目？建议在开发前明确发布许可证和 Cloudreve 参考边界。
2. **多用户节奏**：本设计已保留 owner 模型，但首版 UI 是否仍只做单管理员？建议先保持单管理员入口，底层支持扩展。
3. **默认数据库**：个人单机默认 SQLite，Docker/服务器推荐 PostgreSQL。是否接受同时维护两种数据库的测试成本？如果只选一种，服务器场景更推荐 PostgreSQL。
4. **对象存储范围**：首版只做 Local + S3 兼容，还是必须同时支持国内云厂商？建议先完成契约与 Local/S3，其他后端按同一适配器增量接入。
5. **前端技术栈**：建议保留 React + Tailwind/shadcn，不迁 MUI；如果要求与 Cloudreve 完全同组件生态，需要另做取舍。
6. **回收站与分析保留期**：回收站默认 30 天、访问明细默认 30–90 天、IP 只存哈希；需要按隐私和容量要求定值。
7. **移动端同步首期方向**：建议先做单向 `upload_only` 相册备份，再做双向相册/文件夹；是否需要首版就支持双向冲突 UI 需明确。
8. **离线游标保留窗口**：change log 至少要覆盖手机最长可能离线时间（建议先定 30 天），并明确过期后的重新同步体验。

### 16.2 主要风险与缓解

- **范围膨胀**：多用户、WebDAV、视频转码、多云端一起做会拖垮首版。按 M0–M6 切分，每阶段有可运行结果。
- **SQLite 写入竞争**：大文件上传与统计会争抢写锁。使用短事务、批量/异步统计、WAL 和单 Worker 领取；生产多实例使用 PostgreSQL。
- **对象与数据库不一致**：不追求分布式事务，接受“可回收孤儿”，但通过有方向的写入顺序、宽限期 GC 和周期对账保证不丢已发布数据。
- **迁移丢内容**：停写快照 + 流式复制 + 逐文件 hash 校验 + 回滚备份；缺失文件必须显式报告，不能静默忽略。
- **前端一次重写过大**：先建立共享 shell、Query 层和 Explorer，再把图库/代码片替换为投影；避免同时重写所有弹窗和编辑器。
- **同步地基补建困难**：若第一版没有 change log/墓碑/幂等，移动端上线时必然重写写路径。必须在 M0–M1 先固化事件与事务边界，再按 M5 逐步开放协议。

---

## 17. 参考位置

### z-drive

- `app/services/cloud.py`：目录路径、复制、移动、删除、上传、打包、摘要。
- `app/services/cloud_chunk_upload.py`：磁盘 JSON 元数据、分片合并、暂停/恢复。
- `app/services/cloud_share.py`、`app/services/snippet.py`：两套分享与密码实现。
- `app/services/gallery.py`：图片存储、签名、统计与预览同步。
- `app/core/corn.py`、`app/core/http.py`、`app/core/urls.py`、`app/db/session.py`：调度、响应包装、外部 URL、数据库初始化。
- `web/src/App.tsx`、`web/src/components/cloud-page.tsx`、`web/src/components/snippet-page.tsx`、`web/src/components/public-pages.tsx`：前端壳层与主要页面。

### Cloudreve

- `ent/schema/file.go`、`ent/schema/entity.go`：逻辑文件与物理实体分离、引用计数、存储策略。
- `pkg/filemanager/fs`、`pkg/filemanager/manager/upload.go`、`pkg/filemanager/driver`：URI/文件管理器/存储驱动/上传会话。
- `service/explorer/upload.go`：分片校验与并发完成。
- `pkg/queue`、`application/dependency`：持久任务队列与依赖装配。
- frontend 的 `src/App.tsx`、`src/component/Frame/NavBarFrame.tsx`、`src/component/FileManager/Explorer`、`src/component/FileManager/Uploader`：壳层、视图、详情栏和任务中心。

### Cargo

- [Package Layout - The Cargo Book](https://doc.rust-lang.org/cargo/guide/project-layout.html)：默认 lib/bin、`src/bin`、`tests`、`benches`、`examples` 及命名约定。

