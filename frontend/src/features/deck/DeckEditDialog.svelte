<script lang="ts">
  import { untrack } from 'svelte'
  import type { DeckOverviewDto, EditorDeckOptionDto, ErrorDto, UpdateDeckInput } from '../../api/types'
  import { useServices } from '../../app/context'
  import Dialog from '../../components/Dialog.svelte'
  import ErrorState from '../../components/ErrorState.svelte'
  import { fitsUnder, heightOf } from './deckDepth'

  interface Props {
    open: boolean
    overview: DeckOverviewDto
    /** Every deck; the deck itself and its subdecks are not offered as a new parent (no cycles). */
    decks: EditorDeckOptionDto[]
    onclose: () => void
    onsave: (patch: UpdateDeckInput['patch']) => Promise<ErrorDto | null>
  }

  let { open, overview, decks, onclose, onsave }: Props = $props()
  const { i18n } = useServices()
  const ids = $props.id()

  let name = $state('')
  let description = $state('')
  let parentId = $state('')
  let inStudy = $state(true)
  /** The daily limit field; empty (`null`) = no limit. */
  let dailyLimit = $state<number | null>(null)
  let weight = $state(5)
  let touched = $state(false)
  let saving = $state(false)
  let error = $state<ErrorDto | null>(null)

  // Each opening starts from the stored deck; a background refresh does not reset what is typed.
  $effect.pre(() => {
    if (!open) return
    untrack(() => {
      name = overview.deck.name
      description = overview.description
      parentId = overview.deck.parentId ?? ''
      inStudy = overview.deck.inStudy
      dailyLimit = overview.deck.dailyLimit
      weight = overview.deck.weight
      touched = false
      error = null
    })
  })

  const excluded = $derived(new Set([overview.deck.id, ...overview.subdecks.map((deck) => deck.id)]))
  // A parent is offered when the deck with its own subdecks still fits 3 levels under it.
  const height = $derived(heightOf(overview.deck.id, decks))
  const parents = $derived(decks.filter((deck) => !excluded.has(deck.id) && fitsUnder(deck.id, height, decks)))
  const limitValue = $derived(typeof dailyLimit === 'number' && !Number.isNaN(dailyLimit) ? dailyLimit : null)
  const limitInvalid = $derived(limitValue !== null && !(Number.isInteger(limitValue) && limitValue >= 1 && limitValue <= 9999))
  const hasParent = $derived(parentId !== '')
  const nameMissing = $derived(name.trim() === '')
  const moving = $derived((overview.deck.parentId ?? '') !== parentId)

  async function submit(event: SubmitEvent) {
    event.preventDefault()
    touched = true
    if (nameMissing || limitInvalid || saving) return
    const patch: UpdateDeckInput['patch'] = {}
    if (name.trim() !== overview.deck.name) patch.name = name.trim()
    if (description.trim() !== overview.description) patch.description = description.trim()
    if (moving) patch.parentId = parentId || null
    if (inStudy !== overview.deck.inStudy) patch.inStudy = inStudy
    if (limitValue !== overview.deck.dailyLimit) patch.dailyLimit = limitValue
    if (weight !== overview.deck.weight) patch.weight = weight
    if (Object.keys(patch).length === 0) {
      onclose()
      return
    }
    saving = true
    error = await onsave(patch)
    saving = false
  }
</script>

<Dialog {open} title={i18n.t('deck.edit.title')} onclose={() => !saving && onclose()}>
  <form id="{ids}-form" class="stack" novalidate onsubmit={submit}>
    <div class="field">
      <label for="{ids}-name">{i18n.t('deck.form.name')}</label>
      <input
        id="{ids}-name"
        class="input"
        bind:value={name}
        maxlength="120"
        autocomplete="off"
        aria-invalid={touched && nameMissing}
        aria-describedby={touched && nameMissing ? `${ids}-name-error` : undefined}
      />
      {#if touched && nameMissing}<p id="{ids}-name-error" class="field-error">{i18n.t('deck.form.nameRequired')}</p>{/if}
    </div>
    <div class="field">
      <label for="{ids}-description">{i18n.t('deck.edit.description')}</label>
      <textarea id="{ids}-description" class="input" rows="3" maxlength="2000" bind:value={description}></textarea>
    </div>
    <div class="field">
      <label for="{ids}-parent">{i18n.t('deck.edit.parent')}</label>
      <select id="{ids}-parent" class="input" bind:value={parentId}>
        <option value="">{i18n.t('deck.edit.topLevel')}</option>
        {#each parents as deck (deck.id)}<option value={deck.id}>{deck.name}</option>{/each}
      </select>
      <p class="muted hint">{i18n.t('deck.edit.tooDeep')}</p>
      {#if moving}
        <p class="muted" role="status">
          {i18n.t('deck.edit.moveScope', { decks: overview.subdecks.length + 1, cards: overview.deck.counts.total })}
        </p>
      {/if}
    </div>
    <div class="check-field">
      <label class="check">
        <input type="checkbox" bind:checked={inStudy} aria-describedby="{ids}-in-study-hint" />
        <span>{i18n.t('deck.edit.inStudy')}</span>
      </label>
      <p id="{ids}-in-study-hint" class="muted hint">{i18n.t('deck.edit.inStudyHint')}</p>
    </div>
    <div class="field">
      <label for="{ids}-limit">{i18n.t('deck.edit.dailyLimit')}</label>
      <input
        id="{ids}-limit"
        class="input narrow"
        type="number"
        inputmode="numeric"
        min="1"
        max="9999"
        bind:value={dailyLimit}
        aria-invalid={limitInvalid}
        aria-describedby="{ids}-limit-hint"
      />
      <p id="{ids}-limit-hint" class="muted hint">{i18n.t('deck.edit.dailyLimitHint')}</p>
      {#if limitInvalid}<p class="field-error" role="alert">{i18n.t('deck.edit.dailyLimitError')}</p>{/if}
    </div>
    {#if hasParent}
      <div class="field">
        <label for="{ids}-weight">{i18n.t('deck.edit.weight')}: <strong>{weight}</strong></label>
        <input id="{ids}-weight" type="range" min="1" max="10" step="1" bind:value={weight} aria-describedby="{ids}-weight-hint" />
        <p id="{ids}-weight-hint" class="muted hint">{i18n.t('deck.edit.weightHint')}</p>
      </div>
    {/if}
    {#if error}<ErrorState {error} compact />{/if}
  </form>
  {#snippet actions()}
    <button type="button" class="btn" disabled={saving} onclick={onclose}>{i18n.t('common.cancel')}</button>
    <button type="submit" form="{ids}-form" class="btn btn-primary" disabled={saving} aria-busy={saving}>{i18n.t('common.save')}</button>
  {/snippet}
</Dialog>

<style>
  .check {
    display: flex;
    align-items: flex-start;
    gap: var(--space-2);
    min-height: var(--touch-target);
    cursor: pointer;
  }

  .check input {
    width: 1.25rem;
    height: 1.25rem;
    margin-top: 0.15rem;
    flex: none;
    accent-color: var(--color-primary);
  }

  .narrow {
    max-width: 10rem;
  }

  input[type='range'] {
    width: 100%;
    accent-color: var(--color-primary);
  }

  .hint {
    margin: 0;
    font-size: var(--text-sm);
  }

  .field-error {
    color: var(--color-error);
    font-size: var(--text-sm);
  }
</style>
