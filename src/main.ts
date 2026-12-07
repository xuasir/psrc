import { createApp } from 'vue'
import App from './App.vue'
import './style.css'
import { recordFrontendEvent } from './services/diagnostics'

// 初始化前端入口并挂载到根节点。
const app = createApp(App)
app.config.errorHandler = () => { recordFrontendEvent('vue-error') }
window.addEventListener('error', () => { recordFrontendEvent('window-error') })
window.addEventListener('unhandledrejection', () => { recordFrontendEvent('unhandled-rejection') })
app.mount('#app')
recordFrontendEvent('mounted')
