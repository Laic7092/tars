// shell.ts - Shell 命令执行工具
import { $ } from 'bun'
import { WORKSPACE_PATH } from '../config'
import type { Tool } from '../types'
import { getStringArg, getStringArgOpt, getNumberArgOpt } from './base'
/**
 * 执行 Shell 命令工具定义
 */
export const execTool: Tool = {
  type: 'function',
  function: {
    name: 'exec',
    description: 'bash-like shell, supporting redirection, pipes, environment variables and more.',
    parameters: {
      type: 'object',
      properties: {
        command: {
          type: 'string',
          description: '要执行的 Shell 命令',
        },
        // cwd: {
        //   type: 'string',
        //   description: '命令执行的工作目录（可选，默认为当前目录）',
        // },
        timeout: {
          type: 'number',
          description: '命令执行超时时间（毫秒，可选，默认 60000）',
        },
      },
      required: ['command'],
    },
  },
}

// ---------- 工具实现 ----------

/**
 * 实现 exec：执行 Shell 命令
 */
export async function exec(args: Record<string, unknown>): Promise<string> {
  try {
    const command = getStringArg(args, 'command')
    const cwd = getStringArgOpt(args, 'cwd') || WORKSPACE_PATH
    const timeout = getNumberArgOpt(args, 'timeout') ?? 30000

    const result = await Promise.race([
      $`${command}`.cwd(cwd).text(),
      new Promise<string>((_) => {
        setTimeout(() => {
          _(`命令执行超时（${timeout}ms）`)
        }, timeout)
      }),
    ])
    return result || '命令执行成功（无输出）'
  } catch (error: any) {
    if (error.exitCode !== undefined) {
      return `命令执行失败（退出码：${error.exitCode}）\n${error.stdout ?? ''}\n${error.stderr ?? ''}`
    }
    return `命令执行失败：${error.message}`
  }
}

// ---------- 导出 ----------

/** 所有 Shell 工具定义 */
export const shellTools: Tool[] = [execTool]

/** Shell 工具处理函数映射 */
export const shellHandlers: Record<string, import('./base').ToolHandler> = {
  exec,
}
