import path from 'node:path'
import { ROOT_PATH } from './config'
import bus from './bus'
import type { ChannelMessage } from './channels/types'

const CHANNEL_ID = 'SYSTEM_CRON'
const CRON_FILE = path.join(ROOT_PATH, 'cron.json')

interface CronJob {
  id: string
  expression: string
  intervalMs: number
  task: string
  recurring: boolean
  createdAt: string
  nextRun: string
}

interface CronStore {
  version: 1
  jobs: CronJob[]
}

export class CronManager {
  private jobs: CronJob[] = []
  private timers = new Map<string, ReturnType<typeof setTimeout>>()
  private pendingCount = 0

  constructor() {
    bus.on('InMsg', this.handleResponse.bind(this))
  }

  async init(): Promise<void> {
    await this.load()
    this.scheduleAll()
    console.log(`[Cron] 已加载 ${this.jobs.length} 个任务`)
  }

  // --- Tool handler methods ---

  async add(args: Record<string, unknown>): Promise<string> {
    const expression = String(args.expression ?? '')
    const task = String(args.task ?? '')
    const recurring = args.recurring !== false

    if (!expression || !task) {
      return '错误: 缺少expression或task参数'
    }

    const intervalMs = this.parseExpression(expression)
    if (!intervalMs || intervalMs < 60000) {
      return '错误: 无效的表达式。支持格式: "every N minutes|hours|days"(最小间隔1分钟)'
    }

    const job: CronJob = {
      id: crypto.randomUUID(),
      expression,
      intervalMs,
      task,
      recurring,
      createdAt: new Date().toISOString(),
      nextRun: new Date(Date.now() + intervalMs).toISOString(),
    }

    this.jobs.push(job)
    await this.save()
    this.scheduleJob(job)

    return `任务已创建,ID: ${job.id},下次执行: ${job.nextRun}`
  }

  async list(): Promise<string> {
    if (this.jobs.length === 0) return '暂无定时任务'
    const lines = this.jobs.map(
      (j) =>
        `[${j.id.slice(0, 8)}] ${j.expression} | ${j.recurring ? '循环' : '一次性'} | ${j.task.slice(0, 50)} | 下次: ${j.nextRun ?? '待调度'}`,
    )
    return `共 ${this.jobs.length} 个任务:\n${lines.join('\n')}`
  }

  async remove(args: Record<string, unknown>): Promise<string> {
    const id = String(args.id ?? '')
    const idx = this.jobs.findIndex((j) => j.id.startsWith(id))
    if (idx === -1) return `未找到任务: ${id}`

    const job = this.jobs[idx]!
    this.cancelJob(job.id)
    this.jobs.splice(idx, 1)
    await this.save()
    return `任务已删除: ${job.id.slice(0, 8)}`
  }

  // --- Internal ---

  private parseExpression(expr: string): number | null {
    const match = expr.match(/^every\s+(\d+)\s*(minute|minutes|min|hour|hours|day|days)$/i)
    if (!match) return null

    const value = parseInt(match[1]!, 10)
    const unit = match[2]!.toLowerCase()

    if (unit.startsWith('min')) return value * 60 * 1000
    if (unit.startsWith('hour')) return value * 3600 * 1000
    if (unit.startsWith('day')) return value * 86400 * 1000
    return null
  }

  private async load(): Promise<void> {
    try {
      const file = Bun.file(CRON_FILE)
      const exists = await file.exists()
      if (!exists) return

      const raw = await file.text()
      const store: CronStore = JSON.parse(raw)
      this.jobs = (store.jobs ?? []).filter(
        (j) => j.recurring || new Date(j.nextRun) > new Date(),
      )
    } catch {
      this.jobs = []
    }
  }

  private async save(): Promise<void> {
    const store: CronStore = { version: 1, jobs: this.jobs }
    await Bun.write(CRON_FILE, JSON.stringify(store, null, 2))
  }

  private scheduleAll(): void {
    for (const job of this.jobs) {
      this.scheduleJob(job)
    }
  }

  private scheduleJob(job: CronJob): void {
    const delay = Math.max(0, new Date(job.nextRun).getTime() - Date.now())

    const fire = () => {
      this.fireJob(job)

      if (job.recurring) {
        job.nextRun = new Date(Date.now() + job.intervalMs).toISOString()
        const nextTimer = setTimeout(fire, job.intervalMs)
        this.timers.set(job.id, nextTimer)
        this.save()
      } else {
        this.jobs = this.jobs.filter((j) => j.id !== job.id)
        this.timers.delete(job.id)
        this.save()
      }
    }

    const timer = setTimeout(fire, delay)
    this.timers.set(job.id, timer)
  }

  private cancelJob(id: string): void {
    const timer = this.timers.get(id)
    if (timer) clearTimeout(timer)
    this.timers.delete(id)
  }

  private fireJob(job: CronJob): void {
    this.pendingCount++
    console.log(`[Cron] 触发任务: ${job.id.slice(0, 8)} ${job.task.slice(0, 50)}`)
    bus.emit('OutMsg', {
      channelId: CHANNEL_ID,
      sessionId: `${CHANNEL_ID}-${job.id.slice(0, 8)}-${Date.now()}`,
      message: `[定时任务] ${job.task}`,
    })
  }

  private handleResponse(msg: ChannelMessage): void {
    if (msg.channelId !== CHANNEL_ID) return
    this.pendingCount = Math.max(0, this.pendingCount - 1)
    console.log(`[Cron] 任务完成: ${msg.message.slice(0, 120)}`)
  }

  async shutdown(): Promise<void> {
    for (const [, timer] of this.timers) {
      clearTimeout(timer)
    }
    this.timers.clear()
    await this.save()
  }
}
