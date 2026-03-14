import type { Bus } from './bus'

export class ChannelManager {
  constructor() {}
}

const DEFALUT_SESSION_ID = 'default'

type InMsg = {
  channelId: string
  sessionId: string
  message: string
  content: string
}
type outMsg = string

interface parsedOutMsg {
  channelId: string
  sessionId: string
  message: string
  content: string
}

abstract class BaseChannel {
  abstract send(msg: outMsg): Promise<void>
  abstract receive(msg: InMsg): Promise<void>
}

export class CliChannel implements BaseChannel {
  bus: Bus
  id: string
  cb: (...args: any) => void
  constructor(bus: Bus, cb) {
    this.id = 'CLI'
    this.bus = bus

    this.cb = cb
    bus.on('InMsg', this.receive.bind(this))
  }
  async send(msg: outMsg): Promise<void> {
    msg = msg + ''
    this.bus.emit('OutMsg', {
      channelId: this.id,
      sessionId: `${this.id}-${DEFALUT_SESSION_ID}`,
      message: msg,
    })
  }
  async receive(msg: InMsg): Promise<void> {
    if (msg.channelId !== this.id) return
    typeof this.cb === 'function' && this.cb(msg)
  }
}

export class WebChannel implements BaseChannel {
  bus: Bus
  id: string
  cb: (...args: any) => void
  constructor(bus: Bus, cb) {
    this.id = 'WEB'
    this.bus = bus

    this.cb = cb
    bus.on('InMsg', this.receive.bind(this))
  }
  async send(msg: string): Promise<void> {
    const _msg = JSON.parse(msg) as parsedOutMsg
    this.bus.emit('OutMsg', {
      channelId: this.id,
      sessionId: `${this.id}-${DEFALUT_SESSION_ID}`,
      message: _msg.content,
    })
  }
  async receive(msg: InMsg): Promise<void> {
    if (msg.channelId !== this.id) return
    typeof this.cb === 'function' && this.cb(msg)
  }
}
