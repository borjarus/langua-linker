import { beforeEach, describe, expect, it } from 'vitest'
import { applyDeckOrder, moveDeck, readDeckOrder, saveDeckOrder } from '../src/features/home/deckOrder'
import { cardStateTone } from '../src/components/cardStateTone'

const decks = ['a', 'b', 'c', 'd'].map((id) => ({ id }))

describe('deck order', () => {
  beforeEach(() => localStorage.clear())

  it('puts named decks first and keeps the rest in the dashboard order', () => {
    expect(applyDeckOrder(decks, ['c', 'a']).map((deck) => deck.id)).toEqual(['c', 'a', 'b', 'd'])
    expect(applyDeckOrder(decks, ['gone', 'd']).map((deck) => deck.id)).toEqual(['d', 'a', 'b', 'c'])
    expect(applyDeckOrder(decks, []).map((deck) => deck.id)).toEqual(['a', 'b', 'c', 'd'])
  })

  it('moves a deck one place and clamps at the edges', () => {
    expect(moveDeck(['a', 'b', 'c'], 'c', -1)).toEqual(['a', 'c', 'b'])
    expect(moveDeck(['a', 'b', 'c'], 'a', -1)).toEqual(['a', 'b', 'c'])
    expect(moveDeck(['a', 'b', 'c'], 'x', 1)).toEqual(['a', 'b', 'c'])
  })

  it('persists the order and ignores malformed storage', () => {
    saveDeckOrder(['b', 'a'])
    expect(readDeckOrder()).toEqual(['b', 'a'])
    saveDeckOrder([])
    expect(readDeckOrder()).toEqual([])
    localStorage.setItem('ll:demo:deckOrder', '{bad')
    expect(readDeckOrder()).toEqual([])
  })
})

describe('card state tone', () => {
  it('colours new cards blue and reviews yellow', () => {
    expect(cardStateTone('New')).toBe('info')
    expect(cardStateTone('Review')).toBe('highlight')
    expect(cardStateTone('Learning')).toBe('neutral')
  })
})
