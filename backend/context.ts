import path from 'node:path'
import type { Message, ToolCall } from './types'
import { readdir } from 'node:fs/promises'
import type { SkillsManager } from './skills'

export class ContextBuilder {
  workspace: string
  private skillsManager?: SkillsManager
  constructor(workspace: string, skillsManager?: SkillsManager) {
    this.workspace = workspace
    this.skillsManager = skillsManager
  }

  async loadSystemPrompt() {
    const BOOTSTRAP_FILES = ['SOUL.md', 'AGENT.md', 'USER.md', 'TOOLS.md']
    const sys = []
    for (const entry of BOOTSTRAP_FILES) {
      if (entry.endsWith('.md')) {
        const filePath = path.join(this.workspace, entry)
        const content = await Bun.file(filePath).text()
        sys.push(content)
      }
    }
    return sys.join('\n\n---\n\n')
  }

  async loadMemory() {
    const memoryPath = path.join(this.workspace, 'memory')
    const entries = await readdir(memoryPath)
    const sys = []
    for (const entry of entries) {
      if (entry.endsWith('.md')) {
        const filePath = path.join(memoryPath, entry)
        const content = await Bun.file(filePath).text()
        sys.push(content)
      }
    }
    return sys.join('\n\n---\n\n')
  }

  async buildMessages(history: Message[], curMsg: string): Promise<Message[]> {
    const parts = [await this.loadSystemPrompt()]
    const skillsPrompt = this.skillsManager?.getAvailablePrompt()
    if (skillsPrompt) parts.push(skillsPrompt)
    parts.push(await this.loadMemory())

    return [
      {
        role: 'system',
        content: parts.join('\n\n---\n\n'),
      },
      ...history,
      {
        role: 'user',
        content: curMsg,
      },
    ]
  }

  addUserMsg(message: Message[], content: string) {
    message.push({
      role: 'user',
      content,
    })
  }

  addAssistMsg(message: Message[], content: string, toolCalls?: ToolCall[]) {
    message.push({
      role: 'assistant',
      content,
      tool_calls: toolCalls,
    })
  }

  addToolResult(messages: Message[], content: string, tool_name: string, tool_call_id: string) {
    messages.push({
      role: 'tool',
      content,
      tool_name,
      tool_call_id,
    })
  }
}
