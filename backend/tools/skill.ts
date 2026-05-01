import type { Tool } from '../types'
import { getStringArg, type ToolHandler } from './base'

export const skillTool: Tool = {
  type: 'function',
  function: {
    name: 'skill',
    description: '加载指定skill的完整说明文档。在执行skill相关任务之前调用此工具获取详细指导。',
    parameters: {
      type: 'object',
      properties: {
        name: {
          type: 'string',
          description: 'skill名称(从可用skills列表中选择)',
        },
      },
      required: ['name'],
    },
  },
}

export const skillTools: Tool[] = [skillTool]
