// registry.ts - 工具注册表
import type { Tool } from '../types'
import type { ToolHandler } from './base'
import { fsTools, fsHandlers } from './fs'
import { shellTools, shellHandlers } from './shell'
import { webTools, webHandlers } from './web'
import { spawnTools, spawnHandlers } from './spawn'
import { cronTools } from './cron'
import { skillTools } from './skill'

/**
 * 工具注册表类
 *
 * 管理所有可用工具的定义和处理函数
 */
export class ToolRegistry {
  private tools: Tool[] = []
  private handlers: Record<string, ToolHandler> = {}

  constructor() {
    // 注册所有内置工具
    this.registerTools(fsTools, fsHandlers)
    this.registerTools(shellTools, shellHandlers)
    this.registerTools(webTools, webHandlers)
    this.registerTools(spawnTools, spawnHandlers)
    this.registerTools(cronTools, {})
    this.registerTools(skillTools, {})
  }

  /**
   * 注册一组工具
   * @param toolDefs 工具定义数组
   * @param toolHandlers 工具处理函数映射
   */
  registerTools(toolDefs: Tool[], toolHandlers: Record<string, ToolHandler>): void {
    const existing = new Set(this.tools.map((t) => t.function.name))
    for (const tool of toolDefs) {
      if (!existing.has(tool.function.name)) {
        this.tools.push(tool)
      }
    }
    for (const [name, handler] of Object.entries(toolHandlers)) {
      this.handlers[name] = handler
    }
  }

  /**
   * 获取所有工具定义（用于传递给 AI 接口）
   */
  getAllTools(): Tool[] {
    return [...this.tools]
  }

  /**
   * 根据工具名称获取处理函数
   * @param name 工具名称
   * @returns 工具处理函数，如果不存在则返回 undefined
   */
  getHandler(name: string): ToolHandler | undefined {
    return this.handlers[name]
  }

  /**
   * 检查工具是否存在
   * @param name 工具名称
   */
  hasTool(name: string): boolean {
    return name in this.handlers
  }

  /**
   * 执行工具调用
   * @param name 工具名称
   * @param args 工具参数
   * @returns 执行结果字符串
   * @throws 如果工具不存在
   */
  async execute(name: string, args: Record<string, unknown>): Promise<string> {
    const handler = this.getHandler(name)
    if (!handler) {
      return `错误：未知工具 "${name}"`
    }
    try {
      return await handler(args)
    } catch (error: any) {
      return `工具执行失败：${error.message}`
    }
  }
}

/**
 * 创建默认工具注册表实例
 */
export function createDefaultRegistry(): ToolRegistry {
  return new ToolRegistry()
}
