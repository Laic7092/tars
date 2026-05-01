import path from 'node:path'
import bus from './bus'
import type { ChannelMessage } from './channels/types'

const CHANNEL_ID = 'SYSTEM_HEARTBEAT'

export class HeartbeatManager {
  private heartbeatPath: string
  private intervalMs: number
  private timer: ReturnType<typeof setInterval> | null = null
  private processing = false

  constructor(workspacePath: string, intervalMinutes = 30) {
    this.heartbeatPath = path.join(workspacePath, 'HEARTBEAT.md')
    this.intervalMs = intervalMinutes * 60 * 1000

    bus.on('InMsg', this.handleResponse.bind(this))
  }

  start(): void {
    if (this.timer) return
    console.log(`[Heartbeat] 已启动,间隔 ${this.intervalMs / 60000} 分钟`)
    this.timer = setInterval(() => this.check(), this.intervalMs)
    setTimeout(() => this.check(), 10000)
  }

  stop(): void {
    if (this.timer) {
      clearInterval(this.timer)
      this.timer = null
    }
  }

  private async check(): Promise<void> {
    if (this.processing) return

    try {
      const hasTasks = await this.hasActiveTasks()
      if (!hasTasks) return

      console.log('[Heartbeat] 检测到活动任务,触发代理处理')
      this.processing = true

      bus.emit('OutMsg', {
        channelId: CHANNEL_ID,
        sessionId: `${CHANNEL_ID}-${Date.now()}`,
        message:
          'HEARTBEAT: Review and process the active tasks in HEARTBEAT.md. ' +
          'Use fsRead to read the file, complete each task, then update HEARTBEAT.md ' +
          'to reflect completion by editing or rewriting the file.',
      })
    } catch (error) {
      console.error('[Heartbeat] 检查失败:', error)
      this.processing = false
    }
  }

  private async hasActiveTasks(): Promise<boolean> {
    try {
      const file = Bun.file(this.heartbeatPath)
      const exists = await file.exists()
      if (!exists) return false

      const content = await file.text()

      const match = content.match(/## Active Tasks\n([\s\S]*?)(?:\n## |$)/)
      if (!match) return false

      const section = match[1] ?? ''
      const lines = section
        .split('\n')
        .map((l) => l.trim())
        .filter((l) => l.length > 0 && !l.startsWith('<!--'))

      return lines.length > 0
    } catch {
      return false
    }
  }

  private handleResponse(msg: ChannelMessage): void {
    if (msg.channelId !== CHANNEL_ID) return
    console.log(`[Heartbeat] 处理完成`)
    this.processing = false
  }
}
