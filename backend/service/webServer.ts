import { join } from 'node:path'
import type { WebChannel } from '../channel'
import type { SessionManager } from '../session'

const port = 3000
const wsSet = new Set()

export const startWebServer = (sessionMnager: SessionManager) => {
  const cb = (e) => {
    wsSet.forEach((ws) => {
      ws.send(e.message)
    })
  }

  let _channel: WebChannel

  const setChannel = (c) => (_channel = c)

  const server = Bun.serve({
    port: port,
    fetch(req, server) {
      // 处理路由
      const url = new URL(req.url)

      // 处理 WebSocket 升级
      if (url.pathname === '/ws') {
        const upgraded = server.upgrade(req)
        if (!upgraded) {
          return new Response('WebSocket upgrade failed', { status: 400 })
        }
        return
      }

      const ROOT = 'dist'

      if (url.pathname === '/') {
        return new Response(Bun.file(join(ROOT, 'index.html')))
      } else if (url.pathname === '/session') {
        const channel = url.searchParams.get('channel')
        const id = url.searchParams.get('id')
        const file = sessionMnager.getRaw(`${channel}-${id}`)
        return new Response(file, {
          headers: {
            'Content-Type': 'application/json',
          },
        })
      } else {
        return new Response(Bun.file(join(ROOT, url.pathname)))
      }

      // 404处理
      return new Response('Not Found', { status: 404 })
    },
    websocket: {
      open(ws) {
        console.log('WebSocket连接已建立')
        wsSet.add(ws)
      },
      message(ws, message) {
        _channel.send(message)
        console.log('收到消息:', message)
      },
      close(ws, code, reason) {
        wsSet.delete(ws)
        console.log('WebSocket连接已关闭', code, reason)
      },
    },
  })
  console.log(`服务器运行在: http://localhost:${port}`)
  console.log(`WebSocket服务在: ws://localhost:${port}/ws`)

  return {
    setChannel,
    cb,
  }
}
