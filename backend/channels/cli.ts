import type { Bus } from '../bus'
import { BaseChannel } from './base'
import type { ChannelMessage } from './types'
import { DEFAULT_SESSION_ID } from './types'

export class CliChannel extends BaseChannel {
  readonly id = 'CLI'
  private cb: (...args: any) => void

  constructor(bus: Bus, cb: (...args: any) => void) {
    super(bus)
    this.cb = cb
    this.bus.on('InMsg', this.receive.bind(this))
  }

  async send(msg: string): Promise<void> {
    this.bus.emit('OutMsg', {
      channelId: this.id,
      sessionId: `${this.id}-${DEFAULT_SESSION_ID}`,
      message: String(msg),
    })
  }

  async receive(msg: ChannelMessage): Promise<void> {
    if (msg.channelId !== this.id) return
    this.cb(msg)
  }

  async stop(): Promise<void> {
    // CLI 通道无需特殊清理
  }
}
