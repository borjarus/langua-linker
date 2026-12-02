import type { CardState } from '../api/types'
import type { ChipTone } from './Chip.svelte'

/** Chip colour of a card state: new cards blue, reviews yellow, the learning steps neutral. */
export function cardStateTone(state: CardState): ChipTone {
  switch (state) {
    case 'New':
      return 'info'
    case 'Review':
      return 'highlight'
    default:
      return 'neutral'
  }
}
