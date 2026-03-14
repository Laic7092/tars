// fs.ts - 文件系统工具
import { readdir } from 'node:fs/promises'
import type { Tool } from '../types'
import { safeResolve, getStringArg } from './base'
import { WORKSPACE_PATH } from '../config'

const SAFE_ROOT = WORKSPACE_PATH

/**
 * 读取文件工具定义
 */
export const fsReadTool: Tool = {
  type: 'function',
  function: {
    name: 'fsRead',
    description: '读取指定文本文件的全部内容',
    parameters: {
      type: 'object',
      properties: {
        filePath: {
          type: 'string',
          description: '文件的相对或绝对路径',
        },
      },
      required: ['filePath'],
    },
  },
}

/**
 * 列出目录工具定义
 */
export const fsListDirTool: Tool = {
  type: 'function',
  function: {
    name: 'fsListDir',
    description: '列出指定目录下的文件和子目录名称',
    parameters: {
      type: 'object',
      properties: {
        dirPath: {
          type: 'string',
          description: '目录的相对或绝对路径',
        },
      },
      required: ['dirPath'],
    },
  },
}

/**
 * 写入文件工具定义
 */
export const fsWriteTool: Tool = {
  type: 'function',
  function: {
    name: 'fsWrite',
    description: '向指定文件写入内容。如果文件不存在则创建，存在则覆盖。',
    parameters: {
      type: 'object',
      properties: {
        filePath: {
          type: 'string',
          description: '文件的相对或绝对路径',
        },
        content: {
          type: 'string',
          description: '要写入的文件内容',
        },
      },
      required: ['filePath', 'content'],
    },
  },
}

/**
 * 编辑文件工具定义 - 支持行级编辑
 */
export const fsEditTool: Tool = {
  type: 'function',
  function: {
    name: 'fsEdit',
    description: '编辑文件的指定行内容。支持替换、插入、删除操作。',
    parameters: {
      type: 'object',
      properties: {
        filePath: {
          type: 'string',
          description: '文件的相对或绝对路径',
        },
        startLine: {
          type: 'number',
          description: '起始行号（从 1 开始）',
        },
        endLine: {
          type: 'number',
          description: '结束行号（包含此行，从 1 开始）',
        },
        newContent: {
          type: 'string',
          description: '要插入的新内容（多行用换行符分隔）',
        },
      },
      required: ['filePath', 'startLine', 'endLine', 'newContent'],
    },
  },
}

/**
 * 读取文件信息工具定义
 */
export const fsStatTool: Tool = {
  type: 'function',
  function: {
    name: 'fsStat',
    description: '获取文件或目录的元信息（大小、修改时间等）。',
    parameters: {
      type: 'object',
      properties: {
        path: {
          type: 'string',
          description: '文件或目录的相对或绝对路径',
        },
      },
      required: ['path'],
    },
  },
}

// ---------- 工具实现 ----------

/**
 * 实现 fsRead：读取文件内容
 */
export async function fsRead(args: Record<string, unknown>): Promise<string> {
  try {
    const filePath = getStringArg(args, 'filePath')
    const safePath = safeResolve(filePath, { safeRoot: SAFE_ROOT })
    const file = Bun.file(safePath)
    const exists = await file.exists()
    if (!exists) {
      return `文件不存在：${filePath}`
    }
    const content = await file.text()
    return content
  } catch (error: any) {
    return `读取文件失败：${error.message}`
  }
}

/**
 * 实现 fsListDir：列出目录内容
 */
export async function fsListDir(args: Record<string, unknown>): Promise<string> {
  try {
    const dirPath = getStringArg(args, 'dirPath')
    const safePath = safeResolve(dirPath, { safeRoot: SAFE_ROOT })
    const entries = await readdir(safePath, { withFileTypes: true })
    if (entries.length === 0) {
      return '目录为空'
    }
    return entries.map((e) => (e.isDirectory() ? `${e.name}/` : e.name)).join('\n')
  } catch (error: any) {
    return `列出目录失败：${error.message}`
  }
}

/**
 * 实现 fsWrite：写入文件
 */
export async function fsWrite(args: Record<string, unknown>): Promise<string> {
  try {
    const filePath = getStringArg(args, 'filePath')
    const content = getStringArg(args, 'content')
    const safePath = safeResolve(filePath, { safeRoot: SAFE_ROOT })
    const file = Bun.file(safePath)
    await Bun.write(file, content)
    return `文件已写入：${filePath}`
  } catch (error: any) {
    return `写入文件失败：${error.message}`
  }
}

/**
 * 实现 fsEdit：编辑文件指定行
 */
export async function fsEdit(args: Record<string, unknown>): Promise<string> {
  try {
    const filePath = getStringArg(args, 'filePath')
    const startLine = Number(args.startLine)
    const endLine = Number(args.endLine)
    const newContent = getStringArg(args, 'newContent')

    const safePath = safeResolve(filePath, { safeRoot: SAFE_ROOT })
    const file = Bun.file(safePath)
    const exists = await file.exists()
    if (!exists) {
      return `文件不存在：${filePath}`
    }

    const content = await file.text()
    const lines = content.split('\n')

    if (startLine < 1 || startLine > lines.length) {
      return `起始行号无效：${startLine}（文件共 ${lines.length} 行）`
    }
    if (endLine < startLine || endLine > lines.length) {
      return `结束行号无效：${endLine}（文件共 ${lines.length} 行）`
    }

    const startIndex = startLine - 1
    const endIndex = endLine - 1

    const newLines = newContent.split('\n')
    lines.splice(startIndex, endIndex - startIndex + 1, ...newLines)

    const result = lines.join('\n')
    await Bun.write(file, result)

    return `文件已编辑：${filePath}\n操作：删除第 ${startLine}-${endLine} 行，插入 ${newLines.length} 行`
  } catch (error: any) {
    return `编辑文件失败：${error.message}`
  }
}

/**
 * 实现 fsStat：获取文件信息
 */
export async function fsStat(args: Record<string, unknown>): Promise<string> {
  try {
    const path = getStringArg(args, 'path')
    const safePath = safeResolve(path, { safeRoot: SAFE_ROOT })
    const file = Bun.file(safePath)
    const exists = await file.exists()
    if (!exists) {
      return `文件/目录不存在：${path}`
    }
    const stat = await file.stat()
    const type = stat.isDirectory() ? '目录' : '文件'
    const size = stat.size.toLocaleString()
    const mtime = new Date(stat.mtime).toLocaleString('zh-CN')
    return `类型：${type}\n大小：${size} 字节\n修改时间：${mtime}`
  } catch (error: any) {
    return `获取文件信息失败：${error.message}`
  }
}

// ---------- 导出 ----------

/** 所有文件系统工具定义 */
export const fsTools: Tool[] = [fsReadTool, fsListDirTool, fsWriteTool, fsEditTool, fsStatTool]

/** 文件系统工具处理函数映射 */
export const fsHandlers: Record<string, import('./base').ToolHandler> = {
  fsRead,
  fsListDir,
  fsWrite,
  fsEdit,
  fsStat,
}
