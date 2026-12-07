import { beforeEach, describe, expect, it } from 'vitest'
import { depthOf, fitsUnder, heightOf } from '../src/features/deck/deckDepth'
import { initialNoteType, readLastNote, saveDefaultNoteType, saveLastNote } from '../src/features/editor/editorPrefs'

describe('deck depth', () => {
  // A (1) → B (2) → C (3); D (1) → E (2)
  const decks = [
    { id: 'A', parentId: null },
    { id: 'B', parentId: 'A' },
    { id: 'C', parentId: 'B' },
    { id: 'D', parentId: null },
    { id: 'E', parentId: 'D' },
  ]

  it('counts levels from the top and subtree heights', () => {
    expect([depthOf('A', decks), depthOf('B', decks), depthOf('C', decks)]).toEqual([1, 2, 3])
    expect([heightOf('A', decks), heightOf('D', decks), heightOf('C', decks)]).toEqual([3, 2, 1])
  })

  it('allows at most three levels', () => {
    expect(fitsUnder('B', 1, decks)).toBe(true)
    expect(fitsUnder('C', 1, decks)).toBe(false)
    // D with its subdeck fits only under a top-level deck.
    expect(fitsUnder('A', heightOf('D', decks), decks)).toBe(true)
    expect(fitsUnder('B', heightOf('D', decks), decks)).toBe(false)
    expect(fitsUnder(null, 3, decks)).toBe(true)
  })
})

describe('editor preferences', () => {
  beforeEach(() => localStorage.clear())

  it('opens a new note with the chosen default type', () => {
    expect(initialNoteType(['Basic', 'BasicAndReversed', 'Sentence', 'SentenceAndReversed'])).toBe('Basic')
    saveDefaultNoteType('SentenceAndReversed')
    expect(initialNoteType(['Basic', 'BasicAndReversed', 'Sentence', 'SentenceAndReversed'])).toBe('SentenceAndReversed')
  })

  it('"last used" follows the last saved note, and the deck is remembered', () => {
    saveDefaultNoteType('last')
    saveLastNote('7', 'BasicAndReversed')
    expect(initialNoteType(['Basic', 'BasicAndReversed'])).toBe('BasicAndReversed')
    expect(readLastNote()).toEqual({ deckId: '7', noteType: 'BasicAndReversed' })
  })
})
