import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const directory = path.join(root, 'src/i18n/messages')
const chinese = JSON.parse(fs.readFileSync(path.join(directory, 'zh-CN.json'), 'utf8'))
const english = JSON.parse(fs.readFileSync(path.join(directory, 'en.json'), 'utf8'))
const errors = []

for (const key of Object.keys(chinese)) {
  if (!(key in english)) errors.push(`Missing English message: ${key}`)
}
for (const key of Object.keys(english)) {
  if (!(key in chinese)) errors.push(`Unknown Chinese message: ${key}`)
}

function placeholders(template) {
  return [...new Set([...template.matchAll(/\{([A-Za-z0-9_]+)\}/g)].map((match) => match[1]))]
    .sort()
    .join(',')
}

for (const key of Object.keys(chinese)) {
  if (!(key in english)) continue
  if (placeholders(chinese[key]) !== placeholders(english[key])) {
    errors.push(`Placeholder mismatch for ${key}`)
  }
}

function sourceFiles(directory) {
  return fs.readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const full = path.join(directory, entry.name)
    if (entry.isDirectory()) return entry.name === 'i18n' ? [] : sourceFiles(full)
    return /\.tsx?$/.test(entry.name) ? [full] : []
  })
}

const used = new Set()
for (const file of sourceFiles(path.join(root, 'src'))) {
  const source = fs.readFileSync(file, 'utf8')
  for (const match of source.matchAll(/\bt\(\s*'([^']+)'/g)) used.add(match[1])
  for (const match of source.matchAll(/\bt\(\s*"([^"]+)"/g)) used.add(match[1])
}
for (const key of used) {
  if (!(key in chinese)) errors.push(`Unknown message key in source: ${key}`)
}

if (errors.length) {
  console.error(errors.join('\n'))
  process.exit(1)
}
console.log(`i18n ok: ${Object.keys(chinese).length} messages, ${used.size} literal keys referenced`)
