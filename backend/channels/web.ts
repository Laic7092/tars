import path, { join } from 'node:path'
import type { Bus } from '../bus'
import { BaseChannel } from './base'
import type { ChannelMessage } from './types'
import { DEFAULT_SESSION_ID } from './types'
import { SESSION_PATH, WORKSPACE_PATH } from '../config'

export class WebChannel extends BaseChannel {
  readonly id = 'WEB'
  readonly root = 'dist'
  private wsClients = new Set<any>()
  private server: any

  constructor(bus: Bus) {
    super(bus)

    this.bus.on('InMsg', this.receive.bind(this))

    this.server = Bun.serve({
      port: 3000,
      fetch: (req: Request, server: any) => {
        if (server.upgrade(req)) {
          return
        }

        return new Response(Bun.file(join(this.root, new URL(req.url).pathname)))

        // return new Response("404 NOT FOUND", { status: 404 });
      },
      routes: {
        '/': Bun.file(join(this.root, 'index.html')),
        '/session/:id': async (req) => {
          const p = path.join(SESSION_PATH, req.params.id + '.json')
          const e = await Bun.file(p).exists()
          console.log(p, e)
          return e ? new Response(Bun.file(p)) : new Response('[]')
        },
        '/download': (req) => {
          const url = new URL(req.url)
          const path = url.searchParams.get('path') as string
          return new Response(Bun.file(join(WORKSPACE_PATH, path)))
        },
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
      error(error) {
        console.error(error)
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
