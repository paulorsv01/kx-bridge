const STORAGE_KEY = 'kx.theme'
const system = matchMedia('(prefers-color-scheme: dark)')

export type Theme = 'auto' | 'light' | 'dark'

export function readTheme(): Theme {
  const stored = localStorage.getItem(STORAGE_KEY)
  return stored === 'light' || stored === 'dark' ? stored : 'auto'
}

function apply() {
  const theme = readTheme()
  document.documentElement.classList.toggle('dark', theme === 'dark' || (theme === 'auto' && system.matches))
}

export function setTheme(theme: Theme) {
  localStorage.setItem(STORAGE_KEY, theme)
  apply()
}

apply()
system.addEventListener('change', apply)
