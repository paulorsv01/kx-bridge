import { screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it } from 'vitest'
import { printerState, problem, renderApp, sliced } from './test/bridge'

const user = userEvent.setup()
const job = sliced()
const page = `#/job/${job.id}`
const button = (name: string) => screen.findByRole('button', { name })

describe('starting a print', () => {
  it('needs both confirmations, and names the slice they refer to', async () => {
    const { sent } = renderApp(page, {
      [`GET /jobs/${job.id}`]: job,
      [`POST /jobs/${job.id}/print`]: { ...job, status: 'sending' },
    })
    await user.click(await button('Print'))
    const dialog = within(screen.getByRole('dialog'))
    const print = dialog.getByRole('button', { name: 'Print' })
    expect(await dialog.findByRole('radio', { name: /PLA.*Slot 1/ })).toBeChecked()
    expect(print).toBeDisabled()
    await user.click(dialog.getByLabelText('The plate is empty and clean'))
    expect(print).toBeDisabled()
    await user.click(dialog.getByLabelText('The plate sits flat in its place'))
    await user.click(print)
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
    expect(sent).toEqual([
      {
        route: `POST /jobs/${job.id}/print`,
        body: {
          slice_id: 'slice_1',
          confirmation: { bed_clear: true, plate_in_place: true, confirmed_via: 'ui_dialog' },
        },
      },
    ])
  })

  it('asks for the filament when the bridge could not choose one', async () => {
    const entry = { ...job.slot_mapping!.entries[0]!, slot_index: null, resolution: null, candidates: [0, 1] }
    const ambiguous = sliced({ slot_mapping: { ...job.slot_mapping!, status: 'ambiguous', entries: [entry] } })
    const { sent } = renderApp(page, { [`GET /jobs/${job.id}`]: ambiguous, [`POST /jobs/${job.id}/print`]: ambiguous })
    await user.click(await button('Print'))
    const dialog = within(screen.getByRole('dialog'))
    const slot = await dialog.findByRole('radio', { name: /PLA.*Slot 2/ })
    expect(slot).not.toBeChecked()
    await user.click(dialog.getByLabelText('The plate is empty and clean'))
    await user.click(dialog.getByLabelText('The plate sits flat in its place'))
    expect(dialog.getByRole('button', { name: 'Print' })).toBeDisabled()
    await user.click(slot)
    await user.click(dialog.getByRole('button', { name: 'Print' }))
    await waitFor(() => expect(sent).toHaveLength(1))
    expect(sent[0]!.body).toMatchObject({ slot_mapping: [{ paint_index: 0, slot_index: 1 }] })
  })

  it('says which filament each choice is for, and which slot does not fit', async () => {
    const [first] = job.slot_mapping!.entries
    const second = { ...first!, paint_index: 1, requested: { material: 'PETG', color: '#FF0000' }, slot_index: 1 }
    renderApp(page, {
      [`GET /jobs/${job.id}`]: sliced({ slot_mapping: { ...job.slot_mapping!, entries: [first!, second] } }),
      [`POST /jobs/${job.id}/print`]: () => problem(409, 'slots_changed', 'slot 2 has no PETG loaded'),
    })
    await user.click(await button('Print'))
    const dialog = within(screen.getByRole('dialog'))
    expect(await dialog.findByRole('group', { name: 'Print filament 1, PLA, with' })).toBeInTheDocument()
    expect(dialog.getByRole('group', { name: 'Print filament 2, PETG, with' })).toBeInTheDocument()
    await user.click(dialog.getByLabelText('The plate is empty and clean'))
    await user.click(dialog.getByLabelText('The plate sits flat in its place'))
    await user.click(dialog.getByRole('button', { name: 'Print' }))
    expect(await screen.findByText('slot 2 has no PETG loaded')).toBeInTheDocument()
  })

  it('only sends the file when asked only to send', async () => {
    const { sent } = renderApp(page, { [`GET /jobs/${job.id}`]: job, [`POST /jobs/${job.id}/send`]: job })
    await user.click(await button('Send without printing'))
    await waitFor(() => expect(sent.map(({ route }) => route)).toEqual([`POST /jobs/${job.id}/send`]))
  })
})

describe('a running print', () => {
  const running = sliced({ status: 'printing' })
  const state = printerState({
    active_job_id: job.id,
    printer: { ...printerState().printer, phase: 'printing' },
    progress: {
      fraction: 0.429,
      layer: 377,
      total_layers: 880,
      elapsed_s: 60,
      remaining_s: 7_680,
      slicer_estimate_s: null,
      z_mm_estimated: null,
    },
  })
  const answers = { 'GET /printer': state, [`GET /jobs/${job.id}`]: running }

  it('is cancelled only after a second yes', async () => {
    const { sent } = renderApp('#/', { ...answers, [`POST /jobs/${job.id}/cancel`]: running })
    await screen.findByText('42%')
    await user.click(await button('Cancel print'))
    await user.click(await button('Keep printing'))
    expect(sent).toEqual([])
    await user.click(await button('Cancel print'))
    await user.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Cancel print' }))
    await waitFor(() => expect(sent).toEqual([{ route: `POST /jobs/${job.id}/cancel`, body: { confirm: true } }]))
  })

  // The bridge stops reading the camera when nobody watches, and waits for a viewer.
  it('opens the picture of a camera that sends but is not read', async () => {
    renderApp('#/', {
      ...answers,
      'GET /camera': { pipeline: 'idle', capture: 'confirmed' },
      'POST /camera/stream-token': { token: 'T' },
    })
    expect(await screen.findByText('Waiting for the camera…')).toBeInTheDocument()
    await waitFor(() =>
      expect(screen.getByAltText('Live picture of the printer')).toHaveAttribute('src', '/api/v2/camera/stream?token=T'),
    )
    expect(screen.getByText('42%, Layer 377 of 880')).toBeInTheDocument()
  })

  it('says why the bridge refused a command', async () => {
    renderApp('#/', {
      ...answers,
      [`POST /jobs/${job.id}/pause`]: () => problem(502, 'printer_rejected', 'code 10112'),
    })
    await user.click(await button('Pause'))
    expect(await screen.findByText('The printer refused the command.')).toBeInTheDocument()
    expect(screen.getByText('code 10112')).toBeInTheDocument()
  })

  it('offers no control while the printer is offline', async () => {
    renderApp('#/', {
      ...answers,
      'GET /printer': { ...state, link: { ...state.link, status: 'offline', reason: 'unreachable' } },
    })
    expect(await screen.findByText('The printer is disconnected')).toBeInTheDocument()
    expect(await button('Pause')).toBeDisabled()
    expect(await button('Cancel print')).toBeDisabled()
  })
})

it('asks for the token when the bridge refuses the page, and keeps it', async () => {
  renderApp('#/', {
    'GET /system': ({ headers }: { headers: Record<string, string> }) =>
      headers.Authorization === 'Bearer right' ? {} : problem(401, 'unauthorized'),
  })
  const token = await screen.findByLabelText('Token')
  await user.type(token, 'wrong')
  await user.click(await button('Sign in'))
  expect(await screen.findByText('This token is not valid for the interface.')).toBeInTheDocument()
  await user.clear(token)
  await user.type(token, 'right')
  await user.click(await button('Sign in'))
  expect(await screen.findByText('Ready to print')).toBeInTheDocument()
  expect(localStorage.getItem('kx.token')).toBe('right')
})
