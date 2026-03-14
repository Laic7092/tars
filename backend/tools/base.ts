// base.ts - 基础工具类和函数
import { resolve, sep } from 'path'

/**
 * 安全路径解析选项
 */
export interface SafePathOptions {
  /** 安全根目录 */
  safeRoot: string
  /** 是否允许访问根目录本身 */
  allowRoot?: boolean
}

/**
 * 将请求路径解析为安全的绝对路径，防止路径遍历攻击
 */
export function safeResolve(requestedPath: string, options: SafePathOptions): string {
  const { safeRoot, allowRoot = true } = options

  const absolutePath = resolve(safeRoot, requestedPath)

  if (allowRoot && absolutePath === safeRoot) {
    return absolutePath
  }

  if (!absolutePath.startsWith(safeRoot + sep)) {
    throw new Error(`访问被拒绝：路径 "${requestedPath}" 超出允许的根目录`)
  }

  return absolutePath
}

/**
 * 工具执行函数类型 - 统一返回 string
 */
export type ToolHandler = (args: Record<string, unknown>) => Promise<string>

/**
 * 安全地获取字符串参数
 */
export function getStringArg(args: Record<string, unknown>, name: string): string {
  const value = args[name]
  if (typeof value !== 'string') {
    throw new Error(`参数 "${name}" 必须是字符串类型`)
  }
  return value
}

/**
 * 安全地获取数字参数
 */
export function getNumberArg(args: Record<string, unknown>, name: string): number {
  const value = args[name]
  if (typeof value !== 'number') {
    throw new Error(`参数 "${name}" 必须是数字类型`)
  }
  return value
}

/**
 * 安全地获取可选字符串参数
 */
export function getStringArgOpt(args: Record<string, unknown>, name: string): string | undefined {
  const value = args[name]
  if (value === undefined) return undefined
  if (typeof value !== 'string') {
    throw new Error(`参数 "${name}" 必须是字符串类型`)
  }
  return value
}

/**
 * 安全地获取可选数字参数
 */
export function getNumberArgOpt(args: Record<string, unknown>, name: string): number | undefined {
  const value = args[name]
  if (value === undefined) return undefined
  if (typeof value !== 'number') {
    throw new Error(`参数 "${name}" 必须是数字类型`)
  }
  return value
}
