import type { AssociationMode } from '../api/types'
import { APP_PROFILE, storageKey } from '../app/profile'

export const ASSOCIATION_MODES: readonly AssociationMode[] = ['basic', 'extended', 'both']

const KEY = storageKey(APP_PROFILE, 'association.mode')

/** The last chosen generation mode on this device; `basic` until chosen. */
export function readAssociationMode(): AssociationMode {
  try {
    const value = localStorage.getItem(KEY)
    return (ASSOCIATION_MODES as readonly string[]).includes(value ?? '') ? (value as AssociationMode) : 'basic'
  } catch {
    return 'basic'
  }
}

export function saveAssociationMode(mode: AssociationMode): void {
  try {
    localStorage.setItem(KEY, mode)
  } catch {
    // A convenience kept on this device; a failure only forgets the choice.
  }
}

/** `extended` needs an association to extend; without one, `both` makes it first. */
export function effectiveMode(mode: AssociationMode, hasAssociation: boolean): AssociationMode {
  return mode === 'extended' && !hasAssociation ? 'both' : mode
}
