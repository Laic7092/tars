import type {
  Message as OllamaMessage,
  Tool as OllamaTool,
  ToolCall as OllamaToolCall,
} from 'ollama'

export interface Message extends OllamaMessage {
  role: 'system' | 'user' | 'assistant' | 'tool'
  tool_call_id?: string
}
export type Tool = OllamaTool

export interface ToolCall extends OllamaToolCall {
  id: string
}
