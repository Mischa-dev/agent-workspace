import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'

import '@fontsource-variable/figtree/wght.css'
import '@fontsource/jetbrains-mono/latin-400.css'
import '@fontsource/jetbrains-mono/latin-500.css'
import { App } from './app/App'
import { loadPage } from './app/routes'
import { registerServiceWorker } from './app/serviceWorker'
import { installErrorReporting } from './telemetry/reportErrors'
import './styles/tokens.css'
import './styles/base.css'
import './styles/components.css'
import './styles/shell.css'
import './styles/inApp.css'
import './styles/kit.css'

installErrorReporting()

// The page's own code loads beside its first reads (public/start.js), not after them.
loadPage(window.location.pathname)

const root = document.getElementById('root')

if (!root) {
  throw new Error('Missing root element')
}

// Where the API answers comes first (H1.41); it never fails, and with no
// answer the app keeps to its own origin.
const render = () =>
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  )
void import('./app/clientConfig').then((config) => config.load(), () => null).then(render)

registerServiceWorker()
