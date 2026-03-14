import { join } from 'node:path'
import type { Bus } from './bus'
import type { SessionManager } from './session'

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
  constructor(bus: Bus, cb: (...args: any) => void) {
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
  id = 'WEB'
  private wsClients = new Set<any>()
  private server: any

  constructor(bus: Bus, sessionManager: SessionManager) {
    this.bus = bus

    // 监听 Bus 消息，推送给客户端
    bus.on('InMsg', this.receive.bind(this))

    // 创建 HTTP + WebSocket 服务器
    this.server = Bun.serve({
      port: 3000,
      fetch: (req: Request, server: any) => {
        const url = new URL(req.url)

        // WebSocket 升级
        if (url.pathname === '/ws') {
          const upgraded = server.upgrade(req)
          if (!upgraded) {
            return new Response('WebSocket upgrade failed', { status: 400 })
          }
          return
        }

        // 静态文件
        const ROOT = 'dist'
        if (url.pathname === '/') {
          return new Response(Bun.file(join(ROOT, 'index.html')))
        } else if (url.pathname === '/session') {
          const channel = url.searchParams.get('channel')
          const id = url.searchParams.get('id')
          const file = sessionManager.getRaw(`${channel}-${id}`)
          return new Response(file, {
            headers: {
              'Content-Type': 'application/json',
            },
          })
        } else {
          return new Response(Bun.file(join(ROOT, url.pathname)))
        }
      },
      websocket: {
        open: (ws: any) => {
          console.log('WebSocket 连接已建立')
          this.wsClients.add(ws)
        },
        message: (ws: any, message: any) => {
          console.log('收到消息:', message)
          // 收到消息 → 发送到 Bus
          this.bus.emit('OutMsg', {
            channelId: this.id,
            sessionId: `${this.id}-${DEFALUT_SESSION_ID}`,
            message: message.toString(),
          })
        },
        close: (ws: any, code: number, reason: string) => {
          console.log('WebSocket 连接已关闭', code, reason)
          this.wsClients.delete(ws)
        },
      },
    })

    console.log(`WEB服务运行在：http://localhost:3000`)
  }

  async send(msg: string): Promise<void> {
    // 推送给所有连接的客户端
    this.wsClients.forEach((ws) => {
      ws.send(msg)
    })
  }

  async receive(msg: InMsg): Promise<void> {
    if (msg.channelId !== this.id) return
    this.send(msg.message)
  }

  stop() {
    this.server.stop()
  }
}
