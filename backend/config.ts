import { mkdir } from 'node:fs/promises'
import { homedir } from 'node:os'
import path from 'node:path'
import { templates } from './templates'

const ROOT_DIR_NAME = '.tars'
const HOME_DIR = homedir()
export const ROOT_PATH = path.join(HOME_DIR, ROOT_DIR_NAME)
export const CONFIG_PATH = path.join(ROOT_PATH, 'config.json')
export const SESSION_PATH = path.join(ROOT_PATH, 'sessions')
export const WORKSPACE_PATH = path.join(ROOT_PATH, 'workspace')
const MEMORY_PATH = path.join(WORKSPACE_PATH, 'memory')

export class ConfigLoader {
  constructor() {}

  async onboard() {
    try {
      const writes = Object.entries(templates).map(async ([filePath, content]) => {
        await mkdir(SESSION_PATH, { recursive: true })

        const fullPath = path.join(WORKSPACE_PATH, filePath)
        await mkdir(path.dirname(fullPath), { recursive: true })
        await Bun.write(fullPath, content)
      })

      await Promise.all(writes)
    } catch (error) {
      console.error('Failed to onboard workspace:', error)
      throw error
    }
  }

  loadConfig() {
    return {
      workspace: WORKSPACE_PATH,
      session: SESSION_PATH,
    }
  }
}
