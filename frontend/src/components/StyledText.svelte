<script lang="ts">
  import type { StyledRun } from '../services/markdown'

  let { run }: { run: StyledRun } = $props()
</script>

{#snippet code()}{#if run.code}<code>{run.text}</code>{:else}{run.text}{/if}{/snippet}
{#snippet link()}{#if run.link}<span class="link">{@render code()}</span>{:else}{@render code()}{/if}{/snippet}
{#snippet strike()}{#if run.strike}<s>{@render link()}</s>{:else}{@render link()}{/if}{/snippet}
{#snippet italic()}{#if run.italic}<em>{@render strike()}</em>{:else}{@render strike()}{/if}{/snippet}
{#if run.bold}<strong>{@render italic()}</strong>{:else}{@render italic()}{/if}

<style>
  code {
    padding: 0.1em 0.3em;
    border-radius: var(--radius-sm);
    background: var(--color-surface-sunken);
    font-size: 0.92em;
  }

  .link {
    text-decoration: underline;
  }
</style>
