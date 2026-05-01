import type { Bus } from './bus'
import type { ContextBuilder } from './context'
import { SessionManager } from './session'
import { ToolRegistry } from './tools/registry'
import type { Message, ToolCall, Tool } from './types'

interface ChatParams {
  messages: Message[]
  model?: string
  tools?: Tool[]
}

interface Provider {
  chat(req: ChatParams): Promise<AsyncIterable<{ message: { content: string; tool_calls?: ToolCall[] } }>>
}

interface Deps {
  provider: Provider
  context: ContextBuilder
  sessionManager: SessionManager
  toolRegistry: ToolRegistry
  bus?: Bus
  model?: string
}

interface Msg {
  channelId: string
  sessionId: string
  message: string
}

export class AgentLoop {
  provider: Provider
  context: ContextBuilder
  sessionManager: SessionManager
  toolRegistry: ToolRegistry
  bus?: Bus
  model: string
  maxIteration = 20

  constructor(deps: Deps) {
    this.provider = deps.provider
    this.context = deps.context
    this.sessionManager = deps.sessionManager
    this.toolRegistry = deps.toolRegistry
    this.bus = deps.bus
    this.model = deps.model ?? 'qwen3.5:9b'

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
    } catch (error) {
      console.error(error)
    }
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
          model: this.model,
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
