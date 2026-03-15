import type { Bus } from './bus'
import type { ContextBuilder } from './context'
import type { OllamaProvider } from './provider'
import { SessionManager } from './session'
import { ToolRegistry } from './tools/registry'
import type { Message, ToolCall, Tool } from './types'

interface Deps {
  provider: OllamaProvider
  context: ContextBuilder
  sessionManager: SessionManager
  toolRegistry: ToolRegistry
  bus?: Bus
}

interface Msg {
  channelId: string
  sessionId: string
  message: string
}

export class AgentLoop {
  provider: OllamaProvider
  context: ContextBuilder
  sessionManager: SessionManager
  toolRegistry: ToolRegistry
  bus?: Bus
  maxIteration = 20

  constructor(deps: Deps) {
    this.provider = deps.provider
    this.context = deps.context
    this.sessionManager = deps.sessionManager
    this.toolRegistry = deps.toolRegistry
    this.bus = deps.bus

    this.bus?.on('OutMsg', this.processMessage.bind(this))
  }

  async processMessage({ channelId, sessionId, message }: Msg) {
    try {
      const session = await this.sessionManager.getOrCreateSession(sessionId)

      const initialMessages = await this.context.buildMessages(session.messages, message)
      const { finalContent, finalMessages } = await this.runAgentLoop(initialMessages, arguments[0])
      session.messages.push(...finalMessages.slice(session.messages.length + 1))
      this.sessionManager.saveSession(session)
      this.bus?.emit('InMsg', {
        channelId,
        sessionId,
        message: finalContent.join('\n'),
      })
      return finalContent.join('\n')
    } catch (error) {}
  }

  private async runAgentLoop(initialMessages: Message[], ctx: Msg) {
    const messages = [...initialMessages]
    const finalContent: string[] = []
    const toolUsed: string[] = []
    const allTools = this.toolRegistry.getAllTools()

    try {
      for (let iteration = 0; iteration < this.maxIteration; iteration++) {
        const ctrl = await this.provider.chat({
          messages: messages,
          model: 'qwen3.5:9b',
          tools: allTools as Tool[],
        })
        let tool_calls: ToolCall[] = []
        let content = ''
        for await (const res of ctrl) {
          content += res.message.content
          this.bus?.emit('Stream', res.message.content)
          res.message.tool_calls && tool_calls.push(...res.message.tool_calls)
        }
        finalContent.push(content)
        this.context.addAssistMsg(messages, content, tool_calls.length > 0 ? tool_calls : void 0)

        if (tool_calls && tool_calls.length > 0) {
          for (const toolCall of tool_calls as ToolCall[]) {
            const name = toolCall.function.name
            const args = toolCall.function.arguments

            this.bus?.emit('ToolCall', { name, args })
            const result = await this.toolRegistry.execute(name, args)
            this.bus?.emit('ToolResult', { name, args, result })
            this.context.addToolResult(messages, result, name, toolCall.id)
            toolUsed.push(name)
          }
        } else {
          break
        }
      }
    } catch (error) {
      throw error
    }

    return {
      finalMessages: messages,
      toolUsed,
      finalContent,
    }
  }
}
