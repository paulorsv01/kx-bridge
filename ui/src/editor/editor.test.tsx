import { screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { expect, it } from 'vitest'
import { renderApp, sliced } from '../test/bridge'
import { block, encode, model } from '../test/geometry'

const user = userEvent.setup()
const FILE = 'a'.repeat(64)
const CUBE = 'c'.repeat(64)
const job = sliced({ status: 'slicing', slice: null })
const loops = { key: 'wall_loops', label: 'Wall loops', kind: 'integer', help: 'How many.', min: 0, level: 'simple', per_object: true }
const pattern = { key: 'infill', label: 'Pattern', kind: 'choice', help: '', level: 'expert', choices: [{ value: 'grid', label: 'Grid' }, { value: 'gyroid', label: 'Gyroid' }] }

const bridge = {
  [`GET /files/${FILE}`]: { id: FILE, filename: 'stand.stl', kind: 'model_stl', has_thumbnail: false, metadata: { type: 'model', plates: 1 } },
  [`GET /files/${FILE}/geometry`]: () => new Response(encode(model(block(40, 20, 10)))),
  [`GET /files/${CUBE}/geometry`]: () => new Response(encode(model(block(20, 20, 20)))),
  'GET /files': { files: [], next_page_token: null },
  'POST /files': { id: CUBE },
  'GET /presets': {
    process: [{ id: 'Balanced Fast 0.20 @Kobra X', layer_height_mm: 0.2, is_default: true }],
    filament: [{ id: 'PLA KX', material_family: 'PLA' }],
  },
  'GET /presets/settings': {
    process: [{ title: 'Strength', groups: [{ title: 'Walls', settings: [loops, pattern] }] }],
    filament: [],
    presets: { process: { 'Balanced Fast 0.20 @Kobra X': { wall_loops: '2', infill: 'grid' } }, filament: {} },
  },
  'POST /jobs': job,
  [`GET /jobs/${job.id}`]: job,
}
const button = (name: string | RegExp) => screen.findByRole('button', { name })
const request = (sent: { route: string; body: unknown }[]) =>
  waitFor(() => {
    const found = sent.find(({ route }) => route === 'POST /jobs')
    expect(found).toBeDefined()
    return found!.body as { scene: { objects: Record<string, unknown>[] } } & Record<string, unknown>
  })

it('slices a stored model as it stands, with the filament in the printer', async () => {
  const { sent } = renderApp(`#/prepare/${FILE}`, bridge)
  await user.click(await button('Slice'))
  const body = await request(sent)
  expect(body).toMatchObject({
    file_id: FILE,
    process_preset: 'Balanced Fast 0.20 @Kobra X',
    materials: [{ paint_index: 0, material: 'PLA', color: '#757575', slot_index: 0 }],
    scene: { objects: [{ name: 'part 0', paint_index: 0, parts: [{ file_id: FILE, mesh: 0 }] }] },
  })
  await waitFor(() => expect(location.hash).toBe(`#/job/${job.id}`))
})

it('gives the plate and one object their own settings', async () => {
  const { sent } = renderApp(`#/prepare/${FILE}`, bridge)
  await user.click(await button('All settings'))
  await user.click(screen.getByText('Strength'))
  const field = () => screen.getByLabelText('Wall loops')
  expect(field()).toHaveValue('2')
  await user.clear(field())
  await user.type(field(), '4{Enter}')
  // The level hides what few people change, and the search finds it.
  expect(screen.queryByLabelText('Pattern')).toBeNull()
  await user.type(screen.getByLabelText('Search settings'), 'patt')
  await user.selectOptions(screen.getByLabelText('Pattern'), 'Gyroid')

  await user.click(await button('Back to the plate'))
  await user.click(await button('part 0'))
  await user.click(await button('All settings'))
  await user.click(screen.getByRole('radio', { name: 'part 0' }))
  await user.click(screen.getByText('Strength'))
  expect(field()).toHaveValue('4')
  await user.clear(field())
  await user.type(field(), '6{Enter}')
  await user.click(await button('Slice'))
  const body = await request(sent)
  expect(body.process_settings).toEqual({ wall_loops: '4', infill: 'gyroid' })
  expect(body.scene.objects[0]!.settings).toEqual({ wall_loops: '6' })
})

it('changes a common setting in place, and takes it back', async () => {
  const { sent } = renderApp(`#/prepare/${FILE}`, bridge)
  await user.click(await button('More walls'))
  await user.click(await button('More walls'))
  expect(screen.getByLabelText('Walls')).toHaveValue('4')
  await user.click(await button('Reset Walls'))
  expect(screen.getByLabelText('Walls')).toHaveValue('2')
  await user.click(await button('Less walls'))
  // Only what the catalogue has.
  expect(screen.queryByLabelText('Supports')).toBeNull()
  await user.click(await button('Slice'))
  expect((await request(sent)).process_settings).toEqual({ wall_loops: '1' })
})

it('takes the tools by their letter, but not while somebody types', async () => {
  renderApp(`#/prepare/${FILE}`, bridge)
  await button('Slice')
  await user.keyboard('s')
  expect(screen.getByLabelText('Height')).toHaveValue('10')
  await user.click(await button('All settings'))
  await user.type(screen.getByLabelText('Search settings'), 'mr')
  expect(await button('Scale')).toHaveAttribute('aria-pressed', 'true')
})

it('adds a shape, resizes it, and takes it back', async () => {
  const { sent } = renderApp(`#/prepare/${FILE}`, bridge)
  await user.click(await button('Add model'))
  await user.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Cube' }))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  await user.click(await button('Scale'))
  const height = screen.getByLabelText('Height')
  await user.clear(height)
  await user.type(height, '40{Enter}')
  expect(screen.getByLabelText('Width')).toHaveValue('40')
  await user.click(await button('Duplicate'))
  await user.click(await button('Undo'))
  await user.click(await button('Slice'))
  const { objects } = (await request(sent)).scene
  expect(objects.map(({ parts }) => (parts as { file_id: string }[])[0]!.file_id)).toEqual([FILE, CUBE])
  expect((objects[1]!.matrix as number[]).filter((_, i) => i < 9 && i % 4 === 0)).toEqual([2, 2, 2])
})

it('keeps unsliced changes, and can start over', async () => {
  renderApp(`#/prepare/${FILE}`, bridge)
  await user.click(await button('part 0'))
  await user.click(await button('Duplicate'))
  await waitFor(() => expect(screen.getAllByRole('button', { name: 'part 0' })).toHaveLength(2))
  location.hash = '#/history'
  await screen.findByRole('heading', { name: 'History', level: 1 })
  location.hash = `#/prepare/${FILE}`
  await screen.findByText('Your changes from last time are back.')
  expect(screen.getAllByRole('button', { name: 'part 0' })).toHaveLength(2)
  await user.click(await button('Start over'))
  await waitFor(() => expect(screen.getAllByRole('button', { name: 'part 0' })).toHaveLength(1))
})

it('does not slice an object that hangs over the edge', async () => {
  renderApp(`#/prepare/${FILE}`, bridge)
  await user.click(await button('part 0'))
  const x = screen.getByLabelText('X')
  await user.clear(x)
  await user.type(x, '125{Enter}')
  expect(screen.getByText('Outside the plate')).toBeInTheDocument()
  expect(await button('Slice')).toBeDisabled()
})
