import { join } from 'node:path'
import type { Bus } from '../bus'
import type { SessionManager } from '../session'
import { BaseChannel } from './base'
import type { ChannelMessage } from './types'
import { DEFAULT_SESSION_ID } from './types'

export class WebChannel extends BaseChannel {
  readonly id = 'WEB'
  private wsClients = new Set<any>()
  private server: any

  constructor(bus: Bus, sessionManager: SessionManager) {
    super(bus)

    this.bus.on('InMsg', this.receive.bind(this))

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
          this.bus.emit('OutMsg', {
            channelId: this.id,
            sessionId: `${this.id}-${DEFAULT_SESSION_ID}`,
            message: message.toString(),
          })
        },
        close: (ws: any, code: number, reason: string) => {
          console.log('WebSocket 连接已关闭', code, reason)
          this.wsClients.delete(ws)
        },
      },
    })

    console.log(`WEB 服务运行在：http://localhost:3000`)
  }

  async send(msg: string): Promise<void> {
    this.wsClients.forEach((ws) => {
      ws.send(msg)
    })
  }

  async receive(msg: ChannelMessage): Promise<void> {
    if (msg.channelId !== this.id) return
    await this.send(msg.message)
  }

  async stop(): Promise<void> {
    this.server.stop()
  }
}
