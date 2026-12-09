<script lang="ts">
  import type { AssociationDto, AssociationMode } from '../api/types'
  import { useServices } from '../app/context'
  import { ASSOCIATION_MODES, effectiveMode, readAssociationMode, saveAssociationMode } from './associationMode'

  /**
   * What "Generate" makes: a short association, the extended text of the favorite one, or both
   * (contract 1.15). The choice is kept on this device; `mode` is the one that applies now.
   */
  let { associations, mode = $bindable() }: { associations: AssociationDto[]; mode?: AssociationMode } = $props()
  const { i18n } = useServices()
  const group = $props.id()
  let chosen = $state<AssociationMode>(readAssociationMode())
  const hasReady = $derived(associations.some((association) => association.status === 'ready'))
  const applied = $derived(effectiveMode(chosen, hasReady))

  $effect(() => {
    mode = applied
  })

  function choose(next: AssociationMode) {
    chosen = next
    saveAssociationMode(next)
  }
</script>

<fieldset class="modes">
  <legend class="muted">{i18n.t('association.mode.label')}</legend>
  <div class="segmented">
    {#each ASSOCIATION_MODES as option (option)}
      <label class="segment" class:active={applied === option}>
        <input
          type="radio"
          name="{group}-mode"
          value={option}
          checked={applied === option}
          disabled={option === 'extended' && !hasReady}
          onchange={() => choose(option)}
        />
        {i18n.t(`association.mode.${option}`)}
      </label>
    {/each}
  </div>
  {#if applied !== 'basic'}<p class="muted hint">{i18n.t('association.mode.extendedHint')}</p>{/if}
  {#if !hasReady && chosen === 'extended'}<p class="muted hint">{i18n.t('association.mode.needsAssociation')}</p>{/if}
</fieldset>

<style>
  .modes {
    display: grid;
    gap: var(--space-2);
    margin: 0 0 var(--space-3);
    padding: 0;
    border: 0;
  }

  .segmented {
    display: flex;
    border: 1px solid var(--color-border);
    border-radius: var(--radius-sm);
    overflow: hidden;
  }

  .segment {
    flex: 1 1 0;
    display: flex;
    align-items: center;
    justify-content: center;
    min-height: 2.75rem;
    padding: var(--space-1) var(--space-2);
    cursor: pointer;
    text-align: center;
  }

  .segment + .segment {
    border-left: 1px solid var(--color-border);
  }

  .segment input {
    position: absolute;
    opacity: 0;
    pointer-events: none;
  }

  .segment.active {
    background: var(--color-primary);
    color: var(--color-on-primary, #fff);
    font-weight: var(--weight-medium);
  }

  .segment:has(input:disabled) {
    opacity: 0.5;
    cursor: not-allowed;
  }

  .segment:has(input:focus-visible) {
    outline: 2px solid var(--color-primary);
    outline-offset: -2px;
  }

  .hint {
    margin: 0;
    font-size: var(--text-sm);
  }
</style>
