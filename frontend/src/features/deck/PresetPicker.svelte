<script lang="ts">
  import { untrack } from 'svelte'
  import { toErrorDto } from '../../api/errors'
  import type { ErrorDto, Id, PresetDto } from '../../api/types'
  import { useServices } from '../../app/context'
  import Chip from '../../components/Chip.svelte'
  import Dialog from '../../components/Dialog.svelte'
  import ErrorState from '../../components/ErrorState.svelte'
  import Icon from '../../components/Icon.svelte'
  import { useQuery } from '../../services/query.svelte'
  import QueryView from '../shared/QueryView.svelte'
  import { newOperationId } from '../../services/operationId'

  interface Props {
    currentId: Id
    onclose: () => void
    onpick: (preset: PresetDto) => Promise<ErrorDto | null>
    onedit: (preset: PresetDto) => void
    /** A preset was duplicated or deleted; decks may have moved to another preset. */
    onchanged: () => void
  }

  let { currentId, onclose, onpick, onedit, onchanged }: Props = $props()
  const { api, i18n, queries, toasts } = useServices()
  const presets = useQuery(queries, () => ({ key: ['presets'], fetch: () => api.listPresets() }))
  const group = $props.id()

  let choice = $state<Id>(untrack(() => currentId))
  let saving = $state(false)
  let error = $state<ErrorDto | null>(null)

  /** The preset whose deletion waits for confirmation in its row. */
  let confirmingDelete = $state<Id | null>(null)

  async function duplicate(preset: PresetDto) {
    if (saving) return
    saving = true
    error = null
    try {
      const copy = await api.savePreset({
        operationId: newOperationId(),
        presetId: null,
        expectedVersion: null,
        name: i18n.t('deck.preset.copyName', { name: preset.name }),
        config: preset.config,
      })
      queries.invalidate(['presets'])
      choice = copy.id
      toasts.show(i18n.t('deck.preset.duplicated', { name: copy.name }), 'success')
      onchanged()
    } catch (caught) {
      error = toErrorDto(caught)
    } finally {
      saving = false
    }
  }

  async function remove(preset: PresetDto) {
    if (saving) return
    saving = true
    error = null
    try {
      const result = await api.deletePreset({ operationId: newOperationId(), presetId: preset.id, expectedVersion: preset.version })
      confirmingDelete = null
      queries.invalidate(['presets'])
      if (choice === preset.id) choice = currentId === preset.id ? '' : currentId
      toasts.show(i18n.t('deck.preset.deleted', { name: preset.name, count: result.movedDecks }), 'success')
      onchanged()
    } catch (caught) {
      error = toErrorDto(caught)
    } finally {
      saving = false
    }
  }

  async function apply(list: PresetDto[]) {
    const preset = list.find((item) => item.id === choice)
    if (!preset || saving) return
    if (preset.id === currentId) {
      onclose()
      return
    }
    saving = true
    error = await onpick(preset)
    saving = false
  }
</script>

<Dialog open title={i18n.t('deck.preset.pickTitle')} onclose={() => !saving && onclose()}>
  <QueryView query={presets}>
    {#snippet ready(list)}
      <fieldset class="presets">
        <legend class="visually-hidden">{i18n.t('deck.preset.pickTitle')}</legend>
        {#each list as preset (preset.id)}
          <div class="preset" class:checked={choice === preset.id}>
            <label class="choice">
              <input type="radio" name={group} value={preset.id} bind:group={choice} />
              <span class="text">
                <strong>{preset.name}</strong>
                <span class="muted">
                  {i18n.t('deck.preset.summary', { newPerDay: preset.config.newPerDay, reviewsPerDay: preset.config.reviewsPerDay, retention: i18n.formatPercent(preset.config.desiredRetention) })}
                </span>
                <span class="row">
                  <Chip label={i18n.t('deck.preset.usedBy', { count: preset.dependentDecks })} />
                  {#if preset.builtIn}<Chip label={i18n.t('deck.preset.builtIn')} tone="info" />{/if}
                  {#if preset.id === currentId}<Chip label={i18n.t('deck.preset.current')} tone="primary" />{/if}
                </span>
              </span>
            </label>
            {#if confirmingDelete === preset.id}
              <div class="confirm" role="group" aria-label={i18n.t('deck.preset.deleteNamed', { name: preset.name })}>
                <p>{preset.dependentDecks > 0 ? i18n.t('deck.preset.deleteMoves', { count: preset.dependentDecks }) : i18n.t('deck.preset.deleteUnused')}</p>
                <div class="row actions">
                  <button type="button" class="btn" disabled={saving} onclick={() => (confirmingDelete = null)}>{i18n.t('common.cancel')}</button>
                  <button type="button" class="btn btn-danger" disabled={saving} aria-busy={saving} onclick={() => remove(preset)}>
                    <Icon name="trash" />{i18n.t('deck.preset.deleteConfirm')}
                  </button>
                </div>
              </div>
            {:else}
              <div class="row actions">
                <button type="button" class="btn btn-ghost" disabled={saving} onclick={() => onedit(preset)} aria-label={i18n.t('deck.preset.editNamed', { name: preset.name })}>
                  <Icon name="edit" />{i18n.t('deck.preset.edit')}
                </button>
                <button type="button" class="btn btn-ghost" disabled={saving} onclick={() => duplicate(preset)} aria-label={i18n.t('deck.preset.duplicateNamed', { name: preset.name })}>
                  <Icon name="copy" />{i18n.t('deck.preset.duplicate')}
                </button>
                {#if !preset.builtIn}
                  <button type="button" class="btn btn-ghost danger" disabled={saving} onclick={() => (confirmingDelete = preset.id)} aria-label={i18n.t('deck.preset.deleteNamed', { name: preset.name })}>
                    <Icon name="trash" />{i18n.t('deck.preset.delete')}
                  </button>
                {/if}
              </div>
            {/if}
          </div>
        {/each}
      </fieldset>
      {#if error}<ErrorState {error} compact />{/if}
      <div class="row footer">
        <button type="button" class="btn" disabled={saving} onclick={onclose}>{i18n.t('common.cancel')}</button>
        <button type="button" class="btn btn-primary" disabled={saving} aria-busy={saving} onclick={() => apply(list)}>{i18n.t('deck.preset.use')}</button>
      </div>
    {/snippet}
  </QueryView>
</Dialog>

<style>
  .presets {
    display: grid;
    gap: var(--space-2);
    margin: 0 0 var(--space-4);
    padding: 0;
    border: 0;
  }

  .preset {
    display: grid;
    gap: var(--space-1);
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--color-border);
    border-radius: var(--radius-sm);
  }

  .preset.checked {
    border-color: var(--color-primary);
    background: var(--color-primary-soft);
  }

  .choice {
    display: flex;
    align-items: flex-start;
    gap: var(--space-3);
    min-height: var(--touch-target);
    cursor: pointer;
  }

  .choice input {
    width: 1.25rem;
    height: 1.25rem;
    margin-top: 0.15rem;
    flex: none;
  }

  .text {
    display: grid;
    gap: var(--space-1);
    min-width: 0;
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  .footer {
    justify-content: flex-end;
  }

  .actions {
    flex-wrap: wrap;
    gap: var(--space-1);
  }

  .danger {
    color: var(--color-error);
  }

  .confirm {
    display: grid;
    gap: var(--space-2);
    padding: var(--space-2);
    border: 1px solid var(--color-error);
    border-radius: var(--radius-sm);
    font-size: var(--text-sm);
  }

  .confirm p {
    margin: 0;
  }
</style>
