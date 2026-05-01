import { AgentLoop } from './loop'
import { ContextBuilder } from './context'
import { SessionManager } from './session'
import { ToolRegistry } from './tools/registry'
import { OllamaProvider } from './provider'
import { DeepSeekProvider } from './deepseek-provider'
import { ConfigLoader } from './config'
import { SkillsManager } from './skills'
import { skillTools } from './tools/skill'
import { argv } from 'bun'

export class SubAgent {
  constructor() { }

  static async executeTask(task: string) {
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
    toolRegistry.registerTools(skillTools, {
      skill: async (args) => {
        const name = String(args.name ?? '')
        const content = skillsManager.get(name)
        if (!content) return `Skill "${name}" 不存在。可用skills: ${skillsManager.list().join(', ') || '(无)'}`
        return content
      },
    })
    const loop = new AgentLoop({ provider, context, sessionManager, toolRegistry, model })
    const id = crypto.randomUUID()

    const res = await loop.processMessage({
      channelId: 'SubAgent',
      sessionId: id,
      message: task,
    })

    return res
  }
}

if (Bun.main) {
  const { task = '你好' } = process.env
  try {
    const res = await SubAgent.executeTask(task)
    process.send({ status: 'complete', result: res })
  } catch (error: any) {
    process.send({ status: 'error', error: error.message ?? String(error) })
  }
}
