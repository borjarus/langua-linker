import type { Id } from '../../api/types'

/** Decks nest at most this many levels deep (a top-level deck is level 1), as in Rust. */
export const MAX_DECK_DEPTH = 3

interface TreeDeck {
  id: Id
  parentId: Id | null
}

/** Level of `id`: 1 for a top-level deck. */
export function depthOf(id: Id, decks: readonly TreeDeck[]): number {
  let level = 1
  let parent = decks.find((deck) => deck.id === id)?.parentId ?? null
  while (parent && level <= decks.length) {
    level += 1
    const current: Id = parent
    parent = decks.find((deck) => deck.id === current)?.parentId ?? null
  }
  return level
}

/** Levels of the subtree of `id`: 1 for a deck without subdecks. */
export function heightOf(id: Id, decks: readonly TreeDeck[], guard = 0): number {
  if (guard > MAX_DECK_DEPTH * 4) return 1
  const children = decks.filter((deck) => deck.parentId === id)
  return 1 + Math.max(0, ...children.map((child) => heightOf(child.id, decks, guard + 1)))
}

/** Whether a deck with a subtree of `height` levels fits under `parent` (`null` = top level). */
export function fitsUnder(parent: Id | null, height: number, decks: readonly TreeDeck[]): boolean {
  return (parent === null ? 0 : depthOf(parent, decks)) + height <= MAX_DECK_DEPTH
}
