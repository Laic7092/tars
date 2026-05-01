// @ts-nocheck
import AGENT from './AGENT.md' with { type: 'text' }
import SOUL from './SOUL.md' with { type: 'text' }
import USER from './USER.md' with { type: 'text' }
import TOOLS from './TOOLS.md' with { type: 'text' }
import HEARTBEAT from './HEARTBEAT.md' with { type: 'text' }
import SKILLS_CRON from './skills/cron.md' with { type: 'text' }
import MEMORY from './memory/MEMORY.md' with { type: 'text' }

export const templates = {
  'AGENT.md': AGENT,
  'SOUL.md': SOUL,
  'USER.md': USER,
  'TOOLS.md': TOOLS,
  'HEARTBEAT.md': HEARTBEAT,
  'skills/cron.md': SKILLS_CRON,
  'memory/MEMORY.md': MEMORY,
}
