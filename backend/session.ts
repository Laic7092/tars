import type { Message } from './types'
import path from 'node:path'
import { readdirSync } from 'node:fs'
// ${cli}-${sessionId}

// interface deps {
//   channel: string,
//   id: string
// }

const EXT = '.json'

export class SessionManager {
  sessionPath: string
  entrys: string[]
  constructor(sessionPath: string) {
    this.sessionPath = sessionPath

    this.entrys = readdirSync(this.sessionPath)
  }

  loadEntrys() {
    this.entrys = readdirSync(this.sessionPath)
  }

  async getOrCreateSession(id: string) {
    // let exist = true
    let messages = []
    try {
      const file = await Bun.file(path.join(this.sessionPath, id + EXT)).text()
      messages = JSON.parse(file)
    } catch (error: any) {
      if (error.code === 'ENOENT') {
        console.error('File does not exists')
      }
      // exist = false
    }

    return new Session(id, messages)
  }

  getRaw(id: string) {
    const filePath = path.join(this.sessionPath, id + EXT)

    if (this.entrys.includes(id + EXT)) {
      return Bun.file(filePath)
    }
    return '[]'
  }

  async saveSession(session: Session) {
    try {
      await Bun.write(
        path.join(this.sessionPath, session.id + EXT),
        JSON.stringify(session.messages),
      )
    } catch (error) {
      console.error('Failed to save session:', error)
      throw error
    }
    this.loadEntrys()
  }
}

export class Session {
  id: string
  messages: Message[]

  constructor(id: string, messages = []) {
    this.id = id
    this.messages = messages
  }
}
