// 通道消息类型定义

export const DEFAULT_SESSION_ID = 'default'

/** 从通道接收的消息（用户输入） */
export interface ChannelMessage {
  channelId: string
  sessionId: string
  message: string
  content?: string
}

/** 发送到通道的消息（AI 响应） */
export interface OutgoingMessage {
  channelId: string
  sessionId: string
  message: string
  content?: string
}

/** 钉钉通道配置 */
export interface DingDingConfig {
  clientId: string
  clientSecret: string
}
