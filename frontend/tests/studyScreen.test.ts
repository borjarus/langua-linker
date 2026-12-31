import { fireEvent, screen, waitFor, within } from '@testing-library/svelte'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { Id } from '../src/api/types'
import Shell from '../src/app/Shell.svelte'
import { HOLD_MS } from '../src/features/study/freeHold'
import type { SpeechService } from '../src/services/speech'
import { createTestServices, renderWith, type TestServicesOptions } from './helpers/services'

interface OpenOptions extends TestServicesOptions {
  cardIds?: Id[]
  /** Runs before the shell renders, e.g. to install spies. */
  before?: (services: Awaited<ReturnType<typeof createTestServices>>) => void
}

async function openStudy(deckId: string, { cardIds, before, ...options }: OpenOptions = {}) {
  window.history.replaceState(null, '', '#/home')
  const services = await createTestServices({ language: 'en', ...options })
  const session = await services.api.startStudy(cardIds ? { operationId: 'start', deckId, cardIds } : { operationId: 'start', deckId })
  window.history.replaceState(null, '', `#/study/${deckId}?session=${session.sessionId}`)
  before?.(services)
  const stop = services.router.start()
  renderWith(Shell, services)
  await screen.findByRole('button', { name: 'Show answer' })
  return { services, session, stop, user: userEvent.setup() }
}

const heading = () => document.querySelector('[data-screen-heading]')
const ratingButton = (name: string) => within(screen.getByRole('group', { name: 'How well did you remember?' })).getByRole('button', { name: new RegExp(`^${name}`) })
const front = () => document.querySelector('.front')?.textContent?.trim()

async function reveal() {
  await fireEvent.click(screen.getByRole('button', { name: 'Show answer' }))
  await screen.findByRole('group', { name: 'How well did you remember?' })
}

beforeEach(() => {
  document.body.innerHTML = ''
})

describe('study sections follow DeckCapabilities', () => {
  it('Simple: no associations, grammar tips or word links', async () => {
    const { stop } = await openStudy('4')
    await reveal()
    expect(screen.queryByRole('button', { name: 'Show Associations' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Show Grammar tips' })).not.toBeInTheDocument()
    expect(document.querySelector('.word')).toBeNull()
    stop()
  })

  it('TextWithAssociations: associations only, collapsed at first', async () => {
    const { stop } = await openStudy('3')
    await reveal()
    expect(screen.getByRole('button', { name: 'Show Associations' })).toHaveAttribute('aria-expanded', 'false')
    expect(screen.queryByRole('button', { name: 'Show Grammar tips' })).not.toBeInTheDocument()
    stop()
  })

  it('Linguistic: associations, grammar tips and word links', async () => {
    const { stop } = await openStudy('2')
    expect(document.querySelectorAll('.word').length).toBeGreaterThan(0)
    await reveal()
    expect(screen.getByRole('button', { name: 'Show Associations' })).toHaveAttribute('aria-expanded', 'false')
    expect(screen.getByRole('button', { name: 'Show Grammar tips' })).toHaveAttribute('aria-expanded', 'false')
    stop()
  })
})

describe('study interaction', () => {
  it('Space reveals and 1–4 rate; keys typed in inputs are ignored', async () => {
    const { services, stop, user } = await openStudy('1')
    const rateSpy = vi.spyOn(services.api, 'rateCard')
    const input = document.createElement('input')
    document.body.append(input)
    input.focus()
    await user.keyboard(' ')
    expect(screen.getByRole('button', { name: 'Show answer' })).toBeInTheDocument()

    input.blur()
    await user.keyboard(' ')
    await screen.findByRole('group', { name: 'How well did you remember?' })
    await waitFor(() => expect(document.activeElement).toHaveClass('back'))
    await user.keyboard('3')
    await waitFor(() => expect(rateSpy).toHaveBeenCalledWith(expect.objectContaining({ rating: 'Good' })))
    await waitFor(() => expect(document.activeElement).toHaveClass('front'))
    stop()
  })

  it('a double tap commits one rating', async () => {
    const { services, stop } = await openStudy('1')
    const rateSpy = vi.spyOn(services.api, 'rateCard')
    await reveal()
    const good = ratingButton('Good')
    await fireEvent.click(good)
    await fireEvent.click(good)
    await screen.findByRole('button', { name: 'Show answer' })
    expect(rateSpy).toHaveBeenCalledTimes(1)
    stop()
  })

  it('a failed save keeps the card and retries with the same operation', async () => {
    const { services, stop } = await openStudy('1')
    const rateSpy = vi.spyOn(services.api, 'rateCard')
    const card = front()
    await reveal()
    services.mock.failNext('rateCard', 'DB_BUSY')
    await fireEvent.click(ratingButton('Hard'))
    expect(await screen.findByText(/The collection is busy/)).toBeInTheDocument()
    expect(front()).toBe(card)
    await fireEvent.click(screen.getByRole('button', { name: 'Try again' }))
    await screen.findByRole('button', { name: 'Show answer' })
    expect(rateSpy.mock.calls.map(([input]) => input.operationId)).toEqual([rateSpy.mock.calls[0]?.[0].operationId, rateSpy.mock.calls[0]?.[0].operationId])
    stop()
  })

  it('no next card ends in a finished state that leads to the summary', async () => {
    const services = await createTestServices({ language: 'en' })
    const all = await services.api.startStudy({ operationId: 'probe', deckId: '1' })
    const { stop } = await openStudy('1', { cardIds: [all.current?.cardId ?? ''] })
    await reveal()
    await fireEvent.click(ratingButton('Good'))
    expect(await screen.findByText('No more cards in this session.')).toBeInTheDocument()
    await fireEvent.click(screen.getByRole('button', { name: 'Session summary' }))
    await waitFor(() => expect(heading()).toHaveTextContent('Session summary'))
    stop()
  })

  it('shows what the remaining cards are', async () => {
    const { session, stop } = await openStudy('1')
    const { new: fresh, review, learning } = session.counts
    expect(document.querySelector('.split')?.textContent).toBe(`(N:${fresh}, R:${review}${learning > 0 ? `, L:${learning}` : ''})`)
    stop()
  })

  it('the edit button sits in the line of the deck name', async () => {
    const { stop } = await openStudy('1')
    expect(document.querySelector('.card-head .deck-name')).toBeInTheDocument()
    expect(document.querySelector('.card-head .edit-card')).toBeInTheDocument()
    stop()
  })

  it('holding a free spot of the card opens the rating bar; a tap, a move or a word does not', async () => {
    const { services, stop } = await openStudy('1')
    const rateSpy = vi.spyOn(services.api, 'rateCard')
    const cardEl = document.querySelector<HTMLElement>('.card')!
    const bar = () => document.querySelector<HTMLElement>('.reactions')
    // jsdom has no PointerEvent; a MouseEvent carries the same button and position.
    const press = (target: Element) => target.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true, button: 0, clientX: 5, clientY: 5 }))
    const hold = () => new Promise((resolve) => setTimeout(resolve, HOLD_MS + 80))

    press(cardEl)
    await fireEvent.pointerUp(cardEl)
    await hold()
    expect(bar()).toBeNull()

    press(screen.getByRole('button', { name: 'Edit note' }))
    await hold()
    expect(bar()).toBeNull()

    press(cardEl)
    await hold()
    await fireEvent.pointerUp(cardEl)
    // The answer is shown with the bar, so the card is not rated unseen.
    expect(document.querySelector('.back')).toBeInTheDocument()
    expect(within(bar()!).getAllByRole('button')).toHaveLength(4)
    await fireEvent.keyDown(document.body, { key: 'Escape' })
    expect(bar()).toBeNull()

    press(cardEl)
    await hold()
    await fireEvent.click(within(bar()!).getByRole('button', { name: /^Easy/ }))
    await waitFor(() => expect(rateSpy).toHaveBeenCalledWith(expect.objectContaining({ rating: 'Easy' })))
    await screen.findByRole('button', { name: 'Show answer' })
    expect(bar()).toBeNull()
    expect(rateSpy).toHaveBeenCalledTimes(1)
    stop()
  })

  it('undo brings back the previous card', async () => {
    const { stop } = await openStudy('1')
    const first = front()
    await reveal()
    await fireEvent.click(ratingButton('Good'))
    await screen.findByRole('button', { name: 'Show answer' })
    await fireEvent.click(screen.getByRole('button', { name: 'Undo' }))
    expect(await screen.findByText('Last rating undone.')).toBeInTheDocument()
    expect(front()).toBe(first)
    stop()
  })

  it('pause hides the card and ignores shortcuts until the session continues', async () => {
    const { stop, user } = await openStudy('1')
    await fireEvent.click(screen.getByRole('button', { name: 'Pause' }))
    expect(await screen.findByRole('heading', { name: 'Session paused' })).toBeInTheDocument()
    await user.keyboard(' ')
    expect(screen.queryByRole('group', { name: 'How well did you remember?' })).not.toBeInTheDocument()
    await fireEvent.click(screen.getByRole('button', { name: 'Continue' }))
    await screen.findByRole('button', { name: 'Show answer' })
    stop()
  })
})

describe('leaving, resuming and recovery', () => {
  it('asks before leaving an open session; returning does not duplicate subscriptions or loads', async () => {
    let listeners = 0
    let resumes = 0
    const { services, session, stop } = await openStudy('1', {
      before: (graph) => {
        const subscribe = graph.api.onJobEvent.bind(graph.api)
        vi.spyOn(graph.api, 'onJobEvent').mockImplementation((listener) => {
          listeners += 1
          const unsubscribe = subscribe(listener)
          return () => {
            listeners -= 1
            unsubscribe()
          }
        })
        const resume = graph.api.resumeStudy.bind(graph.api)
        vi.spyOn(graph.api, 'resumeStudy').mockImplementation((id) => {
          resumes += 1
          return resume(id)
        })
      },
    })
    expect(listeners).toBe(1)
    expect(resumes).toBe(1)

    await fireEvent.click(screen.getByRole('button', { name: 'Back' }))
    const dialog = await screen.findByRole('dialog', { name: 'Leave the session?' })
    await fireEvent.click(within(dialog).getByRole('button', { name: 'Keep studying' }))
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())
    expect(heading()).toHaveTextContent('Niemiecki — słówka A1')

    await fireEvent.click(screen.getByRole('button', { name: 'Back' }))
    await fireEvent.click(within(await screen.findByRole('dialog', { name: 'Leave the session?' })).getByRole('button', { name: 'Leave session' }))
    await waitFor(() => expect(heading()).toHaveTextContent('Your decks'))
    expect(listeners).toBe(0)
    expect(await screen.findByRole('button', { name: 'Resume session' })).toBeInTheDocument()

    await services.router.navigate({ name: 'study', params: { deckId: '1' }, query: { session: session.sessionId } })
    await screen.findByRole('button', { name: 'Show answer' })
    expect(listeners).toBe(1)
    expect(resumes).toBe(2)
    stop()
  })

  it('a lost session offers a new one instead of an error', async () => {
    window.history.replaceState(null, '', '#/study/1?session=session-404')
    const services = await createTestServices({ language: 'en' })
    const stop = services.router.start()
    renderWith(Shell, services)
    expect(await screen.findByText('This session is no longer available')).toBeInTheDocument()
    await fireEvent.click(screen.getByRole('button', { name: 'Start a new session' }))
    await screen.findByRole('button', { name: 'Show answer' })
    stop()
  })
})

describe('card actions', () => {
  it('suspend moves on with a message; delete asks first; flag shows on the card', async () => {
    const { stop } = await openStudy('1')
    const first = front()
    await fireEvent.click(screen.getByRole('button', { name: 'More card actions' }))
    await fireEvent.click(within(await screen.findByRole('dialog', { name: 'More card actions' })).getByRole('button', { name: 'Suspend card' }))
    expect(await screen.findByText(/Card suspended/)).toBeInTheDocument()
    await waitFor(() => expect(front()).not.toBe(first))

    await fireEvent.click(screen.getByRole('button', { name: 'More card actions' }))
    await fireEvent.click(within(await screen.findByRole('dialog', { name: 'More card actions' })).getByRole('button', { name: 'Flag…' }))
    const flagDialog = await screen.findByRole('dialog', { name: 'Flag this card' })
    await fireEvent.click(within(flagDialog).getByRole('radio', { name: 'Red' }))
    await fireEvent.click(within(flagDialog).getByRole('button', { name: 'Set flag' }))
    expect(await screen.findByText('Flag: Red')).toBeInTheDocument()

    const second = front()
    await fireEvent.click(screen.getByRole('button', { name: 'More card actions' }))
    await fireEvent.click(within(await screen.findByRole('dialog', { name: 'More card actions' })).getByRole('button', { name: 'Delete card…' }))
    const confirm = await screen.findByRole('dialog', { name: 'Delete this card?' })
    await fireEvent.click(within(confirm).getByRole('button', { name: 'Delete card' }))
    expect(await screen.findByText('Card deleted.')).toBeInTheDocument()
    await waitFor(() => expect(front()).not.toBe(second))
    stop()
  })
})

describe('text to speech', () => {
  const speech = (voices: Record<string, boolean>) =>
    ({
      availability: (lang) => (lang in voices ? (voices[lang] ? 'available' : 'noVoice') : 'unsupported'),
      speak: vi.fn<SpeechService['speak']>(),
      stop: () => {},
      onChange: () => () => {},
    }) satisfies SpeechService

  it('speaks when a voice exists', async () => {
    const fake = speech({ de: true })
    const { stop } = await openStudy('1', { speech: fake })
    await fireEvent.click(screen.getByRole('button', { name: 'Listen (German)' }))
    expect(fake.speak).toHaveBeenCalledWith(front(), 'de', 1)
    stop()
  })

  it('distinguishes a missing voice from missing speech support', async () => {
    const noVoice = await openStudy('3', { speech: speech({ en: false }) })
    expect(screen.getByRole('button', { name: 'No English voice installed' })).toHaveAttribute('aria-disabled', 'true')
    noVoice.stop()
    document.body.innerHTML = ''
    const unsupported = await openStudy('3')
    expect(screen.getByRole('button', { name: 'Speech is not available on this device' })).toHaveAttribute('aria-disabled', 'true')
    unsupported.stop()
  })
})

describe('associations and word links', () => {
  it('generation runs in the background and never blocks rating', async () => {
    const { stop } = await openStudy('3', { jobStepMs: 30 })
    await reveal()
    await fireEvent.click(screen.getByRole('button', { name: 'Show Associations' }))
    const count = document.querySelectorAll('.disclosure .item').length
    await fireEvent.click(screen.getByRole('button', { name: 'Generate' }))
    expect(await screen.findByText('Generating a new association — you can keep studying.')).toBeInTheDocument()
    expect(ratingButton('Good')).toBeEnabled()
    await waitFor(() => expect(screen.queryByText('Generating a new association — you can keep studying.')).not.toBeInTheDocument())
    await waitFor(() => expect(document.querySelectorAll('.disclosure .item').length).toBe(count + 1))
    expect(await screen.findByText(/\(demo\)/)).toBeInTheDocument()
    stop()
  })

  it('the extended mode writes the extended text of an association instead of adding one', async () => {
    localStorage.clear()
    let mode: string | undefined
    const { stop } = await openStudy('3', {
      jobStepMs: 30,
      before: (services) => {
        const original = services.api.generateAssociation.bind(services.api)
        services.api.generateAssociation = (input) => {
          mode = input.mode
          return original(input)
        }
      },
    })
    await reveal()
    await fireEvent.click(screen.getByRole('button', { name: 'Show Associations' }))
    const count = document.querySelectorAll('.disclosure .item').length
    await fireEvent.click(screen.getByRole('radio', { name: 'Extended' }))
    expect(screen.getByText(/The extended version adds pronunciation/)).toBeInTheDocument()
    await fireEvent.click(screen.getByRole('button', { name: 'Generate' }))
    expect(mode).toBe('extended')
    expect(await screen.findByText(/Writing the extended version/)).toBeInTheDocument()
    await waitFor(() => expect(screen.queryByText(/Writing the extended version/)).not.toBeInTheDocument())
    expect(document.querySelectorAll('.disclosure .item').length).toBe(count)
    expect(document.querySelector('.disclosure .extended-toggle')?.textContent?.trim()).toBe('Show extended version')
    // The choice is kept on this device.
    expect(document.querySelector<HTMLInputElement>('.disclosure input[type="radio"][value="extended"]')?.checked).toBe(true)
    localStorage.clear()
    stop()
  })

  it('quota errors are shown inline and the card can still be rated', async () => {
    const { stop } = await openStudy('3', { scenario: 'quota' })
    await reveal()
    await fireEvent.click(screen.getByRole('button', { name: 'Show Associations' }))
    await fireEvent.click(screen.getByRole('button', { name: 'Generate' }))
    expect(await screen.findByText('The AI generation limit has been reached.')).toBeInTheDocument()
    expect(ratingButton('Good')).toBeEnabled()
    stop()
  })

  it('a resolved word opens a sheet with its translation', async () => {
    const { stop } = await openStudy('2')
    const linked = screen.getAllByRole('button', { name: /: linked word$/ })[0]
    if (!linked) throw new Error('expected a resolved link')
    await fireEvent.click(linked)
    const sheet = await screen.findByRole('dialog', { name: linked.textContent?.trim() ?? '' })
    await waitFor(() => expect(sheet.querySelector('.translation')).not.toBeNull())
    // Empty sections are left out of the sheet instead of showing "(0)".
    expect([...sheet.querySelectorAll('.disclosure .count')].map((count) => count.textContent?.trim())).not.toContain('0')
    stop()
  })

  it('an ambiguous word asks for a choice and saves it', async () => {
    const { stop } = await openStudy('2', { scenario: 'ambiguous' })
    const ambiguous = screen.getAllByRole('button', { name: /several possible words/ })[0]
    if (!ambiguous) throw new Error('expected an ambiguous link')
    await fireEvent.click(ambiguous)
    const sheet = await screen.findByRole('dialog')
    const use = within(sheet).getByRole('button', { name: 'Use this word' })
    expect(use).toBeDisabled()
    await fireEvent.click(within(sheet).getAllByRole('radio')[0] as HTMLElement)
    await fireEvent.click(use)
    expect(await within(sheet).findByText('Your choice is saved for this sentence.')).toBeInTheDocument()
    await waitFor(() => expect(sheet.querySelector('.translation')).not.toBeNull())
    stop()
  })

  it('a word missing from the decks is added from the sentence and linked without leaving', async () => {
    const { services, stop } = await openStudy('2', { scenario: 'ambiguous' })
    const saveSpy = vi.spyOn(services.api, 'saveNote')
    const missing = screen.getAllByRole('button', { name: /: no matching word$/ })[0]
    if (!missing) throw new Error('expected an unresolved link')
    await fireEvent.click(missing)
    const sheet = await screen.findByRole('dialog')
    const word = await within(sheet).findByRole('textbox', { name: 'Word' })
    // The base form of the phrase pre-fills the new word.
    expect((word as HTMLInputElement).value).not.toBe('')
    // The deck of the language with the most words is offered, not the sentence's own deck.
    const editor = await services.api.getEditorData()
    const words = editor.decks.filter((deck) => deck.targetLanguage === 'de').sort((a, b) => b.wordCount - a.wordCount)[0]
    expect(words?.wordCount).toBeGreaterThan(0)
    expect((within(sheet).getByRole('combobox', { name: 'Deck' }) as HTMLSelectElement).value).toBe(words?.id)
    const add = within(sheet).getByRole('button', { name: 'Add and link' })
    expect(add).toBeDisabled()
    await fireEvent.input(within(sheet).getByRole('textbox', { name: 'Translation' }), { target: { value: 'zamknięty' } })
    await fireEvent.click(add)
    await waitFor(() => expect(sheet.querySelector('.translation')).not.toBeNull())
    expect(saveSpy).toHaveBeenCalledTimes(1)
    expect(saveSpy.mock.calls[0]?.[0]).toMatchObject({ noteId: null, back: 'zamknięty', wordLinks: null })
    expect(window.location.hash).toMatch(/^#\/study\//)
    stop()
  })
})

describe('words without a link and the deck of the card', () => {
  it('names the deck of the card above it', async () => {
    const { session, stop } = await openStudy('2')
    expect(screen.getByText(`Deck: ${session.current?.deckName}`)).toBeInTheDocument()
    stop()
  })

  it('a word the content left unlinked can be linked to a new word', async () => {
    const { services, stop } = await openStudy('2')
    const addSpy = vi.spyOn(services.api, 'addWordLink')
    const unlinked = screen.getAllByRole('button', { name: /: no link — add one$/ })[0]
    if (!unlinked) throw new Error('expected a word without a link')
    const surface = unlinked.textContent?.trim() ?? ''
    await fireEvent.click(unlinked)
    const sheet = await screen.findByRole('dialog', { name: surface })
    expect(within(sheet).getByText('This word has no link yet. Link it to a word from your decks or add a new one.')).toBeInTheDocument()
    await within(sheet).findByRole('textbox', { name: 'Word' })
    await fireEvent.input(within(sheet).getByRole('textbox', { name: 'Translation' }), { target: { value: 'tłumaczenie' } })
    await fireEvent.click(within(sheet).getByRole('button', { name: 'Add and link' }))
    await waitFor(() => expect(sheet.querySelector('.translation')).not.toBeNull())
    expect(addSpy).toHaveBeenCalledTimes(1)
    expect(addSpy.mock.calls[0]?.[0]).toMatchObject({ surface })
    // The word is now a link of the sentence.
    await fireEvent.click(within(sheet).getAllByRole('button', { name: /close/i })[0] as HTMLElement)
    expect(screen.getAllByRole('button', { name: `${surface}: your choice` }).length).toBeGreaterThan(0)
    stop()
  })
})

describe('section chips above the card', () => {
  it('show the counts with the question and open their section after the answer', async () => {
    const { stop } = await openStudy('1')
    const count = screen.getByRole('img', { name: /associations?$/ })
    expect(count).toHaveTextContent(/\d/)
    await reveal()
    const chip = screen.getByRole('button', { name: /associations?$/ })
    expect(screen.getByRole('button', { name: 'Show Associations' })).toHaveAttribute('aria-expanded', 'false')
    await fireEvent.click(chip)
    const toggle = await screen.findByRole('button', { name: 'Hide Associations' })
    expect(toggle).toHaveAttribute('aria-expanded', 'true')
    expect(document.activeElement).toBe(toggle)
    stop()
  })
})
