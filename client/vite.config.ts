import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

// https://vite.dev/config/
export default defineConfig({
  plugins: [react()],
  server: {
    allowedHosts: ['brk.fucku.top'],
    proxy: {
      '/session': {
        target: 'http://localhost:3000',
      },
      '/download': {
        target: 'http://localhost:3000',
      },
      '/ws': {
        target: 'http://localhost:3000',
        ws: true,
      },
    },
  },
  build: {
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            {
              name: 'react-vendor',
              test: /node_modules[\\/]react/,
              priority: 20,
            },
            {
              name: 'ui-vendor',
              test: /node_modules[\\/]antd/,
              priority: 15,
            },
            {
              name: 'ui-vendor1',
              test: /node_modules[\\/]@ant-design/,
              priority: 10,
            },
            {
              name: 'vendor',
              test: /node_modules/,
              priority: 5,
            },
          ],
        },
      },
    },
  },
})
