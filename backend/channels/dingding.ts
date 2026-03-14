import { DWClient, EventAck, TOPIC_ROBOT } from 'dingtalk-stream'
import type { Bus } from '../bus'
import { BaseChannel } from './base'
import type { ChannelMessage, DingDingConfig } from './types'
import { DEFAULT_SESSION_ID } from './types'

interface RobotMessage {
  text: {
    content: string
  }
  senderStaffId: string
  sessionWebhook: string
}

interface PendingMessage {
  sessionWebhook: string
  senderStaffId: string
  messageId: string
  body: any
}

export class DingDingChannel extends BaseChannel {
  readonly id = 'DINGDING'
  private client: DWClient
  private pending: PendingMessage | null = null

  constructor(bus: Bus, config: DingDingConfig) {
    super(bus)

    this.client = new DWClient({
      clientId: config.clientId,
      clientSecret: config.clientSecret,
    })

    this.client
      .registerCallbackListener(TOPIC_ROBOT, async (res: any) => {
        const { messageId } = res.headers
        const { text, senderStaffId, sessionWebhook } = JSON.parse(res.data) as RobotMessage

        console.log('收到钉钉消息:', text?.content)

        this.bus.emit('OutMsg', {
          channelId: this.id,
          sessionId: `${this.id}-${DEFAULT_SESSION_ID}`,
          message: text?.content || '',
          content: text?.content || '',
        })

        const body = {
          at: {
            atUserIds: [senderStaffId],
            isAtAll: false,
          },
          markdown: {
            title: 'TARS',
            text: '',
          },
          msgtype: 'markdown',
        }

        this.pending = {
          body,
          messageId,
          sessionWebhook,
          senderStaffId,
        }

        return EventAck.SUCCESS
      })
      .connect()

    this.bus.on('InMsg', this.receive.bind(this))
    console.log('🤖 钉钉机器人已连接')
  }

  async send(msg: string): Promise<void> {
    if (!this.pending) {
      console.error('钉钉消息发送失败：没有待处理的消息')
      return
    }

    const accessToken = await this.client.getAccessToken()
    const { sessionWebhook, body, messageId } = this.pending
    body.markdown.text = msg

    try {
      const response = await fetch(sessionWebhook, {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          'x-acs-dingtalk-access-token': accessToken,
        },
        body: JSON.stringify(body),
      })

      const result = await response.json()

      if (result) {
        this.client.socketCallBackResponse(messageId, result)
      }

      console.log('钉钉消息已发送')
    } catch (error) {
      console.error('发送钉钉消息失败:', error)
      throw error
    } finally {
      this.pending = null
    }
  }

  async receive(msg: ChannelMessage): Promise<void> {
    if (msg.channelId !== this.id) return
    await this.send(msg.message)
  }

  async stop(): Promise<void> {
    try {
      this.client.disconnect()
      console.log('钉钉通道已关闭')
    } catch (error) {
      console.error('关闭钉钉通道失败:', error)
    }
  }
}
