export class Bus {
  private listeners: { [event: string]: Function[] } = {}

  // 订阅事件
  on(event: EventName, handler: Function) {
    if (!this.listeners[event]) {
      this.listeners[event] = []
    }
    this.listeners[event].push(handler)
  }

  // 触发事件
  emit(event: EventName, ...args: any[]) {
    if (this.listeners[event]) {
      this.listeners[event].forEach((handler) => handler(...args))
    }
  }

  // 取消订阅
  off(event: EventName, handler: Function) {
    if (this.listeners[event]) {
      this.listeners[event] = this.listeners[event].filter((cb) => cb !== handler)
    }
  }
}

type AgentInternal = 'Stream' | 'ToolCall' | 'ToolResult'
type EventName = 'InMsg' | 'OutMsg' | AgentInternal

export default new Bus()
