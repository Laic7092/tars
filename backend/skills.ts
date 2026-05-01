import path from 'node:path'
import { readdir } from 'node:fs/promises'

export class SkillsManager {
  private skillsPath: string
  private skills: Map<string, string> = new Map()

  constructor(workspacePath: string) {
    this.skillsPath = path.join(workspacePath, 'skills')
  }

  async init(): Promise<void> {
    try {
      const entries = await readdir(this.skillsPath)
      for (const entry of entries) {
        if (entry.endsWith('.md')) {
          const name = entry.replace(/\.md$/, '')
          const content = await Bun.file(path.join(this.skillsPath, entry)).text()
          this.skills.set(name, content)
        }
      }
    } catch {
      // skills directory may not exist yet
    }
  }

  /** List available skill names */
  list(): string[] {
    return [...this.skills.keys()]
  }

  /** Get skill content by name */
  get(name: string): string | undefined {
    return this.skills.get(name)
  }

  /** Get prompt fragment listing available skills for the system message */
  getAvailablePrompt(): string {
    const names = this.list()
    if (names.length === 0) return ''

    const lines = names.map((name) => {
      const content = this.skills.get(name) ?? ''
      const firstLine = content.split('\n')[0]?.replace(/^#\s*/, '') ?? name
      return `- **${name}**: ${firstLine}`
    })

    return `## Available Skills\n\n${lines.join('\n')}\n\nUse the \`skill\` tool to load a skill's full instructions before performing related tasks.`
  }
}
