// web.ts - 网络请求工具
import { $ } from 'bun'
import type { Tool } from '../types'
import { getStringArg, getNumberArgOpt } from './base'

/**
 * Web 内容抓取工具定义
 */
export const webFetchTool: Tool = {
  type: 'function',
  function: {
    name: 'webFetch',
    description: '从指定 URL 抓取网页内容并提取信息。使用 AI 模型分析页面内容并返回相关结果。',
    parameters: {
      type: 'object',
      properties: {
        url: {
          type: 'string',
          description: '要抓取的网页 URL',
        },
        prompt: {
          type: 'string',
          description: '用于提取内容的提示词，描述想要从页面获取什么信息',
        },
      },
      required: ['url', 'prompt'],
    },
  },
}

/**
 * Web 搜索工具定义
 */
export const webSearchTool: Tool = {
  type: 'function',
  function: {
    name: 'webSearch',
    description: '在互联网上搜索信息。返回搜索结果列表，包含标题、摘要和链接。',
    parameters: {
      type: 'object',
      properties: {
        query: {
          type: 'string',
          description: '搜索关键词或查询内容',
        },
        limit: {
          type: 'number',
          description: '返回结果数量限制（可选，默认 5）',
        },
      },
      required: ['query'],
    },
  },
}

// ---------- 工具实现 ----------

/**
 * 实现 webFetch：抓取网页内容
 */
export async function webFetch(args: Record<string, unknown>): Promise<string> {
  try {
    const url = getStringArg(args, 'url')
    const prompt = getStringArg(args, 'prompt')

    const response = await fetch(url, {
      headers: {
        'User-Agent': 'tars-agent/1.0',
      },
    })
    const html = await response.text()
    const text = html
      .replace(/<script[^>]*>[\s\S]*?<\/script>/gi, '')
      .replace(/<style[^>]*>[\s\S]*?<\/style>/gi, '')
      .replace(/<[^>]+>/g, '\n')
      .replace(/\s+/g, ' ')
      .trim()
    return text.slice(0, 5000) + (text.length > 5000 ? '\n...(内容已截断)' : '')
  } catch (error: any) {
    return `抓取网页失败：${error.message}`
  }
}

/**
 * 实现 webSearch：搜索网络
 */
export async function webSearch(args: Record<string, unknown>): Promise<string> {
  try {
    const query = getStringArg(args, 'query')
    const limit = getNumberArgOpt(args, 'limit') ?? 5

    // 尝试使用内置的 web_search 工具
    try {
      // @ts-ignore - 动态导入，可能不存在
      const { web_search } = await import('qwen-code')
      const result = await web_search(query)

      if (typeof result === 'string') {
        return result
      }

      if (Array.isArray(result)) {
        const formatted = result
          .slice(0, limit)
          .map((r: any, i: number) => {
            return `[${i + 1}] ${r.title || '无标题'}\n    ${r.content || r.snippet || '无摘要'}\n    链接：${r.url || r.link || '无链接'}`
          })
          .join('\n\n')
        return formatted || '未找到相关结果'
      }

      return String(result)
    } catch {
      // 降级提示
      return `搜索功能需要 web_search 支持，当前环境不可用。\n搜索查询：${query}`
    }
  } catch (error: any) {
    return `搜索失败：${error.message}`
  }
}

// ---------- 导出 ----------

/** 所有 Web 工具定义 */
export const webTools: Tool[] = [webFetchTool, webSearchTool]

/** Web 工具处理函数映射 */
export const webHandlers: Record<string, import('./base').ToolHandler> = {
  webFetch,
  webSearch,
}
