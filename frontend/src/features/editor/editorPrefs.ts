import type { Id, NoteTypeKind } from '../../api/types'
import { APP_PROFILE, storageKey } from '../../app/profile'

export const NOTE_TYPE_KINDS: readonly NoteTypeKind[] = ['Basic', 'BasicAndReversed', 'Sentence', 'SentenceAndReversed']
/** The note type a new note starts with: one of the kinds, or the one of the last saved note. */
export type DefaultNoteType = NoteTypeKind | 'last'

const DEFAULT_KEY = storageKey(APP_PROFILE, 'editor.defaultNoteType')
const LAST_KEY = storageKey(APP_PROFILE, 'editor.last')

function read(key: string): string | null {
  try {
    return localStorage.getItem(key)
  } catch {
    return null
  }
}

function write(key: string, value: string): void {
  try {
    localStorage.setItem(key, value)
  } catch {
    // A convenience kept on this device; a failure only forgets the choice.
  }
}

const isKind = (value: unknown): value is NoteTypeKind => typeof value === 'string' && (NOTE_TYPE_KINDS as readonly string[]).includes(value)

/** Settings → "Note type of a new card"; `Basic` until chosen. */
export function readDefaultNoteType(): DefaultNoteType {
  const value = read(DEFAULT_KEY)
  return value === 'last' || isKind(value) ? value : 'Basic'
}

export function saveDefaultNoteType(value: DefaultNoteType): void {
  write(DEFAULT_KEY, value)
}

/** Deck and note type of the last saved new note. */
export function readLastNote(): { deckId: Id | null; noteType: NoteTypeKind | null } {
  try {
    const parsed: unknown = JSON.parse(read(LAST_KEY) ?? '{}')
    const record = (parsed ?? {}) as Record<string, unknown>
    return {
      deckId: typeof record.deckId === 'string' ? record.deckId : null,
      noteType: isKind(record.noteType) ? record.noteType : null,
    }
  } catch {
    return { deckId: null, noteType: null }
  }
}

export function saveLastNote(deckId: Id, noteType: NoteTypeKind): void {
  write(LAST_KEY, JSON.stringify({ deckId, noteType }))
}

/** The note type a new note opens with. */
export function initialNoteType(available: readonly NoteTypeKind[]): NoteTypeKind {
  const choice = readDefaultNoteType()
  const wanted = choice === 'last' ? (readLastNote().noteType ?? 'Basic') : choice
  return available.includes(wanted) ? wanted : (available[0] ?? 'Basic')
}
