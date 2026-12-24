# picgo-plugin-rdrive

把 rdrive 配置为 PicGo 的原生上传器。插件没有第三方运行时依赖，直接使用
`Authorization: Bearer` 调用 rdrive 的图床 API，所以 PicGo GUI、PicGo-Core CLI
以及依赖本机 PicGo 的笔记工具都可以使用。

## 本地安装

```bash
picgo add /absolute/path/to/rdrive/integrations/picgo
picgo use uploader rdrive
```

在 PicGo 的 Rdrive 图床配置中填写：

- 服务地址：例如 `https://drive.example.com`
- 图床 API Token：在 rdrive 的“设置 / 图床接入”中生成

插件只保存 rdrive 的专用图床 Token，不保存账号密码。Token 重置后需要更新这里。

## 直连兼容入口

部分工具允许把 PicGo 服务地址改到远端。将基础地址设为：

```text
https://drive.example.com/api/v1/picgo
```

该入口只接受带文件字节的 `multipart/form-data`，不接受本机路径列表和剪贴板上传。
