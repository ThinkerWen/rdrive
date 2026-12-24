# PicGo 兼容与原生图床 API 设计

状态：核心链路已实现，媒体安全增强仍在后续阶段

当前实现包含作用域图床 Token、密码再验证与即时重置、原生单图上传、幂等键、
`/i/{slug}.{ext}` 不可变短链、PicGo HTTP 兼容入口和独立上传器插件。当前仅发布
PNG、JPEG、GIF、WebP、AVIF 原始字节；HEIC 浏览器副本、公开副本元数据清理和
按需图片变换尚未实现，不能把本节后续内容视为已经完全上线。

## 1. 结论

不建议让 rdrive 假装成 PicGo 本机服务。PicGo 是运行在用户电脑上的上传器，笔记软件通常只认识三种入口：PicGo CLI、`127.0.0.1:36677` 的本地服务，或某个具体软件自带的 PicGo 适配。远程图床并不是 PicGo 的标准协议。

更通用、也更稳定的分层是：

1. rdrive 提供独立的原生图床 API，使用作用域 API Token 鉴权。
2. 提供一个很薄的 PicGo 上传器插件 `picgo-plugin-rdrive`。PicGo GUI、CLI、PicGo 本地服务，以及通过它们上传的 Quiet、Obsidian、Typora 等软件都不需要改动。
3. 对能够修改“PicGo 服务地址”且会发送文件字节的客户端，提供一个隔离的 PicGo HTTP 兼容入口。它是适配器，不是 rdrive 的核心协议。

图床数据和网盘文件使用同一套上传、去重、元数据、缩略图和本地/S3 存储能力，不另建一套文件系统。

## 2. 为什么不直接实现一个 `/upload`

PicGo 的常见调用链是：

```text
笔记软件 -> 本机 PicGo -> picgo-plugin-rdrive -> rdrive
```

而不是：

```text
笔记软件 -> rdrive
```

PicGo-Core 较新版本的本机服务支持 `multipart/form-data` 的 `files` 字段，但传统调用仍常发送 `{ "list": ["/本机/绝对路径/a.png"] }`。远程服务器无法读取调用者电脑上的路径，空请求还代表“上传剪贴板”。这些是桌面程序语义，不适合直接放进服务端 API。

因此兼容分两层：

- **完整兼容**：PicGo 插件。它拿到的是文件字节，适用于新旧 PicGo 和所有依赖 PicGo 的笔记软件。
- **有限直连兼容**：`POST /api/v1/picgo/upload`。只接受 `multipart/form-data` 的文件字节，返回 PicGo 形状的响应；本地路径、剪贴板和在本机写临时文件等语义一律不支持，并明确报错。

原生工具如果支持“自定义 HTTP 图片上传”，可以直接调用 rdrive 图床 API，但不能假设所有 PicGo 笔记软件都能这样配置，因为各家的表单字段和鉴权方式并不统一。

## 3. 鉴权设计

### 3.1 三种凭据不能混用

| 凭据 | 用途 | 生命周期 | 图床 API |
| --- | --- | --- | --- |
| 浏览器会话 | 登录 Web 工作台 | 可过期、可注销 | 不接受 Cookie |
| 登录访问令牌 | 账号密码登录后的 `Authorization: Bearer` | 有期限，可注销 | 接受 |
| 图床 API Token | 配置 PicGo 等长期集成 | 独立创建、限定作用域、可立即重置 | 接受 |

已有同步设备凭据只服务设备配对与同步，不应顺带获得图床权限。

账号密码用于换取访问令牌，不在每次上传时发送密码。图床 API 只从 `Authorization: Bearer ...` 读取凭据，不读取 Cookie、URL 查询参数或 `Authorization: Basic`，这样不会引入浏览器 CSRF，也不会把密码放进代理日志。

```http
POST /api/v1/auth/login
Content-Type: application/json

{"username":"demo","password":"..."}
```

登录成功后返回短期访问令牌。PicGo 插件支持用账号密码登录一次，但只保存返回的令牌，不保存密码。长期使用仍推荐设置页生成的 API Token，因为它可以单独撤销，且只拥有图床上传权限。

### 3.2 图床 API Token

Token 使用高熵随机值，例如：

```text
rdi_img_<key-id>_<256-bit-secret>
```

数据库只保存 `key-id`、前缀和密钥摘要，不保存明文。鉴权时先按 `key-id` 查找，再做常量时间摘要比较。Token 不放在 JWT 中，否则重置后旧值在过期前仍然有效。

首个版本只定义一个最小作用域：

```text
imagebed:upload
```

它只允许上传图片并得到公开地址，不能列出网盘、读取其他文件、创建普通分享或删除文件。图片管理操作使用浏览器会话；以后需要自动化管理时再加 `imagebed:manage`，不要用 `drive:*`。

每个用户可以有多条命名 Token，默认提供一条“PicGo 图床”。后端按多条设计，设置页首版可以只展示这一条，后续不需要迁移数据模型。

### 3.3 设置页的查看与重置

图床功能默认关闭，设置页“图床”区域提供总开关；开启后侧边栏显示“图床”标签，可上传、复制短链/ Markdown 和管理公开图片，关闭后标签隐藏且所有图床接口与公开短链立即不可访问。开启状态下设置页展示：

- 图床 API 基地址和上传地址；
- Token 名称、前缀/尾号、作用域、创建时间、最后使用时间和状态；
- 复制 `Authorization: Bearer ...` 的入口；
- 重置和复制新 Token 的入口；
- 根目录、公开地址等接入参数。

安全上不保留可反复查看的明文 Token。所谓“查看”是查看授权状态和指纹；创建或重置后明文只显示一次，复制后页面刷新就不再可取回。重置要求再次验证当前账号密码，提交成功后旧 Token 立即失效，然后只展示一次新值。

如果需要“以后还能再次看到原 Token”，只能把明文或可解密副本存起来，这会扩大数据库泄露后的损失。图床 Token 的重置成本很低，不建议提供该能力。若产品上必须提供，也应使用独立主密钥加密、再次验证身份后短时揭示，而不是直接存明文。

同步设备、登录会话和图床 Token 分开撤销。重置图床 Token 不会把用户从 Web 工作台或手机同步端踢下线。

### 3.4 验证结果

- 缺失、过期、已撤销或格式错误：`401`，统一错误信息。
- Token 有效但缺少作用域：`403 insufficient_scope`。
- 创建或重置后不依赖进程内缓存；每次请求以数据库状态为准，确保旧值立即失效。
- `last_used_at` 最后使用时间按分钟节流更新，避免每次取图都写 SQLite。
- 审计记录创建、重置和撤销事件，不记录明文 Token。

## 4. 原生图床 API

### 4.1 上传接口

```http
POST /api/v1/imagebed/upload
Authorization: Bearer rdi_img_...
Content-Type: multipart/form-data
Idempotency-Key: 客户端生成的 UUID
```

表单只有一个图片字段 `file`，以及两个可选项：

- `folder`：Token 允许范围内的相对子目录；
- `expires_at`：只在确实需要临时图片时使用。

首版一次只上传一个文件。PicGo 本来就按文件逐个调用上传器，批量上传由 PicGo 或调用方并发完成；单文件请求让进度、错误和重试语义更清楚。

成功响应：

```json
{
  "id": "img_...",
  "name": "screenshot.png",
  "content_type": "image/png",
  "size": 18234,
  "width": 1440,
  "height": 900,
  "url": "https://files.example.com/i/FSVo48a2.png",
  "markdown": "![screenshot](https://files.example.com/i/FSVo48a2.png)",
  "expires_at": null,
  "deduplicated": false
}
```

响应不暴露内部节点 ID、对象存储 key、存储模式或本地路径。错误沿用项目现有的 `{ "error": { "code", "message" } }` 形状，并区分：

- `invalid_image`
- `image_too_large`
- `unsupported_image_type`
- `folder_not_allowed`
- `quota_exceeded`
- `storage_unavailable`
- `idempotency_conflict`

`Idempotency-Key` 在账号和接口范围内保存一段时间。相同 key、相同内容的重试返回第一次的结果；相同 key、不同内容返回 `409`。它能处理“服务器已保存但客户端超时”的情况，不能只依赖内容哈希。

### 4.2 公开图片地址

```text
GET /i/{slug}.{ext}
```

例如：

```text
https://drive.example.com/i/FSVo48a2.png
```

`slug` 是不可枚举的随机短码，URL 中不再带原文件名。这样链接短、无需处理中文和空格，也不会把“身份证.png”之类可能敏感的文件名公开到笔记和网页里。原文件名仍保存在网盘节点中，只用于内部管理。

扩展名是这份公开表示的规范后缀，不是查找依据。数据库按 `slug` 精确定位，再校验请求后缀与发布记录；实际 `Content-Type` 来自发布记录和文件内容，不能相信 URL 后缀。生成的链接必须原样使用，不额外提供无后缀或错误后缀的别名，避免同一张图片产生多个缓存键。

新短码使用密码学安全随机数生成，默认 10 位 Base62 字符。它比是否“难以猜中”更重要的是避免碰撞；短码的用途是缩短 URL，不是访问控制，公开图片本来就可以被转发。数据库对 `slug` 做全局唯一约束，插入碰撞时重新生成。不能根据文件名、内容哈希或递增 ID 生成短码，否则会泄露内容和文件之间的关系。

短码区分大小写，数据库比较和路由都不能转成小写。内容一旦生成，短码、扩展名和对应字节永远不变。图片不通过分享链接接口提供，因为分享链接带密码、访问授权、计数和附件下载语义，不适合长期缓存的图片 URL。

公开响应：

- `Content-Disposition: inline`；
- 正确的 `Content-Type`、`Content-Length`、`ETag`；
- `X-Content-Type-Options: nosniff`；
- `Cache-Control: public, max-age=31536000, immutable`。

“不可变”是缓存正确性的基础，也意味着删除、设为私有或到期无法收回已经被 CDN、代理和浏览器缓存的副本。需要严格撤回的图片应使用短期签名地址，默认公开图床则接受这一限制并在删除时立即撤销源站访问。

公开图片不更新文件访问计数。浏览量若以后需要，应异步汇总，不能把一次 SQLite 写操作加到每张图片的 `GET` 热路径上。

### 4.3 表示形式与安全

图床发布的是文件的一种“公开表示”，不总是原始字节：

- JPEG、PNG、WebP、AVIF、GIF 等浏览器可显示格式通常直接使用原图，动图保留动画。
- HEIC 上传后，公开地址使用预生成的 JPEG 或 WebP 副本，扩展名与实际响应格式一致；原图仍保存在网盘。
- 默认移除公开副本中的 EXIF、XMP、IPTC 等元数据，尤其是 GPS 和作者信息。网盘里的原文件不变。用户需要保留元数据时应由服务端显式许可，而不是默认公开。
- SVG 默认禁止上传到图床，因为它可以携带脚本并突破“图片是静态资源”的假设。
- 类型由文件魔数和解码结果判断，不相信客户端声明的 MIME 和后缀；同时限制文件大小与解码后的像素数，防止图片解压炸弹。

“原图直出”和“浏览器兼容副本”是两种表示策略。上传时就要确定公开表示的格式，所以 HEIC 可能得到 `/i/FSVo48a2.jpg`，如果直接发布原图则仍保持 `.heic`。以后增加缩放、WebP/AVIF 转换时，应使用新短码和新后缀生成新的不可变 URL，不能在原 URL 上替换内容。

### 4.4 存储、目录和去重

图床上传复用现有的暂存上传、校验、元数据解析、缩略图、Blob 去重和存储路由。请求体流式写入暂存位置，不把整个文件读进内存；本地盘和上游 S3 使用同一个用例，不为图床单独判断存储后端。

默认保存到配置的“图床”根目录，例如 `/图床/{yyyy}/{MM}`。Token 可以限定到一个根目录及子目录，客户端不能通过 `folder` 逃逸。文件名只做清理和保留扩展名，冲突时自动加后缀，不覆盖旧文件。

内容去重必须限制在同一个用户、同一个图床命名空间和公开范围内：

- 相同内容可以共享 Blob，不重复占用本地盘或 S3；
- 重传相同图片可以复用已有图片记录和 URL，并返回 `deduplicated: true`；
- 不能因为私密空间或另一个目录里已有相同哈希，就把它的文件公开出来；
- 已有图片已到期或取消发布时，只复用底层文件，再创建新的公开记录。

### 4.5 域名与反向代理

公开域名必须来自服务端配置的 `public_base_url`，不能根据请求的 `Host` 头临时拼接，否则可能产生缓存投毒和错误链接。反向代理必须让 `/i/` 直接到后端，不能被前端 SPA 回退接管；静态代理也不能覆盖 `Content-Type` 和缓存头。

## 5. PicGo 兼容层

### 5.1 正式插件

仓库外单独的 npm 包 `picgo-plugin-rdrive` 实现 PicGo 上传器接口：

```text
picgo add picgo-plugin-rdrive
```

配置项只有服务地址、图床 Token 和一个可选的允许目录。插件也可以提供一次性的账号密码登录按钮，但只保存登录返回的令牌。

上传时插件读取 PicGo 给它的输入文件，以 `multipart/form-data` 调用原生图床 API，把结果映射回 `imgUrl`、`fileName`、`contentType`、`size`、`width` 和 `height`。网络超时使用同一个 `Idempotency-Key` 重试；401、413、415、429 和 5xx 返回可读的 PicGo 错误，而不是笼统的“上传失败”。

PicGo 配置文件本身可能以明文保存 Token，文档应提示使用专用图床 Token，不要填写主账号密码。支持系统钥匙串作为存储位置只能作为插件增强，不能假设 PicGo 所有运行方式都提供钥匙串。

### 5.2 可选的 PicGo HTTP 兼容入口

为了支持把“PicGo 服务地址”直接改到远端的客户端，增加独立路由：

```text
POST /api/v1/picgo/upload
POST /api/v1/picgo/heartbeat
```

`upload` 只支持 `multipart/form-data`，重复的 `files` 字段直接包含文件，返回：

```json
{
  "success": true,
  "result": ["https://files.example.com/i/..."],
  "items": [
    {
      "imgUrl": "https://files.example.com/i/...",
      "fileName": "a.png",
      "contentType": "image/png"
    }
  ]
}
```

该入口只接受图床 Token，不接受 Cookie、本地路径列表、空请求剪贴板或 `uploader/configName/configId`。客户端需要把基地址设为 `https://host/api/v1/picgo`，因此它只适用于允许修改完整服务地址的工具。旧客户端如果发送本地路径 JSON，应返回明确的“不支持远程本机路径”，不能静默当成功。

兼容入口只做协议翻译，内部仍调用同一个 `ImagebedService`。PicGo 的字段或状态码变化不会进入网盘领域模型。

## 6. 代码结构与职责

继续遵守当前 Rust workspace 的依赖方向，不先增加新的顶层服务：

| 位置 | 职责 |
| --- | --- |
| `rdrive-domain` | API Token、图片发布记录、公开策略等纯类型与规则 |
| `rdrive-application` | `ImagebedService`：上传、发布、撤销、去重的用例编排 |
| `rdrive-infra` | Token 摘要存取、图片发布索引、SQLite 迁移和对象存储适配 |
| `rdrive-http` | Bearer 提取、Multipart 流式接收、原生 API、`/i` 和 PicGo 协议适配 |
| `integrations/picgo` | 独立发布的 Node.js PicGo 上传器插件，不进入 Rust 构建 |

主要使用组合而不是复杂继承：

- **Facade**：`ImagebedService` 对 HTTP 层只暴露上传和发布用例，内部组合现有上传、文件、媒体派生和存储能力。
- **Strategy**：认证策略解析“登录令牌/API Token”为统一主体；公开表示策略决定原图还是兼容副本。
- **Adapter**：PicGo HTTP 兼容入口只转换请求和响应；媒体派生、本地盘和 S3 继续使用已有端口。
- **Ports & Adapters**：应用层不依赖 Axum、SQLite 或 S3 SDK。

不建议为了“设计模式”再拆很多 crate。只有当 PicGo 或图床逻辑需要被另一个可执行程序复用时，才把 `ImagebedService` 提升成独立 crate。

## 7. 数据模型

新增两张表即可，不改现有文件、上传和分享模型。

### `api_tokens`

- `id`、`owner_id`、`name`
- `purpose`，首版为 `imagebed`
- `key_id`、`secret_hash`、`display_prefix`
- `scopes`
- `created_at`、`last_used_at`、`expires_at`、`revoked_at`

`secret_hash` 只用于校验；`key_id` 只用于高效定位。二者都不等于 Token。

### `image_publications`

- `id`、`owner_id`、`node_id`
- `slug`、`extension`、`representation`
- `content_type`、`size_bytes`
- `visibility`、`expires_at`、`revoked_at`
- `created_at`

发布记录指向文件节点和某个公开表示。它不复制大文件，也不把“图片是否公开、是否到期”塞进通用文件表。文件移入回收站、被删除或移出允许公开的范围时，发布记录必须一起失效。

文件节点和 Blob 仍保持不可变；同名覆盖通过新节点或新 Blob 表示。这样旧图片 URL 不会悄悄换成另一张图的内容。

`slug` 在整张表中唯一，而不是只在用户内唯一，因为公开请求没有账号上下文。短码来源和格式不是主键的一部分，迁移导入的旧 zdrive 短码即使长度、字符集或大小写与新建规则不同，也应原样保存。

### 从 zdrive 迁移

历史图片必须保留原来的短码、大小写和后缀，不能重新生成：

```text
旧：https://drive.404fix.cn/i/FSVo48a2.png
新：https://drive.404fix.cn/i/FSVo48a2.png
```

只要沿用原域名，并把旧图片的短码和实际格式导入发布表，已有笔记和页面中的图片地址就不需要改写。导入时发生短码冲突必须停止并报告，不能给其中一张换码，否则其中一条历史链接会失效。

短路径只保证路径不变，不保证域名自动迁移。更换域名时还需要保留旧域名的 DNS 和反向代理，把旧地址 `301` 到相同路径的新域名，或者让旧域名直接由新服务响应。若旧图片原本带不准确的后缀，应连同当前实际格式一起评估；不能把一个 `.png` 链接悄悄改为返回 WebP。

## 8. 设置页信息架构

设置页分为“存储”和“图床”两个独立区域。后者包含：

1. **功能开关**：默认关闭；关闭时只保留开关，不展示接入配置，侧边栏隐藏“图床”标签。
2. **连接信息**：API 基地址、上传地址、公开图片域名。
3. **授权**：Token 指纹、权限、最后使用时间、重置按钮。新 Token 只在重置成功后的对话框中显示一次。
4. **PicGo 接入**：兼容入口地址。

页面不显示明文 Token 的持久副本，不把 Token 放进可分享链接或浏览器存储。每次重置都明确提示会立刻影响所有使用旧值的 PicGo 和笔记工具。

## 9. 实施顺序与验收

### 第一阶段：鉴权与原生 API

- 新增作用域 Token、重置、最后使用时间和密码再验证。
- 完成流式单文件上传、幂等重试、目录限制、去重边界和响应模型。
- 登录令牌与图床 Token 都能通过 Bearer 验证，Cookie 和设备凭据不能。

验收重点：重置后旧 Token 立即返回 401；私有空间或跨用户内容不会因哈希相同而被公开；相同幂等键重试不会生成两张图片。

### 第二阶段：公开图片与设置页

- 完成 `/i/{slug}.{ext}`、全局短码、不可变缓存、inline、ETag 和撤销。
- 增加公开表示，默认清理敏感元数据，HEIC 返回浏览器兼容副本。
- 设置页提供图床接入与一次性 Token 展示。

验收重点：删除或到期后源站立即失效；公开副本不含 GPS；缓存行为与文档一致；本地盘和 S3 模式行为一致；zdrive 迁移后旧短码和旧链接原样可访问。

### 第三阶段：PicGo

- 先发布插件并验证 PicGo GUI、CLI 和本地服务。
- 再按真实客户端需求决定是否启用 `/api/v1/picgo` 兼容入口。

验收重点：Quiet 等软件保持原有 PicGo 配置方式不变即可上传；超时重试不产生重复；账号密码登录不落盘密码；旧客户端发送本地路径时得到明确、可诊断的错误。
