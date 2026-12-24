import '@testing-library/jest-dom/vitest'
import { cleanup } from '@testing-library/react'
import { afterEach, vi } from 'vitest'

// jsdom has neither of these.
HTMLDialogElement.prototype.showModal = function () {
  this.open = true
}
HTMLDialogElement.prototype.close = function () {
  this.open = false
}
vi.stubGlobal('matchMedia', () => ({ matches: false, addEventListener() {} }))
vi.stubGlobal('scrollTo', () => {})

afterEach(() => {
  cleanup()
  localStorage.clear()
  location.hash = ''
})
// Without WebGL the plate is not drawn, and everything around it still works.
HTMLCanvasElement.prototype.getContext = () => null
