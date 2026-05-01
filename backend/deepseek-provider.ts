import type { Message, Tool, ToolCall } from './types'

interface DeepSeekConfig {
  apiKey?: string
  baseUrl?: string
  model?: string
}

/**
 * DeepSeek API provider, OpenAI-compatible streaming interface.
 * Returns AsyncIterable in the same shape as OllamaProvider so AgentLoop works unchanged.
 */
export class DeepSeekProvider {
  private apiKey: string
  private baseUrl: string
  private model: string

  constructor(config: DeepSeekConfig = {}) {
    this.apiKey = config.apiKey ?? Bun.env.DEEPSEEK_API_KEY ?? ''
    this.baseUrl = config.baseUrl ?? Bun.env.DEEPSEEK_BASE_URL ?? 'https://api.deepseek.com'
    this.model = config.model ?? 'deepseek-chat'
  }

  async chat(req: {
    messages: Message[]
    model?: string
    tools?: Tool[]
  }) {
    const model = req.model ?? this.model
    const messages = req.messages.map((m) => {
      const msg: Record<string, unknown> = { role: m.role, content: m.content }
      if (m.tool_calls) msg.tool_calls = m.tool_calls
      if (m.tool_call_id) msg.tool_call_id = m.tool_call_id
      if (m.tool_name) msg.tool_name = m.tool_name
      return msg
    })

    const body: Record<string, unknown> = {
      model,
      messages,
      stream: true,
    }

    if (req.tools && req.tools.length > 0) {
      body.tools = req.tools.map((t) => ({
        type: 'function',
        function: t.function,
      }))
    }

    const response = await fetch(`${this.baseUrl}/v1/chat/completions`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        Authorization: `Bearer ${this.apiKey}`,
      },
      body: JSON.stringify(body),
    })

    if (!response.ok) {
      const err = await response.text()
      throw new Error(`DeepSeek API error ${response.status}: ${err}`)
    }

    return this.streamResponse(response)
  }

  private async *streamResponse(response: Response): AsyncGenerator<{
    message: { content: string; tool_calls?: ToolCall[] }
  }> {
    const reader = response.body?.getReader()
    if (!reader) throw new Error('No response body')

    const decoder = new TextDecoder()
    let buffer = ''
    let contentStarted = false

    // Track tool calls by index for argument accumulation
    const toolCallMap = new Map<number, ToolCall>()
    let finishedToolCalls: ToolCall[] | undefined

    try {
      while (true) {
        const { done, value } = await reader.read()
        if (done) break

        buffer += decoder.decode(value, { stream: true })
        const lines = buffer.split('\n')
        buffer = lines.pop() ?? ''

        for (const line of lines) {
          const trimmed = line.trim()
          if (!trimmed || !trimmed.startsWith('data: ')) continue

          const data = trimmed.slice(6)
          if (data === '[DONE]') break

          try {
            const parsed = JSON.parse(data)
            const choice = parsed.choices?.[0]
            if (!choice) continue

            const delta = choice.delta
            let content = ''

            // Handle text content
            if (delta?.content) {
              content = delta.content
              contentStarted = true
            }

            // Handle reasoning content (deepseek-reasoner)
            if (delta?.reasoning_content) {
              content = delta.reasoning_content
              contentStarted = true
            }

            // Accumulate tool calls
            if (delta?.tool_calls) {
              for (const tc of delta.tool_calls) {
                const idx: number = tc.index ?? 0
                if (!toolCallMap.has(idx)) {
                  toolCallMap.set(idx, {
                    id: tc.id ?? '',
                    function: {
                      name: tc.function?.name ?? '',
                      arguments: {},
                    },
                  })
                }
                const existing = toolCallMap.get(idx)!
                if (tc.id) existing.id = tc.id
                if (tc.function?.name) existing.function.name = tc.function.name
                if (tc.function?.arguments) {
                  // Arguments are streamed as JSON string fragments
                  const raw = existing._argsFrag ?? ''
                  existing._argsFrag = raw + String(tc.function.arguments)
                }
              }
            }

            // When finish_reason is set, tool calls are complete — parse accumulated args
            if (choice.finish_reason === 'tool_calls' && toolCallMap.size > 0) {
              finishedToolCalls = []
              for (const [, tc] of toolCallMap) {
                const raw = (tc as any)._argsFrag ?? '{}'
                try {
                  tc.function.arguments = JSON.parse(raw)
                } catch {
                  tc.function.arguments = {}
                }
                delete (tc as any)._argsFrag
                finishedToolCalls.push(tc)
              }
              yield { message: { content, tool_calls: finishedToolCalls } }
              return
            }

            if (content) {
              yield { message: { content } }
            }
          } catch {
            // Skip malformed JSON lines
          }
        }
      }
    } finally {
      reader.releaseLock()
    }
  }
}
