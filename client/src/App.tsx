import { useState, useEffect, useRef, lazy } from 'react'
import { Button, Flex, FloatButton, Typography, message } from 'antd'
import { Bubble, Sender, type BubbleItemType } from '@ant-design/x'
import type { BubbleProps } from '@ant-design/x'
import {
  CheckCircleOutlined,
  CloseCircleOutlined,
  RedoOutlined,
  ToolOutlined,
  WifiOutlined,
} from '@ant-design/icons'
import './App.css'

const XMarkdown = lazy(() => import('@ant-design/x-markdown'))

const renderMarkdown: BubbleProps['contentRender'] = (content) => (
  <Typography>
    <XMarkdown content={content} />
  </Typography>
)

type ConnectionStatus = 'connected' | 'disconnected' | 'reconnecting'

const App = () => {
  const [messages, setMessages] = useState<BubbleItemType[]>([])
  const [input, setInput] = useState('')
  const [loading, setLoading] = useState(false)
  const [wsStatus, setWsStatus] = useState<ConnectionStatus>('disconnected')

  const wsRef = useRef<WebSocket | null>(null)
  const reconnectTimerRef = useRef<number>(-1)

  // 处理收到的消息
  const handleMessage = (data: any) => {
    if (data.type === 'session') return

    setMessages((prev) => [
      ...prev,
      {
        role: 'ai',
        key: `ai-${Date.now()}`,
        content: data.content || '收到消息',
        placement: 'start',
        contentRender: renderMarkdown,
      },
    ])
    setLoading(false)
  }

  // 连接 WebSocket
  const connectWs = () => {
    if (wsRef.current?.readyState === WebSocket.OPEN) return

    const wsUrl = `ws://${location.host}/ws`
    const ws = new WebSocket(wsUrl)
    wsRef.current = ws

    ws.onopen = () => {
      setWsStatus('connected')
      message.success('连接成功')
    }

    ws.onmessage = (event) => {
      try {
        const data = JSON.parse(event.data)
        handleMessage(data)
      } catch {
        handleMessage({ content: event.data })
      }
    }

    ws.onclose = (event) => {
      // 非正常关闭才重连
      if (event.code !== 1000) {
        setWsStatus('reconnecting')
        reconnectTimerRef.current = window.setTimeout(connectWs, 3000)
      } else {
        setWsStatus('disconnected')
      }
    }

    ws.onerror = () => {
      setWsStatus('reconnecting')
    }
  }

  // 断开连接
  const disconnectWs = () => {
    if (reconnectTimerRef.current) {
      clearTimeout(reconnectTimerRef.current)
    }
    if (wsRef.current) {
      wsRef.current.close(1000)
      wsRef.current = null
    }
    setWsStatus('disconnected')
  }

  // 发送消息
  const sendMessage = (content: string) => {
    if (wsRef.current?.readyState === WebSocket.OPEN) {
      wsRef.current.send(
        JSON.stringify({
          type: 'message',
          content,
          timestamp: Date.now(),
        }),
      )
      return true
    }
    return false
  }

  // 加载历史消息
  useEffect(() => {
    fetch('/session?channel=WEB&id=default')
      .then((res) => res.json())
      .then((history) => {
        setMessages(
          history
            .filter((msg: any) => msg.role !== 'tool')
            .map((msg: any) => ({
              ...msg,
              role: msg.role === 'user' ? 'user' : 'ai',
              placement: msg.role === 'user' ? 'end' : 'start',
              contentRender: renderMarkdown,
            })),
        )
      })
      .catch(console.error)

    // 自动连接
    connectWs()

    // 清理
    return () => {
      disconnectWs()
    }
  }, [])

  // 发送消息处理
  const handleSend = (content: string) => {
    if (!content.trim() || wsStatus !== 'connected' || loading) return

    setLoading(true)

    setMessages((prev) => [
      ...prev,
      {
        role: 'user',
        key: `user-${Date.now()}`,
        content,
        placement: 'end',
        contentRender: renderMarkdown,
      },
    ])

    const sent = sendMessage(content)
    if (!sent) {
      setLoading(false)
      message.error('发送失败')
    }

    setInput('')
  }

  // 状态显示
  const statusIcon = {
    connected: <CheckCircleOutlined style={{ color: 'green' }} />,
    reconnecting: <WifiOutlined spin style={{ color: 'orange' }} />,
    disconnected: <CloseCircleOutlined style={{ color: 'red' }} />,
  }[wsStatus]

  // const statusText = {
  //   connected: '已连接',
  //   reconnecting: '重连中',
  //   disconnected: '连接断开',
  // }[wsStatus]

  return (
    <div
      style={{
        height: '100vh',
        maxHeight: '100dvh',
        display: 'flex',
        flexDirection: 'column',
        padding: '8px',
      }}
    >
      <FloatButton.Group
        placement="left"
        style={{ bottom: 'unset', right: '8px' }}
        trigger="click"
        icon={<ToolOutlined />}
      >
        <FloatButton icon={statusIcon} onClick={connectWs} />
        <FloatButton
          icon={<RedoOutlined />}
          onClick={() => window.location.reload()}
        />
      </FloatButton.Group>

      <Bubble.List className="bubble-list" style={{ flex: 1, overflow: 'auto' }} items={messages} />

      <Flex
        style={{ position: 'absolute', bottom: '8px', left: '8px', right: '8px' }}
        vertical
        gap={8}
      >
        <Flex wrap gap={8}>
          {['help', 'pwd', 'ls'].map((cmd) => (
            <Button
              key={cmd}
              size="small"
              type="dashed"
              style={{ background: 'transparent' }}
              onClick={() => handleSend(cmd)}
              disabled={wsStatus !== 'connected' || loading}
            >
              {cmd}
            </Button>
          ))}
        </Flex>
        <Sender
          loading={loading}
          value={input}
          onChange={setInput}
          disabled={wsStatus !== 'connected'}
          placeholder={wsStatus !== 'connected' ? '连接中...' : '输入消息...'}
          onSubmit={() => handleSend(input)}
        />
      </Flex>
    </div>
  )
}

export default App
