'use strict'

const crypto = require('node:crypto')
const http = require('node:http')
const https = require('node:https')

const UPLOADER_NAME = 'rdrive'

function uploadEndpoint(serverUrl) {
  const base = String(serverUrl || '').trim().replace(/\/+$/, '')
  if (!base) throw new Error('请先配置 rdrive 服务地址')
  if (base.endsWith('/api/v1/imagebed/upload')) return base
  if (base.endsWith('/api/v1/imagebed')) return `${base}/upload`
  if (base.endsWith('/api/v1')) return `${base}/imagebed/upload`
  return `${base}/api/v1/imagebed/upload`
}

function imageBuffer(image) {
  if (Buffer.isBuffer(image.buffer)) return image.buffer
  if (typeof image.base64Image === 'string') {
    return Buffer.from(image.base64Image, 'base64')
  }
  throw new Error(`无法读取图片 ${image.fileName || ''} 的内容`)
}

function multipartBody(fileName, contentType, bytes, boundary) {
  const safeName = String(fileName || 'image').replace(/[\r\n"]/g, '_')
  const head = Buffer.from(
    `--${boundary}\r\n` +
      `Content-Disposition: form-data; name="file"; filename="${safeName}"\r\n` +
      `Content-Type: ${contentType || 'application/octet-stream'}\r\n\r\n`,
    'utf8',
  )
  const tail = Buffer.from(`\r\n--${boundary}--\r\n`, 'utf8')
  return Buffer.concat([head, bytes, tail])
}

function postBytes(url, headers, body) {
  return new Promise((resolve, reject) => {
    const target = new URL(url)
    const client = target.protocol === 'https:' ? https : http
    const request = client.request(
      target,
      {
        method: 'POST',
        headers: {
          ...headers,
          'Content-Length': body.length,
        },
        timeout: 60_000,
      },
      (response) => {
        const chunks = []
        response.on('data', (chunk) => chunks.push(chunk))
        response.on('end', () => {
          const text = Buffer.concat(chunks).toString('utf8')
          let payload = null
          try {
            payload = text ? JSON.parse(text) : null
          } catch {
            payload = null
          }
          resolve({ status: response.statusCode || 0, payload, text })
        })
      },
    )
    request.on('timeout', () => request.destroy(new Error('rdrive 上传请求超时')))
    request.on('error', reject)
    request.end(body)
  })
}

async function uploadImage(config, image) {
  const bytes = imageBuffer(image)
  const boundary = `----rdrive${crypto.randomBytes(12).toString('hex')}`
  const body = multipartBody(
    image.fileName || 'image',
    image.contentType,
    bytes,
    boundary,
  )
  const headers = {
    Authorization: `Bearer ${config.token}`,
    'Content-Type': `multipart/form-data; boundary=${boundary}`,
    'Idempotency-Key': crypto.randomUUID(),
    'User-Agent': 'picgo-plugin-rdrive/0.1.0',
  }
  const endpoint = uploadEndpoint(config.serverUrl)
  let result = await postBytes(endpoint, headers, body)
  if (result.status >= 500) {
    result = await postBytes(endpoint, headers, body)
  }
  if (result.status < 200 || result.status >= 300) {
    const message =
      result.payload?.error?.message ||
      result.payload?.message ||
      result.text ||
      `HTTP ${result.status}`
    throw new Error(`rdrive 上传失败：${message}`)
  }
  if (!result.payload?.url) {
    throw new Error('rdrive 返回了无效的上传响应')
  }
  return result.payload
}

async function handle(ctx) {
  const config = ctx.getConfig('picBed.rdrive') || {}
  if (!String(config.serverUrl || '').trim()) {
    throw new Error('请先配置 rdrive 服务地址')
  }
  if (!String(config.token || '').trim()) {
    throw new Error('请先在 rdrive 设置中生成图床 Token')
  }
  for (const image of ctx.output) {
    const uploaded = await uploadImage(config, image)
    image.imgUrl = uploaded.url
    image.extname = `.${uploaded.extension}`
    image.contentType = uploaded.content_type
    image.size = uploaded.size_bytes
    image.width = uploaded.width || image.width
    image.height = uploaded.height || image.height
    delete image.buffer
    delete image.base64Image
  }
  return ctx
}

function config(ctx) {
  const current = ctx.getConfig('picBed.rdrive') || {}
  return [
    {
      name: 'serverUrl',
      type: 'input',
      alias: 'rdrive 服务地址',
      message: '例如 https://drive.example.com',
      default: current.serverUrl || '',
      required: true,
    },
    {
      name: 'token',
      type: 'password',
      alias: '图床 API Token',
      message: '在 rdrive 设置 / 图床接入中生成',
      default: current.token || '',
      required: true,
    },
  ]
}

module.exports = () => ({
  register(ctx) {
    ctx.helper.uploader.register(UPLOADER_NAME, {
      get name() {
        return 'Rdrive 图床'
      },
      handle,
      config,
    })
  },
})
