import { Ollama } from 'ollama'

import type { ChatRequest } from 'ollama'

export class OllamaProvider {
  ollama: Ollama
  constructor() {
    this.ollama = new Ollama({
      host: 'http://localhost:11434',
    })
  }

  async chat(req: ChatRequest) {
    return await this.ollama.chat({
      ...req,
      think: false,
      stream: true,
    })
  }
}
