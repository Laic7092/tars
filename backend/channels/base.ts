import type { Bus } from '../bus'
import type { ChannelMessage } from './types'

/** 通道抽象基类 */
export abstract class BaseChannel {
  abstract readonly id: string
  protected bus: Bus

  constructor(bus: Bus) {
    this.bus = bus
  }

  /** 发送消息到通道 */
  abstract send(msg: string, sessionId?: string): Promise<void>

  /** 接收来自通道的消息 */
  abstract receive(msg: ChannelMessage): Promise<void>

  /** 停止通道 */
  abstract stop(): Promise<void>
}
