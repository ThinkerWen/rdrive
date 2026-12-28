import type { Plugin } from 'vite'
import ts from 'typescript'

const HAN = /[\u3400-\u9fff]/
const TRANSLATE = '__rdriveT'

function templateKey(node: ts.TemplateExpression): string {
  let key = node.head.text
  node.templateSpans.forEach((span, index) => {
    key += `{${index}}${span.literal.text}`
  })
  return key
}

function isPropertyName(node: ts.StringLiteral): boolean {
  const parent = node.parent
  return (
    (ts.isPropertyAssignment(parent) && parent.name === node) ||
    (ts.isPropertyDeclaration(parent) && parent.name === node) ||
    (ts.isPropertySignature(parent) && parent.name === node) ||
    (ts.isMethodDeclaration(parent) && parent.name === node) ||
    ts.isImportDeclaration(parent) ||
    ts.isExportDeclaration(parent) ||
    ts.isLiteralTypeNode(parent)
  )
}

function isTranslationArgument(node: ts.Node): boolean {
  const parent = node.parent
  if (!parent) return false
  return (
    ts.isCallExpression(parent) &&
    parent.arguments[0] === node &&
    ts.isIdentifier(parent.expression) &&
    (parent.expression.text === 't' || parent.expression.text === TRANSLATE)
  )
}

function localizedJsxText(text: string, factory: ts.NodeFactory): ts.JsxChild | undefined {
  if (!HAN.test(text)) return undefined
  const collapsed = text.replace(/\s+/g, ' ')
  const core = collapsed.trim()
  if (!core) return undefined
  const translated = factory.createCallExpression(
    factory.createIdentifier(TRANSLATE),
    undefined,
    [factory.createStringLiteral(core)],
  )
  const parts: ts.Expression[] = []
  if (collapsed.startsWith(' ')) parts.push(factory.createStringLiteral(' '))
  parts.push(translated)
  if (collapsed.endsWith(' ')) parts.push(factory.createStringLiteral(' '))
  const expression = parts.length === 1
    ? translated
    : factory.createArrayLiteralExpression(parts)
  return factory.createJsxExpression(undefined, expression)
}

function transformSource(source: string, fileName: string): string {
  const sourceFile = ts.createSourceFile(
    fileName,
    source,
    ts.ScriptTarget.Latest,
    true,
    fileName.endsWith('.tsx') ? ts.ScriptKind.TSX : ts.ScriptKind.TS,
  )
  let changed = false

  const result = ts.transform(sourceFile, [
    (context) => {
      const factory = context.factory
      const visit = (node: ts.Node, executable = false): ts.VisitResult<ts.Node> => {
        const insideExecutable = executable || ts.isFunctionLike(node)
        if (ts.isImportDeclaration(node) || ts.isExportDeclaration(node) || ts.isTypeNode(node)) {
          return node
        }
        if (ts.isJsxAttribute(node) && node.initializer && ts.isStringLiteral(node.initializer)) {
          if (insideExecutable && HAN.test(node.initializer.text)) {
            changed = true
            return factory.updateJsxAttribute(
              node,
              node.name,
              factory.createJsxExpression(
                undefined,
                factory.createCallExpression(
                  factory.createIdentifier(TRANSLATE),
                  undefined,
                  [factory.createStringLiteral(node.initializer.text)],
                ),
              ),
            )
          }
          return node
        }
        if (insideExecutable && ts.isJsxText(node)) {
          const replacement = localizedJsxText(node.text, factory)
          if (replacement) {
            changed = true
            return replacement
          }
          return node
        }
        if (isTranslationArgument(node)) return node
        if (insideExecutable && ts.isStringLiteral(node) && HAN.test(node.text) && !isPropertyName(node)) {
          changed = true
          return factory.createCallExpression(
            factory.createIdentifier(TRANSLATE),
            undefined,
            [factory.createStringLiteral(node.text)],
          )
        }
        if (insideExecutable && ts.isNoSubstitutionTemplateLiteral(node) && HAN.test(node.text)) {
          changed = true
          return factory.createCallExpression(
            factory.createIdentifier(TRANSLATE),
            undefined,
            [factory.createStringLiteral(node.text)],
          )
        }
        if (insideExecutable && ts.isTemplateExpression(node)) {
          const key = templateKey(node)
          if (HAN.test(key)) {
            changed = true
            return factory.createCallExpression(
              factory.createIdentifier(TRANSLATE),
              undefined,
              [
                factory.createStringLiteral(key),
                factory.createArrayLiteralExpression(
                  node.templateSpans.map((span) => ts.visitNode(
                    span.expression,
                    (child) => visit(child, insideExecutable),
                  ) as ts.Expression),
                ),
              ],
            )
          }
        }
        return ts.visitEachChild(
          node,
          (child) => visit(child, insideExecutable),
          context,
        )
      }
      return (root) => ts.visitNode(root, (node) => visit(node, false)) as ts.SourceFile
    },
  ], {})

  if (!changed) {
    result.dispose()
    return source
  }
  const printer = ts.createPrinter({ newLine: ts.NewLineKind.LineFeed })
  const printed = printer.printFile(result.transformed[0] as ts.SourceFile)
  result.dispose()
  const injection = `import { t as ${TRANSLATE} } from '@/i18n'\n`
  return injection + printed
}

export function rdriveI18nPlugin(): Plugin {
  return {
    name: 'rdrive-i18n',
    enforce: 'pre',
    transform(code, id) {
      if (!id.match(/\/web\/src\/.*\.tsx?$/) || id.includes('/src/i18n/')) return null
      if (!HAN.test(code)) return null
      const transformed = transformSource(code, id)
      if (transformed === code) return null
      return { code: transformed, map: null }
    },
  }
}
