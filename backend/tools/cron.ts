import type { Tool } from '../types'

export const cronAddTool: Tool = {
  type: 'function',
  function: {
    name: 'cron_add',
    description: '创建定时任务,在指定时间间隔执行任务。expression格式: "every N minutes|hours|days",例如"every 30 minutes"',
    parameters: {
      type: 'object',
      properties: {
        expression: {
          type: 'string',
          description: '时间表达式,例如:"every 30 minutes","every 1 hour","every 1 day"',
        },
        task: {
          type: 'string',
          description: '要执行的任务描述',
        },
        recurring: {
          type: 'boolean',
          description: '是否循环执行(默认true,false为一次性)',
        },
      },
      required: ['expression', 'task'],
    },
  },
}

export const cronListTool: Tool = {
  type: 'function',
  function: {
    name: 'cron_list',
    description: '列出所有已创建的定时任务',
    parameters: { type: 'object', properties: {} },
  },
}

export const cronRemoveTool: Tool = {
  type: 'function',
  function: {
    name: 'cron_remove',
    description: '删除指定的定时任务',
    parameters: {
      type: 'object',
      properties: {
        id: { type: 'string', description: '任务ID(从cron_list获取)' },
      },
      required: ['id'],
    },
  },
}

export const cronTools: Tool[] = [cronAddTool, cronListTool, cronRemoveTool]
