import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import App from './App'
import { api } from './api'
import './index.css'

api.get<{ title: string }>('/site')
  .then(({ title }) => { document.title = title })
  .catch(() => {})

const savedTheme = localStorage.getItem('rdrive-theme')
const prefersDark = window.matchMedia('(prefers-color-scheme: dark)').matches
const initialTheme = savedTheme === 'dark' || savedTheme === 'light'
  ? savedTheme
  : prefersDark ? 'dark' : 'light'
document.documentElement.classList.toggle('dark', initialTheme === 'dark')

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
)
