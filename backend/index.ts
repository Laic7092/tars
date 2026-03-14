#!/usr/bin/env bun
import { createInterface } from 'node:readline'
import { ContextBuilder } from './context'
import { OllamaProvider } from './provider'
import { AgentLoop } from './loop'
import { SessionManager } from './session'
import { ConfigLoader } from './config'
import { ToolRegistry } from './tools/registry'
import { Command } from 'commander'
import { CliChannel, WebChannel } from './channel'
import bus from './bus'

const program = new Command()

const useTars = async () => {
  const configLoader = new ConfigLoader()
  const config = configLoader.loadConfig()
  const context = new ContextBuilder(config.workspace)
  const provider = new OllamaProvider()
  const sessionManager = new SessionManager(config.session)
  const toolRegistry = new ToolRegistry()
  const loop = new AgentLoop({ provider, context, sessionManager, toolRegistry, bus })

  return {
    configLoader,
    config,
    context,
    provider,
    sessionManager,
    toolRegistry,
    loop,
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
  .command('serve')
  .description('Start Web Service')
  .action(async () => {
    try {
      const tars = await useTars()

      // 创建 WebChannel（内部自动启动 HTTP + WebSocket 服务器）
      const webChannel = new WebChannel(bus, tars.sessionManager)

      console.log('\n按 Ctrl+C 停止服务\n')

      // 优雅退出
      process.on('SIGINT', () => {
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
  .command('agent')
  .description('Start interactive agent session')
  .action(async () => {
    const tars = await useTars()

    console.log('\n🤖 对话开始！（"q" 退出对话，输入消息与 AI 交互）\n')

    const prompt = 'You: '
    const rl = createInterface({
      input: process.stdin,
      output: process.stdout,
      prompt: prompt,
    })

    const cb = (_: any) => {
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

    rl.on('close', () => {
      process.exit(0)
    })
  })

program.parse(process.argv)
