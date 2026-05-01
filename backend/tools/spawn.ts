import path from 'node:path'
import type { Tool } from '../types'
import { getStringArg, getNumberArgOpt, type ToolHandler } from './base'
import bus from '../bus'

export const spawnTool: Tool = {
  type: 'function',
  function: {
    name: 'spawn',
    description: '启动SubAgent子进程独立执行任务,等待完成后返回结果',
    parameters: {
      type: 'object',
      properties: {
        task: {
          type: 'string',
          description: '要执行的任务描述',
        },
        timeout: {
          type: 'number',
          description: '超时时间(毫秒,默认300000即5分钟)',
        },
      },
      required: ['task'],
    },
  },
}

export const spawn: ToolHandler = async (args) => {
  const task = getStringArg(args, 'task')
  const timeout = getNumberArgOpt(args, 'timeout') ?? 300000

  const subAgentPath = path.join(import.meta.dir, '..', 'subAgent.ts')

  return new Promise<string>((resolve) => {
    let settled = false
    let timer: ReturnType<typeof setTimeout>

    const settle = (result: string) => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      resolve(result)
    }

    timer = setTimeout(() => {
      child.kill()
      settle('SubAgent执行超时')
    }, timeout)

    const child = Bun.spawn(['bun', subAgentPath], {
      env: { ...process.env, task },
      ipc(message: any) {
        if (!message || typeof message !== 'object' || !message.status) return

        switch (message.status) {
          case 'complete':
            settle(String(message.result ?? ''))
            child.kill()
            break
          case 'error':
            settle(`SubAgent错误: ${message.error ?? '未知错误'}`)
            child.kill()
            break
          case 'progress':
            if (message.data) {
              bus.emit('Stream', String(message.data))
            }
            break
        }
      },
    })
  })
}

export const spawnTools: Tool[] = [spawnTool]

export const spawnHandlers: Record<string, ToolHandler> = {
  spawn,
}
