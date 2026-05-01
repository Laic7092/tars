#!/usr/bin/env bun
import { createInterface } from 'node:readline'
import { ContextBuilder } from './context'
import { OllamaProvider } from './provider'
import { DeepSeekProvider } from './deepseek-provider'
import { AgentLoop } from './loop'
import { SessionManager } from './session'
import { ConfigLoader } from './config'
import { ToolRegistry } from './tools/registry'
import { Command } from 'commander'
import { CliChannel } from './channels/cli'
import { WebChannel } from './channels/web'
import { DingDingChannel } from './channels/dingding'
import { CronManager } from './cron'
import { HeartbeatManager } from './heartbeat'
import { cronTools } from './tools/cron'
import { skillTools } from './tools/skill'
import { SkillsManager } from './skills'
import bus from './bus'

const program = new Command()

const useTars = async () => {
  const configLoader = new ConfigLoader()
  const config = configLoader.loadConfig()

  const skillsManager = new SkillsManager(config.workspace)
  await skillsManager.init()

  const context = new ContextBuilder(config.workspace, skillsManager)

  const useDeepSeek = Boolean(Bun.env.DEEPSEEK_API_KEY)
  const provider = useDeepSeek ? new DeepSeekProvider() : new OllamaProvider()
  const model = useDeepSeek ? (Bun.env.DEEPSEEK_MODEL ?? 'deepseek-chat') : 'qwen3.5:9b'
  const sessionManager = new SessionManager(config.session)
  await sessionManager.init()
  const toolRegistry = new ToolRegistry()

  const cronManager = new CronManager()
  await cronManager.init()
  toolRegistry.registerTools(cronTools, {
    cron_add: (args) => cronManager.add(args),
    cron_list: () => cronManager.list(),
    cron_remove: (args) => cronManager.remove(args),
  })
  toolRegistry.registerTools(skillTools, {
    skill: async (args) => {
      const name = String(args.name ?? '')
      const content = skillsManager.get(name)
      if (!content) return `Skill "${name}" 不存在。可用skills: ${skillsManager.list().join(', ') || '(无)'}`
      return content
    },
  })

  const heartbeatManager = new HeartbeatManager(config.workspace)
  heartbeatManager.start()

  const loop = new AgentLoop({ provider, context, sessionManager, toolRegistry, bus, model })

  return {
    configLoader,
    config,
    context,
    provider,
    sessionManager,
    toolRegistry,
    loop,
    bus,
    cronManager,
    heartbeatManager,
  }
}

program.name('tars').description('CLI for agent interaction and onboarding').version('1.0.0')

// onboard 命令：执行一次性初始化
program
  .command('onboard')
  .description('Run onboard initialization')
  .action(async () => {
    try {
      await new ConfigLoader().onboard()
      console.log('onboard suc!')
    } catch (error) {
      console.error(error)
    }
  })

program
  .command('web')
  .description('Start Web Service')
  .action(async () => {
    try {
      const tars = await useTars()

      // 创建 WebChannel（内部自动启动 HTTP + WebSocket 服务器）
      const webChannel = new WebChannel(bus, tars.sessionManager)

      console.log('\n按 Ctrl+C 停止服务\n')

      // 优雅退出
      process.on('SIGINT', async () => {
        await tars.cronManager.shutdown()
        tars.heartbeatManager.stop()
        webChannel.stop()
        process.exit(0)
      })
    } catch (error) {
      console.error(error)
      process.exit(1)
    }
  })

// agent 命令：启动交互式对话
program
  .command('cli')
  .option('--logs', 'show log')
  .description('Start interactive agent session')
  .action(async (options) => {
    const tars = await useTars()
    const { bus } = tars
    if (options.logs) {
      bus.on('ToolCall', ({ name, args }: any) => {
        process.stdout.write(`\n⚙️  [ToolCall] name=${name} args=${JSON.stringify(args)}\n`)
      })
      bus.on('ToolResult', ({ result }: any) => {
        process.stdout.write(
          `\n⚙️  [ToolResult] ${result.slice(0, 100) + (result.length > 100 ? '' : '...')}\n`,
        )
      })
    }

    bus.on('Stream', (_: string) => process.stdout.write(_))

    console.log('\n🤖 对话开始！（"q" 退出对话，输入消息与 AI 交互）\n')

    const prompt = 'You: '
    const rl = createInterface({
      input: process.stdin,
      output: process.stdout,
      prompt: prompt,
    })

    const cb = () => {
      console.log()
      rl.prompt()
    }

    const channel = new CliChannel(bus, cb)

    rl.prompt()

    rl.on('line', async (line) => {
      const input = line.trim()

      if (input.toLowerCase() === 'q') {
        console.log('👋 再见！')
        rl.close()
        return
      }

      if (!input) {
        rl.prompt()
        return
      }

      channel.send(input)
    })

    rl.on('close', async () => {
      await tars.cronManager.shutdown()
      tars.heartbeatManager.stop()
      process.exit(0)
    })
  })

// dingding 命令：启动钉钉机器人（Stream 模式）
program
  .command('dingding')
  .description('Start DingDing bot channel (Stream mode)')
  .requiredOption('--client-id <clientId>', 'DingDing client ID (AppKey)')
  .requiredOption('--client-secret <clientSecret>', 'DingDing client secret (AppSecret)')
  .action(async (options) => {
    try {
      const tars = await useTars()

      const config = {
        clientId: options.clientId,
        clientSecret: options.clientSecret,
      }

      // 创建 DingDingChannel
      const dingDingChannel = new DingDingChannel(bus, config)

      // 优雅退出
      process.on('SIGINT', async () => {
        await tars.cronManager.shutdown()
        tars.heartbeatManager.stop()
        dingDingChannel.stop()
        process.exit(0)
      })
    } catch (error) {
      console.error(error)
      process.exit(1)
    }
  })

program.parse(process.argv)
