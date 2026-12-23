import './index.css'
import './theme'
import { createRoot } from 'react-dom/client'
import { App, createClient } from './app'

createRoot(document.getElementById('root')!).render(<App client={createClient()} />)
