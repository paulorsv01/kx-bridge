import { expect, it } from 'vitest'
import { reached, type Toolpath } from './layers3d'

// The first layer has 10 moves, the second 30, the third 20.
const path: Toolpath = {
  features: ['Travel', 'Outer wall'],
  layers: [
    { z: 0.2, start: 0 },
    { z: 0.4, start: 10 },
    { z: 0.6, start: 40 },
  ],
  moves: 60,
  data: new Uint32Array(),
}

it('finds the move a print has reached by its share of the layers', () => {
  expect(reached(path, 0)).toBe(0)
  expect(reached(path, 1 / 3)).toBe(10)
  // The printer counts 100 layers where the file has three.
  expect(reached(path, 50 / 100)).toBe(25)
  expect(reached(path, 1)).toBe(60)
})
