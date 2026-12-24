'use strict'

const assert = require('node:assert/strict')
const http = require('node:http')
const test = require('node:test')

const plugin = require('..')

test('registers a PicGo uploader and sends image bytes with Bearer auth', async () => {
  let requestHeaders
  let requestBody
  const server = http.createServer((request, response) => {
    requestHeaders = request.headers
    const chunks = []
    request.on('data', (chunk) => chunks.push(chunk))
    request.on('end', () => {
      requestBody = Buffer.concat(chunks)
      response.setHeader('Content-Type', 'application/json')
      response.end(
        JSON.stringify({
          id: 'img_1',
          url: 'https://drive.example.com/i/FSVo48a2.png',
          extension: 'png',
          content_type: 'image/png',
          size_bytes: 8,
          width: 1,
          height: 1,
        }),
      )
    })
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const address = server.address()

  try {
    let registered
    const ctx = {
      getConfig() {
        return {
          serverUrl: `http://127.0.0.1:${address.port}`,
          token: 'rdi_img_test_token',
        }
      },
      helper: {
        uploader: {
          register(name, uploader) {
            registered = { name, uploader }
          },
        },
      },
      output: [
        {
          fileName: 'pixel.png',
          contentType: 'image/png',
          buffer: Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
        },
      ],
    }
    plugin().register(ctx)
    assert.equal(registered.name, 'rdrive')
    await registered.uploader.handle(ctx)

    assert.equal(requestHeaders.authorization, 'Bearer rdi_img_test_token')
    assert.match(requestHeaders['content-type'], /^multipart\/form-data; boundary=/)
    assert.match(requestBody.toString('latin1'), /name="file"; filename="pixel.png"/)
    assert.equal(ctx.output[0].imgUrl, 'https://drive.example.com/i/FSVo48a2.png')
    assert.equal(ctx.output[0].buffer, undefined)
  } finally {
    await new Promise((resolve) => server.close(resolve))
  }
})
