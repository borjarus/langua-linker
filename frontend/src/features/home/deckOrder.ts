import type { Id } from '../../api/types'
import { APP_PROFILE, storageKey } from '../../app/profile'

const KEY = storageKey(APP_PROFILE, 'deckOrder')

/**
 * The learner's own order of the dashboard decks, kept on this device like the theme. Decks it
 * does not name (new ones) keep the dashboard order after the named ones.
 */
export function readDeckOrder(): Id[] {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(KEY) ?? '[]')
    return Array.isArray(parsed) ? parsed.filter((id): id is Id => typeof id === 'string') : []
  } catch {
    return []
  }
}

/** `[]` returns to the dashboard order. A failure to persist only loses the order. */
export function saveDeckOrder(order: Id[]): void {
  try {
    if (order.length === 0) localStorage.removeItem(KEY)
    else localStorage.setItem(KEY, JSON.stringify(order))
  } catch {
    // A convenience; never breaks the dashboard.
  }
}

/** Named decks first in the saved order, the rest after them in their given order. */
export function applyDeckOrder<T extends { id: Id }>(decks: readonly T[], order: readonly Id[]): T[] {
  const rank = new Map(order.map((id, index) => [id, index]))
  const at = (deck: T) => rank.get(deck.id) ?? Number.POSITIVE_INFINITY
  return decks
    .map((deck, index) => ({ deck, index }))
    .sort((a, b) => at(a.deck) - at(b.deck) || a.index - b.index)
    .map(({ deck }) => deck)
}

/** The shown ids with `id` moved by `delta` places (clamped); unknown ids change nothing. */
export function moveDeck(shown: readonly Id[], id: Id, delta: number): Id[] {
  const from = shown.indexOf(id)
  if (from < 0) return [...shown]
  const to = Math.min(Math.max(from + delta, 0), shown.length - 1)
  const next = [...shown]
  next.splice(from, 1)
  next.splice(to, 0, id)
  return next
}
